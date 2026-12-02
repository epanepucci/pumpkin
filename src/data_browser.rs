use std::path::{Path, PathBuf};
use std::sync::mpsc;

use hdf5_metno as hdf5;

use crate::bookmarks::Bookmarks;
use crate::browse_pattern::glob_match;
use crate::config::{DataBrowserConfig, DatasetConfig, LevelConfig, ProposalSource};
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
fn fetch_proposals_from_os(source: &ProposalSource) -> Vec<String> {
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
fn find_master_files(dir: &Path, depth: usize, globs: &[String], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_file() {
            if path.file_name().and_then(|n| n.to_str())
                .is_some_and(|n| globs.iter().any(|g| glob_match(g, n)))
            {
                out.push(path);
            }
        } else if ft.is_dir() && depth > 0 {
            find_master_files(&path, depth - 1, globs, out);
        }
    }
}

// ─── Dataset metadata ─────────────────────────────────────────────────────────

#[derive(Clone, Default)]
pub struct DatasetMeta {
    pub ntrigger: Option<u64>,
    pub nimages:  Option<u64>,
    pub total:    Option<u64>,
    pub exp_ms:   Option<f64>,
}

fn read_meta(path: &Path) -> DatasetMeta {
    let Ok(f) = hdf5::File::open(path) else { return DatasetMeta::default() };

    let ntrigger = rd_u64(&f, "/entry/instrument/detector/detectorSpecific/ntrigger");
    let nimages  = rd_u64(&f, "/entry/instrument/detector/detectorSpecific/nimages");
    let count_t  = rd_f64(&f, "/entry/instrument/detector/count_time");
    let total    = ntrigger.zip(nimages).map(|(t, n)| t * n).or(nimages);

    DatasetMeta { ntrigger, nimages, total, exp_ms: count_t.map(|t| t * 1e3) }
}

fn rd_u64(f: &hdf5::File, path: &str) -> Option<u64> {
    let ds = f.dataset(path).ok()?;
    if let Ok(v) = ds.read_scalar::<u64>() { return Some(v); }
    if let Ok(v) = ds.read_scalar::<u32>() { return Some(v as u64); }
    if let Ok(v) = ds.read_scalar::<i64>() { return Some(v.max(0) as u64); }
    if let Ok(v) = ds.read_scalar::<i32>() { return Some(v.max(0) as u64); }
    None
}

fn rd_f64(f: &hdf5::File, path: &str) -> Option<f64> {
    let ds = f.dataset(path).ok()?;
    if let Ok(v) = ds.read_scalar::<f64>() { return Some(v); }
    if let Ok(v) = ds.read_scalar::<f32>() { return Some(v as f64); }
    None
}

// ─── Background loaders ───────────────────────────────────────────────────────

/// Load one level of directory nodes under `parent_path`, applying `level_cfg`.
/// `level` is the index of `level_cfg` in the config's levels.
fn bg_load_level(parent_path: PathBuf, level_cfg: LevelConfig, level: usize) -> Result<Vec<TreeNode>, String> {
    let search_root = if level_cfg.subdir.is_empty() {
        parent_path.clone()
    } else {
        parent_path.join(&level_cfg.subdir)
    };

    let dirs = list_subdirs(&search_root)?;

    let mut nodes: Vec<TreeNode> = dirs
        .into_iter()
        .filter(|p| {
            let Some(n) = p.file_name().and_then(|n| n.to_str()) else { return false };
            let date_ok = !level_cfg.date_only
                || (n.len() == level_cfg.date_dir_len && n.bytes().all(|b| b.is_ascii_digit()));
            date_ok && level_cfg.name_glob.as_deref().is_none_or(|g| glob_match(g, n))
        })
        .map(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            TreeNode::new(name, p, level + 1)
        })
        .collect();

    if level_cfg.sort_desc {
        nodes.sort_by(|a, b| b.name.cmp(&a.name));
    }
    // dirs are already sorted ascending from list_subdirs; only sort again for desc.

    Ok(nodes)
}

fn bg_load_datasets(leaf_path: PathBuf, cfg: DatasetConfig) -> Result<DatasetList, String> {
    let search_root = if cfg.subdir.is_empty() {
        leaf_path.clone()
    } else {
        leaf_path.join(&cfg.subdir)
    };

    let globs = cfg.globs();
    let mut masters = Vec::new();
    find_master_files(&search_root, cfg.search_depth, &globs, &mut masters);
    masters.sort();

    let (tx, rx) = mpsc::channel();
    let meta_paths = masters.clone();
    std::thread::spawn(move || {
        for path in meta_paths {
            let meta = read_meta(&path);
            if tx.send((path, meta)).is_err() {
                break;
            }
        }
    });

    let pending_meta = masters.len();
    let nodes = masters.into_iter().map(|path| {
        let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let name = scan_name(file, &globs).to_string();
        DatasetNode { name, path, meta: None }
    }).collect();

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

/// Background: the proposal's folders under every root that has one. With exactly
/// one, its first level is listed directly; with several, one node per location.
fn bg_load_locations(roots: Vec<(String, PathBuf)>, number: String, cfg: DataBrowserConfig) -> Result<Vec<TreeNode>, String> {
    let found: Vec<(String, PathBuf)> = roots
        .iter()
        .map(|(label, root)| (label.clone(), root.join(&number)))
        .filter(|(_, p)| p.is_dir())
        .collect();
    match found.as_slice() {
        [] => Err(format!(
            "No folder {number} in {}",
            roots.iter().map(|(_, r)| r.display().to_string()).collect::<Vec<_>>().join(", ")
        )),
        [(_, path)] if !cfg.levels.is_empty() => bg_load_level(path.clone(), cfg.levels[0].clone(), 0),
        _ => Ok(found.into_iter().map(|(label, path)| TreeNode::new(label, path, 0)).collect()),
    }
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

struct TreeNode {
    name: String,
    path: PathBuf,
    /// Index in `cfg.levels` of this node's children; past the end means its
    /// children are scans.
    child_level: usize,
    open: bool,
    child_filter: String,
    children: NodeChildren,
}

impl TreeNode {
    fn new(name: String, path: PathBuf, child_level: usize) -> Self {
        Self {
            name,
            path,
            child_level,
            open: false,
            child_filter: String::new(),
            children: NodeChildren::Levels(Async::Idle),
        }
    }

    /// Called when the node is first opened: starts listing its children.
    fn trigger_load(&mut self, cfg: &DataBrowserConfig) {
        let is_idle = match &self.children {
            NodeChildren::Levels(a) => a.is_idle(),
            NodeChildren::Datasets(a) => a.is_idle(),
        };
        if !is_idle {
            return;
        }

        let path = self.path.clone();
        let next = self.child_level;
        if next >= cfg.levels.len() {
            let ds_cfg = cfg.datasets.clone();
            self.children = NodeChildren::Datasets(spawn_load(move || bg_load_datasets(path, ds_cfg)));
        } else {
            let level_cfg = cfg.levels[next].clone();
            self.children = NodeChildren::Levels(spawn_load(move || bg_load_level(path, level_cfg, next)));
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

    fn show(&mut self, ui: &mut egui::Ui, cfg: &DataBrowserConfig, bookmarks: &mut Bookmarks) -> Option<PathBuf> {
        if tree_row(ui, self.open, &self.name) {
            self.open = !self.open;
            if self.open {
                self.trigger_load(cfg);
            }
        }

        if !self.open {
            return None;
        }

        let mut action = None;
        ui.indent(&self.path, |ui| {
            // Filter bar: hint names what's being filtered (children of this node).
            let next = self.child_level;
            let hint = if next < cfg.levels.len() {
                format!("Filter {}…", cfg.levels[next].label)
            } else {
                "Filter files…".to_string()
            };
            filter_bar(ui, &mut self.child_filter, &hint);
            let filter = self.child_filter.to_lowercase();

            match &mut self.children {
                NodeChildren::Levels(a) => match a {
                    Async::Idle => {}
                    Async::Loading(_) => loading_row(ui),
                    Async::Failed(e) => error_row(ui, e),
                    Async::Done(children) => {
                        if children.is_empty() {
                            let lbl = cfg.levels.get(next).map(|l| l.label.as_str()).unwrap_or("entries");
                            ui.label(egui::RichText::new(format!("No {lbl} found")).small().weak());
                        }
                        for child in children.iter_mut() {
                            if filter_matches(&child.name, &filter) {
                                if let Some(p) = child.show(ui, cfg, bookmarks) {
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
                                if ds.show(ui, bookmarks) {
                                    action = Some(ds.path.clone());
                                }
                            }
                        }
                    }
                },
            }
        });
        action
    }
}

struct ProposalNode {
    number: String,
    open: bool,
    child_filter: String,
    children: NodeChildren,
}

impl ProposalNode {
    fn trigger_load(&mut self, cfg: &DataBrowserConfig) {
        let is_idle = match &self.children {
            NodeChildren::Levels(a) => a.is_idle(),
            NodeChildren::Datasets(a) => a.is_idle(),
        };
        if !is_idle {
            return;
        }

        let roots = cfg.proposal_source.roots();
        if roots.len() > 1 {
            let (number, cfg) = (self.number.clone(), cfg.clone());
            self.children = NodeChildren::Levels(spawn_load(move || bg_load_locations(roots, number, cfg)));
            return;
        }
        let path = roots[0].1.join(&self.number);
        if cfg.levels.is_empty() {
            let ds_cfg = cfg.datasets.clone();
            self.children = NodeChildren::Datasets(spawn_load(move || bg_load_datasets(path, ds_cfg)));
        } else {
            let level_cfg = cfg.levels[0].clone();
            self.children = NodeChildren::Levels(spawn_load(move || bg_load_level(path, level_cfg, 0)));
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

    fn show(&mut self, ui: &mut egui::Ui, cfg: &DataBrowserConfig, bookmarks: &mut Bookmarks) -> Option<PathBuf> {
        if tree_row(ui, self.open, &self.number) {
            self.open = !self.open;
            if self.open {
                self.trigger_load(cfg);
            }
        }

        if !self.open {
            return None;
        }

        let mut action = None;
        ui.indent(&self.number, |ui| {
            let hint = if cfg.levels.is_empty() {
                "Filter files…".to_string()
            } else {
                format!("Filter {}…", cfg.levels[0].label)
            };
            filter_bar(ui, &mut self.child_filter, &hint);
            let filter = self.child_filter.to_lowercase();

            match &mut self.children {
                NodeChildren::Levels(a) => match a {
                    Async::Idle => {}
                    Async::Loading(_) => loading_row(ui),
                    Async::Failed(e) => error_row(ui, e),
                    Async::Done(children) => {
                        if children.is_empty() {
                            let lbl = cfg.levels.first().map(|l| l.label.as_str()).unwrap_or("entries");
                            ui.label(egui::RichText::new(format!("No {lbl} found")).small().weak());
                        }
                        for child in children.iter_mut() {
                            if filter_matches(&child.name, &filter) {
                                if let Some(p) = child.show(ui, cfg, bookmarks) {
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
                                if ds.show(ui, bookmarks) {
                                    action = Some(ds.path.clone());
                                }
                            }
                        }
                    }
                },
            }
        });
        action
    }
}

// ─── UI helpers ───────────────────────────────────────────────────────────────

fn filter_matches(label: &str, filter: &str) -> bool {
    filter.is_empty() || label.to_lowercase().contains(filter)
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
        );
        if !value.is_empty() && ui.button("✕").on_hover_text("Clear filter").clicked() {
            value.clear();
        }
    });
    ui.add_space(2.0);
}

fn tree_row(ui: &mut egui::Ui, open: bool, label: &str) -> bool {
    let icon = if open { "▼" } else { "▶" };
    let response = ui.selectable_label(false, format!("{icon} {label}"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response.clicked()
}

/// A collapsible heading of the data browser, initially open. The fixed `id` keeps it
/// open or closed when the count in `title` changes.
fn section(ui: &mut egui::Ui, id: &str, title: String, contents: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(title).id_salt(id).default_open(true).show(ui, contents);
}

fn loading_row(ui: &mut egui::Ui) {
    ui.horizontal(|ui| { ui.spinner(); ui.label("Loading…"); });
}

fn error_row(ui: &mut egui::Ui, e: &str) {
    let resp = ui.label(egui::RichText::new(format!("⚠ {e}")).small());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, format!("Error: {e}")));
}

/// A scan entry: a star that toggles its bookmark, then `contents` beside it, wrapped
/// to the panel width. Returns what `contents` returns.
fn scan_row<R>(
    ui: &mut egui::Ui,
    path: &str,
    bookmarks: &mut Bookmarks,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let total_w = ui.available_width(); // before ui.horizontal(), where it is unreliable
    let left = ui.cursor().left();
    ui.horizontal_top(|ui| {
        let marked = bookmarks.contains(path);
        let (icon, hint) = if marked { ("★", "Remove bookmark") } else { ("☆", "Bookmark this scan") };
        let star = ui
            .add(egui::Label::new(egui::RichText::new(icon).small()).selectable(false).sense(egui::Sense::click()))
            .on_hover_text(hint);
        star.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, marked, hint));
        if star.clicked() {
            bookmarks.toggle(path);
        }
        let used = ui.cursor().left() - left;
        ui.vertical(|ui| {
            ui.set_max_width((total_w - used).max(20.0));
            contents(ui)
        })
        .inner
    })
    .inner
}

impl DatasetNode {
    fn show(&self, ui: &mut egui::Ui, bookmarks: &mut Bookmarks) -> bool {
        scan_row(ui, &self.path.to_string_lossy(), bookmarks, |ui| self.show_details(ui))
    }

    fn show_details(&self, ui: &mut egui::Ui) -> bool {
        let response = ui.add(
            egui::Label::new(egui::RichText::new(&self.name).monospace().small())
                .sense(egui::Sense::click()),
        );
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
        response.clicked()
    }
}

// ─── DataBrowser ──────────────────────────────────────────────────────────────

enum RootState {
    FetchingGroups(mpsc::Receiver<Vec<String>>),
    Ready(Vec<ProposalNode>),
    /// A `[browser]` pattern without `{group}`: the pattern's folders.
    Folders(Vec<TreeNode>),
}

pub struct DataBrowser {
    state: RootState,
    proposal_filter: String,
    cfg: DataBrowserConfig,
    /// Master files seen while monitoring the detector, newest first.
    recent: RecentMonitored,
    bookmarks: Bookmarks,
    /// Cached "does this file exist" answers, so the list doesn't stat network
    /// storage on every repaint.
    exists_cache: std::collections::HashMap<String, (std::time::Instant, bool)>,
}

impl DataBrowser {
    pub fn new(cfg: DataBrowserConfig) -> Self {
        let source = &cfg.proposal_source;
        let state = if cfg.error.is_some() {
            RootState::Ready(vec![])
        } else if cfg.folders_only {
            RootState::Folders(Self::make_folder_nodes(&cfg))
        } else if let Some(cache) = load_proposal_cache() {
            if cache_is_fresh(&cache) && cache.base_path == source.cache_key() {
                RootState::Ready(Self::make_proposal_nodes(&cache.proposals, &cfg))
            } else {
                Self::start_group_fetch(source.clone())
            }
        } else {
            Self::start_group_fetch(source.clone())
        };
        let recent = RecentMonitored::load(cfg.recent_monitored_max);
        Self {
            state,
            proposal_filter: String::new(),
            cfg,
            recent,
            bookmarks: Bookmarks::load(),
            exists_cache: Default::default(),
        }
    }

    fn make_proposal_nodes(proposals: &[String], cfg: &DataBrowserConfig) -> Vec<ProposalNode> {
        // Several roots: the children are locations or levels, never scans directly.
        let levels_empty = cfg.levels.is_empty() && cfg.proposal_source.roots().len() == 1;
        let mut nodes: Vec<ProposalNode> = proposals.iter().map(|p| ProposalNode {
            number: p.clone(),
            open: false,
            child_filter: String::new(),
            children: if levels_empty {
                NodeChildren::Datasets(Async::Idle)
            } else {
                NodeChildren::Levels(Async::Idle)
            },
        }).collect();
        nodes.sort_by(|a, b| b.number.cmp(&a.number));
        nodes
    }

    /// One node per folder of the pattern; a lone folder starts open.
    fn make_folder_nodes(cfg: &DataBrowserConfig) -> Vec<TreeNode> {
        let roots = cfg.proposal_source.roots();
        let single = roots.len() == 1;
        roots
            .into_iter()
            .map(|(label, path)| {
                let name = if single || label.is_empty() { path.display().to_string() } else { label };
                let mut node = TreeNode::new(name, path, 0);
                if single {
                    node.open = true;
                    node.trigger_load(cfg);
                }
                node
            })
            .collect()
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
            RootState::Ready(proposals)  => proposals.iter().any(|p| p.is_loading()),
            RootState::Folders(nodes)    => nodes.iter().any(|n| n.is_loading()),
        }
    }

    pub fn poll(&mut self) -> bool {
        match &mut self.state {
            RootState::FetchingGroups(rx) => match rx.try_recv() {
                Ok(proposals) => {
                    self.state = RootState::Ready(Self::make_proposal_nodes(&proposals, &self.cfg));
                    true
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.state = RootState::Ready(vec![]);
                    true
                }
                Err(mpsc::TryRecvError::Empty) => false,
            },
            RootState::Ready(proposals) => {
                proposals.iter_mut().fold(false, |acc, p| acc | p.poll())
            }
            RootState::Folders(nodes) => nodes.iter_mut().fold(false, |acc, n| acc | n.poll()),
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
        scan_row(ui, path, &mut self.bookmarks, |ui| {
            let name = crate::text::display_name(path).unwrap_or(path);
            let mut text = egui::RichText::new(name).monospace().small();
            if !exists {
                text = text.weak().strikethrough();
            }
            let mut hover = path.to_string();
            if let Some(age) = age {
                hover += &format!("\n{age}");
            }
            if !exists {
                hover += "\nFile not found";
            }
            let response = ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_text(hover);
            exists && response.clicked()
        })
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
        let entries = self.recent.entries().to_vec();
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
        let bookmark_choice = self.show_bookmarks(ui);
        let recent_choice = self.show_recent(ui);
        let mut proposal_choice = None;
        if self.cfg.folders_only {
            section(ui, "data_folders", "Data folders".to_string(), |ui| proposal_choice = self.show_folders(ui));
        } else {
            section(ui, "my_proposals", "My proposals".to_string(), |ui| proposal_choice = self.show_proposals(ui));
        }
        bookmark_choice.or(recent_choice).or(proposal_choice)
    }

    /// The "Data folders" tree of a pattern without `{group}`.
    fn show_folders(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let RootState::Folders(nodes) = &mut self.state else { return None };
        let mut action = None;
        for node in nodes.iter_mut() {
            if let Some(p) = node.show(ui, &self.cfg, &mut self.bookmarks) {
                action = Some(p);
            }
        }
        action
    }

    fn show_proposals(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        filter_bar(ui, &mut self.proposal_filter, "Filter proposals…");
        let proposal_filter = self.proposal_filter.to_lowercase();

        match &mut self.state {
            RootState::FetchingGroups(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Looking up proposals…");
                });
                None
            }
            RootState::Folders(_) => None,
            RootState::Ready(proposals) => {
                if let Some(e) = &self.cfg.error {
                    error_row(ui, e);
                    return None;
                }
                if proposals.is_empty() {
                    let msg = match &self.cfg.proposal_source.group_glob {
                        Some((pre, suf)) => format!("None of your groups match {pre}*{suf}"),
                        None => "No proposals found.".to_string(),
                    };
                    ui.label(egui::RichText::new(msg).weak());
                    return None;
                }
                let cfg = &self.cfg;
                let mut action = None;
                for proposal in proposals.iter_mut() {
                    if filter_matches(&proposal.number, &proposal_filter) {
                        if let Some(path) = proposal.show(ui, cfg, &mut self.bookmarks) {
                            action = Some(path);
                        }
                    }
                }
                action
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
        let proposal = ProposalNode {
            number: "20250001".into(),
            open: true,
            child_filter: String::new(),
            children: NodeChildren::Datasets(Async::Done(DatasetList {
                nodes: vec![DatasetNode { name: "scan".into(), path: PATH.into(), meta: Some(DatasetMeta::default()) }],
                meta_rx: None,
                pending_meta: 0,
            })),
        };
        let db = DataBrowser {
            state: RootState::Ready(vec![proposal]),
            proposal_filter: String::new(),
            cfg: DataBrowserConfig::default(),
            recent: RecentMonitored::for_test(vec![PATH]),
            bookmarks: Bookmarks::load_from(Some(dir.join("bookmarks.json"))),
            exists_cache: Default::default(),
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
        let output = ctx.run(input, |ctx| {
            egui::SidePanel::left("p").default_width(240.0).show(ctx, |ui| {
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

    /// A made-up beamline tree under a temporary folder, browsed with a `[browser]` pattern.
    #[test]
    fn pattern_browser_walks_a_folder_tree() {
        let root = std::env::temp_dir().join(format!("pumpkin-pattern-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let touch = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        };
        // Proposal 1 only on biomax; proposal 2 on both beamlines.
        touch("visitors/biomax/1/20240301/raw/lyso/lyso_1_master.h5");
        touch("visitors/biomax/1/20240301/raw/lyso/lyso_1_data_000001.h5");
        touch("visitors/biomax/1/20240301/raw/lyso/cbf/img_00001.cbf");
        touch("visitors/biomax/1/20240415/raw/thau/notes.txt");
        touch("visitors/biomax/1/not-a-date/raw/x/x_master.h5");
        touch("visitors/biomax/2/20240501/raw/a/a_master.h5");
        touch("staff/micromax/2/20240601/raw/b/b_master.h5");

        let pattern = format!("{}/{{staff,visitors}}/{{biomax,micromax}}/{{group:*-proposal}}/{{date}}/raw/{{acronym}}", root.display());
        let cfg = crate::browse_pattern::BrowserConfig { pattern, ..Default::default() }.to_data_browser_config();
        assert_eq!(cfg.error, None);
        let roots = cfg.proposal_source.roots();
        let names = |nodes: &[TreeNode]| nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();

        // Proposal 1: one location, so its dates come straight away, newest first,
        // without the folder that isn't a date.
        let dates = bg_load_locations(roots.clone(), "1".into(), cfg.clone()).unwrap();
        assert_eq!(names(&dates), ["20240415", "20240301"]);
        assert_eq!(dates[0].child_level, 1);
        let acronyms = bg_load_level(dates[1].path.clone(), cfg.levels[1].clone(), 1).unwrap();
        assert_eq!(names(&acronyms), ["lyso"]);
        assert_eq!(acronyms[0].path, root.join("visitors/biomax/1/20240301/raw/lyso"));
        assert_eq!(acronyms[0].child_level, 2); // scans next

        let scans = bg_load_datasets(acronyms[0].path.clone(), cfg.datasets.clone()).unwrap();
        let scan_names: Vec<_> = scans.nodes.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(scan_names, ["img_00001.cbf", "lyso_1"]);

        // Proposal 2: two locations, labelled by where they are.
        let locations = bg_load_locations(roots.clone(), "2".into(), cfg.clone()).unwrap();
        assert_eq!(names(&locations), ["staff/micromax", "visitors/biomax"]);
        assert_eq!(locations[0].child_level, 0);
        let dates = bg_load_level(locations[0].path.clone(), cfg.levels[0].clone(), 0).unwrap();
        assert_eq!(names(&dates), ["20240601"]);

        // Proposal 3: no folder anywhere.
        let e = bg_load_locations(roots, "3".into(), cfg).err().unwrap();
        assert!(e.starts_with("No folder 3 in "), "{e}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// `pattern = "<folder>/"`: no proposals, the scans under the folder are listed.
    #[test]
    fn pattern_without_group_lists_the_folder() {
        let root = std::env::temp_dir().join(format!("pumpkin-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("lyso")).unwrap();
        std::fs::write(root.join("lyso/lyso_1_master.h5"), b"").unwrap();
        std::fs::write(root.join("top_master.h5"), b"").unwrap();

        let pattern = format!("{}/", root.display());
        let cfg = crate::browse_pattern::BrowserConfig { pattern, ..Default::default() }.to_data_browser_config();
        let nodes = DataBrowser::make_folder_nodes(&cfg);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].name, root.display().to_string());
        assert!(nodes[0].open);
        let mut db = DataBrowser {
            state: RootState::Folders(nodes),
            proposal_filter: String::new(),
            cfg,
            recent: RecentMonitored::for_test(vec![]),
            bookmarks: Bookmarks::load_from(Some(root.join("bookmarks.json"))),
            exists_cache: Default::default(),
        };
        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        for _ in 0..200 {
            db.poll();
            texts = pass(&ctx, &mut db, vec![]);
            if texts.iter().any(|(t, _)| t == "lyso_1") { break; }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let has = |s: &str| texts.iter().any(|(t, _)| t == s);
        assert!(has("Data folders"), "{texts:?}");
        assert!(!has("My proposals"));
        assert!(has("lyso_1") && has("top"), "{texts:?}");
        let _ = std::fs::remove_dir_all(root);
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
        let _ = ctx.run(Default::default(), |_| {});
        let font = egui::FontId::proportional(12.0);
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, "☆★")));
    }
}
