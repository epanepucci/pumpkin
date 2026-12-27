use std::sync::Arc;
use std::time::Duration;

use egui::{CentralPanel, Context, Key, KeyboardShortcut, Modifiers, Ui};
use egui_file_dialog::FileDialog;
use tokio::sync::watch;

use crate::contrast::{ContrastState, auto_contrast, auto_contrast_region};
use crate::frame::{Frame, FrameMetadata};
use crate::frame_loader::{FileSeries, FrameLoader, LoadKey};
use crate::hdf5_loader::Hdf5Series;
use crate::line_profile::{self, LineProfilePeak};
use crate::image_render::{ImageTexture, ToneMapParams};
use crate::monitor::{MonitorBatch, MonitorConfig, MonitorStatus, start_monitor_task};
use crate::monitor_prefetch::MonitorPrefetcher;
use crate::viewport::{self, OverlaySettings, ViewState};

mod histogram;
mod housekeeping;
mod inspector;
mod layout;
mod menus;
mod ruler;
mod theme;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RightDrag {
    #[default]
    Foreground,
    Ruler,
    LineProfile,
    Off,
}

impl RightDrag {
    fn label(self) -> &'static str {
        match self {
            Self::Foreground => "Foreground",
            Self::Ruler => "Ruler",
            Self::LineProfile => "Line Profile",
            Self::Off => "Off",
        }
    }

    fn toggle(&mut self, tool: Self, enabled: bool) {
        if enabled {
            *self = tool;
        } else if *self == tool {
            *self = Self::Foreground;
        }
    }
}

pub struct PumpkinApp {
    frame: Option<Arc<Frame>>,
    monitor_status_rx: Option<watch::Receiver<MonitorStatus>>,
    frame_rx: Option<watch::Receiver<Option<MonitorBatch>>>,

    image_texture: ImageTexture,
    pyramid: crate::image_render::Pyramid,
    /// Incremented every time `self.frame` changes; used as the cache key for
    /// `ImageTexture::update` instead of the raw Arc pointer (which the allocator
    /// can reuse across frames of the same size, causing false cache hits).
    frame_generation: u64,
    view: ViewState,
    contrast: ContrastState,
    foreground_drag_value: Option<f32>,
    overlays: OverlaySettings,

    /// Trigger a fit-to-view on the next frame.
    pending_fit: bool,
    /// Last seen viewport rect, used for zoom buttons in the side panel.
    last_viewport_rect: egui::Rect,

    dcu_url: String,
    poll_period_ms: u64,
    /// Poll period used when the window is visible but not focused (ms).
    unfocused_poll_period_ms: u64,
    /// Pause live frame updates for this duration after zoom/pan. 0 = disabled.
    monitor_pause_ms: u64,
    connected: bool,
    /// Sender side of the monitor poll-period control channel.
    /// Send 0 to pause, any other value to set the interval in ms.
    monitor_ctl_tx: Option<tokio::sync::watch::Sender<u64>>,
    /// Last time the user interacted with the viewport (zoom or pan).
    last_interaction_time: Option<std::time::Instant>,
    /// Whether the monitor was paused on the previous update; used to detect
    /// the pause-expiry transition and resume display immediately.
    was_paused: bool,
    /// Last time any meaningful user input was detected (key, click, scroll).
    /// Used for idle-based monitoring pause.
    last_activity_time: std::time::Instant,
    /// Pause monitoring after this many seconds of inactivity. 0 = disabled.
    idle_pause_secs: u64,

    /// Latest frame from the monitor (single entry, replaced on every poll).
    monitor_frames: Vec<Arc<Frame>>,
    monitor_frame_index: usize,
    monitor_series_id: Option<u64>,
    /// All image IDs available in the current series buffer.
    monitor_image_ids: Vec<u64>,
    /// Currently selected image ID in the frame browser pulldown.
    monitor_selected_id: Option<u64>,
    /// Detector metadata for the current series (used when fetching on-demand frames).
    monitor_series_meta: FrameMetadata,
    /// Replacing this receiver cancels a superseded history request.
    history_request: Option<tokio::sync::oneshot::Receiver<anyhow::Result<Frame>>>,
    frame_error: Option<String>,
    /// VRAM cache for tone-mapped monitor frames.
    monitor_prefetcher: MonitorPrefetcher,
    /// Contrast params last used to submit monitor prefetch requests; invalidate on change.
    monitor_contrast: Option<ToneMapParams>,
    /// The prefetch cache was invalidated by a contrast change and not yet refilled.
    monitor_prefetch_pending: bool,
    /// True while the user is viewing a specific on-demand frame from the browser;
    /// suppresses prefetcher use and batch re-submission so the cached monitor
    /// texture never overwrites what the user explicitly selected.
    on_demand_active: bool,

    file_series: Option<FileSeries>,
    /// Background reader/cache for the open series; `None` when no series is open.
    frame_loader: Option<FrameLoader>,
    /// The frame the user last asked for that has not arrived yet.
    awaiting: Option<LoadKey>,
    egui_ctx: egui::Context,
    /// Current frame index within the file series (always a multiple of hdf5_grouping).
    frame_index: usize,
    /// Number of consecutive frames to sum before displaying.
    hdf5_grouping: usize,
    /// Movie mode: auto-advance through the file series (never active in monitor mode).
    movie_playing: bool,
    movie_fps: f32,
    jump_frames: usize,
    movie_last_advance: std::time::Instant,

    saturation_override_enabled: bool,
    saturation_override_value: u16,
    /// Original saturation_value from the file/detector, before any override.
    file_saturation_value: Option<u16>,

    histogram: histogram::Histogram,
    /// Intensity profiles of the visible region, with what they were computed from.
    projections_cache: Option<(ProjectionsKey, crate::projections::Projections)>,

    // goto a given frame by number
    show_goto_frame: bool,
    goto_frame_input: String,
    goto_frame_needs_focus: bool,

    auto_region: bool,
    lock_zoom: bool,
    zoom_speed: f32,
    mask_return_view: Option<ViewState>,
    show_browser: bool,
    show_inspector: bool,
    monitor_hold: bool,
    show_help: bool,
    show_panel: bool,
    dialog: Option<menus::Dialog>,
    show_tooltip: bool,
    /// Output size of "Save PNG" as a percentage of the frame size.
    save_scale: u32,
    /// Output size of "Copy image" as a percentage of the frame size.
    copy_scale: u32,
    /// Save/copy only the part of the image currently visible in the viewport.
    visible_only: bool,

    start_time: std::time::Instant,

    splash_folder: Option<std::path::PathBuf>,
    cleaner: Option<housekeeping::Cleaner>,
    splash_texture: Option<egui::TextureHandle>,
    splash_loaded: bool,

    /// Last folder used to open a file.
    last_location: Option<std::path::PathBuf>,

    file_dialog: FileDialog,

    data_browser: Option<crate::data_browser::DataBrowser>,

    /// False when no DCU URL was configured (config file or --dcu-url): the
    /// "Eiger Tools" section is then not shown at all.
    eiger_tools_enabled: bool,
    tools_lock: crate::tools_lock::ToolsLock,
    mask_editor: crate::mask_editor::MaskEditor,

    dozor_data: Option<crate::dozor::DozorData>,
    dozor_collapsed: bool,

    right_drag: RightDrag,
    ruler: ruler::Ruler,

    // Line profile (right-button drag)
    line_profile_start: Option<egui::Pos2>,  // image-space
    line_profile_end: Option<egui::Pos2>,    // image-space
    line_profile_data: Vec<f32>,
    line_profile_width: u32,

    remote_rx: tokio::sync::mpsc::UnboundedReceiver<crate::remote::RemoteRequest>,
    commands_file_enabled: bool,
    commands_file_path: String,
    commands_file_poll_interval_ms: u64,
    commands_file_watcher: Option<crate::remote::CommandsFileWatcher>,
    commands_file_rx: Option<tokio::sync::mpsc::UnboundedReceiver<crate::remote::RemoteCmd>>,
}

impl PumpkinApp {
    fn last_location_path() -> Option<std::path::PathBuf> {
        std::env::var_os("HOME").map(|h| {
            std::path::PathBuf::from(h)
                .join(".config")
                .join("pumpkin")
                .join("last_location.txt")
        })
    }

    fn load_last_location() -> Option<std::path::PathBuf> {
        let path = Self::last_location_path()?;
        if path.exists() {
            let s = std::fs::read_to_string(&path).ok()?;
            let p = std::path::PathBuf::from(s.trim());
            if p.exists() {
                return Some(p);
            }
        }
        None
    }

    fn save_last_location(&self) {
        let Some(ref loc) = self.last_location else { return };
        let Some(path) = Self::last_location_path() else { return };

        // Ensure parent directory exists.
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let _ = std::fs::write(&path, loc.to_string_lossy().as_bytes());
    }

    pub fn new(
        cc: &eframe::CreationContext,
        dcu_url: String,
        poll_period_ms: u64,
        unfocused_poll_period_ms: u64,
        monitor_pause_ms: u64,
        idle_pause_secs: u64,
        auto_connect: bool,
        contrast: ContrastState,
        overlays: OverlaySettings,
        splash_folder: Option<std::path::PathBuf>,
        remote_rx: tokio::sync::mpsc::UnboundedReceiver<crate::remote::RemoteRequest>,
        commands_file: Option<std::path::PathBuf>,
        commands_file_enabled: bool,
        commands_file_poll_interval_ms: u64,
        data_browser_cfg: Option<crate::config::DataBrowserConfig>,
        tools_password_hash: Option<String>,
        eiger_tools_enabled: bool,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut app = Self {
            frame: None,
            frame_rx: None,
            monitor_status_rx: None,
            image_texture: ImageTexture::default(),
            pyramid: Default::default(),
            frame_generation: 0,
            view: ViewState::default(),
            contrast,
            foreground_drag_value: None,
            overlays,
            pending_fit: false,
            last_viewport_rect: egui::Rect::NOTHING,
            dcu_url,
            poll_period_ms,
            unfocused_poll_period_ms,
            monitor_pause_ms,
            connected: false,
            monitor_ctl_tx: None,
            last_interaction_time: None,
            was_paused: false,
            last_activity_time: std::time::Instant::now(),
            idle_pause_secs,
            monitor_frames: Vec::new(),
            monitor_frame_index: 0,
            monitor_series_id: None,
            monitor_image_ids: Vec::new(),
            monitor_selected_id: None,
            monitor_series_meta: FrameMetadata::default(),
            history_request: None,
            frame_error: None,
            monitor_prefetcher: MonitorPrefetcher::new(),
            monitor_contrast: None,
            monitor_prefetch_pending: false,
            on_demand_active: false,
            file_series: None,
            frame_loader: None,
            awaiting: None,
            egui_ctx: cc.egui_ctx.clone(),
            frame_index: 0,
            hdf5_grouping: 1,
            movie_playing: false,
            movie_fps: 10.0,
            jump_frames: 10,
            movie_last_advance: std::time::Instant::now(),
            saturation_override_enabled: true,
            saturation_override_value: 32767,
            file_saturation_value: None,
            histogram: Default::default(),
            projections_cache: None,
            show_goto_frame: false,
            goto_frame_input: "0".to_string(),
            goto_frame_needs_focus: false,
            auto_region: false,
            lock_zoom: true,
            zoom_speed: 0.006,
            mask_return_view: None,
            show_browser: false,
            show_inspector: true,
            monitor_hold: false,
            show_help: false,
            show_panel: true,
            dialog: None,
            show_tooltip: true,
            save_scale: 100,
            copy_scale: 50,
            visible_only: true,
            start_time: std::time::Instant::now(),
            splash_folder,
            cleaner: None,
            splash_texture: None,
            splash_loaded: false,
            last_location: Self::load_last_location(),
            file_dialog: FileDialog::new()
                .add_file_filter_extensions("HDF5 or CBF", vec!["h5", "cbf"])
                .add_file_filter_extensions("HDF5 master or data", vec!["h5"])
                .add_file_filter_extensions("CBF image", vec!["cbf"])
                .default_file_filter("HDF5 or CBF"),
            data_browser: data_browser_cfg.map(crate::data_browser::DataBrowser::new),
            eiger_tools_enabled,
            tools_lock: crate::tools_lock::ToolsLock::new(tools_password_hash),
            mask_editor: Default::default(),
            dozor_data: None,
            dozor_collapsed: false,
            right_drag: RightDrag::default(),
            ruler: Default::default(),
            line_profile_start: None,
            line_profile_end: None,
            line_profile_data: Vec::new(),
            line_profile_width: 3,
            remote_rx,
            commands_file_enabled: false,
            commands_file_path: commands_file
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            commands_file_poll_interval_ms,
            commands_file_watcher: None,
            commands_file_rx: None,
        };
        if commands_file_enabled {
            app.set_commands_file_enabled(true);
        }
        if auto_connect {
            app.connect();
        }
        app
    }

    fn format_uptime(elapsed: std::time::Duration) -> String {
        let secs = elapsed.as_secs();
        if secs < 60 {
            format!("{secs}s")
        } else if secs < 3600 {
            format!("{}m", secs / 60)
        } else if secs < 86400 {
            let h = secs / 3600;
            let m = (secs % 3600) / 60;
            format!("{h}h {m}m")
        } else if secs < 7 * 86400 {
            let d = secs / 86400;
            let h = (secs % 86400) / 3600;
            format!("{d}d {h}h")
        } else {
            let w = secs / (7 * 86400);
            let d = (secs % (7 * 86400)) / 86400;
            format!("{w}w {d}d")
        }
    }

    fn pick_random_png(dir: &std::path::Path) -> Option<std::path::PathBuf> {
        let mut pngs: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
            })
            .collect();
        if pngs.is_empty() {
            return None;
        }
        pngs.sort();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        Some(pngs[nanos as usize % pngs.len()].clone())
    }

    fn decode_splash_png(bytes: &[u8]) -> anyhow::Result<egui::ColorImage> {
        use anyhow::Context as _;
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().context("splash PNG info")?;
        let mut buf = vec![0u8; reader.output_buffer_size().context("splash PNG buffer size")?];
        let info = reader.next_frame(&mut buf).context("splash PNG frame")?;
        let raw = &buf[..info.buffer_size()];
        let width = info.width as usize;
        let height = info.height as usize;
        let pixels: Vec<egui::Color32> = match info.color_type {
            png::ColorType::Rgb => raw
                .chunks_exact(3)
                .map(|c| egui::Color32::from_rgb(c[0], c[1], c[2]))
                .collect(),
            png::ColorType::Rgba => raw
                .chunks_exact(4)
                .map(|c| egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]))
                .collect(),
            png::ColorType::Grayscale => raw
                .iter()
                .map(|&v| egui::Color32::from_rgb(v, v, v))
                .collect(),
            png::ColorType::GrayscaleAlpha => raw
                .chunks_exact(2)
                .map(|c| egui::Color32::from_rgba_unmultiplied(c[0], c[0], c[0], c[1]))
                .collect(),
            t => anyhow::bail!("unsupported splash PNG color type: {t:?}"),
        };
        Ok(egui::ColorImage::new([width, height], pixels))
    }

    fn load_hdf5_selection(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        let (master, series, index) = Hdf5Series::open_selection(path)?;
        let first = series.load_frame(index)?;
        self.set_series(Some(FileSeries::Hdf5(master.clone(), series.total_frames)), index);
        self.on_new_frame(Arc::new(first));
        self.dozor_data = crate::dozor::find_dozor_json(&master)
            .and_then(|p| crate::dozor::load_dozor(&p));
        self.dozor_collapsed = false;
        Ok(())
    }

    /// Open `path` as a CBF image, HDF5 master or linked data file.
    pub fn load_image_file(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        if crate::cbf_loader::is_cbf_path(path) { self.load_cbf_file(path) } else { self.load_hdf5_selection(path) }
    }

    fn set_series(&mut self, source: Option<FileSeries>, index: usize) {
        self.cleaner = None;
        self.ruler.clear();
        if let Some(db) = &mut self.data_browser {
            db.selected = None;
        }
        self.movie_playing = false;
        self.history_request = None;
        self.frame_error = None;
        self.frame_loader = source.as_ref().filter(|s| matches!(s, FileSeries::Hdf5(..)) || s.len() > 1)
            .map(|s| FrameLoader::spawn(s.clone(), self.egui_ctx.clone()));
        self.file_series = source;
        self.awaiting = None;
        self.frame_index = index;
        self.hdf5_grouping = 1;
        self.dozor_data = None;
    }

    pub fn load_cbf_file(&mut self, path: &std::path::Path) -> anyhow::Result<()> {
        let frame = if let Some((series, index)) = crate::cbf_loader::CbfSeries::discover(path) {
            let frame = series.load(index)?;
            self.set_series(Some(FileSeries::Cbf(Arc::new(series))), index);
            frame
        } else {
            let frame = crate::cbf_loader::load_cbf(path)?;
            self.set_series(None, 0);
            frame
        };
        self.on_new_frame(Arc::new(frame));
        Ok(())
    }

    /// Start or stop movie mode. Only available for a file series outside monitor mode.
    /// Starting on the last group rewinds to the first frame.
    fn toggle_movie(&mut self) {
        if self.movie_playing {
            self.movie_playing = false;
            return;
        }
        self.start_movie_playback();
    }

    /// Begin movie playback at `self.movie_fps`. Only available for a file series
    /// outside monitor mode. Starting on the last group rewinds to the first frame.
    fn start_movie_playback(&mut self) {
        if self.connected {
            return;
        }
        self.start_movie_playback_inner();
    }

    /// Like `start_movie_playback`, but for remote commands: allowed to start even
    /// while `connected` to the live monitor, since the on-demand display (already
    /// showing a remote-selected HDF5 frame) holds regardless of the live feed.
    fn start_movie_playback_remote(&mut self) {
        self.start_movie_playback_inner();
    }

    fn start_movie_playback_inner(&mut self) {
        let Some(total) = self.file_series.as_ref().map(FileSeries::len).filter(|&n| n > 1) else { return };
        let grouping = self.hdf5_grouping.max(1);
        if self.frame_index + grouping >= total && total > grouping {
            self.frame_index = 0;
            self.request_frame(0);
        }
        self.movie_playing = true;
        self.movie_last_advance = std::time::Instant::now();
    }

    /// Stop movie playback, discard the on-demand HDF5 series, and resume showing
    /// the live-monitored frames.
    fn stop_movie_and_resume_monitoring(&mut self) {
        self.monitor_hold = false;
        self.last_interaction_time = None;
        self.on_demand_active = false;
        self.set_series(None, 0);
        self.monitor_selected_id = self.monitor_image_ids.last().copied();
        self.monitor_frame_index = self.monitor_frames.len().saturating_sub(1);
        self.monitor_prefetcher.invalidate();
        if let Some(frame) = self.monitor_frames.get(self.monitor_frame_index) {
            self.display_frame(frame.clone());
        }
    }

    /// Show the frame (or group of `hdf5_grouping` frames) starting at `start_index`.
    ///
    /// Cached frames are shown immediately; otherwise the read happens on the
    /// loader thread and `poll_frame_loader` displays the result when it arrives.
    fn request_frame(&mut self, start_index: usize) {
        self.frame_error = None;
        let key = LoadKey::new(start_index, self.hdf5_grouping, self.effective_saturation());
        let Some(ref loader) = self.frame_loader else { return };
        if let Some(frame) = loader.get(key) {
            self.awaiting = None;
            self.display_frame(frame);
            self.prefetch_after(key);
        } else {
            self.awaiting = Some(key);
            loader.request(key);
        }
    }

    /// Read ahead the group after `key` so stepping or playing forward is instant.
    fn prefetch_after(&self, key: LoadKey) {
        let (Some(loader), Some(series)) = (&self.frame_loader, &self.file_series) else { return };
        let next = key.start + key.grouping;
        if next < series.len() {
            loader.prefetch(LoadKey::new(next, self.hdf5_grouping, self.effective_saturation()));
        }
    }

    /// Display the awaited frame once the loader thread delivers it.
    fn poll_frame_loader(&mut self) {
        let Some(ref mut loader) = self.frame_loader else { return };
        for loaded in loader.poll() {
            match loaded.result {
                Ok(frame) if self.awaiting == Some(loaded.key) => {
                    self.awaiting = None;
                    self.display_frame(frame);
                    self.prefetch_after(loaded.key);
                }
                Ok(_) => {}
                Err(e) => {
                    if self.awaiting == Some(loaded.key) {
                        self.awaiting = None;
                        self.movie_playing = false;
                        self.frame_error = Some(e.clone());
                    }
                    eprintln!("File frame {}: {e}", loaded.key.start);
                }
            }
        }
    }

    fn effective_saturation(&self) -> u16 {
        if self.saturation_override_enabled {
            self.saturation_override_value
        } else {
            self.file_saturation_value.unwrap_or(u16::MAX)
        }
    }

    /// Current tone-mapping parameters (contrast settings plus effective saturation).
    fn tone_params(&self) -> ToneMapParams {
        ToneMapParams {
            vmin: self.contrast.vmin,
            vmax: self.contrast.vmax,
            gamma: self.contrast.gamma_correction,
            saturation: self.effective_saturation(),
            colormap: self.contrast.colormap,
        }
    }

    fn interaction_paused(&self) -> bool {
        if self.monitor_pause_ms == 0 {
            return false;
        }
        self.last_interaction_time
            .map(|t| t.elapsed().as_millis() < self.monitor_pause_ms as u128)
            .unwrap_or(false)
    }

    /// True if monitoring should be paused due to prolonged inactivity.
    fn is_idle_paused(&self) -> bool {
        if self.idle_pause_secs == 0 {
            return false;
        }
        self.last_activity_time.elapsed().as_secs() >= self.idle_pause_secs
    }

    pub fn goto_frame(&mut self, ctx: &egui::Context) {
        if !self.show_goto_frame {
            return;
        }

        let mut open = true;
        egui::Window::new("Go to frame")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(if matches!(self.file_series, Some(FileSeries::Cbf(_))) { "CBF image number:" } else { "Frame index (from 0):" });

                let response = ui.text_edit_singleline(&mut self.goto_frame_input).on_hover_text("Press Enter to jump to this image or Escape to cancel");

                if self.goto_frame_needs_focus {
                    response.request_focus();
                    self.goto_frame_needs_focus = false;
                }

                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Ok(frame) = self.goto_frame_input.parse::<usize>() {
                        self.do_goto_frame(frame);
                    }
                    self.show_goto_frame = false;
                }

                // Esc cancels
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.show_goto_frame = false;
                }

                ui.horizontal(|ui| {
                    if ui.button("Go").clicked() {
                        if let Ok(frame) = self.goto_frame_input.parse::<usize>() {
                            self.do_goto_frame(frame);
                        }
                        self.show_goto_frame = false;
                    }

                    if ui.button("Cancel").clicked() {
                        self.show_goto_frame = false;
                    }
                });
            });
        // X button sets open=false; buttons/keys set show_goto_frame=false; both close the dialog.
        self.show_goto_frame = self.show_goto_frame && open;
    }

    fn do_goto_frame(&mut self, frame: usize) {
        let index = match &self.file_series {
            Some(FileSeries::Cbf(series)) => {
                let Some(i) = series.files.iter().position(|f| f.0 == frame) else { return };
                i
            }
            Some(FileSeries::Hdf5(_, n)) => frame.min(n.saturating_sub(1)),
            None => return,
        };
        let grouping = self.hdf5_grouping.max(1);
        self.frame_index = index / grouping * grouping;
        self.request_frame(self.frame_index);
    }

    fn open_file_dialog(&mut self) {
        if let Some(ref loc) = self.last_location {
            self.file_dialog.config_mut().initial_directory = loc.clone();
        }
        self.file_dialog.pick_file();
    }

    pub fn show_help_window(&mut self, ctx: &Context) {
        if !self.show_help {
            return;
        }

        let mut open = self.show_help;
        egui::Window::new("Help")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.heading("Keyboard Shortcuts");
                egui::Grid::new("help_grid").num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                    ui.label("Ctrl-0"); ui.label("Fit image to view"); ui.end_row();
                    ui.label("Ctrl-1"); ui.label("Zoom to 1:1"); ui.end_row();
                    ui.label("Page Up / Down"); ui.label("Jump back / forward by the timeline Jump value"); ui.end_row();
                    ui.label("Left / Right"); ui.label("Previous / Next frame"); ui.end_row();
                    ui.label("Ctrl+O"); ui.label("Open HDF5 or CBF image"); ui.end_row();
                    ui.label("Ctrl+G"); ui.label("Go to frame number"); ui.end_row();
                    ui.label("Ctrl+S"); ui.label("Save current image as PNG"); ui.end_row();
                    ui.label("Ctrl+C"); ui.label("Copy current image to clipboard"); ui.end_row();
                    ui.label("Ctrl+Q"); ui.label("Quit"); ui.end_row();
                    ui.label("Tab"); ui.label("Hide / show controls"); ui.end_row();
                    ui.label("Ctrl+P"); ui.label("Play / stop movie (HDF5 / CBF)"); ui.end_row();
                    ui.label("Ctrl+R"); ui.label("Toggle resolution rings"); ui.end_row();
                    ui.label("Right-drag"); ui.label("Foreground by default. Choose Ruler, Line Profile or Off in the toolbar."); ui.end_row();
                    ui.label("Ctrl+I"); ui.label("Toggle Integral Projection"); ui.end_row();
                    if self.eiger_tools_enabled {
                        ui.label("Ctrl+Z"); ui.label("Undo mask brush stroke"); ui.end_row();
                        ui.label("Ctrl+Shift+Z"); ui.label("Redo mask brush stroke"); ui.end_row();
                    }
                    ui.label("F11"); ui.label("Toggle fullscreen"); ui.end_row();
                    ui.label("?"); ui.label("Show this help"); ui.end_row();
                    ui.label("Hold F + left-drag"); ui.label("Adjust contrast (Foreground)"); ui.end_row();
                });

                ui.add_space(10.0);
                ui.separator();
                ui.label(format!("Pumpkin v{}   •   Uptime {}", env!("APP_VERSION"), Self::format_uptime(self.start_time.elapsed())));
            });

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
        self.show_help = open;
    }

    fn set_commands_file_enabled(&mut self, enabled: bool) {
        if enabled {
            self.commands_file_enabled = true;
            self.restart_commands_file_watcher();
        } else {
            self.commands_file_enabled = false;
            self.stop_commands_file_watcher();
        }
    }

    fn restart_commands_file_watcher(&mut self) {
        self.stop_commands_file_watcher();
        if !self.commands_file_enabled {
            return;
        }
        let path_text = self.commands_file_path.trim();
        if path_text.is_empty() {
            eprintln!("Commands file: no path configured");
            self.commands_file_enabled = false;
            return;
        }
        let poll_interval = Duration::from_millis(self.commands_file_poll_interval_ms.max(50));
        let cfg = crate::remote::CommandsFileConfig {
            path: std::path::PathBuf::from(path_text),
            poll_interval,
        };
        let (watcher, rx) = crate::remote::start_commands_file_watcher(cfg, self.egui_ctx.clone());
        self.commands_file_watcher = Some(watcher);
        self.commands_file_rx = Some(rx);
    }

    fn stop_commands_file_watcher(&mut self) {
        self.commands_file_rx = None;
        if let Some(watcher) = self.commands_file_watcher.take() {
            watcher.stop();
        }
    }

    /// Update displayed frame and auto-contrast without touching pending_fit.
    fn display_frame(&mut self, frame: Arc<Frame>) {
        if self.frame.as_ref().is_some_and(|old| (old.width, old.height) != (frame.width, frame.height)) {
            self.ruler.clear();
        }
        // Record the raw file saturation before any user override.
        self.file_saturation_value = Some(frame.saturation_value);
        let sat = self.effective_saturation();
        let frame = if frame.saturation_value != sat {
            let mut f = (*frame).clone();
            f.saturation_value = sat;
            Arc::new(f)
        } else {
            frame
        };
        if self.contrast.auto {
            let (vmin, vmax) = auto_contrast(&frame);
            self.contrast.vmin = vmin;
            self.contrast.vmax = vmax;
        }
        self.frame = Some(frame);
        self.frame_generation += 1;
    }

    fn on_new_frame(&mut self, frame: Arc<Frame>) {
        self.display_frame(frame);
        self.pending_fit = true;
    }

    /// Load `path` as the HDF5 master, unless it's already the one loaded. Returns
    /// `Err` (after logging) if loading fails.
    fn ensure_hdf5_master(&mut self, path: &std::path::Path) -> Result<(), String> {
        if matches!(&self.file_series, Some(FileSeries::Hdf5(master, _)) if master == path) {
            return Ok(());
        }
        self.load_hdf5_selection(path).map_err(|e| {
            let msg = format!("failed to load {}: {e:#}", path.display());
            eprintln!("Remote: {msg}");
            msg
        })
    }

    fn handle_remote_cmd(&mut self, cmd: crate::remote::RemoteCmd) -> Result<(), String> {
        match cmd {
            crate::remote::RemoteCmd::LoadFrame { file, frame: _ } if crate::cbf_loader::is_cbf_path(&file) => {
                // A CBF holds a single image, so the frame number is ignored. Always
                // re-read it: the same path may have been overwritten with a new image.
                self.load_cbf_file(&file).map_err(|e| {
                    let msg = format!("failed to load {}: {e:#}", file.display());
                    eprintln!("Remote: {msg}");
                    msg
                })?;
                // Hold the live monitor display, as for a remote HDF5 frame below.
                self.on_demand_active = true;
                Ok(())
            }
            crate::remote::RemoteCmd::LoadFrame { file, frame } => {
                self.ensure_hdf5_master(&file)?;
                // Remote frame numbers are 1-based; internal indices are 0-based.
                let frame = frame.saturating_sub(1);
                let grouping = self.hdf5_grouping.max(1);
                let snapped = (frame / grouping) * grouping;
                let snapped = if let Some(ref s) = self.file_series {
                    snapped.min(s.len().saturating_sub(1))
                } else {
                    snapped
                };
                self.frame_index = snapped;
                self.request_frame(snapped);
                // Hold the live monitor display in place while showing a remote HDF5 frame.
                // on_monitor_batch clears this when a new detector series is detected.
                self.on_demand_active = true;
                Ok(())
            }
            crate::remote::RemoteCmd::PlayMovie { file: _, fps: 0 } => {
                self.stop_movie_and_resume_monitoring();
                Ok(())
            }
            crate::remote::RemoteCmd::PlayMovie { file, .. } if crate::cbf_loader::is_cbf_path(&file) => {
                Err(format!("movie playback needs an HDF5 series, not a single CBF image: {}", file.display()))
            }
            crate::remote::RemoteCmd::PlayMovie { file, fps } => {
                self.ensure_hdf5_master(&file)?;
                self.movie_fps = fps as f32;
                self.on_demand_active = true;
                self.start_movie_playback_remote();
                if !self.movie_playing {
                    return Err("could not start movie playback (no frames in series?)".to_string());
                }
                Ok(())
            }
        }
    }

    fn on_monitor_batch(&mut self, batch: MonitorBatch) {
        let new_series = Some(batch.series_id) != self.monitor_series_id;
        self.monitor_series_id = Some(batch.series_id);
        self.monitor_image_ids = batch.image_ids;
        self.monitor_series_meta = batch.metadata;
        self.monitor_frames = batch.frames;

        if new_series {
            if let (Some(db), Some(pattern)) = (self.data_browser.as_mut(), self.monitor_series_meta.name_pattern.as_deref()) {
                db.record_monitored(pattern, batch.series_id);
            }
            // New series: always go live, discard any on-demand or remote HDF5 selection.
            self.on_demand_active = false;
            self.set_series(None, 0);
            self.monitor_selected_id = self.monitor_image_ids.last().copied();
            self.monitor_frame_index = self.monitor_frames.len().saturating_sub(1);
            if !self.lock_zoom {
                self.pending_fit = true;
            }
        } else {
            // Keep current index, clamped to valid range.
            self.monitor_frame_index = self.monitor_frame_index.min(self.monitor_frames.len().saturating_sub(1));
            // Don't reset the user's pulldown selection while they're viewing a specific frame.
            if !self.on_demand_active && !self.interaction_paused() {
                self.monitor_selected_id = self.monitor_image_ids.last().copied();
            }
        }

        if self.on_demand_active {
            // User is viewing a specific on-demand frame — don't touch the display or
            // submit prefetch tasks that would later overwrite it via the texture cache.
            return;
        }

        // Invalidate stale textures — frames at the same index change on every poll,
        // so cached textures are never reusable across batches.
        self.monitor_prefetcher.invalidate();

        if self.interaction_paused() {
            // User is actively panning/zooming — keep showing the current frame until
            // the interaction has been idle for monitor_pause_ms.
            return;
        }

        // Kick off background tone-mapping for all frames in the batch.
        self.monitor_prefetcher.submit_batch(
            &self.monitor_frames,
            false, // cache already cleared by invalidate() above
            self.tone_params(),
        );

        if let Some(frame) = self.monitor_frames.get(self.monitor_frame_index) {
            self.display_frame(frame.clone());
        }
    }

    fn connect(&mut self) {
        self.on_demand_active = false;
        self.last_interaction_time = None;
        self.set_series(None, 0);
        let cfg = MonitorConfig {
            dcu_url: self.dcu_url.clone(),
            api_version: "1.8.0".to_string(),
        };
        let (period_tx, period_rx) = tokio::sync::watch::channel(self.poll_period_ms);
        let (status_tx, status_rx) = watch::channel(MonitorStatus::Waiting);
        self.monitor_status_rx = Some(status_rx);
        self.frame_rx = Some(start_monitor_task(cfg, period_rx, status_tx));
        self.monitor_ctl_tx = Some(period_tx);
        self.connected = true;
    }

    fn disconnect(&mut self) {
        self.frame_rx = None;
        self.monitor_status_rx = None;
        self.monitor_ctl_tx = None;
        self.connected = false;
        self.monitor_hold = false;
        self.history_request = None;
        self.frame_error = None;
        self.monitor_image_ids.clear();
        self.monitor_selected_id = None;
        self.monitor_frames.clear();
        self.monitor_series_id = None;
        self.monitor_frame_index = 0;
        self.on_demand_active = false;
        self.monitor_prefetcher.invalidate();
        self.dozor_data = None;
    }

    fn poll_new_frame(&mut self) -> bool {
        let Some(ref mut rx) = self.frame_rx else {
            return false;
        };
        if !rx.has_changed().unwrap_or(false) {
            return false;
        }
        let maybe_batch = rx.borrow_and_update().clone();
        if let Some(batch) = maybe_batch {
            self.on_monitor_batch(batch);
            return true;
        }
        false
    }

    /// Image-pixel region currently visible in the viewport, clipped to the frame.
    /// `Ok(None)` means "use the whole image" (option off); `Err` means nothing is visible.
    fn output_crop(&self, frame: &Frame) -> Result<Option<crate::png_export::CropRect>, &'static str> {
        if !self.visible_only {
            return Ok(None);
        }
        let vp = self.last_viewport_rect;
        if !vp.is_positive() {
            return Err("viewport size unknown");
        }
        let min = self.view.screen_to_image(vp.min, vp.min);
        let max = self.view.screen_to_image(vp.max, vp.min);
        let x0 = min.x.floor().max(0.0) as u32;
        let y0 = min.y.floor().max(0.0) as u32;
        let x1 = (max.x.ceil().max(0.0) as u32).min(frame.width);
        let y1 = (max.y.ceil().max(0.0) as u32).min(frame.height);
        if x1 <= x0 || y1 <= y0 {
            return Err("no part of the image is visible");
        }
        Ok(Some(crate::png_export::CropRect { x0, y0, x1, y1 }))
    }

    fn save_png(&self) {
        let Some(ref frame) = self.frame else { return };
        let crop = match self.output_crop(frame) {
            Ok(c) => c,
            Err(why) => {
                eprintln!("PNG export skipped: {why}");
                return;
            }
        };
        let save_dir = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        match crate::png_export::export_png(
            frame,
            self.tone_params(),
            &self.overlays,
            &save_dir,
            crop,
            self.save_scale,
        ) {
            Ok(path) => eprintln!("Saved PNG: {}", path.display()),
            Err(e)   => eprintln!("PNG export failed: {e:#}"),
        }
    }

    fn copy_image(&self, ctx: &egui::Context) {
        let Some(ref frame) = self.frame else { return };
        let crop = match self.output_crop(frame) {
            Ok(c) => c,
            Err(why) => {
                eprintln!("Copy skipped: {why}");
                return;
            }
        };
        ctx.copy_image(crate::png_export::render_color_image(
            frame,
            self.tone_params(),
            &self.overlays,
            crop,
            self.copy_scale,
        ));
        eprintln!("Copied image to clipboard");
    }

    fn select_monitor_image(&mut self, id: u64) {
        self.monitor_selected_id = Some(id);
        self.on_demand_active = true;
        self.fetch_monitor_frame_on_demand(id);
    }

    fn handle_page_keys(&mut self, ctx: &Context) {
        if self.mask_return_view.is_some() || self.show_goto_frame || self.dialog.is_some()
            || self.show_help || matches!(self.file_dialog.state(), egui_file_dialog::DialogState::Open)
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|m| m.focused()).is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
        {
            return;
        }
        let monitoring = self.file_series.is_none() && self.connected;
        let total = if monitoring {
            self.monitor_image_ids.len()
        } else {
            self.file_series.as_ref().map_or(0, FileSeries::len)
        };
        if total < 2 { return; }
        let direction = ctx.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::PageDown) { Some(true) }
            else if i.consume_key(Modifiers::NONE, Key::PageUp) { Some(false) }
            else { None }
        });
        let Some(forward) = direction else { return };
        let (current, group) = if monitoring {
            (self.monitor_image_ids.iter().position(|&id| Some(id) == self.monitor_selected_id).unwrap_or(total - 1), 1)
        } else {
            (self.frame_index, self.hdf5_grouping)
        };
        let target = layout::page_target(current, total, group, self.jump_frames, forward);
        if target == current { return; }
        if monitoring {
            self.select_monitor_image(self.monitor_image_ids[target]);
        } else {
            self.frame_index = target;
            self.movie_last_advance = std::time::Instant::now();
            self.request_frame(target);
        }
    }

    fn fetch_monitor_frame_on_demand(&mut self, image_id: u64) {
        let Some(series_id) = self.monitor_series_id else {
            eprintln!("On-demand: no active series, ignoring request for image {image_id}");
            return;
        };
        let url = format!("{}/monitor/api/1.8.0/images/{}/{}", self.dcu_url, series_id, image_id);
        eprintln!("On-demand: spawning fetch for {series_id}/{image_id} via {url}");
        let meta = self.monitor_series_meta.clone();
        let (mut tx, rx) = tokio::sync::oneshot::channel();
        self.history_request = Some(rx);
        self.frame_error = None;
        tokio::spawn(async move {
            let client = reqwest::Client::new();
            tokio::select! {
                _ = tx.closed() => {}
                result = crate::monitor::fetch_tiff(&client, &url) => {
                    let _ = tx.send(result.map(|mut frame| {
                        frame.metadata = meta;
                        frame.metadata.image_number = Some(image_id as i64);
                        frame
                    }));
                }
            }
        });
    }

    fn poll_history(&mut self) {
        use tokio::sync::oneshot::error::TryRecvError;
        let Some(rx) = self.history_request.as_mut() else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Closed) => self.frame_error = Some("History request cancelled".into()),
            Ok(Err(e)) => self.frame_error = Some(e.to_string()),
            Ok(Ok(frame)) => {
                self.monitor_prefetcher.invalidate();
                self.display_frame(Arc::new(frame));
            }
        }
        self.history_request = None;
    }

    fn tools_open(&self) -> bool {
        self.mask_return_view.is_some() && self.eiger_tools_enabled && self.tools_lock.is_unlocked()
    }

    fn show_viewport(&mut self, ctx: &Context, ui: &mut Ui, status: Option<&egui::Painter>) {
        let available = ui.available_rect_before_wrap();

        // Intensity profiles take a strip under and to the right of the image.
        let s = crate::projections::PLOT_SIZE;
        let profiles = self.overlays.show_projections
            && self.frame.is_some()
            && available.width() > 3.0 * s
            && available.height() > 3.0 * s;
        let (available, profile_rects) = if profiles {
            let image = egui::Rect::from_min_max(available.min, available.max - egui::vec2(s, s));
            let bottom = egui::Rect::from_min_max(egui::pos2(image.min.x, image.max.y), egui::pos2(image.max.x, available.max.y));
            let right = egui::Rect::from_min_max(egui::pos2(image.max.x, image.min.y), egui::pos2(available.max.x, image.max.y));
            (image, Some((bottom, right)))
        } else {
            (available, None)
        };

        self.last_viewport_rect = available;
        // The central panel is added last. Keep the plot's resize grip out
        // of the image pan target so either side of the divider is draggable.
        let mut pan_rect = available;
        if self.show_panel && self.mask_return_view.is_none() && self.dozor_data.is_some()
            && !self.dozor_collapsed && !profiles {
            pan_rect.max.y -= ui.style().interaction.resize_grab_radius_side;
        }
        let response = ui.allocate_rect(pan_rect, egui::Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Detector image viewport"));
        if let Some((bottom, right)) = profile_rects {
            let corner = egui::Rect::from_min_max(right.left_bottom(), bottom.right_bottom() + egui::vec2(s, 0.0));
            for (rect, label) in [(bottom, "Column intensity profile"), (right, "Row intensity profile"), (corner, "Profile scale")] {
                ui.allocate_rect(rect, egui::Sense::hover())
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, label));
            }
        }

        // While the Eiger Tools section is open the pixel mask is drawn over the image, or on
        // its own (`mask_only`) when there is no image of the same size.
        let mask_open = self.tools_open();
        if !mask_open {
            self.mask_editor.reset_to_pan();
        }
        let displayed = if mask_open {
            self.mask_editor.display_frame(self.frame.clone())
        } else {
            self.frame.clone().map(|f| (f, false))
        };
        let Some((ref frame, mask_only)) = displayed else {
            if !self.splash_loaded {
                self.splash_loaded = true;
                if let Some(ref dir) = self.splash_folder.clone() {
                    if let Some(path) = Self::pick_random_png(dir) {
                        match std::fs::read(&path) {
                            Ok(bytes) => match Self::decode_splash_png(&bytes) {
                                Ok(image) => {
                                    self.splash_texture = Some(ctx.load_texture(
                                        "splash",
                                        image,
                                        egui::TextureOptions::LINEAR,
                                    ));
                                }
                                Err(e) => eprintln!("splash: cannot decode {}: {e:#}", path.display()),
                            },
                            Err(e) => eprintln!("splash: cannot read {}: {e}", path.display()),
                        }
                    } else {
                        eprintln!("splash: no PNG files found in {}", dir.display());
                    }
                }
            }
            if let Some(ref texture) = self.splash_texture {
                let tex_size = texture.resolution_vec2();
                let scale = (available.width() / tex_size.x)
                    .min(available.height() / tex_size.y)
                    .min(1.0);
                let draw_size = tex_size * scale;
                let draw_rect = egui::Rect::from_center_size(available.center(), draw_size);
                ui.painter().image(
                    texture.id(),
                    draw_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            return;
        };

        // Center at 1:1 the first time a frame arrives.
        // Never move the view under the brush in the middle of a stroke.
        if self.pending_fit && !self.mask_editor.is_stroking() {
            self.view.zoom_to_one_centered(frame.width as f32, frame.height as f32, available);
            self.pending_fit = false;
        }

        if mask_open && self.mask_editor.take_fit_request() && mask_only {
            self.view.fit_to(frame.width as f32, frame.height as f32, available);
            self.pending_fit = false;
        }

        // F + left drag adjusts foreground independently of the selected right-drag tool.
        // Dragging right brightens the image (lower vmax), left darkens it.
        let right_drag = if self.mask_return_view.is_some() { RightDrag::Off } else { self.right_drag };
        let contrast_drag = (ctx.input(|i| i.key_down(egui::Key::F))
            && response.dragged_by(egui::PointerButton::Primary))
            || (right_drag == RightDrag::Foreground && response.dragged_by(egui::PointerButton::Secondary));
        if contrast_drag {
            const CONTRAST_DRAG_SPEED: f32 = 0.005; // log-units of vmax per pixel
            let dx = response.drag_delta().x;
            if dx != 0.0 {
                let max = self.effective_saturation() as f32;
                let min = (self.contrast.vmin + 1.0).min(max);
                // The inspector rounds to tenths on every repaint. Accumulate small
                // pointer movements independently so slow drags still move the slider.
                let value = self.foreground_drag_value.unwrap_or(self.contrast.vmax);
                let next = (value * (-dx * CONTRAST_DRAG_SPEED).exp()).clamp(min, max);
                self.foreground_drag_value = Some(next);
                self.contrast.auto = false;
                self.contrast.vmax = (min + ((next - min) * 10.).round() / 10.).min(max);
            }
        } else {
            self.foreground_drag_value = None;
        }

        let brush_active = mask_open && self.mask_editor.brush_active();
        if brush_active && !contrast_drag {
            self.mask_editor.handle_input(&response, &self.view, available.min);
            if self.connected && self.mask_editor.is_stroking() {
                self.last_interaction_time = Some(std::time::Instant::now());
            }
            // The brush takes over the left button, so pan with the middle one.
            if response.dragged_by(egui::PointerButton::Middle) {
                self.view.offset -= response.drag_delta() / self.view.zoom;
                self.view.clamp_offset(frame.width as f32, frame.height as f32, available);
            }
        } else {
            self.mask_editor.end_stroke();
        }

        // Handle pan + zoom input.
        let view_changed = viewport::handle_input(&mut self.view, &response, Some(frame), self.zoom_speed, !contrast_drag && !brush_active);
        if view_changed {
            if self.connected {
                self.last_interaction_time = Some(std::time::Instant::now());
            }
            if self.auto_region {
                if let Some(ref frame) = self.frame.clone() {
                    let (vmin, vmax) = auto_contrast_region(frame, &self.view, available);
                    self.contrast.vmin = vmin;
                    self.contrast.vmax = vmax;
                }
            }
        }

        if let Some(painter) = status {
            self.paint_status(painter, frame, response.hover_pos());
        }

        let measuring = right_drag == RightDrag::Ruler;
        if measuring {
            self.ruler.interact(&response, &self.view, frame);
        } else if right_drag == RightDrag::LineProfile {
            if response.drag_started_by(egui::PointerButton::Secondary) {
                if let Some(pos) = ctx.input(|i| i.pointer.press_origin()) {
                    let img = self.view.screen_to_image(pos, available.min);
                    self.line_profile_start = Some(img);
                    self.line_profile_end = Some(img);
                    self.line_profile_data.clear();
                }
            }
            if response.dragged_by(egui::PointerButton::Secondary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    let img = self.view.screen_to_image(pos, available.min);
                    self.line_profile_end = Some(img);
                    if let Some(start) = self.line_profile_start {
                        let profile = line_profile::sample(frame, start, img, self.line_profile_width);
                        self.line_profile_data = profile;
                    }
                }
            }
        }

        let mask_texture = if mask_open { self.mask_editor.texture(ctx) } else { None };

        let prefetched_id = if mask_only {
            mask_texture
        } else if !self.monitor_hold && !self.on_demand_active {
            self.monitor_prefetcher
                .get(self.monitor_frame_index)
                .map(|h| h.id())
        } else {
            None
        };

        let params = self.tone_params();
        let scale = self.view.zoom * ctx.pixels_per_point();
        let reduced = if mask_only || self.cleaner.as_ref().is_some_and(|c| c.needs_original_texture()) {
            None
        } else {
            self.pyramid.texture(ctx, frame, self.frame_generation, params, self.contrast.downsampling, scale)
        };
        // Avoid uploading the full image while zoomed out unless the loupe needs it.
        let z_held = ctx.input(|i| i.key_down(egui::Key::Z) && !i.modifiers.command);
        let mut original = prefetched_id;
        if original.is_none() && (reduced.is_none() || z_held) {
            original = self.image_texture.update(ctx, frame, self.frame_generation, params).map(|t| t.id());
        }
        let Some(texture_id) = reduced.or(original) else { return };

        // Compute where the image should be rendered on screen.
        let image_screen_rect = egui::Rect::from_min_size(
            available.min - egui::Vec2::new(self.view.offset.x * self.view.zoom, self.view.offset.y * self.view.zoom),
            egui::Vec2::new(frame.width as f32 * self.view.zoom, frame.height as f32 * self.view.zoom),
        );

        // Clip the drawn image to the viewport area.
        let painter = ui.painter().with_clip_rect(available);
        if mask_only {
            painter.rect_filled(image_screen_rect, 0.0, egui::Color32::BLACK);
        }
        painter.image(
            texture_id,
            image_screen_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );

        if let (Some(id), false) = (mask_texture, mask_only) {
            painter.image(
                id,
                image_screen_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }

        // Draw overlays.
        viewport::draw_overlays(&painter, &self.view, available, frame, &self.overlays);

        if let Some((bottom, right)) = profile_rects {
            let region = crate::projections::visible_region(&self.view, available, frame.width, frame.height);
            let key = ProjectionsKey {
                frame: Arc::as_ptr(frame) as usize,
                generation: self.frame_generation,
                region,
                saturation: self.effective_saturation(),
                mean: self.overlays.projections_mean,
            };
            if self.projections_cache.as_ref().is_none_or(|(k, _)| *k != key) {
                let (x0, x1, y0, y1) = region;
                let p = crate::projections::compute(frame, x0, x1, y0, y1, key.saturation, key.mean);
                self.projections_cache = Some((key, p));
            }
            let hover = response.hover_pos().and_then(|pos| {
                let img = self.view.screen_to_image(pos, available.min);
                (img.x >= 0.0 && img.y >= 0.0 && img.x < frame.width as f32 && img.y < frame.height as f32)
                    .then(|| (img.x as usize, img.y as usize))
            });
            if let Some((_, p)) = &self.projections_cache {
                crate::projections::draw(
                    ui.painter(),
                    p,
                    &self.view,
                    available.min,
                    bottom,
                    right,
                    self.overlays.projections_log,
                    self.overlays.projections_mean,
                    hover,
                );
            }
        }
        if let Some(cleaner) = &self.cleaner && cleaner.uses_spots() {
            if cleaner.paint_spots(ui, texture_id, image_screen_rect, self) {
                return;
            }
            self.cleaner = None;
        }

        self.draw_series_name_overlay(ui, available, frame);

        if brush_active {
            if let Some(hover) = response.hover_pos() {
                self.mask_editor.draw_cursor(&painter, &self.view, available.min, hover);
            }
        }

        // Fullscreen hint in the top-right corner.
        if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            painter.text(
                egui::pos2(available.right() - 8.0, available.top() + 8.0),
                egui::Align2::RIGHT_TOP,
                "Press F11 to exit fullscreen",
                egui::FontId::proportional(12.0),
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 160),
            );
        }

        // Hover tooltip balloon: pixel coords, value, and resolution near the cursor.
        // tooltip_rect is saved so the loupe can avoid overlapping it.
        let mut tooltip_rect: Option<egui::Rect> = None;
        if self.show_tooltip && let Some(hover) = response.hover_pos() {
            let img_pos = self.view.screen_to_image(hover, available.min);
            let ix = img_pos.x.floor() as i64;
            let iy = img_pos.y.floor() as i64;
            if ix >= 0 && iy >= 0 && ix < frame.width as i64 && iy < frame.height as i64 {
                let pixel_index = (iy as u32 * frame.width + ix as u32) as usize;
                if !frame.is_masked_index(pixel_index) {
                    let value = frame.pixels[pixel_index];
                    let resolution = viewport::pixel_to_resolution(ix as f64, iy as f64, frame);

                    let line1 = format!("x={ix}  y={iy}  I={value}");
                    let line2 = resolution.map(|d| format!("d = {d:.2} Å"));

                    let font = egui::FontId::monospace(12.0);
                    let color = egui::Color32::WHITE;
                    let padding = egui::vec2(6.0, 4.0);
                    let line_gap = 2.0;

                    let g1 = painter.layout_no_wrap(line1, font.clone(), color);
                    let g2 = line2.as_deref().map(|s| painter.layout_no_wrap(s.to_string(), font.clone(), color));

                    let text_w = g2.as_ref().map_or(g1.size().x, |g| g1.size().x.max(g.size().x));
                    let text_h = g1.size().y + g2.as_ref().map_or(0.0, |g| line_gap + g.size().y);
                    let box_size = egui::vec2(text_w + padding.x * 2.0, text_h + padding.y * 2.0);

                    // Position at cursor + offset, clamped so the box stays inside the viewport.
                    let offset = self.overlays.hover_tooltip_offset;
                    let origin = egui::pos2(
                        (hover.x + offset.x).min(available.right()  - box_size.x - 2.0),
                        (hover.y + offset.y).min(available.bottom() - box_size.y - 2.0),
                    );
                    let bg_rect = egui::Rect::from_min_size(origin, box_size);
                    tooltip_rect = Some(bg_rect);

                    painter.rect_filled(bg_rect, 3.0, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 180));
                    let text_origin = origin + padding;
                    let g1_h = g1.size().y;
                    painter.galley(text_origin, g1, color);
                    if let Some(g) = g2 {
                        painter.galley(text_origin + egui::vec2(0.0, g1_h + line_gap), g, color);
                    }
                }
            }
        }

        // Loupe (magnifying glass): hold Z to see a zoomed region around the cursor.
        if z_held && let Some(original_id) = original {
            if let Some(hover) = response.hover_pos() {
                let img_pos = self.view.screen_to_image(hover, available.min);
                let ix = img_pos.x;
                let iy = img_pos.y;
                if ix >= 0.0 && iy >= 0.0 && ix < frame.width as f32 && iy < frame.height as f32 {
                    let loupe_radius = self.overlays.loupe_radius as i64;
                    const LOUPE_PX: f32 = 200.0;

                    let fw = frame.width as f32;
                    let fh = frame.height as f32;
                    let ix_int = ix.floor() as i64;
                    let iy_int = iy.floor() as i64;

                    // UV snapped to integer pixel boundaries for clean cell alignment.
                    let src_x0 = (ix_int - loupe_radius).max(0);
                    let src_y0 = (iy_int - loupe_radius).max(0);
                    let src_x1 = (ix_int + loupe_radius).min(frame.width as i64);
                    let src_y1 = (iy_int + loupe_radius).min(frame.height as i64);
                    let uv = egui::Rect::from_min_max(
                        egui::pos2(src_x0 as f32 / fw, src_y0 as f32 / fh),
                        egui::pos2(src_x1 as f32 / fw, src_y1 as f32 / fh),
                    );

                    // Place the loupe in the first quadrant around the cursor that
                    // fits inside the viewport and does not overlap the tooltip.
                    let loupe_size = egui::vec2(LOUPE_PX, LOUPE_PX);
                    let m = 10.0_f32;
                    let offsets = [
                        egui::vec2(m, m),                           // lower-right
                        egui::vec2(m, -LOUPE_PX - m),              // upper-right
                        egui::vec2(-LOUPE_PX - m, m),              // lower-left
                        egui::vec2(-LOUPE_PX - m, -LOUPE_PX - m), // upper-left
                    ];
                    let loupe_rect = offsets.iter()
                        .map(|&off| {
                            let origin = egui::pos2(
                                (hover.x + off.x).clamp(available.left() + 4.0, available.right()  - LOUPE_PX - 4.0),
                                (hover.y + off.y).clamp(available.top()  + 4.0, available.bottom() - LOUPE_PX - 4.0),
                            );
                            egui::Rect::from_min_size(origin, loupe_size)
                        })
                        .find(|r| tooltip_rect.map_or(true, |tr| !r.intersects(tr)))
                        .unwrap_or_else(|| {
                            let origin = egui::pos2(
                                (hover.x + m).clamp(available.left() + 4.0, available.right()  - LOUPE_PX - 4.0),
                                (hover.y + m).clamp(available.top()  + 4.0, available.bottom() - LOUPE_PX - 4.0),
                            );
                            egui::Rect::from_min_size(origin, loupe_size)
                        });
                    let loupe_origin = loupe_rect.min;

                    painter.rect_filled(loupe_rect, 2.0, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 220));
                    painter.image(original_id, loupe_rect, uv, egui::Color32::WHITE);
                    if let (Some(id), false) = (mask_texture, mask_only) {
                        painter.image(id, loupe_rect, uv, egui::Color32::WHITE);
                    }
                    painter.rect_stroke(loupe_rect, 2.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE), egui::StrokeKind::Outside);

                    // Pixel value labels — one per source pixel, centered in its cell.
                    // Label colour is chosen for contrast against the rendered pixel colour.
                    let uv_w = uv.width();
                    let uv_h = uv.height();
                    let label_font = egui::FontId::monospace(7.0);
                    let params = ToneMapParams { saturation: frame.saturation_value, ..self.tone_params() };
                    for spy in src_y0..src_y1 {
                        for spx in src_x0..src_x1 {
                            let pixel_index = (spy as u32 * frame.width + spx as u32) as usize;
                            if frame.is_masked_index(pixel_index) {
                                continue;
                            }
                            let value = frame.pixels[pixel_index];
                            let screen_x = loupe_origin.x + ((spx as f32 + 0.5) / fw - uv.min.x) / uv_w * LOUPE_PX;
                            let screen_y = loupe_origin.y + ((spy as f32 + 0.5) / fh - uv.min.y) / uv_h * LOUPE_PX;
                            let [r, g, b] = crate::image_render::pixel_to_rgb(value, params);
                            let lum = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
                            let label_color = if lum > 140.0 { egui::Color32::BLACK } else { egui::Color32::WHITE };
                            painter.text(
                                egui::pos2(screen_x, screen_y),
                                egui::Align2::CENTER_CENTER,
                                value.to_string(),
                                label_font.clone(),
                                label_color,
                            );
                        }
                    }

                    // Crosshair marking the cursor pixel.
                    let ch_x = loupe_origin.x + ((ix_int as f32 + 0.5) / fw - uv.min.x) / uv_w * LOUPE_PX;
                    let ch_y = loupe_origin.y + ((iy_int as f32 + 0.5) / fh - uv.min.y) / uv_h * LOUPE_PX;
                    let cell = LOUPE_PX / (uv_w * fw);
                    let arm = cell * 0.4;
                    let ch_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 80, 80, 220));
                    let c = egui::pos2(ch_x, ch_y);
                    painter.line_segment([egui::pos2(c.x - arm, c.y), egui::pos2(c.x + arm, c.y)], ch_stroke);
                    painter.line_segment([egui::pos2(c.x, c.y - arm), egui::pos2(c.x, c.y + arm)], ch_stroke);
                }
            }
        }

        if measuring {
            self.ruler.paint(&painter, &self.view, frame);
            return;
        }

        if right_drag != RightDrag::LineProfile {
            return;
        }

        // Line profile overlay: draw the line and integration band on the viewport.
        if let (Some(start), Some(end)) = (self.line_profile_start, self.line_profile_end) {
            let ss = self.view.image_to_screen(start, available.min);
            let se = self.view.image_to_screen(end, available.min);
            let dx = se.x - ss.x;
            let dy = se.y - ss.y;
            let len = (dx * dx + dy * dy).sqrt();
            if len > 0.5 {
                let nx = -dy / len;
                let ny = dx / len;
                let half_w = self.line_profile_width as f32 * self.view.zoom * 0.5;
                let amber = egui::Color32::from_rgba_unmultiplied(255, 200, 0, 220);
                let amber_fill = egui::Color32::from_rgba_unmultiplied(255, 200, 0, 45);
                let amber_edge = egui::Color32::from_rgba_unmultiplied(255, 200, 0, 150);

                if self.line_profile_width > 1 {
                    let pts = vec![
                        egui::pos2(ss.x + nx * half_w, ss.y + ny * half_w),
                        egui::pos2(ss.x - nx * half_w, ss.y - ny * half_w),
                        egui::pos2(se.x - nx * half_w, se.y - ny * half_w),
                        egui::pos2(se.x + nx * half_w, se.y + ny * half_w),
                    ];
                    painter.add(egui::Shape::convex_polygon(pts, amber_fill, egui::Stroke::new(0.8_f32, amber_edge)));
                }

                painter.line_segment([ss, se], egui::Stroke::new(1.5_f32, amber));
                painter.circle_filled(ss, 3.5, amber);
                painter.circle_filled(se, 3.5, amber);

                // Distance label near the end point.
                let dist_px = ((end.x - start.x).powi(2) + (end.y - start.y).powi(2)).sqrt();
                let label = format!("{dist_px:.0} px");
                let lpos = egui::pos2(se.x + 6.0, se.y - 12.0);
                painter.text(lpos, egui::Align2::LEFT_BOTTOM, label,
                    egui::FontId::proportional(11.0), amber);
            }
        }

    }

    fn show_line_profile_window(&mut self, ctx: &Context) {
        if self.line_profile_data.is_empty() {
            return;
        }
        let data = self.line_profile_data.clone();
        let mut open = true;
        egui::Window::new("Line Profile")
            .resizable(true)
            .default_size([480.0, 180.0])
            .open(&mut open)
            .show(ctx, |ui| {
                let size = ui.available_size();
                let (resp, painter) = ui.allocate_painter(size, egui::Sense::hover());
                let peaks = match (self.frame.as_deref(), self.line_profile_start, self.line_profile_end) {
                    (Some(frame), Some(start), Some(end)) => {
                        line_profile::peaks_with_resolution(frame, start, end, &data)
                    }
                    _ => Vec::new(),
                };
                Self::draw_line_profile(&painter, resp.rect, &data, &peaks);
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
        if !open {
            self.line_profile_data.clear();
            self.line_profile_start = None;
            self.line_profile_end = None;
        }
    }

    fn draw_line_profile(painter: &egui::Painter, rect: egui::Rect, data: &[f32], peaks: &[LineProfilePeak]) {
        let n = data.len();
        if n < 2 { return; }

        painter.rect_filled(rect, 0.0, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 215));

        let pad = egui::vec2(36.0, 26.0);
        let plot = egui::Rect::from_min_max(
            rect.min + pad,
            rect.max - egui::vec2(8.0, 18.0),
        );
        if plot.width() < 8.0 || plot.height() < 8.0 { return; }

        let min_v = data.iter().cloned().fold(f32::INFINITY, f32::min);
        let max_v = data.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let range = (max_v - min_v).max(1.0);

        let x_of = |i: usize| plot.left() + (i as f32 / (n - 1) as f32) * plot.width();
        let y_of = |v: f32| plot.bottom() - ((v - min_v) / range) * plot.height();

        // Axes
        let axis_color = egui::Color32::from_rgba_unmultiplied(180, 180, 180, 200);
        let axis_stroke = egui::Stroke::new(1.0_f32, axis_color);
        painter.line_segment([plot.left_bottom(), plot.right_bottom()], axis_stroke);
        painter.line_segment([plot.left_bottom(), plot.left_top()], axis_stroke);

        // Y-axis labels
        let font = egui::FontId::monospace(9.0);
        let label_color = egui::Color32::from_rgba_unmultiplied(180, 180, 180, 220);
        for (val, label) in [(max_v, format!("{max_v:.0}")), (min_v, format!("{min_v:.0}"))] {
            painter.text(
                egui::pos2(plot.left() - 2.0, y_of(val)),
                egui::Align2::RIGHT_CENTER,
                label,
                font.clone(),
                label_color,
            );
        }

        // X-axis labels (start and end distance)
        painter.text(
            egui::pos2(plot.left(), plot.bottom() + 2.0),
            egui::Align2::LEFT_TOP,
            "0",
            font.clone(),
            label_color,
        );
        painter.text(
            egui::pos2(plot.right(), plot.bottom() + 2.0),
            egui::Align2::RIGHT_TOP,
            format!("{} px", n - 1),
            font.clone(),
            label_color,
        );

        // Profile line
        let pts: Vec<egui::Pos2> = (0..n).map(|i| egui::pos2(x_of(i), y_of(data[i]))).collect();
        painter.add(egui::Shape::line(pts, egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(100, 210, 255))));

        if peaks.is_empty() {
            return;
        }

        let peak_color = egui::Color32::from_rgb(255, 200, 50);
        let gap_color = egui::Color32::from_rgb(230, 230, 230);
        let marker_stroke = egui::Stroke::new(1.0_f32, peak_color);
        for peak in peaks {
            let x = x_of(peak.index);
            painter.line_segment([egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())], marker_stroke);
            painter.circle_filled(egui::pos2(x, y_of(data[peak.index])), 3.0, peak_color);
        }

        for pair in peaks.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            let (Some(da), Some(db)) = (a.d_spacing, b.d_spacing) else {
                continue;
            };
            let x0 = x_of(a.index);
            let x1 = x_of(b.index);
            if x1 - x0 < 28.0 {
                continue;
            }
            // Two adjacent spots along a diffraction row sit at reciprocal-space
            // positions 1/d spaced by 1/a, where `a` is the real-space periodicity
            // that produced them — so `a` is the reciprocal of the difference in
            // 1/d, not the difference of d itself (which isn't evenly spaced).
            let delta_inv_d = (1.0 / db - 1.0 / da).abs();
            if delta_inv_d <= 0.0 {
                continue;
            }
            let real_space = 1.0 / delta_inv_d;
            let y = plot.top() + 10.0;
            let stroke = egui::Stroke::new(1.0_f32, gap_color);
            painter.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
            painter.line_segment([egui::pos2(x0, y - 3.0), egui::pos2(x0, y + 3.0)], stroke);
            painter.line_segment([egui::pos2(x1, y - 3.0), egui::pos2(x1, y + 3.0)], stroke);
            painter.text(
                egui::pos2((x0 + x1) * 0.5, y - 3.0),
                egui::Align2::CENTER_BOTTOM,
                format!("a {:.3} Å", real_space),
                egui::FontId::monospace(9.0),
                gap_color,
            );
        }
    }

    fn draw_series_name_overlay(&self, ui: &Ui, viewport: egui::Rect, frame: &Frame) {
        let Some(name_pattern) = frame.metadata.name_pattern.as_deref() else {
            return;
        };
        let full_label = match frame.metadata.data_collection_date.as_deref() {
            Some(date) => format!("Last dataset on {}: {}", date, name_pattern),
            None => name_pattern.to_string(),
        };
        let max_text_width = (viewport.width() - 44.0).max(0.0);
        let max_chars = (max_text_width / 7.0).floor().max(8.0) as usize;
        let label = crate::text::elide_middle(&full_label, max_chars);

        let font_id = egui::FontId::proportional(13.0);
        let galley = ui.painter().layout_no_wrap(
            label,
            font_id,
            egui::Color32::WHITE,
        );
        let padding = egui::vec2(10.0, 5.0);
        let rect_size = egui::vec2(
            galley.size().x + padding.x * 2.0,
            galley.size().y + padding.y * 2.0,
        );
        let rect = egui::Rect::from_min_size(
            egui::pos2(viewport.center().x - rect_size.x * 0.5, viewport.top() + 8.0),
            rect_size,
        );
        let painter = ui.painter().with_clip_rect(viewport);
        painter.rect_filled(
            rect,
            4.0,
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 170),
        );
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x.min(rect.width() - padding.x * 2.0) * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(text_pos, galley, egui::Color32::WHITE);
    }
}

impl eframe::App for PumpkinApp {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        let quit_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
        let next_image_shortcut = KeyboardShortcut::new(Modifiers::NONE, Key::ArrowRight);
        let previous_image_shortcut = KeyboardShortcut::new(Modifiers::NONE, Key::ArrowLeft);
        let goto_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::G);
        let open_file_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
        let fit_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
        let zoom11_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
        let help_shortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Questionmark);
        let panel_shortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Tab);
        let fullscreen_shortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F11);
        let save_png_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
        let movie_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::P);
        let redo_shortcut = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        let undo_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
        let rings_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::R);
        let projections_shortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::I);

        // Movie mode never runs without a file series, nor against the live monitor
        // display — but a remote-started movie is allowed to keep playing while
        // connected, since on_demand_active means it's showing the on-demand HDF5
        // series rather than the live feed.
        if self.movie_playing && (self.file_series.is_none() || (self.connected && !self.on_demand_active)) {
            self.movie_playing = false;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&rings_shortcut)) {
            self.overlays.show_resolution_rings = !self.overlays.show_resolution_rings;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&projections_shortcut)) {
            self.overlays.show_projections = !self.overlays.show_projections;
        }
        let editing = self.mask_return_view.is_some();
        if editing || self.cleaner.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.cleaner = None;
        } else if ctx.input(|i| i.events.iter().any(|event| matches!(event,
            egui::Event::Key { key: Key::F4, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none()
        ))) {
            self.cleaner = if self.cleaner.is_some() { None } else { housekeeping::Cleaner::new(ctx, self) };
        }
        if !editing && ctx.input_mut(|i| i.consume_shortcut(&movie_shortcut)) {
            self.toggle_movie();
        }

        if ctx.input_mut(|i| i.consume_shortcut(&help_shortcut)) {
            self.show_help = !self.show_help;
        }

        if !editing && !ctx.egui_wants_keyboard_input() && ctx.input_mut(|i| i.consume_shortcut(&panel_shortcut)) {
            // egui queues Tab focus traversal before shortcuts are consumed.
            // Cancel it so the viewport does not capture the next Tab.
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            self.show_panel = !self.show_panel;
        }

        if ctx.input_mut(|i| i.consume_shortcut(&fullscreen_shortcut)) {
            let is_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if is_fullscreen {
                // Exiting fullscreen: ensure the panel is visible.
                self.show_panel = true;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!is_fullscreen));
        }

        if self.show_help {
            self.show_help_window(ctx);
        }

        self.mask_editor.poll();
        if self.tools_open() {
            self.mask_editor.show_confirm(ctx, &self.dcu_url);
        }
        if self.tools_open() && !ctx.egui_wants_keyboard_input() {
            if ctx.input_mut(|i| i.consume_shortcut(&redo_shortcut)) {
                self.mask_editor.redo();
            } else if ctx.input_mut(|i| i.consume_shortcut(&undo_shortcut)) {
                self.mask_editor.undo();
            }
        }

        self.show_dialog(ctx);
        if !editing && self.right_drag == RightDrag::LineProfile { self.show_line_profile_window(ctx); }

        if !editing && self.file_series.is_some() && ctx.input_mut(|i| i.consume_shortcut(&goto_shortcut)) {
            self.open_frame_dialog();
        }

        if !editing && ctx.input_mut(|i| i.consume_shortcut(&open_file_shortcut)) {
            self.open_file_dialog();
        }

        if ctx.input_mut(|i| i.consume_shortcut(&fit_shortcut)) {
            self.fit_image();
        }

        if ctx.input_mut(|i| i.consume_shortcut(&zoom11_shortcut)) {
            if (self.frame.is_some() || self.tools_open()) && self.last_viewport_rect.is_positive() {
                self.view.zoom_to_one(self.last_viewport_rect);
            }
        }

        if self.show_goto_frame {
            self.goto_frame(ctx);
        }

        if !editing && ctx.input_mut(|i| i.consume_shortcut(&save_png_shortcut)) {
            println!("saving PNG...");

            self.save_png();
        }

        // egui-winit turns Ctrl+C (with or without Shift) into Event::Copy and never
        // emits the key event, so a KeyboardShortcut for it can't match. Use the event
        // instead, unless a text field is focused and wants it for its own copy.
        if !editing && !ctx.egui_wants_keyboard_input() {
            let copy_requested = ctx.input_mut(|i| {
                let before = i.events.len();
                i.events.retain(|e| !matches!(e, egui::Event::Copy));
                i.events.len() != before
            });
            if copy_requested {
                self.copy_image(ctx);
            }
        }

        if ctx.input_mut(|i| i.consume_shortcut(&quit_shortcut)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        self.handle_page_keys(ctx);

        let mouse_over_viewport = ctx.input(|i| {
            i.pointer.hover_pos().map_or(false, |p| self.last_viewport_rect.contains(p))
        });

        if let Some(ref series) = self.file_series {
            let total = series.len();
            let grouping = self.hdf5_grouping.max(1);
            let old_index = self.frame_index;

            if !editing && mouse_over_viewport && !ctx.egui_wants_keyboard_input() {
                if ctx.input_mut(|i| i.consume_shortcut(&previous_image_shortcut)) && self.frame_index >= grouping {
                    self.frame_index -= grouping;
                }

                if ctx.input_mut(|i| i.consume_shortcut(&next_image_shortcut)) && self.frame_index + grouping < total {
                    self.frame_index += grouping;
                }
            }

            if self.movie_playing && self.awaiting.is_none() {
                let interval = std::time::Duration::from_secs_f32(1.0 / self.movie_fps.max(0.5));
                let elapsed = self.movie_last_advance.elapsed();
                if elapsed >= interval {
                    if self.frame_index + grouping < total {
                        self.frame_index += grouping;
                        self.movie_last_advance = std::time::Instant::now();
                    } else {
                        self.movie_playing = false; // reached the end
                    }
                }
            }

            if self.frame_index != old_index {
                self.request_frame(self.frame_index);
            }
        }

        self.poll_frame_loader();
        if self.movie_playing && self.awaiting.is_none() {
            let interval = std::time::Duration::from_secs_f32(1.0 / self.movie_fps.max(0.5));
            ctx.request_repaint_after(interval.saturating_sub(self.movie_last_advance.elapsed()));
        }

        // Poll monitor prefetcher and upload any completed textures.
        if self.monitor_prefetcher.poll(ctx) {
            ctx.request_repaint();
        }

        // Detect pause-expiry transition before anything else touches display state.
        let currently_paused = self.interaction_paused();
        let just_resumed = self.was_paused && !currently_paused;
        self.was_paused = currently_paused;

        // Invalidate monitor prefetcher cache when contrast settings change.
        let cur_contrast = self.tone_params();
        // While the settings are changing (slider drag) only invalidate: the frame on
        // screen is re-rendered synchronously, and the rest of the batch is
        // re-queued once the settings have been stable for a repaint.
        if !self.monitor_frames.is_empty() && !self.on_demand_active {
            if Some(cur_contrast) != self.monitor_contrast {
                self.monitor_prefetcher.invalidate();
                self.monitor_prefetch_pending = true;
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            } else if self.monitor_prefetch_pending {
                self.monitor_prefetch_pending = false;
                self.monitor_prefetcher.submit_batch_skipping(
                    &self.monitor_frames,
                    Some(self.monitor_frame_index),
                    false,
                    cur_contrast,
                );
            }
        }
        self.monitor_contrast = Some(cur_contrast);

        let poll_got_frame = !editing && !self.monitor_hold && self.poll_new_frame();
        if poll_got_frame {
            ctx.request_repaint();
        }

        // Pause just expired and the monitor hasn't delivered a new batch yet —
        // immediately display the last cached frame rather than waiting up to
        // poll_period_ms for the next poll.
        if !editing && !self.monitor_hold && just_resumed && !poll_got_frame && !self.on_demand_active && !self.monitor_frames.is_empty() {
            self.monitor_selected_id = self.monitor_image_ids.last().copied();
            self.monitor_prefetcher.invalidate();
            self.monitor_prefetcher.submit_batch(
                &self.monitor_frames,
                false,
                self.tone_params(),
            );
            if let Some(frame) = self.monitor_frames.get(self.monitor_frame_index) {
                self.display_frame(frame.clone());
                ctx.request_repaint();
            }
        }

        self.poll_history();

        // Receive remote commands (load HDF5 file + frame, or start/stop movie,
        // from an external client), acknowledging each one back over its socket.
        while let Ok(req) = self.remote_rx.try_recv() {
            let result = self.handle_remote_cmd(req.cmd);
            let _ = req.ack.send(result);
            ctx.request_repaint();
        }
        if let Some(rx) = &mut self.commands_file_rx {
            let mut commands = Vec::new();
            while let Ok(cmd) = rx.try_recv() {
                commands.push(cmd);
            }
            for cmd in commands {
                let _ = self.handle_remote_cmd(cmd);
                ctx.request_repaint();
            }
        }

        // Record activity on any key press, pointer click, or scroll wheel event.
        // Mouse movement alone is ignored — it doesn't indicate intent to keep
        // monitoring active.
        let has_activity = ctx.input(|i| {
            !i.events.is_empty() && i.events.iter().any(|e| matches!(
                e,
                egui::Event::Key { .. }
                | egui::Event::PointerButton { .. }
                | egui::Event::MouseWheel { .. }
                | egui::Event::Zoom(_)
            ))
        });
        if has_activity {
            self.last_activity_time = std::time::Instant::now();
        }

        // Adjust the background poll rate based on window visibility/focus, and
        // keep the UI ticking so new frames are displayed promptly.
        if self.connected {
            let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            let focused   = ctx.input(|i| i.viewport().focused.unwrap_or(true));
            let idle      = self.is_idle_paused();

            let desired_period = if minimized || idle || editing || self.monitor_hold {
                0 // paused — no fetches while hidden or idle
            } else if focused {
                self.poll_period_ms
            } else {
                self.unfocused_poll_period_ms
            };

            if let Some(ref tx) = self.monitor_ctl_tx {
                tx.send_if_modified(|period| {
                    std::mem::replace(period, desired_period) != desired_period
                });
            }

            // Only request repaints when the window can actually be seen.
            if !minimized {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }

        // While paused, schedule a repaint at the moment the pause expires so
        // the "⏸ paused" label disappears and live updates resume promptly.
        if let Some(t) = self.last_interaction_time {
            if self.monitor_pause_ms > 0 {
                let elapsed = t.elapsed().as_millis() as u64;
                if elapsed < self.monitor_pause_ms {
                    let remaining = self.monitor_pause_ms - elapsed;
                    ctx.request_repaint_after(std::time::Duration::from_millis(remaining));
                }
            }
        }

        self.file_dialog.update(ctx);
        if let Some(path) = self.file_dialog.take_picked() {
            eprintln!("Loading: {}", path.display());
            self.disconnect();
            if let Some(parent) = path.parent() {
                self.last_location = Some(parent.to_path_buf());
                self.save_last_location();
            }
            if let Err(e) = self.load_image_file(&path) {
                self.frame_error = Some(format!("Failed to open {}: {e:#}", path.display()));
            }
        }

        // Poll data browser background loads; request repaint while loading.
        if let Some(ref mut db) = self.data_browser {
            if db.poll() { ctx.request_repaint(); }
            if db.is_loading() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        let (browser_file, status) = self.show_layout(root);
        if let Some(path) = browser_file {
            self.disconnect();
            if let Some(parent) = path.parent() {
                self.last_location = Some(parent.to_path_buf());
                self.save_last_location();
            }
            match self.load_image_file(&path) {
                Ok(()) => {
                    if let Some(db) = &mut self.data_browser {
                        db.selected = Some(path);
                    }
                }
                Err(e) => self.frame_error = Some(format!("Failed to open {}: {e:#}", path.display())),
            }
            ctx.request_repaint();
        }

        CentralPanel::default().frame(egui::Frame::new().fill(theme::CANVAS)).show(root, |ui| {
            self.show_viewport(ctx, ui, status.as_ref());
            if let Some(cleaner) = &self.cleaner
                && !cleaner.paint_wipe(ui, self.last_viewport_rect)
            {
                self.cleaner = None;
            }
        });
    }
}

/// What the cached intensity profiles were computed from.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ProjectionsKey {
    frame: usize,
    generation: u64,
    region: (usize, usize, usize, usize),
    saturation: u16,
    mean: bool,
}
