use super::{FileSeries, MonitorStatus, PumpkinApp, navigation, theme, tour::Step};
use egui::{Button, Color32, Panel, ScrollArea, Ui};
use std::path::PathBuf;

impl PumpkinApp {
    pub(super) fn show_layout(&mut self, root: &mut Ui) -> (Option<PathBuf>, Option<egui::Painter>) {
        if !self.show_panel {
            return (None, None);
        }
        if self.mask_return_view.is_none() {
            Panel::top("menu_bar").show(root, |ui| self.menus(ui));
        }
        let demo = self.demonstrating();
        let status = Panel::bottom("status")
            .exact_size(24.0)
            .show(root, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !demo && self.frame.is_some() && self.mask_return_view.is_none() {
                        ui.menu_button(format!("{:.1}%", self.view.zoom * 100.0), |ui| self.zoom_menu(ui))
                            .response
                            .on_hover_text("Fit image or show actual size");
                    }
                    ui.painter_at(ui.available_rect_before_wrap())
                })
                .inner
            })
            .inner;
        self.spotlight(Step::Status, root, status.clip_rect());
        if demo {
            Panel::bottom("tour_space").exact_size(175.).show(root, |_| {});
            return (None, Some(status));
        }
        if self.mask_return_view.is_some() {
            self.mask_workspace(root);
            return (None, Some(status));
        }
        // Let the timeline span the window when the side panels would crowd its controls.
        let narrow = root.available_width() < 800.0;
        let guiding = self.tour.as_ref().is_some_and(|t| t.step().in_inspector());
        let wide_timeline = root.available_width() < 1000.0 && (self.show_browser || self.show_inspector || guiding);
        if wide_timeline {
            self.timelines(root);
        }
        let mut picked = None;
        if self.show_browser
            && let Some(db) = self.data_browser.as_mut()
        {
            Panel::left(("browser", narrow)).default_size(if narrow { 170.0 } else { 260.0 }).show(root, |ui| {
                theme::Sidebar::Browser.heading(ui);
                if ui.add_enabled(self.mask_return_view.is_none(), egui::Button::new("Search datasets…"))
                    .on_hover_text("Search indexed files by name, acquisition date and metadata (/ or Ctrl+Shift+F).").clicked()
                {
                    self.catalogue.open_search();
                }
                ScrollArea::vertical().show(ui, |ui| {
                    if self.mask_return_view.is_none() { self.catalogue.shortcuts(ui); }
                    picked = db.show(ui);
                });
            });
        }
        if self.show_inspector || guiding {
            Panel::right(("inspector", narrow)).default_size(if narrow { 235.0 } else { 260.0 }).show(root, |ui| {
                theme::Sidebar::Inspector.heading(ui);
                let scroll = ScrollArea::vertical();
                let scroll = if guiding { scroll.id_salt("tour_inspector") } else { scroll };
                scroll.show(ui, |ui| self.show_inspector_panel(ui));
            });
        }
        if !wide_timeline {
            self.timelines(root);
        }
        (picked, Some(status))
    }

    fn timelines(&mut self, root: &mut Ui) {
        if self.file_series.as_ref().is_some_and(|s| s.len() > 1 || self.dozor_data.is_some()) {
            let timeline = Panel::bottom("frames").show(root, |ui| self.file_timeline(ui));
            self.spotlight(Step::Timeline, root, timeline.response.rect);
            let axis = timeline.inner;
            if !self.dozor_collapsed
                && let (Some(data), Some(series)) = (&self.dozor_data, &self.file_series)
            {
                let max_height = (root.available_rect_before_wrap().height() * 0.55).max(72.);
                let selected = Panel::bottom("dozor")
                    .resizable(true)
                    .default_size(150.)
                    .size_range(72.0..=max_height)
                    .frame(egui::Frame::new().fill(theme::CANVAS).inner_margin(egui::Margin {
                        top: 8,
                        left: 4,
                        right: 4,
                        bottom: 4,
                    }))
                    .show(root, |ui| crate::dozor::chart(ui, data, self.frame_index, series.len(), axis))
                    .inner;
                if let Some(index) = selected
                    && index / self.hdf5_grouping != self.frame_index / self.hdf5_grouping
                {
                    self.do_goto_frame(index);
                }
            }
        } else if self.connected && !self.monitor_image_ids.is_empty() && self.file_series.is_none() {
            Panel::bottom("history").show(root, |ui| self.monitor_timeline(ui));
        }
    }

    pub(super) fn enter_mask_editor(&mut self) {
        if !self.can_edit_detector() || self.mask_return_view.is_some() {
            return;
        }
        self.dialog = None;
        self.show_goto_frame = false;
        self.movie_playing = false;
        self.mask_return_view = Some(self.view.clone());
        self.mask_editor.reset_to_pan();
        self.egui_ctx.request_repaint();
    }

    fn exit_mask_editor(&mut self) {
        self.mask_editor.reset_to_pan();
        self.mask_editor.cancel_confirm();
        self.tools_lock.lock();
        if let Some(view) = self.mask_return_view.take() {
            self.view = view;
        }
        self.egui_ctx.request_repaint();
    }

    fn mask_workspace(&mut self, root: &mut Ui) {
        let mut exit = false;
        Panel::top("mask_header").frame(egui::Frame::new().fill(Color32::from_rgb(52, 38, 29)).inner_margin(8)).show(
            root,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(theme::ACCENT, egui::RichText::new("PIXEL MASK EDITOR").strong());
                    if ui.button("Exit editor").on_hover_text("Lock the editor and keep edits in memory").clicked() {
                        exit = true;
                    }
                    if self.connected {
                        ui.label("Monitor paused");
                    }
                    if self.mask_editor.unsaved() {
                        ui.colored_label(Color32::YELLOW, "Unsaved changes");
                    }
                    ui.separator();
                    ui.monospace(self.mask_editor.source().unwrap_or(&self.dcu_url));
                });
                if self.tools_open() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Fit").on_hover_text("Fit the whole image in the viewport (Ctrl+0)").clicked() {
                            self.fit_image();
                        }
                        if ui.button("1:1").on_hover_text("Show one detector pixel per screen pixel (Ctrl+1)").clicked()
                            && self.last_viewport_rect.is_positive()
                        {
                            self.view.zoom_to_one(self.last_viewport_rect);
                        }
                        self.mask_editor.toolbar(ui);
                    });
                }
            },
        );
        if exit {
            self.exit_mask_editor();
            return;
        }
        Panel::right("mask_controls").default_size(280.).show(root, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                if self.tools_open() {
                    self.mask_editor.show(ui, &self.dcu_url);
                    ui.separator();
                    if ui
                        .button("Lock editor")
                        .on_hover_text("Require the password again before editing the mask")
                        .clicked()
                    {
                        self.mask_editor.reset_to_pan();
                        self.mask_editor.cancel_confirm();
                        self.tools_lock.lock();
                    }
                } else {
                    ui.heading("Unlock detector tools");
                    self.tools_lock.show(ui);
                }
            });
        });
    }

    pub(super) fn paint_status(
        &self,
        painter: &egui::Painter,
        frame: &crate::frame::Frame,
        hover: Option<egui::Pos2>,
        view: &crate::viewport::ViewState,
    ) {
        let rect = painter.clip_rect();
        let font = egui::FontId::monospace(12.0);
        let mut info = String::new();
        if rect.width() >= 700.0 {
            if let Some(energy) = frame.metadata.energy_ev() {
                info.push_str(&format!("{:.3} keV    ", energy / 1000.0));
            }
            if let Some(distance) = frame.metadata.detector_distance {
                info.push_str(&format!("{:.1} mm    ", distance * 1000.0));
            }
            info.push_str(&format!("{}×{}    ", frame.width, frame.height));
        }
        if self.mask_return_view.is_some() || self.demonstrating() {
            info.push_str(&format!("{:.1}%", view.zoom * 100.0));
        }
        let right = painter.text(
            rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            info,
            font.clone(),
            egui::Color32::LIGHT_GRAY,
        );
        let text = hover
            .and_then(|pos| {
                let p = view.screen_to_image(pos, self.last_viewport_rect.min);
                pixel_readout(frame, p.x, p.y)
            })
            .unwrap_or_else(|| {
                frame
                    .metadata
                    .name_pattern
                    .as_deref()
                    .and_then(crate::text::display_name)
                    .unwrap_or("Move over the image to inspect pixels")
                    .to_owned()
            });
        painter.with_clip_rect(rect.with_max_x(right.left() - 10.0)).text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            theme::ACCENT,
        );
    }

    pub(super) fn monitor_status(&mut self, ui: &mut Ui) {
        if let Some(message) = &self.frame_error {
            ui.colored_label(Color32::LIGHT_RED, "Frame unavailable").on_hover_text(message);
        } else if self.awaiting.is_some() || self.history_request.is_some() {
            ui.add(egui::Spinner::new().size(14.0));
        }
        if self.simulated() {
            let badge = egui::RichText::new("SIMULATED").strong().color(Color32::from_rgb(205, 160, 255));
            if self.sim.server.is_some() {
                if ui.button(badge).on_hover_text("Open virtual detector controls").clicked() {
                    self.sim.open = true;
                }
            } else {
                ui.label(badge);
            }
        }
        if !self.connected {
            if self.file_series.is_some() {
                ui.weak("File").on_hover_text("Viewing a saved dataset. Live detector monitoring is off.");
            } else {
                ui.weak("Disconnected").on_hover_text("Use Detector > Connection to start monitoring");
            }
            return;
        }
        let status = self.monitor_status_rx.as_ref().map(|rx| *rx.borrow());
        let (label, color) = if self.on_demand_active {
            ("History", Color32::LIGHT_BLUE)
        } else if self.monitor_hold || self.interaction_paused() {
            ("Paused", Color32::YELLOW)
        } else if self.is_idle_paused() {
            ("Idle", Color32::GRAY)
        } else if status == Some(MonitorStatus::Error) {
            ("Monitor error", Color32::LIGHT_RED)
        } else if self.monitor_series_id.is_none() || status == Some(MonitorStatus::Waiting) {
            ("Waiting", Color32::GRAY)
        } else {
            ("LIVE", Color32::LIGHT_GREEN)
        };
        ui.colored_label(color, label).on_hover_text(self.monitor_url());
        if self.on_demand_active || self.monitor_hold || self.interaction_paused() {
            if ui.button("Go live").on_hover_text("Resume monitoring the latest detector image").clicked() {
                self.stop_movie_and_resume_monitoring();
            }
        } else if ui.button("Pause").on_hover_text("Hold this image and stop polling the detector").clicked() {
            self.monitor_hold = true;
        }
    }

    fn file_timeline(&mut self, ui: &mut Ui) -> egui::Rangef {
        let series = self.file_series.as_ref().expect("timeline requires an open file");
        let total = series.len();
        let mut grouping = self.hdf5_grouping;
        let mut index = self.frame_index;
        let mut toggle = false;
        let mut go = None;
        timeline_row(ui, |ui| {
            let mut pos = index / grouping;
            timeline_group(ui, NAVIGATION, |ui| {
                transport(ui, &mut pos, total.div_ceil(grouping));
            });
            index = pos * grouping;
            let label = navigation::frame_label(series, index, grouping);
            let text = match series {
                FileSeries::Cbf(_) => format!("{label}  ({}/{total})", index + 1),
                FileSeries::Hdf5(..) => format!("{label}  /  {total} total"),
            };
            if ui.link(text).on_hover_text("Go to a frame (Ctrl+G)").clicked() {
                go = Some(false);
            }
            if let Some(r) = &self.rotation {
                if ui.link(r.label(index)).on_hover_text("Go to a rotation angle").clicked() {
                    go = Some(true);
                }
            }
            if matches!(series, FileSeries::Hdf5(..)) {
                timeline_group(ui, GROUPING, |ui| {
                    ui.label("Grouping");
                    ui.add(crate::numeric::entry(&mut grouping, 1..=total))
                        .on_hover_text("Sum consecutive frames into one image. Set to 1 to view individual frames.");
                });
            }
            timeline_group(ui, PAGING, |ui| {
                let angle = self.rotation.as_ref().map(|r| (r, &mut self.jump_by_angle, &mut self.jump_degrees));
                jump_control(ui, &mut self.jump_frames, &mut index, total, grouping, angle);
            });
            timeline_group(ui, PLAYBACK, |ui| {
                toggle = ui
                    .add_enabled(!self.connected, Button::new(if self.movie_playing { "Stop" } else { "Play" }))
                    .on_hover_text(if self.movie_playing {
                        "Stop playback (Ctrl+P)"
                    } else {
                        "Play frames at the selected speed (Ctrl+P)"
                    })
                    .on_disabled_hover_text("Disconnect from the detector to play a file")
                    .clicked();
                ui.add(crate::numeric::entry(&mut self.movie_fps, 0.5..=60.0))
                    .on_hover_text("Set playback speed in frames per second");
                ui.label("fps");
            });
            if self.dozor_data.is_some() {
                let mut visible = !self.dozor_collapsed;
                if ui.toggle_value(&mut visible, "Dozor").on_hover_text("Show or hide the quality plot").changed() {
                    self.dozor_collapsed = !visible;
                }
            }
        });
        let axis = scrubber(ui, &mut index, total, grouping, |i| {
            navigation::preview(series, self.rotation.as_ref(), i, grouping)
        });
        if let Some(angle) = go {
            self.open_frame_dialog();
            self.goto_angle = angle;
        }
        index = index / grouping * grouping;
        if index != self.frame_index || grouping != self.hdf5_grouping {
            self.hdf5_grouping = grouping;
            self.frame_index = index;
            self.movie_last_advance = std::time::Instant::now();
            self.request_frame(index);
        }
        if toggle {
            self.toggle_movie();
        }
        axis
    }

    fn monitor_timeline(&mut self, ui: &mut Ui) {
        let ids = &self.monitor_image_ids;
        let selected = ids.iter().position(|id| Some(*id) == self.monitor_selected_id);
        let expired = self.on_demand_active && selected.is_none();
        let mut pos = selected.unwrap_or(if expired { 0 } else { ids.len() - 1 });
        let old = pos;
        let mut picked = false;
        timeline_row(ui, |ui| {
            timeline_group(ui, NAVIGATION, |ui| {
                transport(ui, &mut pos, ids.len());
            });
            timeline_group(ui, GROUPING, |ui| {
                ui.label(format!("Series {}    Image", self.monitor_series_id.unwrap_or_default()));
                egui::ComboBox::from_id_salt("monitor_id")
                    .selected_text(if expired {
                        format!("{} (expired)", self.monitor_selected_id.unwrap_or_default())
                    } else {
                        ids[pos].to_string()
                    })
                    .show_ui(ui, |ui| {
                        for (i, id) in ids.iter().enumerate().rev() {
                            if ui.selectable_label(!expired && i == pos, id.to_string()).clicked() {
                                pos = i;
                                picked = true;
                            }
                        }
                    })
                    .response
                    .on_hover_text("Select an image by detector ID");
                ui.label(format!("{} images", ids.len()));
            });
            timeline_group(ui, PAGING, |ui| {
                jump_control(ui, &mut self.jump_frames, &mut pos, ids.len(), 1, None);
            });
        });
        scrubber(ui, &mut pos, ids.len(), 1, |i| format!("Image {}", ids[i]));
        if pos != old || picked {
            self.select_monitor_image(ids[pos]);
        }
    }
}

const NAVIGATION: Color32 = Color32::from_rgb(100, 137, 169);
const GROUPING: Color32 = Color32::from_rgb(88, 146, 133);
const PAGING: Color32 = Color32::from_rgb(178, 130, 86);
const PLAYBACK: Color32 = Color32::from_rgb(144, 119, 158);

fn timeline_row(ui: &mut Ui, controls: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(12., 7.);
        controls(ui);
    });
    ui.add_space(4.);
}

fn timeline_group(ui: &mut Ui, color: Color32, controls: impl FnOnce(&mut Ui)) {
    // Use the last measured width so the whole group wraps together.
    let id = ui.next_auto_id().with("timeline_width");
    let width = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or_default();
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let rect = ui
        .allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            controls(ui);
        })
        .response
        .rect;
    if (rect.width() - width).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, rect.width()));
        if rect.right() > ui.clip_rect().right() {
            ui.ctx().request_discard("Wrap timeline controls");
        }
    }
    ui.painter().hline(rect.x_range(), rect.bottom() + 3., (1., color));
}

fn pixel_readout(frame: &crate::frame::Frame, x: f32, y: f32) -> Option<String> {
    if !(0.0..frame.width as f32).contains(&x) || !(0.0..frame.height as f32).contains(&y) {
        return None;
    }
    let (x, y) = (x as usize, y as usize);
    let index = y * frame.width as usize + x;
    let intensity =
        if frame.is_masked_index(index) { "masked".to_owned() } else { format!("{} counts", frame.pixels[index]) };
    let mut text = format!("X {x}    Y {y}    {intensity}");
    if let Some(d) = crate::viewport::pixel_to_resolution(x as f64, y as f64, frame) {
        text.push_str(&format!("    d {d:.2} Å"));
    }
    Some(text)
}

pub(super) fn page_target(current: usize, total: usize, group: usize, jump: usize, forward: bool) -> usize {
    // Move by whole groups, including the final partial group.
    let steps = jump.div_ceil(group);
    let pos = current / group;
    let target = if forward { pos.saturating_add(steps).min((total - 1) / group) } else { pos.saturating_sub(steps) };
    target * group
}

fn jump_control(
    ui: &mut Ui,
    frames: &mut usize,
    pos: &mut usize,
    total: usize,
    group: usize,
    angle: Option<(&crate::rotation::Rotation, &mut bool, &mut f64)>,
) {
    let angular = if let Some((r, enabled, degrees)) = angle {
        egui::ComboBox::from_id_salt("jump_unit")
            .width(76.)
            .selected_text(if *enabled { "Degrees" } else { "Frames" })
            .show_ui(ui, |ui| {
                ui.selectable_value(enabled, false, "Frames");
                ui.selectable_value(enabled, true, "Degrees");
            })
            .response
            .on_hover_text("Units for the jump buttons and Page Up / Down");
        (*enabled).then_some((r, degrees))
    } else {
        ui.label("Jump");
        None
    };
    let back = match &angular {
        Some((r, d)) => r.page(*pos, group, **d, false),
        None => page_target(*pos, total, group, *frames, false),
    };
    if ui
        .add_enabled(*pos != back, Button::new("◀◀"))
        .on_hover_text("Jump back (Page Up)")
        .on_disabled_hover_text("Already at the first image")
        .clicked()
    {
        *pos = back;
    }
    let next = if let Some((r, degrees)) = angular {
        ui.add(crate::numeric::entry(degrees, 0.000001..=f64::MAX)).on_hover_text("Degrees per jump along the scan");
        r.page(*pos, group, *degrees, true)
    } else {
        ui.add(crate::numeric::entry(frames, 1..=usize::MAX))
            .on_hover_text("Frames per jump (Page Up or Page Down). Type a number and press Enter.");
        page_target(*pos, total, group, *frames, true)
    };
    if ui
        .add_enabled(*pos != next, Button::new("▶▶"))
        .on_hover_text("Jump forward (Page Down)")
        .on_disabled_hover_text("Already at the last image")
        .clicked()
    {
        *pos = next;
    }
}

fn transport(ui: &mut Ui, pos: &mut usize, count: usize) {
    let last = count - 1;
    for (label, target, hint) in [
        ("|◀", 0, "First"),
        ("◀", pos.saturating_sub(1), "Previous"),
        ("▶", (*pos + 1).min(last), "Next"),
        ("▶|", last, "Last"),
    ] {
        if ui
            .add_enabled(*pos != target, Button::new(label))
            .on_hover_text(hint)
            .on_disabled_hover_text(if target == 0 {
                "Already at the first image"
            } else {
                "Already at the last image"
            })
            .clicked()
        {
            *pos = target;
        }
    }
}

fn scrubber(
    ui: &mut Ui,
    pos: &mut usize,
    count: usize,
    grouping: usize,
    preview: impl FnOnce(usize) -> String,
) -> egui::Rangef {
    ui.spacing_mut().slider_width = ui.available_width();
    let before = *pos;
    let slider = egui::Slider::new(pos, 0..=count - 1)
        .show_value(false)
        .smart_aim(false)
        .handle_shape(egui::style::HandleShape::Circle);
    let response = ui.add_enabled(count > grouping, slider);
    // Keyboard stepping should advance an entire group while the pointer
    // and chart continue to use individual frame positions.
    if grouping > 1
        && response.has_focus()
        && !response.dragged()
        && *pos > before
        && ui.input(|i| i.key_pressed(egui::Key::ArrowRight))
    {
        *pos = (before + grouping).min(count - 1);
    }
    let rect = response.rect;
    // egui centers a circular handle one radius in from either end.
    let axis = rect.x_range().shrink(rect.height() / 2.5);
    if let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
        && rect.contains(pointer)
        && axis.span() > 0.
    {
        let index = egui::remap_clamp(pointer.x, axis.min..=axis.max, 0.0..=(count - 1) as f32).round() as usize;
        let text = preview(index);
        if response.enabled() {
            response.on_hover_text_at_pointer(text);
        } else {
            response.on_disabled_hover_text(text);
        }
    }
    axis
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::RightDrag;
    use eframe::App;
    use egui::Context;

    fn test_app(ctx: &Context) -> PumpkinApp {
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        PumpkinApp::new(
            &cc,
            String::new(),
            100,
            1000,
            0,
            0,
            false,
            Default::default(),
            Default::default(),
            None,
            tokio::sync::mpsc::unbounded_channel().1,
            None,
            false,
            1000,
            Some(crate::config::DataBrowserConfig { folders_only: true, ..Default::default() }),
            None,
            false,
        )
    }

    #[tokio::test]
    async fn simulator_history_selection_and_reconnect_use_local_url() {
        use crate::simulator::{self, Options, Synthetic};
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.dcu_url = "http://configured-detector.invalid".into();
        app.eiger_tools_enabled = true;
        app.poll_period_ms = 20;
        app.sim.server = Some(
            simulator::start(Options {
                fps: 0.01,
                buffer: 3,
                synthetic: Synthetic { size: 128, ..Options::default().synthetic },
                ..Default::default()
            })
            .await
            .unwrap(),
        );
        let clock = app.sim.server.as_ref().unwrap().detector.clone();
        clock.lock().unwrap().advance(3);
        assert!(!app.can_edit_detector());
        app.connect();
        async fn receive(app: &mut PumpkinApp) {
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while !app.poll_new_frame() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        }
        receive(&mut app).await;
        assert_eq!(app.monitor_selected_id, Some(2));
        app.select_monitor_image(0);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while app.history_request.is_some() {
                app.poll_history();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(app.frame.as_ref().unwrap().metadata.image_number, Some(0));
        clock.lock().unwrap().advance(4);
        receive(&mut app).await;
        assert_eq!(app.monitor_image_ids, [4, 5, 6]);
        assert_eq!(app.frame.as_ref().unwrap().metadata.image_number, Some(0));
        app.stop_movie_and_resume_monitoring();
        assert_eq!(app.frame.as_ref().unwrap().metadata.image_number, Some(6));
        app.select_monitor_image(5);
        {
            let mut d = clock.lock().unwrap();
            d.next_series();
            d.advance(1);
        }
        receive(&mut app).await;
        assert!(!app.on_demand_active);
        assert_eq!(app.monitor_series_id, Some(2));
        app.disconnect();
        clock.lock().unwrap().advance(2);
        app.connect();
        receive(&mut app).await;
        assert_eq!(app.monitor_selected_id, Some(2));
        app.disconnect();
        app.sim.server = None;
        assert_eq!(app.monitor_url(), "http://configured-detector.invalid");
    }

    #[test]
    fn f_left_drag_adjusts_low_foreground_with_inspector_visible() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let frame =
            crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(128, 128, &[1; 128 * 128])).unwrap();
        app.on_new_frame(std::sync::Arc::new(frame));
        let mut window = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 800.));
            let _ = crate::run_test_ui(
                &ctx,
                egui::RawInput { screen_rect: Some(screen), events, ..Default::default() },
                |ui| app.ui(ui, &mut window),
            );
        };
        for _ in 0..3 {
            run(&mut app, vec![]);
        }
        let a = app.last_viewport_rect.center();
        let offset = app.view.offset;
        run(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        for (mode, initial) in
            [(RightDrag::Foreground, 8.), (RightDrag::LineProfile, 5.), (RightDrag::Ruler, 6.), (RightDrag::Off, 7.)]
        {
            app.right_drag = mode;
            app.contrast.vmin = 0.;
            app.contrast.vmax = initial;
            run(&mut app, vec![egui::Event::PointerMoved(a), press(a, true)]);
            for dx in 1..=24 {
                run(&mut app, vec![egui::Event::PointerMoved(a + egui::vec2(dx as f32, 0.))]);
            }
            run(&mut app, vec![press(a + egui::vec2(24., 0.), false)]);
            assert!(app.contrast.vmax < initial - 0.3, "{mode:?}: {}", app.contrast.vmax);
            assert!(!app.contrast.auto);
            assert_eq!(app.view.offset, offset);
        }
    }

    #[test]
    fn primary_drag_shortcuts_lock_until_release_and_leave_right_drag_alone() {
        use egui::{Event, Key};
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let bytes = crate::cbf_loader::tests::make_cbf(256, 256, &[5; 256 * 256]);
        app.on_new_frame(std::sync::Arc::new(crate::cbf_loader::decode_cbf(&bytes).unwrap()));
        let run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                app.show_viewport(&ctx, ui, None);
            })
        };
        let key = |key, pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        run(&mut app, vec![]);
        let start = app.last_viewport_rect.center();
        let mid = start + egui::vec2(20., 0.);
        let end = start + egui::vec2(60., 0.);
        let drag = |app: &mut PumpkinApp, shortcut: Option<Key>| {
            let mut events = vec![Event::PointerMoved(start)];
            if let Some(k) = shortcut {
                events.push(key(k, true));
            }
            // A tap followed by a held primary press is how tap-drag reaches egui.
            run(app, events);
            run(app, vec![press(start, true)]);
            run(app, vec![press(start, false)]);
            run(app, vec![press(start, true)]);
            run(app, vec![Event::PointerMoved(mid)]);
            if let Some(k) = shortcut {
                run(app, vec![key(k, false)]);
            }
            let out = run(app, vec![Event::PointerMoved(end)]);
            run(app, vec![press(end, false)]);
            out
        };
        let initial = app.view.offset;
        app.right_drag = RightDrag::Off;
        app.contrast.vmin = 0.;
        app.contrast.vmax = 100.;
        drag(&mut app, Some(Key::F));
        assert!(app.contrast.vmax < 80.);
        let ruler = drag(&mut app, Some(Key::R));
        assert!(ruler.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "4.500 mm")));
        drag(&mut app, Some(Key::L));
        assert!(app.profile_analysis.is_some() && !app.profile_dragging);
        assert_eq!(app.line_profile_start.unwrap().distance(app.line_profile_end.unwrap()), 60.);
        assert_eq!(app.view.offset, initial);
        assert_eq!(app.right_drag, RightDrag::Off);
        drag(&mut app, None);
        assert_eq!(app.view.offset, initial - egui::vec2(60., 0.));
    }

    #[test]
    fn touchpad_zoom_uses_the_hovered_image_and_separate_wheel_settings() {
        use egui::{Event, MouseWheelSource as Source, MouseWheelUnit as Unit, vec2};
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let bytes = crate::cbf_loader::tests::make_cbf(256, 256, &[5; 256 * 256]);
        app.on_new_frame(std::sync::Arc::new(crate::cbf_loader::decode_cbf(&bytes).unwrap()));
        app.show_inspector = true;
        let mut window = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000., 700.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                app.ui(ui, &mut window)
            })
        };
        let swipe = |source, unit, y| Event::MouseWheel {
            unit,
            delta: vec2(0., y),
            source,
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        };
        run(&mut app, vec![]);
        let output = run(&mut app, vec![]);
        let viewport = app.last_viewport_rect;
        let pointer = viewport.center() + vec2(30., 10.);
        let focal = app.view.screen_to_image(pointer, viewport.min);
        let over_inspector = text_center(&output, "Contrast");
        run(
            &mut app,
            vec![Event::PointerMoved(over_inspector), swipe(Source::Unknown, Unit::Line, 2.), Event::Zoom(1.2)],
        );
        assert_eq!(app.view.zoom, 1.);
        run(&mut app, vec![Event::PointerMoved(pointer)]);
        assert_eq!(app.view.zoom, 1.);
        app.dialog = Some(crate::app::menus::Dialog::Preferences);
        run(&mut app, vec![]);
        let tab = text_center(&run(&mut app, vec![]), "General");
        run(&mut app, vec![Event::PointerMoved(tab), Event::Zoom(2.), swipe(Source::Unknown, Unit::Point, 6.)]);
        assert_eq!(app.view.zoom, 1.);
        app.dialog = None;
        run(&mut app, vec![Event::PointerMoved(pointer)]);
        run(&mut app, vec![Event::Zoom(1.5)]);
        assert_eq!(app.view.zoom, 1.5);
        assert!(app.view.image_to_screen(focal, viewport.min).distance(pointer) < 0.01);
        app.zoom_input.pinch = false;
        run(&mut app, vec![Event::Zoom(1.5)]);
        assert_eq!(app.view.zoom, 1.5);
        app.zoom_input.swipe_speed = 0.02;
        app.zoom_input.invert_swipe = true;
        run(&mut app, vec![swipe(Source::Unknown, Unit::Point, 5.)]);
        assert!(app.view.zoom < 1.5);
        let after_swipe = app.view.zoom;
        run(&mut app, vec![swipe(Source::Wheel, Unit::Point, 5.)]);
        assert!(app.view.zoom > after_swipe);
        let after_wheel = app.view.zoom;
        run(&mut app, vec![swipe(Source::Unknown, Unit::Line, 0.5)]);
        assert!(app.view.zoom < after_wheel);
    }

    #[test]
    fn right_drag_only_runs_the_selected_tool() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let frame =
            crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(128, 128, &[10; 128 * 128])).unwrap();
        app.on_new_frame(std::sync::Arc::new(frame));
        app.contrast.vmin = 0.;
        app.contrast.vmax = 200.;
        let run = |app: &mut PumpkinApp, events| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 400.));
            let _ = crate::run_test_ui(
                &ctx,
                egui::RawInput { screen_rect: Some(screen), events, ..Default::default() },
                |ui| app.show_viewport(&ctx, ui, None),
            );
        };
        run(&mut app, vec![]);
        let a = app.last_viewport_rect.center();
        let b = a + egui::vec2(40., 0.);
        let drag = |app: &mut PumpkinApp| {
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            };
            run(app, vec![egui::Event::PointerMoved(a), button(a, true)]);
            run(app, vec![egui::Event::PointerMoved(b)]);
            run(app, vec![button(b, false)]);
        };
        let offset = app.view.offset;
        drag(&mut app);
        assert!(app.contrast.vmax < 200. && !app.contrast.auto);
        let adjusted = app.contrast.vmax;
        for mode in [RightDrag::Off, RightDrag::Ruler, RightDrag::LineProfile] {
            assert!(app.line_profile_start.is_none());
            app.right_drag = mode;
            drag(&mut app);
            assert_eq!(app.contrast.vmax, adjusted);
            assert_eq!(app.view.offset, offset);
        }
        assert!(!app.line_profile_data.is_empty());
        assert_eq!(app.line_profile_start.unwrap().distance(app.line_profile_end.unwrap()), 40.);
    }

    #[test]
    fn line_profile_keeps_the_top_left_drag_clear() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let frame =
            crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(128, 128, &[10; 128 * 128])).unwrap();
        app.on_new_frame(std::sync::Arc::new(frame));
        app.right_drag = RightDrag::LineProfile;
        let run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 800.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                app.show_viewport(&ctx, ui, None);
                app.show_line_profile_window(&ctx);
            })
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        let window = || ctx.memory(|m| m.area_rect(egui::Id::unique("Line Profile")));
        run(&mut app, vec![]);
        app.view = Default::default();
        let a = app.last_viewport_rect.min + egui::vec2(10., 10.);
        let b = a + egui::vec2(90., 45.);
        run(&mut app, vec![egui::Event::PointerMoved(a), button(a, true)]);
        let preview = run(&mut app, vec![egui::Event::PointerMoved(b)]);
        assert!(app.profile_dragging && !app.line_profile_data.is_empty());
        let trace = preview
            .shapes
            .iter()
            .find(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "0.0 px"))
            .expect("live trace axis");
        assert!(!trace.clip_rect.intersects(egui::Rect::from_two_pos(a, b)));
        assert!(window().is_none());
        run(&mut app, vec![button(b, false)]);
        run(&mut app, vec![]);
        assert!(app.profile_analysis.is_some());
        assert!(!window().unwrap().intersects(egui::Rect::from_two_pos(a, b)));
    }

    #[test]
    fn tour_from_help_visits_widgets_without_an_image() {
        let ctx = Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut app = test_app(&ctx);
        app.show_inspector = false;
        app.data_browser = None;
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                app.ui(ui, &mut frame)
            })
        };
        run(&mut app, vec![]);
        let mut click = |app: &mut PumpkinApp, label| {
            let pos = text_center(&run(app, vec![]), label);
            run(app, vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(app, vec![press(pos, false)]);
            run(app, vec![]);
            run(app, vec![]);
        };
        click(&mut app, "Help");
        click(&mut app, "App tour");
        assert_eq!(app.tour.as_ref().unwrap().step(), Step::File);
        click(&mut app, "Next");
        assert_eq!(app.tour.as_ref().unwrap().step(), Step::View);
        click(&mut app, "Back");
        for step in [
            Step::File,
            Step::View,
            Step::Image,
            Step::Detector,
            Step::Tools,
            Step::Inspector,
            Step::Contrast,
            Step::Palette,
            Step::StatisticsAndTools,
            Step::Metadata,
        ] {
            assert_eq!(app.tour.as_ref().unwrap().step(), step);
            click(&mut app, if step == Step::Metadata { "Finish" } else { "Next" });
        }
        assert!(app.tour.is_none() && app.frame.is_none() && !app.show_inspector);
    }

    #[test]
    fn slash_opens_search_but_types_normally_in_text_fields() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut window = eframe::Frame::_new_kittest();
        let slash = || vec![
            egui::Event::Key {
                key: egui::Key::Slash, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("/".into()),
            egui::Event::Key {
                key: egui::Key::Slash, physical_key: None, pressed: false, repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let mut path = String::new();
        let field = egui::Id::unique("test path");
        let _ = crate::run_test_ui(&ctx, Default::default(), |ui| {
            ui.add(egui::TextEdit::singleline(&mut path).id(field)).request_focus();
        });
        let input = egui::RawInput { events: slash(), ..Default::default() };
        let _ = crate::run_test_ui(&ctx, input, |ui| {
            app.ui(ui, &mut window);
            ui.add(egui::TextEdit::singleline(&mut path).id(field));
        });
        assert_eq!(path, "/");
        assert!(!app.catalogue.open);
        ctx.memory_mut(|m| m.surrender_focus(field));
        let mut run = |events| {
            let input = egui::RawInput { events, ..Default::default() };
            crate::run_test_ui(&ctx, input, |ui| app.ui(ui, &mut window))
        };
        run(vec![]);
        run(slash());
        run(vec![]);
        assert!(ctx.memory(|m| m.has_focus(egui::Id::unique("catalogue search"))));
        run(slash());
        text_center(&run(vec![]), "/");
        assert!(app.catalogue.open);
    }

    #[test]
    fn search_shortcut_without_browser_configuration() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.data_browser = None;
        let mut window = eframe::Frame::_new_kittest();
        let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        for _ in 0..2 {
            let events = [true, false].map(|pressed| egui::Event::Key {
                key: egui::Key::F, physical_key: None, pressed, repeat: false, modifiers,
            }).to_vec();
            let input = egui::RawInput { events, ..Default::default() };
            let _ = crate::run_test_ui(&ctx, input, |ui| app.ui(ui, &mut window));
            assert!(app.catalogue.open && app.catalogue.hints);
            app.catalogue.hints = false;
            app.catalogue.open = false;
        }
    }

    #[test]
    fn image_tour_keys_and_previews_preserve_dataset_and_view() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let frame =
            crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(128, 128, &[7; 128 * 128])).unwrap();
        app.on_new_frame(std::sync::Arc::new(frame));
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 20));
        app.right_drag = RightDrag::Ruler;
        let mut window = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, time, key: Option<egui::Key>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.)));
            let mut input = egui::RawInput { time: Some(time), screen_rect, ..Default::default() };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().fullscreen = Some(true);
            input.events.push(egui::Event::PointerMoved(egui::pos2(280., 180.)));
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    });
                }
            }
            crate::run_test_ui(&ctx, input, |ui| app.ui(ui, &mut window))
        };
        run(&mut app, 0., None);
        let view = app.view.clone();
        let original = app.frame.clone().unwrap();
        app.start_tour(&ctx);
        run(&mut app, 0.1, Some(egui::Key::Space));
        run(&mut app, 7.2, None);
        assert_eq!(app.tour.as_ref().unwrap().step(), Step::Browser);
        run(&mut app, 7.3, Some(egui::Key::Space));
        run(&mut app, 15., None);
        assert_eq!(app.tour.as_ref().unwrap().step(), Step::Browser);
        for i in 1..=10 {
            run(&mut app, 15. + i as f64 * 0.05, Some(egui::Key::ArrowRight));
        }
        assert_eq!(app.tour.as_ref().unwrap().step(), Step::Timeline);
        for (i, (step, label)) in
            [(Step::Status, "Hover"), (Step::Zoom, "Scroll wheel"), (Step::Pan, "Left-drag"), (Step::Loupe, "Hold Z")]
                .into_iter()
                .enumerate()
        {
            let time = 16. + i as f64 * 4.;
            run(&mut app, time, Some(egui::Key::ArrowRight));
            run(&mut app, time + 0.1, None);
            let output = run(&mut app, time + 2., None);
            let tour = app.tour.as_ref().unwrap();
            assert_eq!(tour.step(), step);
            assert!(text_center(&output, label).y < 480.);
            assert_eq!(tour.pointer().is_some(), step.demo());
            assert_eq!((app.view.zoom, app.view.offset), (view.zoom, view.offset));
        }
        let output = run(&mut app, 33., Some(egui::Key::Escape));
        assert!(
            !output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|c| matches!(c, egui::ViewportCommand::Fullscreen(_)))
        );
        assert!(app.tour.is_none() && app.show_inspector);
        assert_eq!(app.right_drag, RightDrag::Ruler);
        assert_eq!(app.frame_index, 0);
        assert!(std::sync::Arc::ptr_eq(&original, app.frame.as_ref().unwrap()));
    }

    #[test]
    fn escape_cancels_timeline_edit_without_leaving_fullscreen() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 180));
        let mut window = eframe::Frame::_new_kittest();
        let mut run = |events| {
            let mut input = egui::RawInput { events, ..Default::default() };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().fullscreen = Some(true);
            crate::run_test_ui(&ctx, input, |ui| app.ui(ui, &mut window))
        };
        run(vec![]);
        let pos = text_center(&run(vec![]), "1");
        run(vec![egui::Event::PointerMoved(pos), press(pos, true)]);
        run(vec![press(pos, false)]);
        run(vec![egui::Event::Text("4".into())]);
        assert!(PumpkinApp::editing_text(&ctx));
        let output = run(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert!(
            !output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::Fullscreen(_)))
        );
        assert_eq!(app.hdf5_grouping, 1);
    }

    #[test]
    fn escape_dismisses_help_before_leaving_fullscreen() {
        use egui::{ViewportCommand, ViewportId};
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut window = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, fullscreen, pressed| {
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&ViewportId::ROOT).unwrap().fullscreen = Some(fullscreen);
            input.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            });
            let output = crate::run_test_ui(&ctx, input, |ui| app.ui(ui, &mut window));
            output.viewport_output[&ViewportId::ROOT].commands.iter().find_map(|cmd| match cmd {
                ViewportCommand::Fullscreen(value) => Some(*value),
                _ => None,
            })
        };
        app.show_panel = false;
        app.help_tab = Some(crate::app::help::Tab::General);
        assert_eq!(run(&mut app, true, true), None);
        assert!(app.help_tab.is_none() && !app.show_panel);
        assert_eq!(run(&mut app, true, true), None); // held key
        run(&mut app, true, false);
        assert_eq!(run(&mut app, true, true), Some(false));
        assert!(app.show_panel);
        run(&mut app, false, false);
        assert_eq!(run(&mut app, false, true), None);
    }

    #[test]
    fn both_help_shortcuts_toggle_the_dialog() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        for key in [egui::Key::F10, egui::Key::Questionmark] {
            for open in [true, false] {
                for pressed in [true, false] {
                    let events = vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    }];
                    let _ = crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                        app.ui(ui, &mut frame);
                    });
                }
                assert_eq!(app.help_tab.is_some(), open, "{key:?}");
            }
        }
    }

    #[test]
    fn help_tabs_switch_content() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.help_tab = Some(crate::app::help::Tab::General);
        let mut run = |events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                app.show_help_window(ui.ctx());
            })
        };
        let find = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
                _ => None,
            })
        };
        run(vec![]);
        let mut output = run(vec![]);
        for (tab, before, after) in [
            ("Keybindings", "Open a dataset", "Ctrl+O"),
            ("Mouse bindings", "Ctrl+O", "Scroll wheel"),
            ("General usage", "Scroll wheel", "Open a dataset"),
        ] {
            let pos = find(&output, tab).unwrap();
            run(vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(vec![press(pos, false)]);
            output = run(vec![]);
            assert!(find(&output, before).is_none(), "{before}");
            assert!(find(&output, after).is_some(), "{after}");
        }
    }

    #[test]
    fn tab_repeatedly_hides_and_restores_controls() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            let _ = crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |root| {
                app.ui(root, &mut frame);
            });
        };
        run(&mut app, vec![]);
        for visible in [false, true, false, true] {
            for pressed in [true, false] {
                run(
                    &mut app,
                    vec![egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                );
            }
            assert_eq!(app.show_panel, visible);
        }
    }

    #[test]
    fn cbf_navigation_uses_image_numbers_and_preserves_the_selected_file() {
        use crate::cbf_loader::tests::make_cbf;
        let dir = std::env::temp_dir().join(format!("pumpkin-play-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for n in [1, 7, 12] {
            std::fs::write(dir.join(format!("run5_{n:04}.cbf")), make_cbf(2, 1, &[n, n])).unwrap();
        }
        let mut app = test_app(&Context::default());
        app.load_image_file(&dir.join("run5_0007.cbf")).unwrap();
        assert_eq!(app.frame_index, 1);
        assert_eq!(app.frame.as_ref().unwrap().metadata.image_number, Some(7));
        app.do_goto_frame(6);
        assert_eq!(app.frame_index, 1);
        app.do_goto_frame(12);
        assert_eq!(app.frame_index, 2);
        for expected in [12, 1] {
            let start = std::time::Instant::now();
            while app.awaiting.is_some() {
                assert!(start.elapsed().as_secs() < 5);
                std::thread::sleep(std::time::Duration::from_millis(5));
                app.poll_frame_loader();
            }
            assert_eq!(app.frame.as_ref().unwrap().metadata.image_number, Some(expected));
            if expected == 12 {
                app.toggle_movie();
                assert!(app.movie_playing);
                assert_eq!(app.frame_index, 0);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn profile_hover_and_pin_track_the_selected_peak() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut pixels = vec![5; 100 * 16];
        for x in [20, 50, 80] {
            pixels[800 + x] = 200;
        }
        let bytes = crate::cbf_loader::tests::make_cbf(100, 16, &pixels);
        app.display_frame(std::sync::Arc::new(crate::cbf_loader::decode_cbf(&bytes).unwrap()));
        app.line_profile_start = Some(egui::pos2(0.5, 8.5));
        app.line_profile_end = Some(egui::pos2(99.5, 8.5));
        app.refresh_profile();
        let run = |app: &mut PumpkinApp, events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |_| {
                app.show_line_profile_window(&ctx);
            })
        };
        run(&mut app, vec![]);
        run(&mut app, vec![]);
        let output = run(&mut app, vec![]);
        let peaks = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Circle(c) if c.radius == 3. => Some(c.center),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(peaks.len(), 3);
        let hover = |app: &mut PumpkinApp, i: usize| {
            run(app, vec![egui::Event::PointerMoved(peaks[i])]);
            app.profile_ui.highlight
        };
        let click = |app: &mut PumpkinApp| {
            run(app, vec![press(peaks[0], true)]);
            run(app, vec![press(peaks[0], false)]);
        };
        assert_eq!(hover(&mut app, 0), Some(0));
        click(&mut app);
        assert_eq!(hover(&mut app, 2), Some(0));
        hover(&mut app, 0);
        click(&mut app);
        assert_eq!(hover(&mut app, 2), Some(2));
        app.clear_profile();
        assert_eq!(app.profile_ui.highlight, None);
    }

    #[test]
    fn profile_follows_frame_changes_and_clears_on_resize() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut window = eframe::Frame::_new_kittest();
        let frame = |width: usize, value| {
            let bytes = crate::cbf_loader::tests::make_cbf(width as u32, 16, &vec![value; width * 16]);
            std::sync::Arc::new(crate::cbf_loader::decode_cbf(&bytes).unwrap())
        };
        app.right_drag = RightDrag::LineProfile;
        app.line_profile_start = Some(egui::pos2(1.5, 8.5));
        app.line_profile_end = Some(egui::pos2(14.5, 8.5));
        for value in [5, 10] {
            app.display_frame(frame(16, value));
            let _ = crate::run_test_ui(&ctx, Default::default(), |ui| app.ui(ui, &mut window));
            assert_eq!(app.line_profile_data, vec![value as f32 * 3.; 14]);
        }
        app.display_frame(frame(12, 5));
        assert!(app.line_profile_start.is_none() && app.line_profile_data.is_empty());
    }

    #[test]
    fn profile_width_edit_resamples_an_existing_line() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let frame = crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(3, 3, &[1; 9])).unwrap();
        app.on_new_frame(std::sync::Arc::new(frame));
        app.line_profile_start = Some(egui::pos2(0., 1.));
        app.line_profile_end = Some(egui::pos2(2., 1.));
        app.line_profile_data = vec![3.; 3];
        app.dialog = Some(crate::app::menus::Dialog::Preferences);
        let mut run = |events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                app.show_dialog(ui.ctx());
            })
        };
        ctx.global_style_mut(|style| style.animation_time = 0.);
        run(vec![]);
        let tab = text_center(&run(vec![]), "Analysis");
        run(vec![egui::Event::PointerMoved(tab), press(tab, true)]);
        run(vec![press(tab, false)]);
        let output = run(vec![]);
        let detection = text_center(&output, "Peak detection");
        assert!(text_center(&output, "Line Profile").y < detection.y);
        for label in ["Minimum SNR", "Separation (px)"] {
            assert!(text_center(&output, label).y > detection.y);
        }
        let point = text_center(&output, "3");
        run(vec![egui::Event::PointerMoved(point), press(point, true)]);
        run(vec![press(point, false)]);
        run(vec![egui::Event::Text("1".into())]);
        run(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert_eq!(app.line_profile_width, 1);
        assert_eq!(app.line_profile_data, vec![1.; 3]);
    }

    #[test]
    fn histogram_drag_switches_to_manual_contrast() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let frame = crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(2, 1, &[1, 50])).unwrap();
        app.on_new_frame(std::sync::Arc::new(frame));
        app.contrast.auto = true;
        app.auto_region = true;
        app.contrast.vmin = 0.;
        app.contrast.vmax = 1000.;
        let mut run = |events| {
            let mut rect = egui::Rect::NOTHING;
            let _ = crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    rect = ui.available_rect_before_wrap();
                    app.histogram(ui);
                });
            });
            rect
        };
        let rect = run(vec![]);
        let a = rect.left_top() + egui::vec2(7., 86.);
        let b = a + egui::vec2(rect.width() * 0.22, 0.);
        run(vec![egui::Event::PointerMoved(a), press(a, true)]);
        run(vec![egui::Event::PointerMoved(b)]);
        run(vec![press(b, false)]);
        assert!(!app.contrast.auto && !app.auto_region);
        assert!(app.contrast.vmin > 1. && app.contrast.vmin < 100.);
        assert_eq!(app.contrast.vmax, 1000.);
    }

    #[test]
    fn jump_buttons_move_by_the_configured_count() {
        let ctx = Context::default();
        let mut pos = 0;
        let mut frames = 20;
        let mut run = |events| {
            let output = crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    ui.horizontal(|ui| jump_control(ui, &mut frames, &mut pos, 103, 1, None));
                });
            });
            (output, pos)
        };
        for (label, expected) in [("▶▶", 20), ("◀◀", 0)] {
            let (output, _) = run(vec![]);
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
                    _ => None,
                })
                .unwrap();
            run(vec![egui::Event::PointerMoved(point), press(point, true)]);
            assert_eq!(run(vec![press(point, false)]).1, expected);
        }
    }

    #[test]
    fn page_keys_use_the_jump_control_and_stop_at_group_boundaries() {
        use egui::Key::{PageDown, PageUp};
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 103));
        let mut frame = eframe::Frame::_new_kittest();
        let mut jump = |app: &mut PumpkinApp, key| {
            let events = [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                })
                .to_vec();
            let _ = crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |root| {
                app.ui(root, &mut frame)
            });
            app.frame_index
        };
        assert_eq!(jump(&mut app, PageDown), 10);
        app.jump_frames = 50;
        assert_eq!(jump(&mut app, PageDown), 60);
        assert_eq!(jump(&mut app, PageDown), 102);
        assert_eq!(jump(&mut app, PageUp), 52);
        app.hdf5_grouping = 4;
        assert_eq!(jump(&mut app, PageDown), 100);
        assert_eq!(jump(&mut app, PageUp), 48);
        assert_eq!(jump(&mut app, PageUp), 0);
        app.rotation = crate::rotation::Rotation::new(
            "ω",
            (0..103).map(|i| 20. - i as f64 * 0.5).collect(),
            (1..=103).map(|i| 20. - i as f64 * 0.5).collect(),
        );
        app.jump_by_angle = true;
        app.jump_degrees = 10.;
        assert_eq!(jump(&mut app, PageDown), 20);
        assert_eq!(jump(&mut app, PageUp), 0);
    }

    #[test]
    fn chart_can_resize_navigate_and_collapse() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 101));
        app.show_inspector = false;
        app.dozor_data = Some(crate::dozor::DozorData {
            frames: vec![crate::dozor::DozorFrame { number: 1, score: 1., spots: 1., resolution: 1. }],
            score_range: (0., 2.),
            spots_range: (0., 2.),
            resolution_range: (0., 2.),
        });
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 800.));
            let _ = crate::run_test_ui(
                &ctx,
                egui::RawInput { screen_rect: Some(screen), events, ..Default::default() },
                |root| app.ui(root, &mut frame),
            );
            app.last_viewport_rect.bottom()
        };
        for _ in 0..3 {
            run(&mut app, vec![]);
        }
        let start = run(&mut app, vec![]);
        let mid = egui::pos2(600., start + 65.);
        run(&mut app, vec![egui::Event::PointerMoved(mid), press(mid, true)]);
        run(&mut app, vec![press(mid, false)]);
        assert_eq!(app.frame_index, 50);
        let edge = egui::pos2(400., start);
        let up = edge - egui::vec2(0., 45.);
        run(&mut app, vec![egui::Event::PointerMoved(edge)]);
        run(&mut app, vec![press(edge, true)]);
        run(&mut app, vec![egui::Event::PointerMoved(up)]);
        run(&mut app, vec![press(up, false)]);
        let resized = run(&mut app, vec![]);
        assert!(resized < start - 30., "{start} -> {resized}");
        app.dozor_collapsed = true;
        assert!(run(&mut app, vec![]) > start + 100.);
        app.dozor_collapsed = false;
        assert!((run(&mut app, vec![]) - resized).abs() < 1.);
    }

    #[test]
    fn editor_preserves_panel_selection_and_restores_view() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.enter_mask_editor();
        assert!(app.mask_return_view.is_none());
        app.eiger_tools_enabled = true;
        app.show_browser = true;
        app.show_inspector = false;
        app.view.zoom = 2.;
        app.enter_mask_editor();
        assert!(!app.tools_open());
        app.view.zoom = 4.;
        app.exit_mask_editor();
        assert!(!app.tools_open() && !app.tools_lock.is_unlocked());
        assert!(app.show_browser && !app.show_inspector);
        assert_eq!(app.view.zoom, 2.);
    }

    #[test]
    fn status_reports_raw_values_and_respects_masks_and_bounds() {
        let mut frame = crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(2, 1, &[42, -1])).unwrap();
        assert!(pixel_readout(&frame, 0.9, 0.4).unwrap().contains("42 counts"));
        assert!(pixel_readout(&frame, 0.9, 0.4).unwrap().contains("Å"));
        assert!(pixel_readout(&frame, 1.1, 0.4).unwrap().contains("masked"));
        assert!(pixel_readout(&frame, -0.1, 0.4).is_none());
        assert!(pixel_readout(&frame, 2.0, 0.4).is_none());
        frame.metadata = Default::default();
        assert!(!pixel_readout(&frame, 0.0, 0.0).unwrap().contains("Å"));
    }

    #[test]
    fn f4_wipe_is_temporary_and_leaves_the_frame_intact() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let image = crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(2, 1, &[1, 50])).unwrap();
        let image = std::sync::Arc::new(image);
        app.on_new_frame(image);
        let image = app.frame.clone().unwrap();
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |time, key: Option<egui::Key>| {
            let mut input = egui::RawInput { time: Some(time), ..Default::default() };
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    });
                }
            }
            crate::run_test_ui(&ctx, input, |root| app.ui(root, &mut frame));
            assert!(std::sync::Arc::ptr_eq(app.frame.as_ref().unwrap(), &image));
            app.cleaner.is_some()
        };
        assert!(run(0., Some(egui::Key::F4)));
        assert!(run(5., None));
        assert!(!run(12., None));
        assert!(run(13., Some(egui::Key::F4)));
        assert!(!run(14., Some(egui::Key::F4)));
        assert!(run(15., Some(egui::Key::F4)));
        assert!(!run(16., Some(egui::Key::Escape)));
    }

    #[test]
    fn slider_hover_previews_start_without_seeking() {
        let ctx = Context::default();
        let mut index = 0;
        let series = FileSeries::Hdf5("test.h5".into(), 101);
        let angles = crate::rotation::Rotation::new(
            "ω",
            (0..101).map(|i| i as f64 / 10.).collect(),
            (1..=101).map(|i| i as f64 / 10.).collect(),
        )
        .unwrap();
        let mut run = |time, events| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 400.));
            let mut point = egui::Pos2::ZERO;
            let output = crate::run_test_ui(
                &ctx,
                egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() },
                |ui| {
                    let top = ui.cursor().top();
                    let axis =
                        scrubber(ui, &mut index, 101, 10, |i| navigation::preview(&series, Some(&angles), i, 10));
                    point = egui::pos2(axis.min + 0.43 * axis.span(), top + 8.);
                },
            );
            (point, output)
        };
        let (p, _) = run(0., vec![]);
        run(0.1, vec![egui::Event::PointerMoved(p)]);
        run(0.5, vec![]);
        run(1., vec![]);
        let (_, output) = run(1.2, vec![]);
        assert_eq!(index, 0);
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Frames 40–49 · ω 4.00°"))
        );
    }

    #[test]
    fn angle_dialog_previews_group_and_jumps_on_enter() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 100));
        app.rotation = crate::rotation::Rotation::new(
            "ω",
            (0..100).map(|i| i as f64).collect(),
            (1..=100).map(|i| i as f64).collect(),
        );
        app.hdf5_grouping = 10;
        app.open_frame_dialog();
        let mut run = |events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |_| app.goto_frame(&ctx))
        };
        run(vec![]);
        run(vec![]);
        let output = run(vec![egui::Event::Text("42.5d".into())]);
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Frames 40–49 · ω 40.00°"))
        );
        run(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        assert!(!app.show_goto_frame);
        assert_eq!(app.frame_index, 40);
    }

    #[test]
    fn timeline_groups_wrap_above_the_scrubber() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 3600));
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(380., 240.));
        let mut lines = Vec::new();
        let mut bottom = 0.;
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let output = crate::run_test_ui(&ctx, input, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    app.file_timeline(ui);
                    bottom = ui.min_rect().bottom();
                });
            });
            lines = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::LineSegment { points, stroke }
                        if [NAVIGATION, GROUPING, PAGING, PLAYBACK].contains(&stroke.color) =>
                    {
                        Some(*points)
                    }
                    _ => None,
                })
                .collect();
        }
        assert_eq!(lines.len(), 4);
        assert!(lines[0][0].y < lines[3][0].y);
        for [start, end] in lines {
            assert!(screen.contains(start) && screen.contains(end));
            assert!(end.y + ctx.global_style().spacing.interact_size.y <= bottom);
        }
    }

    fn text_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {label}"))
    }

    #[test]
    fn statistics_and_tools_keeps_settings_separate_from_tool_selection() {
        let ctx = Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut app = test_app(&ctx);
        app.right_drag = RightDrag::Ruler;
        app.overlays.show_projections = false;
        let run = |app: &mut PumpkinApp, events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| app.statistics_and_tools(ui))
        };
        let visible = |out: &egui::FullOutput, label: &str| {
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label))
        };
        let mut output = run(&mut app, vec![]);
        assert!(!visible(&output, "Beam center") && !visible(&output, "Resolution rings"));
        let [line, projection, ruler] =
            ["Line Profile", "Integral Projection", "Ruler"].map(|label| text_center(&output, label).y);
        assert!(line < projection && projection < ruler);
        assert!(!visible(&output, "Logarithmic scale") && !visible(&output, "Width (px)"));
        for (label, expected) in [
            ("Ruler", RightDrag::Foreground),
            ("Ruler", RightDrag::Ruler),
            ("Line Profile", RightDrag::LineProfile),
            ("Integral Projection", RightDrag::LineProfile),
        ] {
            let pos = text_center(&output, label);
            run(&mut app, vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(&mut app, vec![press(pos, false)]);
            output = run(&mut app, vec![]);
            assert_eq!(app.right_drag, expected);
            for setting in ["Offset", "Logarithmic scale", "Show mean instead of sum", "Width (px)", "Lattice analysis"]
            {
                assert!(!visible(&output, setting));
            }
        }
        assert!(app.overlays.show_projections);
    }

    #[test]
    fn png_saves_keep_the_requested_frame_and_settings_through_shutdown() {
        let dir = std::env::temp_dir().join(format!("pumpkin-png-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut app = test_app(&Context::default());
        app.contrast.auto = false;
        app.contrast.vmin = 0.;
        app.contrast.vmax = 255.;
        app.contrast.gamma_correction = 1.;
        app.contrast.colormap = crate::image_render::Colormap::Standard;
        app.overlays.show_beam_center = false;
        app.visible_only = true;
        app.view.offset = egui::vec2(2., 0.);
        app.last_viewport_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2., 2.));
        app.save_scale = 50;
        let bytes = crate::cbf_loader::tests::make_cbf(4, 2, &[0, 0, 10, 20, 0, 0, 30, 40]);
        let mut frame = crate::cbf_loader::decode_cbf(&bytes).unwrap();
        frame.metadata.name_pattern = Some("sample_master.h5".into());
        frame.metadata.image_number = Some(1);
        frame.metadata.beam_center_x = Some(3.);
        app.display_frame(std::sync::Arc::new(frame.clone()));
        app.save_png_to(dir.clone());

        frame.metadata.image_number = Some(2);
        frame.pixels.fill(180);
        app.display_frame(std::sync::Arc::new(frame));
        app.save_scale = 100;
        app.visible_only = false;
        app.save_png_to(dir.clone());
        app.contrast.vmax = 10.;
        drop(app);

        for (n, size, gray, beam_x) in [(1, (1, 1), 25, "0.5000 px"), (2, (4, 2), 180, "3.0000 px")] {
            let path = dir.join(format!("sample_{n:06}.png"));
            let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
            let mut reader = png::Decoder::new(file).read_info().unwrap();
            let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut rgba).unwrap();
            assert_eq!((info.width, info.height), size);
            assert!(rgba.chunks_exact(4).all(|px| px == [gray, gray, gray, 255]));
            let chunks = &reader.info().uncompressed_latin1_text;
            assert!(chunks.iter().any(|c| c.keyword == "BeamCenterX" && c.text == beam_x));
            assert!(chunks.iter().any(|c| c.keyword == "ImageNumber" && c.text == n.to_string()));
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn peak_table_highlights_then_centers_the_pixel_at_two_hundred_percent() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let mut pixels = vec![0; 128 * 128];
        pixels[21 * 128 + 37] = 1234;
        pixels[64 * 128 + 64] = 456;
        let bytes = crate::cbf_loader::tests::make_cbf(128, 128, &pixels);
        let frame = std::sync::Arc::new(crate::cbf_loader::decode_cbf(&bytes).unwrap());
        app.on_new_frame(frame.clone());
        let run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 650.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |root| {
                egui::Panel::right("peak_test").exact_size(235.).show(root, |ui| app.statistics_and_tools(ui));
                egui::CentralPanel::default().show(root, |ui| app.show_viewport(&ctx, ui, None));
            })
        };
        let click = |app: &mut PumpkinApp, pos| {
            run(app, vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(app, vec![press(pos, false)]);
            run(app, vec![])
        };
        let highlight = |out: &egui::FullOutput| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Circle(c) if c.stroke.color == egui::Color32::from_rgb(255, 112, 192) => Some(c.center),
                _ => None,
            })
        };
        run(&mut app, vec![]);
        let pos = text_center(&run(&mut app, vec![]), "Peak Finder");
        let mut output = click(&mut app, pos);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Counts")) {
            assert!(std::time::Instant::now() < deadline);
            output = run(&mut app, vec![]);
        }
        text_center(&output, "200");
        output = click(&mut app, text_center(&output, "+"));
        text_center(&output, "201");
        assert!(text_center(&output, "1234").y < text_center(&output, "456").y);
        // Separate the spinner click from the double-click gesture.
        for _ in 0..20 {
            run(&mut app, vec![]);
        }
        let row = text_center(&output, "1234");
        let peak = egui::pos2(37.5, 21.5);
        let initial = app.view.image_to_screen(peak, app.last_viewport_rect.min);
        output = click(&mut app, row);
        assert_eq!(highlight(&output), Some(initial));
        assert_eq!(app.view.zoom, 1.);
        output = click(&mut app, row);
        assert_eq!(app.view.zoom, 2.);
        assert_eq!(app.view.image_to_screen(peak, app.last_viewport_rect.min), app.last_viewport_rect.center());
        assert_eq!(highlight(&output), Some(app.last_viewport_rect.center()));
        app.display_frame(frame);
        assert_eq!(highlight(&run(&mut app, vec![])), None);
    }

    #[test]
    fn export_preferences_preview_cropped_and_full_dimensions() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let bytes = crate::cbf_loader::tests::make_cbf(80, 60, &[0; 4800]);
        app.display_frame(std::sync::Arc::new(crate::cbf_loader::decode_cbf(&bytes).unwrap()));
        app.last_viewport_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(24., 16.));
        app.dialog = Some(crate::app::menus::Dialog::Preferences);
        let run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                app.show_dialog(ui.ctx())
            })
        };
        let click = |app: &mut PumpkinApp, label| {
            let pos = text_center(&run(app, vec![]), label);
            run(app, vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(app, vec![press(pos, false)]);
            run(app, vec![])
        };
        run(&mut app, vec![]);
        let output = click(&mut app, "Export");
        text_center(&output, "24 × 16 px");
        text_center(&output, "12 × 8 px");
        let output = click(&mut app, "Only visible pixels");
        text_center(&output, "80 × 60 px");
        text_center(&output, "40 × 30 px");
        assert!(!app.visible_only);
        let output = click(&mut app, "Remote");
        text_center(&output, "Watch for new commands");
        let output = click(&mut app, "Export");
        text_center(&output, "80 × 60 px");
    }

    #[test]
    fn projection_preferences_do_not_toggle_the_plots() {
        let ctx = Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut app = test_app(&ctx);
        app.dialog = Some(crate::app::menus::Dialog::Preferences);
        let before = (app.overlays.projections_log, app.overlays.projections_mean, app.overlays.show_projections);
        let mut run = |events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| app.show_dialog(ui.ctx()))
        };
        run(vec![]);
        for label in ["Analysis", "Logarithmic scale", "Show mean instead of sum"] {
            let pos = text_center(&run(vec![]), label);
            run(vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(vec![press(pos, false)]);
            run(vec![]);
        }
        assert_eq!(app.overlays.projections_log, !before.0);
        assert_eq!(app.overlays.projections_mean, !before.1);
        assert_eq!(app.overlays.show_projections, before.2);
    }

    #[test]
    fn view_toggles_overlays_and_preferences_only_expands_their_settings() {
        let ctx = Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut app = test_app(&ctx);
        app.overlays.show_beam_center = false;
        app.overlays.show_resolution_rings = true;
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| app.ui(ui, &mut frame))
        };
        let mut output = run(&mut app, vec![]);
        let mut click = |app: &mut PumpkinApp, output: &mut egui::FullOutput, label: &str| {
            let pos = text_center(output, label);
            run(app, vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(app, vec![press(pos, false)]);
            run(app, vec![]);
            *output = run(app, vec![]);
        };
        click(&mut app, &mut output, "View");
        click(&mut app, &mut output, "Beam center");
        assert!(app.overlays.show_beam_center && app.overlays.show_resolution_rings);
        click(&mut app, &mut output, "View");
        click(&mut app, &mut output, "Resolution rings");
        assert!(!app.overlays.show_resolution_rings);
        click(&mut app, &mut output, "Tools");
        click(&mut app, &mut output, "Preferences…");
        click(&mut app, &mut output, "Overlays");
        click(&mut app, &mut output, "Beam center");
        click(&mut app, &mut output, "Resolution rings");
        text_center(&output, "Font scale");
        assert_eq!(
            output
                .shapes
                .iter()
                .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Color"))
                .count(),
            2
        );
        // Collapse the other sections so the full ruler grid fits in the dialog.
        click(&mut app, &mut output, "Resolution rings");
        click(&mut app, &mut output, "Beam center");
        let mode = app.right_drag;
        click(&mut app, &mut output, "Ruler");
        assert_eq!(app.right_drag, mode);
        for label in ["Color", "Width", "Font scale", "Offset"] {
            text_center(&output, label);
        }
        assert!(app.overlays.show_beam_center && !app.overlays.show_resolution_rings);
    }

    #[test]
    fn compact_sidebar_titles_leave_room_for_contents() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.show_browser = true;
        app.show_inspector = true;
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.)));
        let mut run = || {
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, ..Default::default() }, |ui| {
                app.show_layout(ui);
            })
        };
        run();
        let output = run();
        let browser = text_center(&output, "Browser");
        let inspector = text_center(&output, "Inspector");
        assert!(browser.x < 100. && inspector.x > 540.);
        assert!(browser.y < 60. && inspector.y < 60.);
        assert!(text_center(&output, "Contrast").y < 100.);
    }

    #[test]
    fn menu_edges_tools_drag_selector_and_status_zoom() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        let image = crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(64, 64, &[1; 4096])).unwrap();
        app.on_new_frame(std::sync::Arc::new(image));
        let mut frame = eframe::Frame::_new_kittest();
        let mut run = |app: &mut PumpkinApp, events| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366., 768.)));
            crate::run_test_ui(&ctx, egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                app.ui(ui, &mut frame)
            })
        };
        run(&mut app, vec![]);
        let output = run(&mut app, vec![]);
        assert!(text_center(&output, "Browser").x < 100.);
        assert!(text_center(&output, "Inspector").x > 1266.);
        let mut click = |app: &mut PumpkinApp, label: &str| {
            let pos = text_center(&run(app, vec![]), label);
            run(app, vec![egui::Event::PointerMoved(pos), press(pos, true)]);
            run(app, vec![press(pos, false)]);
            run(app, vec![]);
        };
        click(&mut app, "Browser");
        assert!(app.show_browser && app.show_inspector);
        click(&mut app, "Inspector");
        assert!(app.show_browser && !app.show_inspector);
        click(&mut app, "Browser");
        assert!(!app.show_browser && !app.show_inspector);
        let zoom = format!("{:.1}%", app.view.zoom * 100.);
        click(&mut app, &zoom);
        click(&mut app, "Actual size");
        assert_eq!(app.view.zoom, 1.);
        // Keep the Inspector closed so its Foreground slider cannot be mistaken for the menu item.
        for mode in [RightDrag::Ruler, RightDrag::LineProfile, RightDrag::Off, RightDrag::Foreground] {
            click(&mut app, "Tools");
            click(&mut app, "Right-drag");
            click(&mut app, mode.label());
            assert_eq!(app.right_drag, mode);
        }
    }

    #[test]
    fn narrow_menu_keeps_monitor_visible_without_drag_selector() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.connected = true;
        app.monitor_hold = true;
        app.frame_error = Some("test".into());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let output = crate::run_test_ui(&ctx, input, |ui| {
                egui::Panel::top("test").show(ui, |ui| app.menus(ui));
            });
            let mut last = 0.;
            assert!(
                !output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("Foreground")))
            );
            for label in ["Menu", "Go live", "Paused", "Frame unavailable"] {
                let pos = text_center(&output, label);
                assert!(screen.contains(pos) && pos.x > last && pos.y < 32., "{label} {pos:?}");
                last = pos.x;
            }
        }
    }

    #[test]
    fn panels_and_timeline_leave_room_for_the_image() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 1800));
        let mut frame = eframe::Frame::_new_kittest();
        for (width, height) in [(640., 480.), (1366., 768.), (1920., 1080.), (2560., 1440.)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            for (browser, inspector) in [(true, true), (false, true), (true, false), (false, false)] {
                app.show_browser = browser;
                app.show_inspector = inspector;
                for _ in 0..3 {
                    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    let _ = crate::run_test_ui(&ctx, input, |root| app.ui(root, &mut frame));
                }
                let rect = app.last_viewport_rect;
                assert_eq!(rect.left() > 150., browser);
                assert_eq!(width - rect.right() > 150., inspector);
                assert!(
                    rect.top() < 35. && rect.width() > (width - 600.).max(200.) && rect.height() > height - 155.,
                    "{rect:?}"
                );
                assert!(height - rect.bottom() > 40.);
            }
        }
    }
}
