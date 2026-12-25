use super::PumpkinApp;
use egui::{Button, Context, Ui};

#[derive(Clone, Copy)]
pub(super) enum Dialog {
    Export,
    Connection,
    Preferences,
    LineProfile,
}

impl PumpkinApp {
    pub(super) fn show_dialog(&mut self, ctx: &Context) {
        let Some(dialog) = self.dialog else { return };
        let title = match dialog {
            Dialog::Export => "Export settings",
            Dialog::Connection => "Detector connection",
            Dialog::Preferences => "Preferences",
            Dialog::LineProfile => "Line profile settings",
        };
        let mut open = true;
        egui::Window::new(title).open(&mut open).collapsible(false).default_width(340.0).vscroll(true).show(
            ctx,
            |ui| {
                self.dialog_content(ui, dialog);
            },
        );
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.dialog = None;
        }
    }

    fn dialog_content(&mut self, ui: &mut Ui, dialog: Dialog) {
        match dialog {
            Dialog::Export => {
                ui.horizontal(|ui| {
                    ui.label("Save scaling factor:");
                    ui.add(egui::Slider::new(&mut self.save_scale, 10..=100).step_by(10.0).suffix("%"))
                        .on_hover_text("Set the PNG dimensions as a percentage of the original size");
                });
                ui.horizontal(|ui| {
                    ui.label("Copy scaling factor:");
                    ui.add(egui::Slider::new(&mut self.copy_scale, 10..=100).step_by(10.0).suffix("%"))
                        .on_hover_text("Set the clipboard image dimensions as a percentage of the original size");
                });
                ui.checkbox(&mut self.visible_only, "Only visible pixels")
                    .on_hover_text("Save/copy just the part of the image shown in the viewport");
            }
            Dialog::Connection => {
                ui.horizontal(|ui| {
                    ui.label("DCU URL:");
                    ui.add_enabled(!self.connected, egui::TextEdit::singleline(&mut self.dcu_url))
                        .on_disabled_hover_text("Disconnect before changing the address")
                        .on_hover_text("Base URL of the detector control unit");
                });
                if self.connected {
                    if ui
                        .button("Disconnect")
                        .on_hover_text("Stop monitoring and disconnect from the detector")
                        .clicked()
                    {
                        self.disconnect();
                    }
                } else if ui
                    .add_enabled(!self.dcu_url.trim().is_empty(), Button::new("Connect"))
                    .on_disabled_hover_text("Enter the detector URL first")
                    .on_hover_text("Start monitoring the detector at this address")
                    .clicked()
                {
                    self.connect();
                    self.dialog = None;
                }
            }
            Dialog::Preferences => {
                ui.heading("Viewport");
                egui::Grid::new("viewport_grid").num_columns(2).show(ui, |ui| {
                    ui.label("Zoom speed");
                    ui.add(egui::Slider::new(&mut self.zoom_speed, 0.001..=0.1).step_by(0.001).fixed_decimals(3))
                        .on_hover_text("Higher values zoom faster with the mouse wheel");
                    ui.end_row();
                });
                ui.checkbox(&mut self.show_tooltip, "Show pixel tooltip")
                    .on_hover_text("Show pixel coordinates and intensity under the pointer");
                if let Some(db) = self.data_browser.as_mut() {
                    let mut max = db.recent_max();
                    ui.horizontal(|ui| {
                        ui.label("Recent scans kept:");
                        if ui
                            .add(egui::DragValue::new(&mut max).range(0..=200))
                            .on_hover_text(
                                "Older entries are dropped from the list and from disk (config: recent_monitored_max)",
                            )
                            .changed()
                        {
                            db.set_recent_max(max);
                        }
                    });
                }

                ui.separator();
                ui.heading("Commands file");
                let mut enabled = self.commands_file_enabled;
                if ui
                    .checkbox(&mut enabled, "Enabled")
                    .on_hover_text("Watch the commands file for new image requests")
                    .changed()
                {
                    self.set_commands_file_enabled(enabled);
                }
                egui::Grid::new("commands_file_grid").num_columns(2).show(ui, |ui| {
                    ui.label("Path");
                    let path_resp = ui
                        .text_edit_singleline(&mut self.commands_file_path)
                        .on_hover_text("Path to the file that receives JSON commands");
                    ui.end_row();
                    ui.label("Interval");
                    let interval_resp = ui
                        .add(
                            egui::DragValue::new(&mut self.commands_file_poll_interval_ms)
                                .speed(50.0)
                                .range(50..=60_000)
                                .suffix(" ms"),
                        )
                        .on_hover_text("Time between checks for new commands");
                    ui.end_row();
                    if (path_resp.lost_focus() || interval_resp.changed()) && self.commands_file_enabled {
                        self.restart_commands_file_watcher();
                    }
                });
            }
            Dialog::LineProfile => {
                ui.label("Right-drag on the image to measure a line.");
                egui::Grid::new("line_profile_grid").num_columns(2).show(ui, |ui| {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut self.line_profile_width).range(1u32..=200).suffix(" px"))
                        .on_hover_text("Width of the strip sampled along the measurement line");
                    ui.end_row();
                });
            }
        }
    }

    pub(super) fn menus(&mut self, ui: &mut Ui) {
        let image = self.frame.is_some();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if item(ui, "Open…", "Ctrl+O", true) {
                    self.open_file_dialog();
                }
                if item(ui, "Save PNG", "Ctrl+S", image) {
                    self.save_png();
                }
                if item(ui, "Copy image", "Ctrl+C", image) {
                    self.copy_image(ui.ctx());
                }
                if item(ui, "Export settings…", "", true) {
                    self.dialog = Some(Dialog::Export);
                }
                ui.separator();
                if item(ui, "Quit", "Ctrl+Q", true) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("View", |ui| {
                if self.data_browser.is_some() {
                    ui.checkbox(&mut self.show_browser, "Data browser")
                        .on_hover_text("Browse datasets, recent scans and bookmarks");
                }
                ui.checkbox(&mut self.show_inspector, "Inspector")
                    .on_hover_text("Show or hide contrast, overlays and metadata");
                if self.dozor_data.is_some() {
                    let mut visible = !self.dozor_collapsed;
                    if ui
                        .checkbox(&mut visible, "Dozor chart")
                        .on_hover_text("Show the diffraction quality score for each frame")
                        .changed()
                    {
                        self.dozor_collapsed = !visible;
                    }
                }
                ui.separator();
                if item(ui, "Fit image", "Ctrl+0", image) {
                    self.fit_image();
                }
                if item(ui, "Actual size", "Ctrl+1", image) {
                    self.view.zoom_to_one(self.last_viewport_rect);
                }
                if item(ui, "Hide controls", "Tab", true) {
                    self.show_panel = false;
                }
                if item(ui, "Fullscreen", "F11", true) {
                    let full = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                }
            });
            ui.menu_button("Image", |ui| {
                if item(ui, "Go to frame…", "Ctrl+G", self.file_series.is_some()) {
                    self.open_frame_dialog();
                }
                ui.separator();
                if item(ui, "Adjust full image", "", image) {
                    self.adjust_contrast(false);
                }
                if item(ui, "Adjust visible area", "", image) {
                    self.adjust_contrast(true);
                }
                ui.checkbox(&mut self.contrast.auto, "Auto on each new frame")
                    .on_hover_text("Recalculate contrast whenever a new frame loads");
                ui.menu_button("Overlays", |ui| self.overlay_settings(ui));
                ui.checkbox(&mut self.overlays.show_projections, "Intensity profiles")
                    .on_hover_text("Plot row and column intensities for the visible area (Ctrl+I)");
                ui.checkbox(&mut self.show_tooltip, "Pixel tooltip")
                    .on_hover_text("Show pixel coordinates and intensity under the pointer");
            });
            ui.menu_button("Detector", |ui| {
                if item(ui, "Connection…", "", true) {
                    self.dialog = Some(Dialog::Connection);
                }
                if self.connected {
                    if self.monitor_hold || self.on_demand_active || self.interaction_paused() {
                        if item(ui, "Go live", "", true) {
                            self.stop_movie_and_resume_monitoring();
                        }
                    } else if item(ui, "Pause", "", true) {
                        self.monitor_hold = true;
                    }
                    if item(ui, "Disconnect", "", true) {
                        self.disconnect();
                    }
                }
            });
            ui.menu_button("Tools", |ui| {
                if item(ui, "Line profile…", "", true) {
                    self.dialog = Some(Dialog::LineProfile);
                }
                if self.eiger_tools_enabled && item(ui, "Pixel mask editor…", "", true) {
                    self.enter_mask_editor();
                }
                if item(ui, "Preferences…", "", true) {
                    self.dialog = Some(Dialog::Preferences);
                }
            });
            ui.menu_button("Help", |ui| {
                if item(ui, "Shortcuts and version", "?", true) {
                    self.show_help = true;
                }
            });
        });
    }

    pub(super) fn fit_image(&mut self) {
        let displayed = if self.tools_open() {
            self.mask_editor.display_frame(self.frame.clone()).map(|(frame, _)| frame)
        } else {
            self.frame.clone()
        };
        if let Some(frame) = displayed
            && self.last_viewport_rect.is_positive()
        {
            self.view.fit_to(frame.width as f32, frame.height as f32, self.last_viewport_rect);
        }
    }

    pub(super) fn open_frame_dialog(&mut self) {
        self.show_help = false;
        self.show_goto_frame = true;
        self.goto_frame_needs_focus = true;
        self.goto_frame_input.clear();
    }
}

fn item(ui: &mut Ui, text: &str, shortcut: &str, enabled: bool) -> bool {
    let clicked = ui.add_enabled(enabled, Button::new(text).shortcut_text(shortcut)).clicked();
    if clicked {
        ui.close();
    }
    clicked
}
