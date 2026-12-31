use super::PumpkinApp;
use crate::{
    numeric,
    simulator::{self, Faults, Options, Server},
};
use egui::{Color32, Context, Ui};
use egui_file_dialog::FileDialog;
use tokio::sync::oneshot;

pub(super) struct Panel {
    pub open: bool,
    pub server: Option<Server>,
    pub(super) pending: Option<oneshot::Receiver<anyhow::Result<Server>>>,
    options: Options,
    picker: FileDialog,
    auto_connect: bool,
    error: Option<String>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            server: None,
            pending: None,
            options: Default::default(),
            auto_connect: true,
            error: None,
            picker: FileDialog::new()
                .id(egui::Id::unique("simulation_source"))
                .title("Replay a diffraction dataset")
                .add_file_filter_extensions("HDF5 or CBF", vec!["h5", "cbf"])
                .default_file_filter("HDF5 or CBF"),
        }
    }
}

impl PumpkinApp {
    pub(super) fn monitor_url(&self) -> &str {
        self.sim.server.as_ref().map_or(&self.dcu_url, |s| s.url.as_str())
    }

    pub(super) fn simulated(&self) -> bool {
        self.sim.server.is_some()
            || (self.connected
                && self.monitor_series_meta.name_pattern.as_deref().is_some_and(|s| s.starts_with("SIMULATED-")))
    }

    pub(super) fn can_edit_detector(&self) -> bool {
        self.eiger_tools_enabled && !self.simulated() && self.sim.pending.is_none()
    }

    pub(super) fn show_simulator(&mut self, ctx: &Context) {
        if let Some(rx) = self.sim.pending.as_mut() {
            match rx.try_recv() {
                Ok(result) => {
                    self.sim.pending = None;
                    match result {
                        Ok(server) => {
                            self.sim.server = Some(server);
                            if self.sim.auto_connect {
                                self.connect();
                            }
                        }
                        Err(e) => {
                            self.sim.error = Some(format!("{e:#}"));
                            self.sim.open = true;
                        }
                    }
                }
                Err(oneshot::error::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
                Err(_) => {
                    self.sim.pending = None;
                    self.sim.error = Some("Could not start simulator".into());
                }
            }
        }
        self.sim.picker.update(ctx);
        if let Some(path) = self.sim.picker.take_picked() {
            self.sim.options.file = Some(path);
            self.sim.options.first = None;
            self.sim.options.last = None;
            self.sim.error = None;
        }
        if !self.sim.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Virtual detector").open(&mut open).default_size([355., 520.]).vscroll(true).show(ctx, |ui| {
            if self.sim.server.is_some() {
                self.running_simulator(ui);
            } else if self.sim.pending.is_some() {
                ui.spinner();
                ui.label("Opening data source…");
                if ui.button("Cancel").clicked() {
                    self.sim.pending = None;
                }
            } else {
                self.sim.settings(ui);
                if let Some(error) = &self.sim.error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                let ready = !self.connected && self.mask_return_view.is_none();
                if !ready {
                    ui.small("Disconnect and leave the mask editor before starting.");
                }
                if ui.add_enabled(ready, egui::Button::new("Start simulator")).clicked() {
                    self.sim.error = None;
                    let options = self.sim.options.clone();
                    let (tx, rx) = oneshot::channel();
                    self.sim.pending = Some(rx);
                    let ctx = ctx.clone();
                    tokio::spawn(async move {
                        let _ = tx.send(simulator::start(options).await);
                        ctx.request_repaint();
                    });
                }
            }
        });
        self.sim.open = open;
    }

    fn running_simulator(&mut self, ui: &mut Ui) {
        let server = self.sim.server.as_ref().unwrap();
        ui.horizontal(|ui| {
            ui.colored_label(Color32::from_rgb(205, 160, 255), "SIMULATED");
            ui.monospace(&server.url);
            if ui.small_button("Copy URL").clicked() {
                ui.ctx().copy_text(server.url.clone());
            }
        });
        {
            let mut d = server.detector.lock().unwrap();
            let s = d.snapshot();
            let state = if s.finished {
                "Complete"
            } else if d.paused {
                "Paused"
            } else {
                "Acquiring"
            };
            ui.label(format!("{state} · Series {} · {} × {}", s.series, d.shape.0, d.shape.1));
            let current = if s.acquired == 0 { 0 } else { (s.acquired - 1) % d.count as u64 + 1 };
            let text = if current == 0 {
                "Waiting for first image".to_owned()
            } else {
                format!("Image {} · Source frame {}", s.acquired - 1, d.first + current as usize - 1)
            };
            ui.add(egui::ProgressBar::new(current as f32 / d.count as f32).text(text));
            ui.horizontal_wrapped(|ui| {
                let paused = d.paused;
                if ui
                    .add_enabled(
                        !s.finished,
                        egui::Button::new(if paused { "Resume acquisition" } else { "Pause acquisition" }),
                    )
                    .clicked()
                {
                    d.pause(!paused);
                }
                if ui
                    .add_enabled(!s.finished, egui::Button::new("Step"))
                    .on_hover_text("Pause and acquire one more image")
                    .clicked()
                {
                    d.advance(1);
                }
                if ui
                    .button("Next series")
                    .on_hover_text("Increment series ID and restart the selected range")
                    .clicked()
                {
                    d.next_series();
                }
            });
            let mut fps = d.options.fps;
            rate(ui, &mut fps, &mut d.options.buffer);
            if fps != d.options.fps {
                d.rate(fps);
            }
            faults(ui, &mut d.options.faults);
            if ui
                .button("Empty buffer")
                .on_hover_text("Remove history. Pause acquisition first to keep it empty.")
                .clicked()
            {
                d.clear();
            }
            if let Some(message) = &d.error {
                ui.colored_label(Color32::LIGHT_RED, message);
            }
            self.sim.options.fps = d.options.fps;
            self.sim.options.buffer = d.options.buffer;
            self.sim.options.faults = d.options.faults;
            self.sim.options.faults.offline = false;
            self.sim.options.faults.corrupt = false;
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button(if self.connected { "Disconnect viewer" } else { "Connect viewer" }).clicked() {
                if self.connected { self.disconnect() } else { self.connect() }
            }
            if ui.button("Stop simulator").clicked() {
                if self.connected {
                    self.disconnect();
                }
                self.sim.server = None;
            }
        });
        ui.small("Closing this window leaves acquisition running.");
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn rate(ui: &mut Ui, fps: &mut f64, buffer: &mut usize) {
    ui.horizontal_wrapped(|ui| {
        ui.label("FPS");
        ui.add(numeric::entry(fps, 0.01..=100000.)).on_hover_text("Acquisition rate, independent of monitor polling");
        ui.label("Buffer");
        ui.add(numeric::entry(buffer, 1..=100000)).on_hover_text("Number of recent acquisition slots to retain");
    });
}
fn faults(ui: &mut Ui, f: &mut Faults) {
    ui.collapsing("Advanced simulation", |ui| {
        egui::Grid::new("simulator_faults").show(ui, |ui| {
            ui.label("Latency (ms)");
            ui.add(numeric::entry(&mut f.latency_ms, 0..=60000));
            ui.end_row();
            ui.label("Extra jitter (ms)");
            ui.add(numeric::entry(&mut f.jitter_ms, 0..=60000));
            ui.end_row();
            ui.label("HTTP failures (%)");
            ui.add(numeric::entry(&mut f.failure_percent, 0..=100));
            ui.end_row();
            ui.label("Dropped images (%)");
            ui.add(numeric::entry(&mut f.drop_percent, 0..=100));
            ui.end_row();
        });
        ui.checkbox(&mut f.omit_metadata, "Omit detector metadata")
            .on_hover_text("Applies when the viewer fetches metadata for a new series");
        ui.checkbox(&mut f.offline, "Interrupt service")
            .on_hover_text("Close incoming requests without a response until unchecked");
        ui.checkbox(&mut f.corrupt, "Corrupt next TIFF")
            .on_hover_text("Return invalid bytes for the next buffered image request");
    });
}
impl Panel {
    pub(super) fn picker_open(&self) -> bool {
        matches!(self.picker.state(), egui_file_dialog::DialogState::Open)
    }

    fn settings(&mut self, ui: &mut Ui) {
        let o = &mut self.options;
        ui.strong("Source");
        ui.horizontal(|ui| {
            if ui.selectable_label(o.file.is_none(), "Synthetic").clicked() {
                o.file = None;
                o.first = None;
                o.last = None;
            }
            if ui.button("Browse HDF5 or CBF…").clicked() {
                self.picker.pick_file();
            }
        });
        if let Some(path) = &o.file {
            ui.label(path.to_string_lossy());
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label("Side (px)");
                ui.add(numeric::entry(&mut o.synthetic.size, 64..=4096));
                ui.label("Frames");
                ui.add(numeric::entry(&mut o.synthetic.frames, 1..=10_000_000));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Seed");
                ui.add(numeric::entry(&mut o.synthetic.seed, 0..=u64::MAX));
                ui.checkbox(&mut o.synthetic.ice_rings, "Ice rings");
            });
        }
        ui.horizontal_wrapped(|ui| {
            for (label, v) in [("First", &mut o.first), ("Last", &mut o.last)] {
                let mut enabled = v.is_some();
                if ui.checkbox(&mut enabled, label).changed() {
                    *v = enabled.then_some(0);
                }
                if let Some(x) = v {
                    ui.add(numeric::entry(x, 0..=usize::MAX));
                }
            }
        });
        ui.small("Zero-based positions. Defaults to the selected image through the last frame.");
        ui.separator();
        ui.strong("Acquisition");
        rate(ui, &mut o.fps, &mut o.buffer);
        ui.horizontal_wrapped(|ui| {
            ui.label("Series ID");
            ui.add(numeric::entry(&mut o.series, 1..=i64::MAX as u64));
            ui.label("Local port");
            ui.add(numeric::entry(&mut o.port, 0..=65535)).on_hover_text("Use 0 for an available port on 127.0.0.1");
        });
        ui.checkbox(&mut o.repeat, "Repeat collection");
        if o.repeat {
            let mut increment = !o.same_series;
            if ui.checkbox(&mut increment, "Increment series ID on repeat").changed() {
                o.same_series = !increment;
            }
        }
        ui.checkbox(&mut self.auto_connect, "Connect Pumpkin automatically");
        faults(ui, &mut o.faults);
    }
}
