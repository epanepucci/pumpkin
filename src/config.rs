/// Pumpkin configuration file, loaded from `~/.config/pumpkin/config.toml`
/// or from the path given by `--config`.
///
/// All fields are optional — missing fields fall back to the built-in defaults.
///
/// Example:
/// ```toml
/// dcu_url                  = "http://192.168.1.100"
/// poll_period_ms           = 200
/// unfocused_poll_period_ms = 2000   # slower poll rate when window is not focused
/// monitor_pause_ms         = 2000   # pause live updates for this many ms after zoom/pan
/// pause_if_idle_after      = 600    # pause monitoring after N seconds idle (0 = never)
/// commands_file            = "/tmp/pumpkin-command.txt"
/// commands_file_enabled    = true
/// commands_file_poll_interval_ms = 500
///
/// [contrast]
/// colormap = "Inferno"   # Standard | Grayscale | Inferno | Rocket | Heat
///
/// [resolution_rings]
/// color        = [0, 200, 255, 200]   # [R, G, B, A]  0-255
/// stroke_width = 1.0
/// font_scale   = 1.0
///
/// [beam_center]
/// color        = [0, 200, 255, 200]
/// stroke_width = 1.5
/// ```
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub dcu_url: Option<String>,
    pub poll_period_ms: Option<u64>,
    /// Poll period when the window is visible but not focused (ms). Default 2000.
    /// The monitor continues downloading frames at this slower rate so it stays
    /// up to date without hammering the detector when the user is doing something else.
    #[serde(alias = "unfocused-poll-period-ms")]
    pub unfocused_poll_period_ms: Option<u64>,
    /// How long to pause live frame updates after a user zoom/pan interaction (ms).
    /// Default is 2000 (2 seconds). Set to 0 to disable the pause.
    #[serde(alias = "monitor-pause-ms")]
    pub monitor_pause_ms: Option<u64>,
    /// Pause monitoring completely after this many seconds of inactivity (seconds).
    /// Default is 600 (10 minutes). Set to 0 to never pause on idle.
    #[serde(alias = "pause-if-idle-after")]
    pub pause_if_idle_after: Option<u64>,
    /// Connect to the detector automatically on startup.
    #[serde(alias = "auto-connect")]
    pub auto_connect: Option<bool>,
    /// Directory containing HDF5 filter plugins (e.g. bitshuffle). Overrides
    /// auto-discovery; still superseded by the HDF5_PLUGIN_PATH env var.
    #[serde(alias = "hdf5-plugin-path")]
    pub hdf5_plugin_path: Option<PathBuf>,
    /// Directory containing PNG images shown as splash art when no image is loaded.
    /// A random PNG from this folder is chosen each launch.
    #[serde(alias = "splash-folder")]
    pub splash_folder: Option<PathBuf>,
    /// Global UI scale factor (pixels per point). Default is 1.0.
    /// Increase for high-DPI displays or larger widgets; decrease to fit more on screen.
    #[serde(alias = "ui-scale")]
    pub ui_scale: Option<f32>,
    /// TCP port for the remote control interface. Default is 8100.
    /// Send newline-delimited JSON: {"file": "/path/to/master.h5", "frame": 42}
    #[serde(alias = "remote-port")]
    pub remote_port: Option<u16>,
    /// Text file containing the same JSON commands accepted by the remote socket.
    #[serde(alias = "commands-file")]
    pub commands_file: Option<PathBuf>,
    /// Enable commands-file monitoring on startup. Defaults to true when
    /// commands_file is configured.
    #[serde(alias = "commands-file-enabled")]
    pub commands_file_enabled: Option<bool>,
    /// Poll interval used by the commands-file watcher. The watcher also tries
    /// to install an inotify handle on Linux, but polling remains active because
    /// NFS/GPFS-backed paths may not reliably emit local inotify events.
    #[serde(alias = "commands-file-poll-interval-ms")]
    pub commands_file_poll_interval_ms: Option<u64>,
    /// X offset of the hover tooltip balloon from the mouse pointer (screen pixels). Default 20.
    #[serde(alias = "hover-tooltip-offset-x")]
    pub hover_tooltip_offset_x: Option<f32>,
    /// Y offset of the hover tooltip balloon from the mouse pointer (screen pixels). Default 20.
    #[serde(alias = "hover-tooltip-offset-y")]
    pub hover_tooltip_offset_y: Option<f32>,
    /// Half-width in source pixels of the loupe region shown when Z is held (default 10 → 20×20 pixels).
    #[serde(alias = "loupe-radius")]
    pub loupe_radius: Option<u32>,
    /// Argon2 hash of the numerical password protecting the "Eiger Tools" section, as
    /// printed by `pumpkin --hash-password`. The section stays locked without it.
    #[serde(alias = "eiger-tools-password-hash")]
    pub eiger_tools_password_hash: Option<String>,
    pub contrast: ContrastConfig,
    #[serde(alias = "resolution-rings")]
    pub resolution_rings: RingConfig,
    #[serde(alias = "beam-center")]
    pub beam_center: BeamCenterConfig,
    /// Intensity profiles under and to the right of the image.
    pub projections: ProjectionsConfig,
    /// Explicit ring definitions. When present, supersedes the built-in defaults.
    /// Each entry requires `resolution` (d-spacing in Å) and optionally `label`.
    pub rings: Option<Vec<RingEntry>>,
    #[serde(alias = "data-browser")]
    pub data_browser: Option<DataBrowserConfig>,
    /// The data browser layout as one path template; replaces `[data_browser]`.
    pub browser: Option<crate::browse_pattern::BrowserConfig>,
}

/// Intensity profiles plotted under (columns) and to the right of (rows) the image.
///
/// ```toml
/// [projections]
/// enabled = true    # shown at startup (default false; Ctrl+I toggles)
/// log     = false   # logarithmic scale
/// mean    = false   # mean of each column/row instead of the sum
/// ```
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ProjectionsConfig {
    pub enabled: Option<bool>,
    pub log: Option<bool>,
    pub mean: Option<bool>,
}

/// One explicit resolution ring from the config file.
///
/// ```toml
/// [[rings]]
/// resolution = 3.5
/// label = "ice 3.5"
///
/// [[rings]]
/// resolution = 2.0
/// ```
#[derive(Deserialize)]
pub struct RingEntry {
    /// d-spacing in Ångströms.
    pub resolution: f64,
    /// Text drawn next to the ring. Defaults to "<resolution> Å".
    pub label: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ContrastConfig {
    /// Colormap name: Standard | Grayscale | Inferno | Rocket | Heat
    pub colormap: Option<String>,
    #[serde(alias = "attenuation")]
    pub gamma_correction: Option<f32>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct RingConfig {
    pub enabled: Option<bool>,
    /// RGBA color as [R, G, B, A], each 0–255.
    pub color: Option<[u8; 4]>,
    #[serde(alias = "thickness")]
    pub stroke_width: Option<f32>,
    /// Multiplier applied to the ring-label font size (default 1.0).
    pub font_scale: Option<f32>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct BeamCenterConfig {
    pub enabled: Option<bool>,
    /// RGBA color as [R, G, B, A], each 0–255.
    pub color: Option<[u8; 4]>,
    #[serde(alias = "thickness")]
    pub stroke_width: Option<f32>,
}

/// Which OS groups qualify as proposal IDs and where proposals live on disk.
#[derive(serde::Deserialize, Clone)]
#[serde(default)]
pub struct ProposalSource {
    /// Root directory containing one subdirectory per proposal.
    pub base_path: String,
    /// Suffix that OS group names must end with; the part before it becomes the proposal ID.
    /// Example: "-group" matches "20240001-group" → proposal "20240001".
    pub group_suffix: String,
    /// Required number of ASCII digits for the proposal ID portion (0 = no constraint).
    pub proposal_id_digits: usize,
    /// Set by a `[browser]` pattern: the folders that may hold proposal folders, each
    /// with a label naming it among the others (e.g. "visitors/biomax"). Replaces
    /// `base_path` when not empty.
    #[serde(skip)]
    pub roots: Vec<(String, PathBuf)>,
    /// Set by a `[browser]` pattern: the group name must be prefix + proposal + suffix.
    /// Replaces `group_suffix` and `proposal_id_digits`.
    #[serde(skip)]
    pub group_glob: Option<(String, String)>,
    /// Set by a `[browser]` pattern: the pattern itself, which keys the proposal cache.
    #[serde(skip)]
    pub pattern: Option<String>,
}

impl ProposalSource {
    /// The folders that may hold proposal folders, with their labels.
    pub fn roots(&self) -> Vec<(String, PathBuf)> {
        if self.roots.is_empty() {
            vec![(String::new(), PathBuf::from(&self.base_path))]
        } else {
            self.roots.clone()
        }
    }

    /// The proposal folder name for OS group `group`, if the group is a proposal group.
    pub fn proposal_from_group(&self, group: &str) -> Option<String> {
        if let Some((prefix, suffix)) = &self.group_glob {
            let id = group.strip_prefix(prefix.as_str())?.strip_suffix(suffix.as_str())?;
            let digits_ok = self.proposal_id_digits == 0
                || (id.len() == self.proposal_id_digits && id.bytes().all(|b| b.is_ascii_digit()));
            return (!id.is_empty() && !id.contains('/') && digits_ok).then(|| id.to_string());
        }
        let prefix = group.strip_suffix(&self.group_suffix)?;
        if self.proposal_id_digits > 0 {
            (prefix.len() == self.proposal_id_digits && prefix.bytes().all(|b| b.is_ascii_digit()))
                .then(|| prefix.to_string())
        } else {
            (!prefix.is_empty()).then(|| prefix.to_string())
        }
    }

    /// Identifies these settings in the proposal cache.
    pub fn cache_key(&self) -> &str {
        self.pattern.as_deref().unwrap_or(&self.base_path)
    }
}

impl Default for ProposalSource {
    fn default() -> Self {
        Self {
            base_path: "/data/visitors/biomax".to_string(),
            group_suffix: "-group".to_string(),
            proposal_id_digits: 8,
            roots: Vec::new(),
            group_glob: None,
            pattern: None,
        }
    }
}

/// One directory level in the browseable hierarchy between proposals and datasets.
#[derive(serde::Deserialize, Clone)]
#[serde(default)]
pub struct LevelConfig {
    /// Display label used in filter bar hint text, e.g. "dates" → "Filter dates…".
    pub label: String,
    /// Fixed subdirectory to descend into before listing entries for this level.
    /// Empty string means list the parent directory directly.
    /// Example: "raw" → list `{parent}/raw/`.
    pub subdir: String,
    /// If true, only entries whose names consist entirely of ASCII digits
    /// and are exactly `date_dir_len` characters long are shown.
    pub date_only: bool,
    /// Required character length when `date_only` is true.
    pub date_dir_len: usize,
    /// Sort entries newest-first (reverse lexicographic order).
    pub sort_desc: bool,
    /// Only list entries whose names match this glob (`*`, `?`).
    pub name_glob: Option<String>,
}

impl Default for LevelConfig {
    fn default() -> Self {
        Self {
            label: "items".to_string(),
            subdir: String::new(),
            date_only: false,
            date_dir_len: 8,
            sort_desc: false,
            name_glob: None,
        }
    }
}

/// Controls how dataset files are located at the leaf of the hierarchy.
#[derive(serde::Deserialize, Clone)]
#[serde(default)]
pub struct DatasetConfig {
    /// Fixed subdirectory under the leaf node to search in. Empty = search from leaf dir.
    pub subdir: String,
    /// Filename suffix that identifies dataset master files.
    pub file_suffix: String,
    /// Maximum recursive subdirectory depth for the dataset search.
    pub search_depth: usize,
    /// Set by a `[browser]` section: file name globs that identify scans. Replaces
    /// `file_suffix` when not empty.
    #[serde(skip)]
    pub file_globs: Vec<String>,
}

impl DatasetConfig {
    /// File name globs that identify scans.
    pub fn globs(&self) -> Vec<String> {
        if self.file_globs.is_empty() {
            vec![format!("*{}", self.file_suffix)]
        } else {
            self.file_globs.clone()
        }
    }
}

impl Default for DatasetConfig {
    fn default() -> Self {
        Self {
            subdir: String::new(),
            file_suffix: "_master.h5".to_string(),
            search_depth: 2,
            file_globs: Vec::new(),
        }
    }
}

/// Configuration for the data browser panel. As a config section (`[data_browser]`)
/// it is deprecated in favour of `[browser]` (see `browse_pattern`), which is turned
/// into this same structure.
///
/// ```toml
/// [data_browser]
/// [data_browser.proposal_source]
/// base_path            = "/data/visitors/biomax"
/// group_suffix         = "-group"
/// proposal_id_digits   = 8
///
/// [[data_browser.levels]]
/// label      = "dates"
/// date_only  = true
/// sort_desc  = true
///
/// [[data_browser.levels]]
/// label  = "samples"
/// subdir = "raw"
///
/// [data_browser.datasets]
/// file_suffix   = "_master.h5"
/// search_depth  = 2
///
/// # Table-level key; must come before the sub-tables above in the file.
/// recent_monitored_max = 20   # how many "Recent scans" files to remember
/// ```
#[derive(serde::Deserialize, Clone)]
#[serde(default)]
pub struct DataBrowserConfig {
    /// How many files the "Recent scans" list keeps, in memory and on disk.
    /// Default 20; 0 keeps none.
    #[serde(alias = "recent-monitored-max")]
    pub recent_monitored_max: usize,
    pub proposal_source: ProposalSource,
    /// Ordered directory levels between the proposal root and the dataset files.
    /// Empty means datasets live directly under each proposal directory.
    pub levels: Vec<LevelConfig>,
    pub datasets: DatasetConfig,
    /// Set when a `[browser]` pattern couldn't be used; shown in the browser.
    #[serde(skip)]
    pub error: Option<String>,
    /// Set by a `[browser]` pattern without `{group}`: no proposals, the browser
    /// lists the pattern's folders (`proposal_source.roots`) instead.
    #[serde(skip)]
    pub folders_only: bool,
}

impl Default for DataBrowserConfig {
    fn default() -> Self {
        Self {
            recent_monitored_max: crate::recent_files::DEFAULT_MAX_ENTRIES,
            proposal_source: ProposalSource::default(),
            levels: vec![
                // Level 0: visit dates — 8-digit dirs directly under the proposal.
                LevelConfig {
                    label: "dates".to_string(),
                    subdir: String::new(),
                    date_only: true,
                    date_dir_len: 8,
                    sort_desc: true,
                    name_glob: None,
                },
                // Level 1: samples — all subdirs of raw/.
                LevelConfig {
                    label: "samples".to_string(),
                    subdir: "raw".to_string(),
                    date_only: false,
                    date_dir_len: 8,
                    sort_desc: false,
                    name_glob: None,
                },
            ],
            datasets: DatasetConfig::default(),
            error: None,
            folders_only: false,
        }
    }
}

impl Config {
    /// Load a config from an explicit path. Returns an error if the file cannot
    /// be read or parsed.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| anyhow::anyhow!("Parse error in {}: {e}", path.display()))
    }

    /// Try the default location (`$HOME/.config/pumpkin/config.toml`).
    /// Returns `Config::default()` if the file does not exist; warns on parse errors.
    pub fn load_default() -> (Self, Option<PathBuf>) {
        if let Some(path) = default_config_path() {
            if path.exists() {
                match Self::load(&path) {
                    Ok(c) => return (c, Some(path)),
                    Err(e) => {
                        eprintln!("Warning: {e}");
                        return (Self::default(), Some(path));
                    }
                }
            }
        }
        (Self::default(), None)
    }
}

/// The app's config folder (`$HOME/.config/pumpkin`), where settings and
/// remembered state live.
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("pumpkin"))
}

fn default_config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.toml"))
}
