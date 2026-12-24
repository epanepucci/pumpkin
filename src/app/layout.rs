use super::{FileSeries, MonitorStatus, PumpkinApp};
use egui::{Button, Color32, Context, ScrollArea, SidePanel, TopBottomPanel, Ui};
use std::path::PathBuf;

impl PumpkinApp {
    pub(super) fn show_layout(&mut self, ctx: &Context) -> Option<PathBuf> {
        if !self.show_panel {
            return None;
        }
        TopBottomPanel::top("toolbar").show(ctx, |ui| self.toolbar(ui));
        let mut picked = None;
        if self.show_browser
            && let Some(db) = self.data_browser.as_mut()
        {
            SidePanel::left("browser").default_width(260.0).show(ctx, |ui| {
                ui.heading("Data browser");
                ui.separator();
                ScrollArea::vertical().show(ui, |ui| picked = db.show(ui));
            });
        }
        if self.show_inspector {
            SidePanel::right("inspector").default_width(260.0).show(ctx, |ui| {
                TopBottomPanel::bottom("inspector_footer").show_inside(ui, |ui| self.show_panel_footer(ui));
                ScrollArea::vertical().show(ui, |ui| self.show_inspector_panel(ui));
            });
        }
        if self.file_series.as_ref().is_some_and(|s| s.len() > 1) {
            TopBottomPanel::bottom("frames").show(ctx, |ui| self.file_timeline(ui));
        } else if self.connected && !self.monitor_image_ids.is_empty() && self.file_series.is_none() {
            TopBottomPanel::bottom("history").show(ctx, |ui| self.monitor_timeline(ui));
        }
        picked
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 25.0;
            if self.data_browser.is_some() {
                ui.toggle_value(&mut self.show_browser, "Browser");
            }
            ui.toggle_value(&mut self.show_inspector, "Inspector");
            ui.separator();
            if ui.button("Open…").on_hover_text("Open HDF5 or CBF (Ctrl+O)").clicked() {
                self.open_hdf5_dialog();
            }
            ui.add_enabled_ui(self.frame.is_some(), |ui| {
                if ui.button("Save PNG").clicked() {
                    self.save_png();
                }
                if ui.button("Copy").clicked() {
                    self.copy_image(ui.ctx());
                }
                ui.separator();
                if ui.button("Fit").clicked()
                    && let Some(f) = &self.frame
                {
                    self.view.fit_to(f.width as f32, f.height as f32, self.last_viewport_rect);
                }
                if ui.button("1:1").clicked() {
                    self.view.zoom_to_one(self.last_viewport_rect);
                }
                ui.toggle_value(&mut self.overlays.show_resolution_rings, "Rings");
                ui.toggle_value(&mut self.overlays.show_beam_center, "Center").on_hover_text("Beam center");
                ui.toggle_value(&mut self.overlays.show_projections, "Profiles");
            });
            if ui.button("Actions…").clicked() {
                self.show_actions = true;
            }
            if ui.button("?").clicked() {
                self.show_help = true;
            }
            ui.separator();
            self.monitor_status(ui);
            if let Some(message) = &self.frame_error {
                ui.colored_label(Color32::LIGHT_RED, "Frame unavailable").on_hover_text(message);
            } else if self.awaiting.is_some() || self.history_request.is_some() {
                ui.spinner();
            }
        });
    }

    fn monitor_status(&mut self, ui: &mut Ui) {
        if !self.connected {
            ui.label(if self.file_series.is_some() { "File" } else { "Disconnected" });
            if ui.button("Connect…").clicked() {
                self.show_actions = true;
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
        ui.colored_label(color, label).on_hover_text(&self.dcu_url);
        if self.on_demand_active || self.monitor_hold || self.interaction_paused() {
            if ui.button("Go live").clicked() {
                self.stop_movie_and_resume_monitoring();
            }
        } else if ui.button("Pause").clicked() {
            self.monitor_hold = true;
        }
        if ui.button("Disconnect").clicked() {
            self.disconnect();
        }
    }

    fn file_timeline(&mut self, ui: &mut Ui) {
        let Some(series) = &self.file_series else { return };
        let total = series.len();
        let mut grouping = self.hdf5_grouping;
        let mut index = self.frame_index;
        let mut toggle = false;
        ui.horizontal_wrapped(|ui| {
            let mut pos = index / grouping;
            transport(ui, &mut pos, total.div_ceil(grouping));
            index = pos * grouping;
            match series {
                FileSeries::Cbf(s) => {
                    ui.label(format!("CBF #{}  ({}/{total})", s.files[index].0, index + 1));
                }
                FileSeries::Hdf5(..) => {
                    let end = (index + grouping).min(total) - 1;
                    let text = if grouping == 1 { format!("Frame {index}") } else { format!("Frames {index}–{end}") };
                    ui.label(format!("{text}  /  {total} total")).on_hover_text("Frame indices start at 0");
                    ui.label("Group");
                    ui.add(egui::DragValue::new(&mut grouping).range(1..=total).speed(0.1));
                }
            }
            toggle = ui
                .add_enabled(!self.connected, Button::new(if self.movie_playing { "Stop" } else { "Play" }))
                .clicked();
            ui.add(egui::DragValue::new(&mut self.movie_fps).range(0.5..=60.0).speed(0.1).suffix(" fps"));
        });
        let mut pos = index / grouping;
        scrubber(ui, &mut pos, total.div_ceil(grouping));
        index = pos * grouping;
        if index != self.frame_index || grouping != self.hdf5_grouping {
            self.hdf5_grouping = grouping;
            self.frame_index = index;
            self.request_frame(index);
        }
        if toggle {
            self.toggle_movie();
        }
    }

    fn monitor_timeline(&mut self, ui: &mut Ui) {
        let ids = &self.monitor_image_ids;
        let mut pos = ids.iter().position(|id| Some(*id) == self.monitor_selected_id).unwrap_or(ids.len() - 1);
        let old = pos;
        ui.horizontal_wrapped(|ui| {
            transport(ui, &mut pos, ids.len());
            ui.label(format!("Series {}    Image", self.monitor_series_id.unwrap_or_default()));
            egui::ComboBox::from_id_salt("monitor_id").selected_text(ids[pos].to_string()).show_ui(ui, |ui| {
                for (i, id) in ids.iter().enumerate().rev() {
                    ui.selectable_value(&mut pos, i, id.to_string());
                }
            });
            ui.label(format!("{} images", ids.len()));
        });
        scrubber(ui, &mut pos, ids.len());
        if pos != old {
            let id = ids[pos];
            self.monitor_selected_id = Some(id);
            self.on_demand_active = true;
            self.fetch_monitor_frame_on_demand(id);
        }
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
        if ui.add_enabled(*pos != target, Button::new(label)).on_hover_text(hint).clicked() {
            *pos = target;
        }
    }
}

fn scrubber(ui: &mut Ui, pos: &mut usize, count: usize) {
    ui.spacing_mut().slider_width = ui.available_width();
    ui.add_enabled(count > 1, egui::Slider::new(pos, 0..=count - 1).show_value(false));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App;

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

    #[test]
    fn panels_and_timeline_leave_room_for_the_image() {
        let ctx = Context::default();
        let mut app = test_app(&ctx);
        app.file_series = Some(FileSeries::Hdf5("test.h5".into(), 1800));
        let mut frame = eframe::Frame::_new_kittest();
        for (width, height) in [(1366., 768.), (1920., 1080.), (2560., 1440.)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            for (browser, inspector) in [(true, true), (false, true), (true, false), (false, false)] {
                app.show_browser = browser;
                app.show_inspector = inspector;
                for _ in 0..3 {
                    let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                    let _ = ctx.run(input, |ctx| app.update(ctx, &mut frame));
                }
                let rect = app.last_viewport_rect;
                assert_eq!(rect.left() > 150., browser);
                assert_eq!(width - rect.right() > 150., inspector);
                assert!(rect.width() > width - 600. && rect.height() > height - 155., "{rect:?}");
                assert!(height - rect.bottom() > 40.);
            }
        }
    }
}
