use super::PumpkinApp;
use crate::contrast::{auto_contrast, auto_contrast_region};
use crate::image_render::Colormap;
use egui::Ui;
use std::sync::Arc;

impl PumpkinApp {
    pub(super) fn show_inspector_panel(&mut self, ui: &mut Ui) {
        ui.heading("Contrast");
        self.histogram(ui);
        ui.horizontal_wrapped(|ui| {
            ui.label("Apply once");
            if ui.add_enabled(self.frame.is_some(), egui::Button::new("Full image")).clicked() {
                self.adjust_contrast(false);
            }
            if ui.add_enabled(self.frame.is_some(), egui::Button::new("Visible area")).clicked() {
                self.adjust_contrast(true);
            }
        });
        ui.checkbox(&mut self.contrast.auto, "Auto on each new frame");
        ui.checkbox(&mut self.auto_region, "Auto after pan or zoom")
            .on_hover_text("Use the visible area after navigating the image");
        ui.add_space(4.0);
        let frame_max = self.effective_saturation() as f32;
        let vmin_max = (self.contrast.vmax - 1.0).clamp(0.0, frame_max);
        ui.add_enabled(
            !self.contrast.auto,
            egui::Slider::new(&mut self.contrast.vmin, 0.0..=vmin_max)
                .logarithmic(true)
                .smallest_positive(1.0)
                .fixed_decimals(1)
                .text("Background"),
        )
        .on_hover_text("Pixel value mapped to the darkest colour (black point)");
        ui.add_enabled(
            !self.contrast.auto,
            egui::Slider::new(&mut self.contrast.vmax, (self.contrast.vmin + 1.0).min(frame_max)..=frame_max)
                .logarithmic(true)
                .smallest_positive(1.0)
                .fixed_decimals(1)
                .text("Foreground"),
        )
        .on_hover_text("Pixel value mapped to the brightest colour (white point); capped by the saturation threshold");
        ui.add(egui::Slider::new(&mut self.contrast.gamma_correction, 1.0..=10.0).step_by(0.1).text("Gamma"))
            .on_hover_text("Gamma correction applied after the colormap");

        egui::ComboBox::from_label("Colormap")
            .selected_text(self.contrast.colormap.label())
            .show_ui(ui, |ui| {
                for &cmap in Colormap::ALL {
                    ui.selectable_value(&mut self.contrast.colormap, cmap, cmap.label());
                }
            })
            .response
            .on_hover_text("Colour palette used to render pixel intensities");

        // Colormap preview bar — full panel width, 1 px per sample.
        let bar_height = 16.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), bar_height), egui::Sense::hover());
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let n = rect.width().ceil() as usize;
            let gamma = self.contrast.gamma_correction;
            let att = |c: u8| -> u8 { ((c as f32 / 255.0).powf(gamma) * 255.0).round() as u8 };
            for i in 0..n {
                let t = i as f32 / (n.saturating_sub(1)) as f32;
                let [r, g, b] = self.contrast.colormap.apply(t);
                let (r, g, b) = (att(r), att(g), att(b));
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left() + i as f32, rect.top()),
                        egui::pos2(rect.left() + i as f32 + 1.0, rect.bottom()),
                    ),
                    0.0,
                    egui::Color32::from_rgb(r, g, b),
                );
            }
        }

        ui.add_space(4.0);
        ui.collapsing("Advanced contrast", |ui| self.advanced_contrast(ui));
        ui.separator();
        ui.collapsing("Overlays", |ui| self.overlay_settings(ui));
        ui.collapsing("Intensity profiles", |ui| {
            ui.checkbox(&mut self.overlays.show_projections, "Show profiles")
                .on_hover_text("Plot column and row intensities for the visible region (Ctrl+I)");
            ui.checkbox(&mut self.overlays.projections_log, "Logarithmic scale");
            ui.checkbox(&mut self.overlays.projections_mean, "Show mean instead of sum");
        });
        ui.collapsing("Metadata", |ui| self.metadata(ui));
    }

    pub(super) fn adjust_contrast(&mut self, visible: bool) {
        if let Some(frame) = &self.frame {
            (self.contrast.vmin, self.contrast.vmax) = if visible {
                auto_contrast_region(frame, &self.view, self.last_viewport_rect)
            } else {
                auto_contrast(frame)
            };
        }
    }

    fn advanced_contrast(&mut self, ui: &mut Ui) {
        // Saturation override
        let sat_changed = ui
            .horizontal(|ui| {
                let before = (self.saturation_override_enabled, self.saturation_override_value);
                ui.checkbox(&mut self.saturation_override_enabled, "Force saturation").on_hover_text(
                    "Override the detector-reported saturation threshold used to clip overflowed pixels",
                );
                ui.add_enabled(
                    self.saturation_override_enabled,
                    egui::DragValue::new(&mut self.saturation_override_value).range(1..=u16::MAX),
                )
                .on_hover_text("Saturation threshold (counts); pixels at or above this render as black");
                (self.saturation_override_enabled, self.saturation_override_value) != before
            })
            .inner;
        if sat_changed {
            self.image_texture = crate::image_render::ImageTexture::default();
            let sat = self.effective_saturation();
            if let Some(ref mut frame) = self.frame {
                Arc::make_mut(frame).saturation_value = sat;
            }
        }

        ui.checkbox(&mut self.contrast.histogram_log, "Log bins")
            .on_hover_text("Scale histogram bar heights logarithmically (display only, does not affect the image)");
        ui.add(egui::Slider::new(&mut self.contrast.histogram_bins, 32..=512).step_by(32.0).text("Bins"))
            .on_hover_text("Number of histogram bins");
    }

    pub(super) fn overlay_settings(&mut self, ui: &mut Ui) {
        let overlays = &mut self.overlays;
        overlay_group(
            ui,
            "Beam center",
            &mut overlays.show_beam_center,
            &mut overlays.beam_center_color,
            &mut overlays.beam_center_stroke_width,
            None,
        );
        ui.add_space(6.0);
        overlay_group(
            ui,
            "Resolution rings",
            &mut overlays.show_resolution_rings,
            &mut overlays.ring_color,
            &mut overlays.ring_stroke_width,
            Some(&mut overlays.ring_font_scale),
        );
    }

    fn metadata(&self, ui: &mut Ui) {
        if let Some(ref frame) = self.frame {
            let meta = &frame.metadata;
            egui::Grid::new("meta_grid").num_columns(2).show(ui, |ui| {
                macro_rules! row {
                    ($label:expr, $val:expr) => {
                        ui.label($label);
                        ui.add(egui::Label::new(egui::RichText::new($val).monospace()).truncate());
                        ui.end_row();
                    };
                }
                row!("Size", format!("{}×{}", frame.width, frame.height));
                row!("Beam X", meta.beam_center_x.map_or("-".into(), |v| format!("{v:.1} px")));
                row!("Beam Y", meta.beam_center_y.map_or("-".into(), |v| format!("{v:.1} px")));
                row!("Distance", meta.detector_distance.map_or("-".into(), |v| format!("{:.1} mm", v * 1000.0)));
                row!("Wavelength", meta.wavelength.map_or("-".into(), |v| format!("{v:.4} Å")));
                row!("Energy", meta.incident_energy.map_or("-".into(), |v| format!("{:.3} keV", v / 1000.0)));
                row!("Exposure", meta.exposure_time.map_or("-".into(), |v| format!("{v:.4} s")));
                if let Some(n) = meta.nimages {
                    row!("# images", n.to_string());
                }
                if let Some(n) = meta.ntrigger {
                    row!("# triggers", n.to_string());
                }
                if let Some(n) = meta.image_number {
                    row!("Image #", n.to_string());
                }
                if let Some(ref p) = meta.name_pattern {
                    if let Some(name) = crate::text::display_name(p) {
                        row!("Name", name.to_string());
                    }
                }
                if let Some(ref d) = meta.data_collection_date {
                    row!("Collect date", d.clone());
                }
            });
        } else {
            ui.label("No image loaded.");
        }
    }
}

fn overlay_group(
    ui: &mut Ui,
    title: &str,
    visible: &mut bool,
    color: &mut egui::Color32,
    width: &mut f32,
    font_scale: Option<&mut f32>,
) {
    let group = egui::Frame::new().inner_margin(egui::Margin { left: 11, ..Default::default() }).show(ui, |ui| {
        ui.checkbox(visible, egui::RichText::new(title).strong());
        let indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        egui::Frame::new().inner_margin(egui::Margin { left: indent as i8, ..Default::default() }).show(ui, |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 120.0).clamp(54.0, 100.0);
            egui::Grid::new(title).num_columns(2).min_col_width(62.0).show(ui, |ui| {
                ui.label("Color");
                ui.color_edit_button_srgba(color);
                ui.end_row();
                ui.label("Width");
                ui.add(egui::Slider::new(width, 0.5..=5.0));
                ui.end_row();
                if let Some(scale) = font_scale {
                    ui.label("Font scale");
                    ui.add(egui::Slider::new(scale, 0.5..=3.0));
                    ui.end_row();
                }
            });
        });
    });
    let rect = group.response.rect;
    ui.painter().vline(rect.left() + 1.5, rect.y_range(), egui::Stroke::new(3.0_f32, color.to_opaque()));
}
