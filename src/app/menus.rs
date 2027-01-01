use super::{PumpkinApp, RightDrag, theme::Sidebar, tour::Step};
use egui::{Button, Context, Ui};

#[derive(Clone, Copy)]
pub(super) enum Dialog {
    Connection,
    Preferences,
}

impl PumpkinApp {
    pub(super) fn show_dialog(&mut self, ctx: &Context) {
        let Some(dialog) = self.dialog else { return };
        let title = match dialog {
            Dialog::Connection => "Detector connection",
            Dialog::Preferences => "Preferences",
        };
        let mut open = true;
        let window = egui::Window::new(title).open(&mut open).collapsible(false);
        match dialog {
            Dialog::Connection => {
                window.default_width(340.).vscroll(true).show(ctx, |ui| self.connection_settings(ui));
            }
            Dialog::Preferences => {
                window.default_size([430., 450.]).show(ctx, |ui| self.preferences(ui));
            }
        }
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.dialog = None;
        }
    }

    fn connection_settings(&mut self, ui: &mut Ui) {
        if let Some(server) = &self.sim.server {
            ui.label(format!("Simulated detector · {}", server.url));
        } else {
            ui.horizontal(|ui| {
                ui.label("DCU URL:");
                ui.add_enabled(!self.connected, egui::TextEdit::singleline(&mut self.dcu_url))
                    .on_disabled_hover_text("Disconnect before changing the address")
                    .on_hover_text("Base URL of the detector control unit");
            });
        }
        if self.connected {
            if ui.button("Disconnect").on_hover_text("Stop monitoring and disconnect from the detector").clicked() {
                self.disconnect();
            }
        } else if ui
            .add_enabled(!self.monitor_url().trim().is_empty() && self.sim.pending.is_none(), Button::new("Connect"))
            .on_disabled_hover_text("Enter the detector URL first")
            .on_hover_text("Start monitoring the detector at this address")
            .clicked()
        {
            self.connect();
            self.dialog = None;
        }
    }

    pub(super) fn menus(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let compact = width < 1080.0;
        let crowded = width < 860.0 && (self.connected || self.simulated() || self.frame_error.is_some());
        egui::MenuBar::new().ui(ui, |ui| {
            if self.data_browser.is_some() {
                let rect = panel_toggle(ui, &mut self.show_browser, Sidebar::Browser, compact);
                self.spotlight(Step::Browser, ui, rect);
            }
            if crowded {
                let menu = if self.mask_editor.unsaved() { "Menu •" } else { "Menu" };
                let rect = ui.menu_button(menu, |ui| self.commands(ui)).response.rect;
                for step in [Step::File, Step::View, Step::Image, Step::Detector, Step::Tools] {
                    self.spotlight(step, ui, rect);
                }
            } else {
                self.commands(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let rect = panel_toggle(ui, &mut self.show_inspector, Sidebar::Inspector, compact);
                self.spotlight(Step::Inspector, ui, rect);
                ui.separator();
                self.monitor_status(ui);
            });
        });
    }

    pub(super) fn zoom_menu(&mut self, ui: &mut Ui) {
        let image = self.frame.is_some();
        if item(ui, "Fit image", "Ctrl+0", image) {
            self.fit_image();
        }
        if item(ui, "Actual size", "Ctrl+1", image) {
            self.view.zoom_to_one(self.last_viewport_rect);
        }
    }

    fn commands(&mut self, ui: &mut Ui) {
        let image = self.frame.is_some();
        let menu = ui.menu_button("File", |ui| {
            if item(ui, "Open…", "Ctrl+O", true) {
                self.open_file_dialog();
            }
            if item(ui, "Search datasets…", "/ or Ctrl+Shift+F", self.mask_return_view.is_none()) {
                self.catalogue.open_search();
            }
            if item(ui, "Save PNG", "Ctrl+S", image) {
                self.save_png();
            }
            if item(ui, "Copy image", "Ctrl+C", image) {
                self.copy_image(ui.ctx());
            }
            ui.separator();
            if item(ui, "Quit", "Ctrl+Q", true) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
        self.spotlight(Step::File, ui, menu.response.rect);
        let menu = ui.menu_button("View", |ui| {
            if self.data_browser.is_some() {
                ui.checkbox(&mut self.show_browser, Sidebar::Browser.name())
                    .on_hover_text("Browse datasets, recent scans and bookmarks");
            }
            ui.checkbox(&mut self.show_inspector, Sidebar::Inspector.name())
                .on_hover_text("Show or hide contrast, measurement tools and metadata");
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
            ui.checkbox(&mut self.overlays.show_beam_center, "Beam center")
                .on_hover_text("Mark the beam position. Change color and width in Tools > Preferences > Overlays.");
            ui.checkbox(&mut self.overlays.show_resolution_rings, "Resolution rings").on_hover_text(
                "Show resolution rings (Ctrl+R). Change their appearance in Tools > Preferences > Overlays.",
            );
            ui.separator();
            self.zoom_menu(ui);
            if item(ui, "Hide controls", "Tab", true) {
                self.show_panel = false;
            }
            if item(ui, "Fullscreen", "F11", true) {
                let full = ui.ctx().input(|i| i.viewport().fullscreen.unwrap_or(false));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
        });
        self.spotlight(Step::View, ui, menu.response.rect);
        let menu = ui.menu_button("Image", |ui| {
            if item(ui, "Go to frame or angle…", "Ctrl+G", self.file_series.is_some()) {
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
            ui.menu_button("Statistics and Tools", |ui| self.statistics_and_tools(ui));
            ui.checkbox(&mut self.show_tooltip, "Pixel tooltip")
                .on_hover_text("Show pixel coordinates and intensity under the pointer");
        });
        self.spotlight(Step::Image, ui, menu.response.rect);
        let menu = ui.menu_button("Detector", |ui| {
            if item(ui, "Simulator…", "", true) {
                self.sim.open = true;
            }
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
        self.spotlight(Step::Detector, ui, menu.response.rect);
        let tools = if self.mask_editor.unsaved() { "Tools •" } else { "Tools" };
        let menu = ui.menu_button(tools, |ui| {
            if self.can_edit_detector() && item(ui, "Pixel mask editor…", "", true) {
                self.enter_mask_editor();
            }
            ui.menu_button("Right-drag", |ui| {
                for mode in [RightDrag::Foreground, RightDrag::Ruler, RightDrag::LineProfile, RightDrag::Off] {
                    if ui.selectable_value(&mut self.right_drag, mode, mode.label()).clicked() {
                        self.shortcut_result = None;
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(
                "Choose the right-drag action. Hold F, R or L and left-drag for Foreground, Ruler or Line Profile.",
            );
            if item(ui, "Preferences…", "", true) {
                self.dialog = Some(Dialog::Preferences);
            }
        });
        self.spotlight(Step::Tools, ui, menu.response.rect);
        ui.menu_button("Help", |ui| {
            if item(ui, "App tour", "", true) {
                self.start_tour(ui.ctx());
            }
            if item(ui, "Usage and controls", "? / F10", true) {
                self.help_tab = Some(super::help::Tab::General);
            }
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
        self.help_tab = None;
        self.show_goto_frame = true;
        self.goto_angle = false;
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

fn panel_toggle(ui: &mut Ui, visible: &mut bool, side: Sidebar, compact: bool) -> egui::Rect {
    let name = side.name();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let label = ui.painter().layout_no_wrap(name.into(), font, ui.visuals().text_color());
    let width = if compact { 26.0 } else { 32.0 + label.size().x };
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ui.spacing().interact_size.y), egui::Sense::click());
    if response.clicked() {
        *visible = !*visible;
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *visible, name));
    let style = ui.style().interact_selectable(&response, *visible);
    let color = style.fg_stroke.color;
    ui.painter().rect_filled(rect, style.corner_radius, style.weak_bg_fill);
    side.paint_icon(ui, rect, color);
    if !compact {
        let pos = egui::pos2(
            rect.left() + if side == Sidebar::Browser { 26.0 } else { 6.0 },
            rect.center().y - label.size().y / 2.0,
        );
        ui.painter().galley_with_override_text_color(pos, label, color);
    }
    response.on_hover_text(format!("{} {name}", if *visible { "Hide" } else { "Show" }));
    rect
}
