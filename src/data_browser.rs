use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::catalogue::{self, db};

use crate::bookmarks::Bookmarks;
use crate::browse_pattern::glob_match;
use crate::cbf_loader::{is_cbf_path, numbered_stem};
use crate::config::{DataBrowserConfig, DatasetConfig, ProposalSource};
use crate::recent_files::{self, RecentMonitored};

// ─── Proposal cache ───────────────────────────────────────────────────────────

#[derive(serde::Serialize, serde::Deserialize)]
struct ProposalCache {
    timestamp_secs: u64,
    base_path: String,
    proposals: Vec<String>,
}

fn cache_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join(".config")
            .join("pumpkin")
            .join("proposals_cache.json")
    })
}

fn load_proposal_cache() -> Option<ProposalCache> {
    let path = cache_path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_proposal_cache(proposals: &[String], base_path: &str) {
    let Some(path) = cache_path() else { return };
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let cache = ProposalCache {
        timestamp_secs: unix_now(),
        base_path: base_path.to_string(),
        proposals: proposals.to_vec(),
    };
    if let Ok(json) = serde_json::to_string(&cache) {
        let _ = std::fs::write(path, json);
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_is_fresh(cache: &ProposalCache) -> bool {
    unix_now().saturating_sub(cache.timestamp_secs) < 86_400
}

/// Blocking: runs `id -nG`, extracts proposal IDs from matching group names.
pub(crate) fn fetch_proposals_from_os(source: &ProposalSource) -> Vec<String> {
    let Ok(out) = std::process::Command::new("id").arg("-nG").output() else {
        return vec![];
    };
    let mut proposals: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|g| source.proposal_from_group(g))
        .collect();
    proposals.sort();
    proposals.dedup();
    proposals
}

// ─── Async load state ─────────────────────────────────────────────────────────

enum Async<T> {
    Idle,
    Loading(mpsc::Receiver<Result<T, String>>),
    Done(T),
    Failed(String),
}

impl<T> Async<T> {
    fn poll(&mut self) -> bool {
        let prev = std::mem::replace(self, Async::Idle);
        match prev {
            Async::Loading(rx) => match rx.try_recv() {
                Ok(Ok(v))  => { *self = Async::Done(v);           true  }
                Ok(Err(e)) => { *self = Async::Failed(e);         true  }
                Err(mpsc::TryRecvError::Empty) => {
                    *self = Async::Loading(rx);                    false
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    *self = Async::Failed("thread disconnected".into()); true
                }
            },
            other => { *self = other; false }
        }
    }

    fn is_loading(&self) -> bool { matches!(self, Async::Loading(_)) }
    fn is_idle(&self)    -> bool { matches!(self, Async::Idle) }
}

fn spawn_load<T, F>(f: F) -> Async<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(f()); });
    Async::Loading(rx)
}

// ─── Filesystem helpers ───────────────────────────────────────────────────────

fn list_subdirs(path: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(path)
        .map_err(|e| format!("Cannot list {}: {e}", path.display()))?;
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    Ok(dirs)
}

/// Recursively collect files whose names match one of `globs`, up to `depth` levels down.
fn find_master_files(dir: &Path, depth: usize, globs: &[String], out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_file() || (ft.is_symlink() && is_cbf_path(&path) && path.is_file()) {
            if path.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
                if globs.iter().any(|g| glob_match(g, name)) { return true; }
                if !is_cbf_path(&path) || name.ends_with(".cbf") { return false; }
                let Some((stem, _)) = name.rsplit_once('.') else { return false };
                let normalized = format!("{stem}.cbf");
                globs.iter().any(|g| glob_match(g, &normalized))
            })
            {
                out.push(path);
            }
        } else if ft.is_dir() && depth > 0 {
            let _ = find_master_files(&path, depth - 1, globs, out);
        }
    }
    Ok(())
}

// ─── Dataset metadata ─────────────────────────────────────────────────────────

#[derive(Clone, Default)]
pub struct DatasetMeta {
    pub ntrigger: Option<u64>,
    pub nimages:  Option<u64>,
    pub total:    Option<u64>,
    pub exp_ms:   Option<f64>,
}

fn read_meta(cache: Option<&rusqlite::Connection>, path: &Path) -> DatasetMeta {
    if let Some(meta) = cache.and_then(|c| db::cached(c, path, None)) { return meta; }
    let Some(s) = db::extract(path, None) else { return DatasetMeta::default() };
    DatasetMeta { ntrigger: s.frame.ntrigger, nimages: s.frame.nimages, total: s.total(),
        exp_ms: s.frame.exposure_time.map(|v| v * 1000.) }
}

// ─── Background loaders ───────────────────────────────────────────────────────

/// What a tree node's children are.
#[derive(Clone)]
enum ChildKind {
    /// The user's proposals with a folder under the node's paths.
    Proposals(Vec<String>),
    /// The folders of `cfg.levels[i]`.
    Level(usize),
    /// Scan files.
    Datasets,
    /// Built up front (the beamline nodes of the root).
    Fixed,
}

/// What comes below `cfg.levels[level - 1]` (or below proposals, for `level` 0).
fn kind_at(level: usize, cfg: &DataBrowserConfig) -> ChildKind {
    if level < cfg.levels.len() { ChildKind::Level(level) } else { ChildKind::Datasets }
}

/// Folders of `cfg.levels[level]` under every one of `paths`, merged by name: a
/// folder found under several paths is one node holding all of them.
fn bg_load_level(paths: Vec<PathBuf>, cfg: DataBrowserConfig, level: usize) -> Result<Vec<TreeNode>, String> {
    let cache = catalogue::browser_connection();
    load_level(paths, cfg, level, cache.as_ref(), false)
}

fn load_level(paths: Vec<PathBuf>, cfg: DataBrowserConfig, level: usize, cache: Option<&rusqlite::Connection>, scan: bool) -> Result<Vec<TreeNode>, String> {
    let level_cfg = &cfg.levels[level];
    let mut by_name: std::collections::BTreeMap<String, Vec<PathBuf>> = Default::default();
    let mut errors = Vec::new();
    let mut listed = 0;
    for parent in &paths {
        let search_root = if level_cfg.subdir.is_empty() { parent.clone() } else { parent.join(&level_cfg.subdir) };
        match db::listing(cache, &format!("dirs:{search_root:?}"), scan, || list_subdirs(&search_root)) {
            Ok(dirs) => {
                listed += 1;
                for d in dirs {
                    let Some(n) = d.file_name().and_then(|n| n.to_str()) else { continue };
                    let date_ok = !level_cfg.date_only
                        || (n.len() == level_cfg.date_dir_len && n.bytes().all(|b| b.is_ascii_digit()));
                    if date_ok && level_cfg.name_glob.as_deref().is_none_or(|g| glob_match(g, n)) {
                        by_name.entry(n.to_string()).or_default().push(d);
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    }
    // One merged location lacking the folder is normal; all of them failing is not.
    if listed == 0 && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    let next = kind_at(level + 1, &cfg);
    let mut nodes: Vec<TreeNode> =
        by_name.into_iter().map(|(name, paths)| TreeNode::new(name, paths, next.clone())).collect();
    if level_cfg.sort_desc {
        nodes.reverse();
    }
    Ok(nodes)
}

/// The proposals (newest first) that have a folder under any of `paths`, each holding
/// all its folders.
fn bg_load_proposals(paths: Vec<PathBuf>, mut numbers: Vec<String>, cfg: DataBrowserConfig) -> Result<Vec<TreeNode>, String> {
    numbers.sort_by(|a, b| b.cmp(a));
    let next = kind_at(0, &cfg);
    Ok(numbers
        .into_iter()
        .filter_map(|number| {
            let found: Vec<PathBuf> = paths.iter().map(|p| p.join(&number)).filter(|p| p.is_dir()).collect();
            (!found.is_empty()).then(|| TreeNode::new(number, found, next.clone()))
        })
        .collect())
}

fn leaf_key(root: &Path, cfg: &DatasetConfig, globs: &[String]) -> String {
    format!("files:{root:?}:{}:{globs:?}", cfg.search_depth)
}

fn dataset_nodes(paths: &[PathBuf], cfg: &DatasetConfig, cache: Option<&rusqlite::Connection>, scan: bool) -> Vec<DatasetNode> {
    let globs = cfg.globs();
    let mut masters = Vec::new();
    for leaf in paths {
        let search_root = if cfg.subdir.is_empty() { leaf.clone() } else { leaf.join(&cfg.subdir) };
        let key = leaf_key(&search_root, cfg, &globs);
        if let Ok(files) = db::listing(cache, &key, scan, || {
            let mut files = Vec::new();
            find_master_files(&search_root, cfg.search_depth, &globs, &mut files)?;
            Ok(files)
        }) { masters.extend(files); }
    }
    masters.sort_unstable();
    masters.dedup();

    // Group only within a directory. Keep a real file for opening and bookmarking.
    let mut groups = std::collections::HashMap::new();
    let mut nodes = Vec::new();

    for path in &masters {
        if let Some((prefix, number)) = numbered_stem(path) {
            let (first, count) = groups.entry((path.parent(), prefix)).or_insert(((number, path), 0u64));
            *first = (*first).min((number, path));
            *count += 1;
            continue;
        }
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let name = scan_name(file, &globs).to_string();
        let meta = if is_cbf_path(path) {
            Some(DatasetMeta::default())
        } else {
            None
        };
        nodes.push(DatasetNode { name, path: path.clone(), meta });
    }
    for ((_, prefix), ((_, path), count)) in groups {
        let name = if count > 1 {
            format!("{prefix}*.cbf")
        } else {
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        let meta = DatasetMeta { nimages: Some(count), ..Default::default() };
        nodes.push(DatasetNode { name, path: path.clone(), meta: Some(meta) });
    }
    nodes.sort_by(|a, b| a.path.file_name().cmp(&b.path.file_name()).then_with(|| a.path.cmp(&b.path)));

    nodes
}

/// Reuse the configured hierarchy, date filters, globs and numeric CBF grouping.
pub(crate) fn discover(
    cfg: &DataBrowserConfig,
    db: &rusqlite::Connection,
    mut visit: impl FnMut(&Path, Option<u64>, &str, &str) -> Option<bool>,
    stop: impl Fn() -> bool,
) {
    if cfg.error.is_some() { return; }
    let groups = if cfg.folders_only { vec![String::new()] } else { fetch_proposals_from_os(&cfg.proposal_source) };
    for (line, root) in cfg.proposal_source.roots() {
        for group in groups.iter().rev() {
            let mut stack = vec![(0, vec![root.join(group)])];
            while let Some((level, paths)) = stack.pop() {
                if stop() { return; }
                if level < cfg.levels.len() {
                    if let Ok(nodes) = load_level(paths, cfg.clone(), level, Some(db), true) {
                        stack.extend(nodes.into_iter().rev().map(|n| (level + 1, n.paths)));
                    }
                } else {
                    let nodes = dataset_nodes(&paths, &cfg.datasets, Some(db), true);
                    if nodes.is_empty() { continue; }
                    let mut complete = true;
                    for node in nodes {
                        let count = node.meta.map(|m| m.nimages.unwrap_or(1));
                        let Some(ready) = visit(&node.path, count, group, &line) else { return };
                        complete &= ready;
                    }
                    if complete {
                        for path in paths {
                            let ds = &cfg.datasets;
                            let root = if ds.subdir.is_empty() { path } else { path.join(&ds.subdir) };
                            let key = leaf_key(&root, ds, &ds.globs());
                            let _ = db.execute("INSERT OR IGNORE INTO visited VALUES(?)", [key]);
                        }
                    }
                }
            }
        }
    }
}

/// Scan files up to `cfg.search_depth` folders below any of `paths`, by name.
fn bg_load_datasets(paths: Vec<PathBuf>, cfg: DatasetConfig) -> Result<DatasetList, String> {
    let cache = catalogue::browser_connection();
    let mut nodes = dataset_nodes(&paths, &cfg, cache.as_ref(), false);
    if let Some(db) = &cache {
        for node in &mut nodes {
            let count = node.meta.as_ref().and_then(|m| m.nimages);
            if let Some(meta) = db::cached(db, &node.path, count) {
                node.meta = Some(meta);
            }
        }
    }
    let meta_paths: Vec<_> = nodes.iter().filter(|n| n.meta.is_none()).map(|n| n.path.clone()).collect();
    let pending_meta = meta_paths.len();
    let (tx, rx) = mpsc::channel();
    if pending_meta > 0 {
        std::thread::spawn(move || {
            for path in meta_paths {
                let meta = read_meta(cache.as_ref(), &path);
                if tx.send((path, meta)).is_err() {
                    break;
                }
            }
        });
    }

    Ok(DatasetList {
        nodes,
        meta_rx: (pending_meta > 0).then_some(rx),
        pending_meta,
    })
}

/// How a scan file is listed: without the fixed ending of the glob it matched when
/// that ending says more than the extension, so `lyso_1_master.h5` (from
/// `*_master.h5`) shows as `lyso_1` while `image_00001.cbf` keeps its name.
fn scan_name<'a>(file: &'a str, globs: &[String]) -> &'a str {
    let ext_len = Path::new(file).extension().map_or(0, |e| e.len() + 1);
    globs
        .iter()
        .filter(|g| glob_match(g, file))
        .filter_map(|g| g.strip_prefix('*').filter(|t| !t.contains(['*', '?']) && t.len() > ext_len))
        .find_map(|tail| file.strip_suffix(tail).filter(|s| !s.is_empty()))
        .unwrap_or(file)
}

// ─── Tree nodes ───────────────────────────────────────────────────────────────

struct DatasetNode {
    name: String,
    path: PathBuf,
    meta: Option<DatasetMeta>,
}

struct DatasetList {
    nodes: Vec<DatasetNode>,
    meta_rx: Option<mpsc::Receiver<(PathBuf, DatasetMeta)>>,
    pending_meta: usize,
}

impl DatasetList {
    fn poll_meta(&mut self) -> bool {
        let Some(rx) = self.meta_rx.take() else { return false };
        let mut changed = false;

        loop {
            match rx.try_recv() {
                Ok((path, meta)) => {
                    if let Some(node) = self.nodes.iter_mut().find(|n| n.path == path) {
                        node.meta = Some(meta);
                        changed = true;
                    }
                    self.pending_meta = self.pending_meta.saturating_sub(1);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.meta_rx = Some(rx);
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending_meta = 0;
                    break;
                }
            }
        }

        changed
    }

    fn is_loading(&self) -> bool {
        self.pending_meta > 0 && self.meta_rx.is_some()
    }
}

enum NodeChildren {
    /// More directory levels remain below this node.
    Levels(Async<Vec<TreeNode>>),
    /// This is the leaf level; children are dataset files.
    Datasets(Async<DatasetList>),
}

/// A row of the tree. `paths` are the folders it stands for: one per merged location
/// (e.g. the same date under visitors/ and proprietary/).
struct TreeNode {
    name: String,
    paths: Vec<PathBuf>,
    child: ChildKind,
    open: bool,
    child_filter: String,
    children: NodeChildren,
}

impl TreeNode {
    fn new(name: String, paths: Vec<PathBuf>, child: ChildKind) -> Self {
        let children = match child {
            ChildKind::Datasets => NodeChildren::Datasets(Async::Idle),
            _ => NodeChildren::Levels(Async::Idle),
        };
        Self { name, paths, child, open: false, child_filter: String::new(), children }
    }

    /// A node whose children are already known.
    fn with_children(name: String, children: Vec<TreeNode>) -> Self {
        let mut node = Self::new(name, Vec::new(), ChildKind::Fixed);
        node.children = NodeChildren::Levels(Async::Done(children));
        node
    }

    /// Starts listing the children, unless already done.
    fn trigger_load(&mut self, cfg: &DataBrowserConfig) {
        let is_idle = match &self.children {
            NodeChildren::Levels(a) => a.is_idle(),
            NodeChildren::Datasets(a) => a.is_idle(),
        };
        if !is_idle {
            return;
        }
        let paths = self.paths.clone();
        self.children = match self.child.clone() {
            ChildKind::Datasets => {
                let ds_cfg = cfg.datasets.clone();
                NodeChildren::Datasets(spawn_load(move || bg_load_datasets(paths, ds_cfg)))
            }
            ChildKind::Level(i) => {
                let cfg = cfg.clone();
                NodeChildren::Levels(spawn_load(move || bg_load_level(paths, cfg, i)))
            }
            ChildKind::Proposals(numbers) => {
                let cfg = cfg.clone();
                NodeChildren::Levels(spawn_load(move || bg_load_proposals(paths, numbers, cfg)))
            }
            ChildKind::Fixed => NodeChildren::Levels(Async::Done(Vec::new())),
        };
    }

    /// What the children are called, for the filter hint and the empty message.
    fn child_label<'a>(&self, cfg: &'a DataBrowserConfig) -> &'a str {
        match self.child {
            ChildKind::Proposals(_) => "proposals",
            ChildKind::Level(i) => cfg.levels.get(i).map_or("entries", |l| l.label.as_str()),
            ChildKind::Datasets => "files",
            ChildKind::Fixed => "",
        }
    }

    fn poll(&mut self) -> bool {
        match &mut self.children {
            NodeChildren::Levels(a) => {
                let changed = a.poll();
                if let Async::Done(children) = a {
                    children.iter_mut().fold(changed, |acc, c| acc | c.poll())
                } else {
                    changed
                }
            }
            NodeChildren::Datasets(a) => {
                let changed = a.poll();
                if let Async::Done(ds) = a { ds.poll_meta() | changed } else { changed }
            }
        }
    }

    fn is_loading(&self) -> bool {
        match &self.children {
            NodeChildren::Levels(a) => {
                a.is_loading()
                    || matches!(a, Async::Done(cs) if cs.iter().any(|c| c.is_loading()))
            }
            NodeChildren::Datasets(a) => {
                a.is_loading() || matches!(a, Async::Done(ds) if ds.is_loading())
            }
        }
    }

    /// The node's row and, when open, its children.
    fn show(&mut self, ui: &mut egui::Ui, cfg: &DataBrowserConfig, bookmarks: &mut Bookmarks, selected: Option<&Path>) -> Option<PathBuf> {
        if tree_row(ui, self.open, &self.name) {
            self.open = !self.open;
            if self.open {
                // Reopening a leaf picks up the scanner's most recent snapshot.
                if let NodeChildren::Datasets(a) = &mut self.children && !a.is_loading() {
                    *a = Async::Idle;
                }
                self.trigger_load(cfg);
            }
        }
        if !self.open {
            return None;
        }
        let id = self.paths.first().cloned().unwrap_or_else(|| PathBuf::from(&self.name));
        ui.indent(id, |ui| self.show_children(ui, cfg, bookmarks, selected)).inner
    }

    /// A filter bar and the children (rows, or scans).
    fn show_children(&mut self, ui: &mut egui::Ui, cfg: &DataBrowserConfig, bookmarks: &mut Bookmarks, selected: Option<&Path>) -> Option<PathBuf> {
        let label = self.child_label(cfg);
        let hint = if label.is_empty() { "Filter…".to_string() } else { format!("Filter {label}…") };
        filter_bar(ui, &mut self.child_filter, &hint);
        let filter = db::fold(&self.child_filter);

        let mut action = None;
        match &mut self.children {
            NodeChildren::Levels(a) => match a {
                Async::Idle => {}
                Async::Loading(_) => loading_row(ui),
                Async::Failed(e) => error_row(ui, e),
                Async::Done(children) => {
                    if children.is_empty() {
                        ui.label(egui::RichText::new(format!("No {label} found")).small().weak());
                    }
                    for child in children.iter_mut() {
                        if filter_matches(&child.name, &filter) {
                            if let Some(p) = child.show(ui, cfg, bookmarks, selected) {
                                action = Some(p);
                            }
                        }
                    }
                }
            },
            NodeChildren::Datasets(a) => match a {
                Async::Idle => {}
                Async::Loading(_) => loading_row(ui),
                Async::Failed(e) => error_row(ui, e),
                Async::Done(datasets) => {
                    if datasets.nodes.is_empty() {
                        ui.label(egui::RichText::new("No datasets found").small().weak());
                    }
                    for ds in datasets.nodes.iter() {
                        if filter_matches(&ds.name, &filter) {
                            if ds.show(ui, bookmarks, selected) {
                                action = Some(ds.path.clone());
                            }
                        }
                    }
                }
            },
        }
        action
    }
}

// ─── UI helpers ───────────────────────────────────────────────────────────────

fn filter_matches(label: &str, filter: &str) -> bool {
    filter.is_empty() || db::fold(label).contains(filter)
}

fn filter_bar(ui: &mut egui::Ui, value: &mut String, hint: &str) {
    ui.add_space(2.0);
    // Capture available_width from the *vertical* layout context — inside a
    // ui.horizontal() the max_rect is infinite in x, making available_width()
    // unreliable.  add_sized then forces the TextEdit to exactly this width so
    // the horizontal layout never reports a wider min_rect than the panel.
    let total_w = ui.available_width();
    let btn_w = ui.spacing().interact_size.x + ui.spacing().item_spacing.x;
    let edit_h = ui.spacing().interact_size.y;
    ui.horizontal(|ui| {
        ui.add_sized(
            egui::vec2((total_w - btn_w).max(20.0), edit_h),
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .font(egui::TextStyle::Small),
        ).on_hover_text("Type part of a name to filter this list. Matching ignores case.");
        if !value.is_empty() && ui.button("🗙").on_hover_text("Clear filter").clicked() {
            value.clear();
        }
    });
    ui.add_space(2.0);
}

fn tree_row(ui: &mut egui::Ui, open: bool, label: &str) -> bool {
    let icon = if open { "⏷" } else { "⏵" };
    let background = ui.painter().add(egui::Shape::Noop);
    let row = ui.vertical(|ui| {
        ui.set_min_width(ui.available_width());
        ui.add(egui::Label::new(format!("{icon} {label}")).selectable(false).wrap());
    });
    let response = row.response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    highlight(ui, background, &response, false);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    response.clicked()
}

/// A collapsible heading of the data browser, initially open. The fixed `id` keeps it
/// open or closed when the count in `title` changes.
fn section(ui: &mut egui::Ui, id: &str, title: String, contents: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(title).id_salt(id).default_open(true).show(ui, contents)
        .header_response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

fn loading_row(ui: &mut egui::Ui) {
    ui.horizontal(|ui| { ui.spinner(); ui.label("Loading…"); });
}

fn error_row(ui: &mut egui::Ui, e: &str) {
    let resp = ui.label(egui::RichText::new(format!("⚠ {e}")).small());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Error: {e}")));
}

const LOADED_SCAN_FILL: egui::Color32 = egui::Color32::from_rgb(50, 54, 61);

/// Paint behind the text after layout so wrapped names and metadata share one target.
fn highlight(ui: &egui::Ui, background: egui::layers::ShapeIdx, response: &egui::Response, selected: bool) {
    if selected || response.hovered() || response.has_focus() || response.is_pointer_button_down_on() {
        let rect = response.rect.expand2(egui::vec2(1.0, 2.0));
        let rect = rect.with_min_x(rect.left() - 4.0);
        let fill = if selected { LOADED_SCAN_FILL } else { ui.visuals().selection.bg_fill };
        ui.painter().set(background, egui::Shape::rect_filled(rect, 3.0, fill));
        if !selected {
            ui.painter().vline(rect.left(), rect.y_range(), egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color));
        }
    }
}

pub(crate) fn scan_row(
    ui: &mut egui::Ui,
    path: &str,
    bookmarks: &mut Bookmarks,
    enabled: bool,
    selected: bool,
    contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let total_w = ui.available_width();
    let left = ui.cursor().left();
    ui.horizontal_top(|ui| {
        if selected {
            let visuals = ui.visuals_mut();
            let accent = visuals.selection.stroke.color;
            visuals.override_text_color = Some(accent);
            visuals.weak_text_color = Some(accent);
        }
        let marked = bookmarks.contains(path);
        let (icon, hint) = if marked { ("★", "Remove bookmark") } else { ("☆", "Bookmark this scan") };
        let background = ui.painter().add(egui::Shape::Noop);
        let star = ui
            .add(egui::Label::new(egui::RichText::new(icon)).selectable(false).sense(egui::Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hint);
        star.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, marked, hint));
        if star.clicked() {
            bookmarks.toggle(path);
        }

        let used = ui.cursor().left() - left;
        let row = ui.vertical(|ui| {
            ui.set_width((total_w - used).max(20.0));
            ui.style_mut().interaction.selectable_labels = false;
            contents(ui);
        });
        let response = if enabled {
            let scan = row.response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            scan.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, path));
            scan
        } else {
            row.response
        };
        // Include the gap between the star and filename without merging their clicks.
        if enabled {
            response.context_menu(|ui| {
                if ui.button("Notes and labels…").clicked() {
                    catalogue::editor::request(ui.ctx(), PathBuf::from(path));
                    ui.close();
                }
                if ui.button("Copy path").clicked() {
                    ui.ctx().copy_text(path.to_owned());
                    ui.close();
                }
            });
        }
        let bounds = star.rect.union(response.rect);
        let hover = ui.interact(bounds, star.id.with("scan_hover"), egui::Sense::hover());
        highlight(ui, background, &hover.union(star).union(response.clone()), selected);
        response
    }).inner
}

impl DatasetNode {
    fn show(&self, ui: &mut egui::Ui, bookmarks: &mut Bookmarks, selected: Option<&Path>) -> bool {
        let path = self.path.to_string_lossy();
        scan_row(ui, &path, bookmarks, true, selected == Some(self.path.as_path()), |ui| self.show_details(ui))
            .on_hover_text(path.as_ref()).clicked()
    }

    fn show_details(&self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new(&self.name).monospace().small());
        match &self.meta {
            Some(meta) => {
                let mut parts = Vec::<String>::new();
                if let Some(n) = meta.ntrigger { parts.push(format!("ntrigger:{n}")); }
                if let Some(n) = meta.nimages  { parts.push(format!("nimages:{n}")); }
                if let Some(t) = meta.total    { parts.push(format!("total:{t}")); }
                if let Some(e) = meta.exp_ms   { parts.push(format!("exp:{:.1}ms", e)); }
                if !parts.is_empty() {
                    ui.label(egui::RichText::new(parts.join("  ")).small().weak());
                }
            }
            None => {
                ui.label(egui::RichText::new("Reading metadata…").small().weak());
            }
        }
    }
}

// ─── DataBrowser ──────────────────────────────────────────────────────────────

enum RootState {
    FetchingGroups(mpsc::Receiver<Vec<String>>),
    /// The invisible, always-open root of the "My proposals" tree.
    Ready(TreeNode),
}

pub struct DataBrowser {
    state: RootState,
    pub selected: Option<PathBuf>,
    cfg: DataBrowserConfig,
    /// Master files seen while monitoring the detector, newest first.
    recent: RecentMonitored,
    pub(crate) bookmarks: Bookmarks,
    /// Cached "does this file exist" answers, so the list doesn't stat network
    /// storage on every repaint.
    exists_cache: std::collections::HashMap<String, (std::time::Instant, bool)>,
    /// True when the OS group lookup found no proposal groups.
    no_proposals: bool,
}

impl DataBrowser {
    pub fn new(cfg: DataBrowserConfig) -> Self {
        let source = &cfg.proposal_source;
        let mut no_proposals = false;
        let state = if cfg.error.is_some() {
            RootState::Ready(TreeNode::with_children(String::new(), Vec::new()))
        } else if cfg.folders_only {
            RootState::Ready(Self::make_root(&[], &cfg))
        } else if let Some(cache) = load_proposal_cache()
            .filter(|c| cache_is_fresh(c) && c.base_path == source.cache_key())
        {
            no_proposals = cache.proposals.is_empty();
            RootState::Ready(Self::make_root(&cache.proposals, &cfg))
        } else {
            Self::start_group_fetch(source.clone())
        };
        let recent = RecentMonitored::load(cfg.recent_monitored_max);
        Self {
            state,
            cfg,
            recent,
            bookmarks: Bookmarks::load(),
            selected: None,
            exists_cache: Default::default(),
            no_proposals,
        }
    }

    /// The root of the tree. Its children are one node per beamline (the last `{a,b}`
    /// part of a `[browser]` pattern) when there is more than one, each searching all
    /// its merged locations; otherwise directly the proposals (or, without `{group}`,
    /// the first level or the scans) of all locations.
    fn make_root(proposals: &[String], cfg: &DataBrowserConfig) -> TreeNode {
        let kind = if cfg.folders_only { kind_at(0, cfg) } else { ChildKind::Proposals(proposals.to_vec()) };
        let mut groups: Vec<(String, Vec<PathBuf>)> = Vec::new();
        for (label, path) in cfg.proposal_source.roots() {
            match groups.iter_mut().find(|(l, _)| *l == label) {
                Some((_, paths)) => paths.push(path),
                None => groups.push((label, vec![path])),
            }
        }
        let mut root = if groups.len() > 1 {
            let children = groups.into_iter().map(|(label, paths)| TreeNode::new(label, paths, kind.clone())).collect();
            TreeNode::with_children(String::new(), children)
        } else {
            TreeNode::new(String::new(), groups.into_iter().flat_map(|(_, p)| p).collect(), kind)
        };
        root.open = true;
        root.trigger_load(cfg);
        root
    }

    fn start_group_fetch(source: ProposalSource) -> RootState {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let proposals = fetch_proposals_from_os(&source);
            save_proposal_cache(&proposals, source.cache_key());
            let _ = tx.send(proposals);
        });
        RootState::FetchingGroups(rx)
    }

    pub fn is_loading(&self) -> bool {
        match &self.state {
            RootState::FetchingGroups(_) => true,
            RootState::Ready(root) => root.is_loading(),
        }
    }

    pub fn poll(&mut self) -> bool {
        match &mut self.state {
            RootState::FetchingGroups(rx) => match rx.try_recv() {
                Ok(proposals) => {
                    self.no_proposals = proposals.is_empty();
                    self.state = RootState::Ready(Self::make_root(&proposals, &self.cfg));
                    true
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.no_proposals = true;
                    self.state = RootState::Ready(Self::make_root(&[], &self.cfg));
                    true
                }
                Err(mpsc::TryRecvError::Empty) => false,
            },
            RootState::Ready(root) => root.poll(),
        }
    }

    /// How many files the "Recent scans" list keeps.
    pub fn recent_max(&self) -> usize {
        self.recent.max_entries()
    }

    /// Change how many files the "Recent scans" list keeps; older ones are dropped.
    pub fn set_recent_max(&mut self, max: usize) {
        self.recent.set_max_entries(max);
    }

    /// Remember that the series `series_id` (written with `name_pattern`) was monitored.
    pub fn record_monitored(&mut self, name_pattern: &str, series_id: u64) {
        self.recent.record(name_pattern, series_id, unix_now());
    }

    /// Whether `path` exists, from the cache when possible.
    fn exists(&mut self, path: &str) -> bool {
        const EXISTS_TTL: std::time::Duration = std::time::Duration::from_secs(30);
        if let Some(&(t, e)) = self.exists_cache.get(path) {
            if t.elapsed() < EXISTS_TTL {
                return e;
            }
        }
        let e = Path::new(path).exists();
        self.exists_cache.insert(path.to_string(), (std::time::Instant::now(), e));
        e
    }

    /// One entry of the bookmarked or recent list. Returns true if it was clicked open.
    fn show_scan(&mut self, ui: &mut egui::Ui, path: &str, age: Option<&str>) -> bool {
        let exists = self.exists(path);
        let selected = self.selected.as_deref() == Some(Path::new(path));
        let response = scan_row(ui, path, &mut self.bookmarks, exists, selected, |ui| {
            let name = crate::text::display_name(path).unwrap_or(path);
            let mut text = egui::RichText::new(name).monospace().small();
            if !exists {
                text = text.weak().strikethrough();
            }
            ui.label(text);
        });
        let mut hover = path.to_string();
        if let Some(age) = age {
            hover += &format!("\n{age}");
        }
        if !exists {
            hover += "\nFile not found";
        }
        response.on_hover_text(hover).clicked()
    }

    /// The "Bookmarked scans" list. Returns the file the user clicked, if any.
    fn show_bookmarks(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let mut clicked = None;
        let paths = self.bookmarks.paths().to_vec();
        section(ui, "bookmarked_scans", format!("Bookmarked scans ({})", paths.len()), |ui| {
            if paths.is_empty() {
                ui.label(egui::RichText::new("Click ☆ next to a scan to bookmark it").small().weak());
            }
            for path in &paths {
                if self.show_scan(ui, path, None) {
                    clicked = Some(PathBuf::from(path));
                }
            }
            if let Some(e) = self.bookmarks.error() {
                error_row(ui, e);
            }
        });
        clicked
    }

    /// The "Recent scans" list. Returns the file the user clicked, if any.
    fn show_recent(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let mut entries = self.recent.entries().to_vec();
        entries.retain(|entry| self.exists(&entry.path));
        if entries.is_empty() {
            return None;
        }
        let now = unix_now();
        let mut clicked = None;
        section(ui, "recent_scans", format!("Recent scans ({})", entries.len()), |ui| {
            for entry in &entries {
                let age = recent_files::format_age(now.saturating_sub(entry.seen_unix));
                if self.show_scan(ui, &entry.path, Some(&age)) {
                    clicked = Some(PathBuf::from(&entry.path));
                }
            }
        });
        clicked
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let visuals = ui.visuals_mut();
        visuals.collapsing_header_frame = true;
        visuals.widgets.hovered.weak_bg_fill = visuals.selection.bg_fill;
        visuals.widgets.hovered.bg_fill = visuals.selection.bg_fill;
        let bookmark_choice = self.show_bookmarks(ui);
        let recent_choice = self.show_recent(ui);
        let mut proposal_choice = None;
        section(ui, "my_proposals", "My proposals".to_string(), |ui| proposal_choice = self.show_proposals(ui));
        bookmark_choice.or(recent_choice).or(proposal_choice)
    }

    fn show_proposals(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        match &mut self.state {
            RootState::FetchingGroups(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Looking up proposals…");
                });
                None
            }
            RootState::Ready(root) => {
                if let Some(e) = &self.cfg.error {
                    error_row(ui, e);
                    return None;
                }
                if self.no_proposals && !self.cfg.folders_only {
                    let msg = match &self.cfg.proposal_source.group_glob {
                        Some((pre, suf)) => format!("None of your groups match {pre}*{suf}"),
                        None => "No proposals found.".to_string(),
                    };
                    ui.label(egui::RichText::new(msg).weak());
                    return None;
                }
                root.show_children(ui, &self.cfg, &mut self.bookmarks, self.selected.as_deref())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "/data/a_very_long_scan_name_that_is_much_wider_than_the_side_panel_itself_1_master.h5";

    /// Temporary bookmark file, so tests never touch the user's own.
    fn browser(name: &str) -> (DataBrowser, PathBuf) {
        let dir = std::env::temp_dir().join(format!("pumpkin-browser-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut proposal = TreeNode::new("20250001".into(), vec![], ChildKind::Datasets);
        proposal.open = true;
        proposal.children = NodeChildren::Datasets(Async::Done(DatasetList {
            nodes: vec![DatasetNode { name: "scan".into(), path: PATH.into(), meta: Some(DatasetMeta::default()) }],
            meta_rx: None,
            pending_meta: 0,
        }));
        let db = DataBrowser {
            state: RootState::Ready(TreeNode::with_children(String::new(), vec![proposal])),
            cfg: DataBrowserConfig::default(),
            recent: RecentMonitored::for_test(vec![PATH]),
            bookmarks: Bookmarks::load_from(Some(dir.join("bookmarks.json"))),
            selected: None,
            exists_cache: [(PATH.to_owned(), (std::time::Instant::now(), true))].into(),
            no_proposals: false,
        };
        (db, dir)
    }

    /// Run one UI pass in a 240 px panel; returns the drawn texts with their centres.
    fn pass(ctx: &egui::Context, db: &mut DataBrowser, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events,
            ..Default::default()
        };
        let output = crate::run_test_ui(ctx, input, |root| {
            egui::Panel::left("p").default_size(240.0).show(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| db.show(ui));
            });
        });
        let mut out = Vec::new();
        output.shapes.iter().for_each(|s| collect(&s.shape, &mut out));
        out
    }

    fn click(ctx: &egui::Context, db: &mut DataBrowser, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(ctx, db, vec![egui::Event::PointerMoved(pos)]);
        pass(ctx, db, vec![button(true)]);
        pass(ctx, db, vec![button(false)]);
    }

    #[test]
    fn recent_scans_hide_missing_files_without_forgetting_them() {
        let (mut db, _) = browser("missing");
        let ctx = egui::Context::default();
        let missing = "/data/missing_master.h5";
        db.recent = RecentMonitored::for_test(vec![PATH, missing]);
        let now = std::time::Instant::now();
        db.exists_cache.insert(missing.into(), (now, false));
        let render = |db: &mut DataBrowser| (0..3).map(|_| pass(&ctx, db, vec![])).last().unwrap();
        let texts = render(&mut db);
        assert!(texts.iter().any(|(t, _)| t == "Recent scans (1)"));
        assert!(!texts.iter().any(|(t, _)| t.contains("missing_master")));
        db.exists_cache.insert(PATH.into(), (now, false));
        assert!(!render(&mut db).iter().any(|(t, _)| t.starts_with("Recent scans")));
        assert_eq!(db.recent.entries().len(), 2);
        db.exists_cache.insert(missing.into(), (now, true));
        assert!(render(&mut db).iter().any(|(t, _)| t.contains("missing_master")));
    }

    #[test]
    fn hovering_and_clicking_the_metadata_area_targets_the_scan() {
        let ctx = egui::Context::default();
        let mut bookmarks = Bookmarks::load_from(None);
        let mut run = |events, selected| {
            let mut row = None;
            let output = crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |root| {
                egui::Panel::left("browser").default_size(240.0).show(root, |ui| {
                    row = Some(scan_row(ui, PATH, &mut bookmarks, true, selected, |ui| {
                        ui.label("scan");
                        ui.label("nimages:42");
                    }));
                });
            });
            let fill = if selected { LOADED_SCAN_FILL } else { ctx.global_style().visuals.selection.bg_fill };
            let highlight = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                _ => None,
            });
            (row.unwrap(), output.platform_output.cursor_icon, highlight)
        };
        let rect = run(vec![], false).0.rect;
        let pos = rect.right_bottom() - egui::vec2(10.0, 6.0);
        let star = rect.left_top() + egui::vec2(-13.0, 6.0);
        let from_star = run(vec![egui::Event::PointerMoved(star)], false).2.unwrap();
        let (row, cursor, from_scan) = run(vec![egui::Event::PointerMoved(pos)], false);
        assert_eq!(from_scan, Some(from_star));
        assert!(from_star.contains(star) && from_star.contains(pos));
        assert!(row.hovered());
        assert_eq!(cursor, egui::CursorIcon::PointingHand);
        let button = |pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
        };
        run(vec![button(true)], false);
        assert!(run(vec![button(false)], false).0.clicked());
        assert_eq!(run(vec![egui::Event::PointerGone], true).2, Some(from_star));
        assert_eq!(run(vec![], true).2, Some(from_star));
        assert!(run(vec![], false).2.is_none());
        assert!(!bookmarks.contains(PATH));
    }

    #[test]
    fn stars_toggle_bookmarks_from_every_list() {
        let (mut db, dir) = browser("stars");
        let ctx = egui::Context::default();
        let settle = |db: &mut DataBrowser| (0..30).map(|_| pass(&ctx, db, vec![])).last().unwrap();

        let texts = settle(&mut db);
        let y = |start: &str| texts.iter().find(|(t, _)| t.starts_with(start)).unwrap().1.center().y;
        assert!(y("Bookmarked scans (0)") < y("Recent scans (1)"));
        assert!(y("Recent scans (1)") < y("My proposals"));

        // Recent scans, then My proposals: star it, then unstar it from the bookmarks.
        for nth in [0, 1] {
            let stars: Vec<_> = settle(&mut db).into_iter().filter(|(t, _)| t == "☆").collect();
            assert_eq!(stars.len(), 2);
            click(&ctx, &mut db, stars[nth].1.center());
            assert!(db.bookmarks.contains(PATH));
            let texts = settle(&mut db);
            assert!(texts.iter().any(|(t, _)| t == "Bookmarked scans (1)"));
            let stars: Vec<_> = texts.into_iter().filter(|(t, _)| t == "★").collect();
            assert_eq!(stars.len(), 3);
            click(&ctx, &mut db, stars[0].1.center());
            assert!(!db.bookmarks.contains(PATH));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn long_names_wrap_instead_of_widening_the_panel() {
        let (mut db, dir) = browser("width");
        db.bookmarks.toggle(PATH);
        let ctx = egui::Context::default();
        let texts = (0..60).map(|_| pass(&ctx, &mut db, vec![])).last().unwrap();
        let names: Vec<_> = texts.iter().filter(|(t, _)| t.contains("very_long")).collect();
        assert_eq!(names.len(), 2);
        for (_, rect) in names {
            assert!(rect.right() <= 256.0, "{rect:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A temporary folder that is removed when dropped.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("pumpkin-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn touch(&self, rel: &str) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        }

        /// The browser settings for `pattern`, with `{root}` standing for this folder.
        fn cfg(&self, pattern: &str, depth: usize) -> DataBrowserConfig {
            let pattern = pattern.replace("{root}", &self.0.display().to_string());
            let b = crate::browse_pattern::BrowserConfig { pattern, search_depth: depth, ..Default::default() };
            let cfg = b.to_data_browser_config();
            assert_eq!(cfg.error, None);
            cfg
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Lists a node's children synchronously, as opening it in the GUI would.
    fn children(node: &TreeNode, cfg: &DataBrowserConfig) -> Vec<TreeNode> {
        let paths = node.paths.clone();
        match node.child.clone() {
            ChildKind::Level(i) => bg_load_level(paths, cfg.clone(), i).unwrap(),
            ChildKind::Proposals(numbers) => bg_load_proposals(paths, numbers, cfg.clone()).unwrap(),
            ChildKind::Fixed => match &node.children {
                NodeChildren::Levels(Async::Done(c)) => c.iter().map(|n| TreeNode::new(n.name.clone(), n.paths.clone(), n.child.clone())).collect(),
                _ => panic!("fixed node without children"),
            },
            ChildKind::Datasets => panic!("{} holds scans", node.name),
        }
    }

    fn scans(node: &TreeNode, cfg: &DataBrowserConfig) -> Vec<String> {
        assert!(matches!(node.child, ChildKind::Datasets), "{} doesn't hold scans", node.name);
        bg_load_datasets(node.paths.clone(), cfg.datasets.clone()).unwrap().nodes.into_iter().map(|d| d.name).collect()
    }

    fn names(nodes: &[TreeNode]) -> Vec<&str> {
        nodes.iter().map(|n| n.name.as_str()).collect()
    }

    fn find<'a>(nodes: &'a [TreeNode], name: &str) -> &'a TreeNode {
        nodes.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name} in {:?}", names(nodes)))
    }

    /// Example 1: beamlines on top, visitors/ and proprietary/ merged below them.
    #[test]
    fn beamlines_on_top_with_merged_locations() {
        let t = TempTree::new("example1");
        t.touch("visitors/biomax/20170251/20240301/raw/project_1/p1_master.h5");
        t.touch("visitors/biomax/20170251/20240301/raw/project_1/run/deep/deeper/too_deep_master.h5");
        t.touch("proprietary/biomax/20170251/20240301/raw/project_2/p2_master.h5");
        t.touch("proprietary/biomax/20170251/20240415/raw/project_n/x/pn_master.h5");
        t.touch("visitors/micromax/20170251/20240501/raw/m/m_master.h5");
        let cfg = t.cfg("{root}/{visitors,proprietary}/{biomax,micromax}/{group:*-proposal}/{date}/raw/{project}/", 2);

        // 20179999 is one of the user's proposals with no folder anywhere: hidden.
        let root = DataBrowser::make_root(&["20170251".into(), "20179999".into()], &cfg);
        let top = children(&root, &cfg);
        assert_eq!(names(&top), ["biomax", "micromax"]);
        assert_eq!(top[0].paths, [t.0.join("visitors/biomax"), t.0.join("proprietary/biomax")]);

        let proposals = children(&top[0], &cfg);
        assert_eq!(names(&proposals), ["20170251"]);
        assert_eq!(proposals[0].paths.len(), 2);
        let dates = children(&proposals[0], &cfg);
        assert_eq!(names(&dates), ["20240415", "20240301"]);
        let projects = children(find(&dates, "20240301"), &cfg);
        assert_eq!(names(&projects), ["project_1", "project_2"]);
        assert_eq!(scans(find(&projects, "project_1"), &cfg), ["p1"]); // too_deep is 3 folders down
        assert_eq!(scans(find(&projects, "project_2"), &cfg), ["p2"]);
        let projects = children(find(&dates, "20240415"), &cfg);
        assert_eq!(scans(find(&projects, "project_n"), &cfg), ["pn"]);

        let micromax = children(&top[1], &cfg);
        assert_eq!(names(&micromax), ["20170251"]);
        assert_eq!(names(&children(&micromax[0], &cfg)), ["20240501"]);
    }

    /// Example 2: scans directly under the dates, searched 5 folders deep.
    #[test]
    fn scans_directly_under_dates() {
        let t = TempTree::new("example2");
        t.touch("visitors/biomax/20170251/20240301/raw/a/b/c/d/deep_master.h5");
        t.touch("proprietary/biomax/20170251/20240301/top_master.h5");
        t.touch("visitors/biomax/20170251/20240301/raw/a/b/c/d/e/too_deep_master.h5");
        let cfg = t.cfg("{root}/{visitors,proprietary}/{biomax,micromax}/{group:*-proposal}/{date}/", 5);
        let root = DataBrowser::make_root(&["20170251".into()], &cfg);
        let top = children(&root, &cfg);
        assert_eq!(names(&top), ["biomax", "micromax"]);
        let proposals = children(&top[0], &cfg);
        let dates = children(&proposals[0], &cfg);
        assert_eq!(names(&dates), ["20240301"]);
        assert_eq!(scans(&dates[0], &cfg), ["deep", "top"]);
        assert!(children(&top[1], &cfg).is_empty()); // nothing on micromax
    }

    /// Example 3: no `{group}`, so the folders are the top level.
    #[test]
    fn folders_without_group_are_the_top_level() {
        let t = TempTree::new("example3");
        t.touch("raw/folder_1/a/s1_master.h5");
        t.touch("raw/folder_2/s2_master.h5");
        t.touch("raw/loose_master.h5");
        let cfg = t.cfg("{root}/raw/{folders}", 5);
        let root = DataBrowser::make_root(&[], &cfg);
        let top = children(&root, &cfg);
        assert_eq!(names(&top), ["folder_1", "folder_2"]);
        assert_eq!(scans(&top[0], &cfg), ["s1"]);
        assert_eq!(scans(&top[1], &cfg), ["s2"]);

        // Just a folder: its scans are the top level.
        let cfg = t.cfg("{root}/raw/", 1);
        let root = DataBrowser::make_root(&[], &cfg);
        assert_eq!(scans(&root, &cfg), ["loose", "s2"]);
    }

    /// The GUI: a pattern without `{group}` shows its folders under "My proposals".
    #[test]
    fn folders_show_under_my_proposals() {
        let t = TempTree::new("folders-ui");
        t.touch("raw/folder_1/s1_master.h5");
        let cfg = t.cfg("{root}/raw/{folders}", 2);
        let mut db = DataBrowser {
            state: RootState::Ready(DataBrowser::make_root(&[], &cfg)),
            cfg,
            recent: RecentMonitored::for_test(vec![]),
            bookmarks: Bookmarks::load_from(Some(t.0.join("bookmarks.json"))),
            selected: None,
            exists_cache: Default::default(),
            no_proposals: false,
        };
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..200 {
            db.poll();
            texts = pass(&ctx, &mut db, vec![]);
            if texts.iter().any(|(t, _)| t.contains("folder_1")) { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let has = |s: &str| texts.iter().any(|(t, _)| t.contains(s));
        assert!(has("My proposals") && has("folder_1") && has("Filter folders"), "{texts:?}");
        assert!(!has("Data folders"));
    }

    #[test]
    fn cbf_sets_are_grouped_by_directory_and_prefix_with_numeric_first_frame() {
        let t = TempTree::new("cbf-groups");
        for file in ["a/run2_010.cbf", "a/run2_2.CBF", "a/run3_01.cbf", "a/dark.cbf",
                     "b/run2_12.cbf", "b/run2_9.cbf"] {
            t.touch(file);
        }
        let cfg = DatasetConfig { file_globs: vec!["*.cbf".into()], ..Default::default() };
        let list = bg_load_datasets(vec![t.0.clone()], cfg).unwrap();
        assert!(!list.is_loading());
        let rows: Vec<_> = list.nodes.iter().map(|node| {
            (node.name.as_str(), node.path.strip_prefix(&t.0).unwrap().to_str().unwrap(), node.meta.as_ref().unwrap().nimages)
        }).collect();
        assert_eq!(rows, [
            ("dark.cbf", "a/dark.cbf", None),
            ("run2_*.cbf", "a/run2_2.CBF", Some(2)),
            ("run2_*.cbf", "b/run2_9.cbf", Some(2)),
            ("run3_01.cbf", "a/run3_01.cbf", Some(1)),
        ]);
    }

    #[test]
    fn scan_names_drop_only_informative_endings() {
        let globs = vec!["*_master.h5".to_string(), "*.cbf".to_string()];
        assert_eq!(scan_name("lyso_1_master.h5", &globs), "lyso_1");
        assert_eq!(scan_name("img_00001.cbf", &globs), "img_00001.cbf");
        assert_eq!(scan_name("_master.h5", &globs), "_master.h5");
    }

    #[test]
    fn star_glyphs_are_in_the_default_font() {
        let ctx = egui::Context::default();
        let _ = crate::run_test_ui(&ctx, Default::default(), |_| {});
        let font = egui::FontId::proportional(12.0);
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, "☆★")));
    }
}
