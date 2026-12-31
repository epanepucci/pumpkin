use super::{PumpkinApp, inspector::overlay_group, theme};
use crate::{numeric, png_export::scaled_size};
use egui::{RichText, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    #[default]
    General,
    Overlays,
    Analysis,
    Export,
    Remote,
}

pub(super) fn heading(ui: &mut Ui, title: &str) {
    ui.heading(RichText::new(title).color(theme::ACCENT).strong());
}

impl PumpkinApp {
    pub(super) fn preferences(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (Tab::General, "General"),
                (Tab::Overlays, "Overlays"),
                (Tab::Analysis, "Analysis"),
                (Tab::Export, "Export"),
                (Tab::Remote, "Remote"),
            ] {
                ui.selectable_value(&mut self.preferences_tab, tab, label);
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt(self.preferences_tab).auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(4.);
            ui.spacing_mut().slider_width = (ui.available_width() - 190.).clamp(60., 180.);
            match self.preferences_tab {
                Tab::General => self.general_settings(ui),
                Tab::Overlays => self.overlay_preferences(ui),
                Tab::Analysis => self.analysis_settings(ui),
                Tab::Export => self.export_settings(ui),
                Tab::Remote => self.remote_settings(ui),
            }
        });
    }

    fn general_settings(&mut self, ui: &mut Ui) {
        heading(ui, "Viewport");
        ui.horizontal(|ui| {
            ui.label("Wheel zoom speed");
            ui.add(numeric::slider(&mut self.zoom_input.wheel_speed, 0.001..=0.1, "", Some(0.001), false))
                .on_hover_text("Higher values zoom faster with the mouse wheel");
        });
        ui.checkbox(&mut self.show_tooltip, "Show pixel tooltip")
            .on_hover_text("Show pixel coordinates and intensity under the pointer");
        ui.separator();
        heading(ui, "Touchpad");
        ui.horizontal(|ui| {
            ui.label("Zoom sensitivity");
            ui.add(numeric::slider(&mut self.zoom_input.swipe_speed, 0.001..=0.1, "", Some(0.001), false))
                .on_hover_text("Set the zoom speed of two-finger vertical swipes");
        });
        ui.checkbox(&mut self.zoom_input.invert_swipe, "Invert zoom direction")
            .on_hover_text("Reverse two-finger swipe zoom without changing wheel or pinch zoom");
        ui.checkbox(&mut self.zoom_input.pinch, "Pinch to zoom")
            .on_hover_text("Use native pinch gestures when the system reports them");
        ui.small("Double-tap, hold and drag to pan. Hold F for Foreground, R for Ruler or L for Line Profile.");
        if let Some(db) = self.data_browser.as_mut() {
            ui.separator();
            heading(ui, "Browser");
            let mut max = db.recent_max();
            ui.horizontal(|ui| {
                ui.label("Recent scans kept");
                ui.add(numeric::entry(&mut max, 0..=200))
                    .on_hover_text("Maximum number of monitored scans in the recent list");
            });
            ui.small("Lowering this limit removes older entries from the saved history.");
            if max != db.recent_max() {
                db.set_recent_max(max);
            }
        }
    }

    fn overlay_preferences(&mut self, ui: &mut Ui) {
        heading(ui, "Overlay appearance");
        ui.small("Use View to show the beam center and resolution rings. Enable Ruler in Statistics and Tools.");
        ui.add_space(6.);
        let overlays = &mut self.overlays;
        overlay_group(
            ui,
            "Beam center",
            &mut overlays.beam_center_color,
            &mut overlays.beam_center_stroke_width,
            None,
            |_| {},
        );
        ui.add_space(6.0);
        overlay_group(
            ui,
            "Resolution rings",
            &mut overlays.ring_color,
            &mut overlays.ring_stroke_width,
            Some(&mut overlays.ring_font_scale),
            |_| {},
        );
        ui.add_space(6.0);
        let style = &mut self.ruler.style;
        overlay_group(ui, "Ruler", &mut style.color, &mut style.width, Some(&mut style.font_scale), |ui| {
            ui.label("Offset");
            ui.add(numeric::slider(&mut style.offset, 12.0..=90.0, "", Some(1.), false))
                .on_hover_text("Distance between the endpoints and dimension line in screen points");
            ui.end_row();
        });
    }

    fn analysis_settings(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 3.;
        heading(ui, "Integral Projection");
        ui.checkbox(&mut self.overlays.projections_log, "Logarithmic scale")
            .on_hover_text("Make weak peaks easier to see alongside strong peaks");
        ui.checkbox(&mut self.overlays.projections_mean, "Show mean instead of sum")
            .on_hover_text("Average the visible intensities in each row and column");
        ui.separator();
        heading(ui, "Line Profile");
        self.profile_controls(ui);
    }

    fn export_settings(&mut self, ui: &mut Ui) {
        heading(ui, "Image area");
        ui.checkbox(&mut self.visible_only, "Only visible pixels")
            .on_hover_text("Crop both outputs to the visible part of the detector before scaling");
        ui.small(if self.visible_only {
            "Save and copy the part of the image currently in view."
        } else {
            "Save and copy the full detector frame at any zoom."
        });
        ui.separator();
        heading(ui, "Output size");
        let source = self.frame.as_ref().map(|frame| {
            self.output_crop(frame).map(|crop| match crop {
                Some(c) => (c.width(), c.height()),
                None => (frame.width, frame.height),
            })
        });
        egui::Grid::new("export_scales").num_columns(2).spacing([12., 6.]).show(ui, |ui| {
            for (label, scale) in [("Save PNG", &mut self.save_scale), ("Clipboard", &mut self.copy_scale)] {
                ui.label(label);
                ui.add(numeric::slider(scale, 10..=100, "%", Some(10.), false))
                    .on_hover_text("Percentage of the selected image width and height");
                ui.end_row();
                if let Some(Ok((w, h))) = source {
                    let (width, height) = scaled_size(w, h, *scale);
                    ui.label("");
                    ui.monospace(format!("{width} × {height} px"));
                    ui.end_row();
                }
            }
        });
        match source {
            None => {
                ui.small("Open an image to preview output dimensions.");
            }
            Some(Err(reason)) => {
                ui.small(format!("Output size unavailable because {reason}."));
            }
            Some(Ok(_)) => {}
        }
    }

    fn remote_settings(&mut self, ui: &mut Ui) {
        heading(ui, "Commands file");
        let mut enabled = self.commands_file_enabled;
        if ui
            .checkbox(&mut enabled, "Watch for new commands")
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
            let old_interval = self.commands_file_poll_interval_ms;
            ui.horizontal(|ui| {
                ui.add(numeric::entry(&mut self.commands_file_poll_interval_ms, 50..=60_000))
                    .on_hover_text("Time between checks for new commands");
                ui.label("ms");
            });
            ui.end_row();
            if (path_resp.lost_focus() || old_interval != self.commands_file_poll_interval_ms)
                && self.commands_file_enabled
            {
                self.restart_commands_file_watcher();
            }
        });
    }
}
