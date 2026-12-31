use super::{PumpkinApp, RightDrag, tour::Step};
use crate::contrast::{auto_contrast, auto_contrast_region};
use crate::image_render::Colormap;
use egui::Ui;
use std::sync::Arc;

impl PumpkinApp {
    pub(super) fn show_inspector_panel(&mut self, ui: &mut Ui) {
        ui.heading("Interaction");
        let interaction = ui.horizontal_wrapped(|ui| {
            ui.label("Right-drag");
            self.drag_selector(ui);
        });
        self.spotlight(Step::Interaction, ui, interaction.response.rect);
        match self.right_drag {
            RightDrag::Ruler => {
                ui.horizontal(|ui| {
                    ui.label(format!("Measurements: {}", self.ruler.count()));
                    self.ruler.controls(ui);
                });
            }
            RightDrag::LineProfile => {
                ui.menu_button("Profile settings…", |ui| self.profile_controls(ui));
            }
            _ => {}
        }
        ui.separator();
        let contrast = ui.heading("Contrast");
        self.histogram(ui);
        let apply = ui.horizontal_wrapped(|ui| {
            ui.label("Apply once");
            if ui
                .add_enabled(self.frame.is_some(), egui::Button::new("Full image"))
                .on_disabled_hover_text("Load an image to adjust contrast")
                .on_hover_text("Set contrast once using all pixels in the image")
                .clicked()
            {
                self.adjust_contrast(false);
            }
            if ui
                .add_enabled(self.frame.is_some(), egui::Button::new("Visible area"))
                .on_disabled_hover_text("Load an image to adjust contrast")
                .on_hover_text("Set contrast once using only the visible area")
                .clicked()
            {
                self.adjust_contrast(true);
            }
        });
        self.spotlight(Step::Contrast, ui, contrast.rect.union(apply.response.rect));
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.contrast.auto, "On new frame")
                .on_hover_text("Recalculate contrast whenever a new frame loads");
            ui.checkbox(&mut self.auto_region, "On pan or zoom")
                .on_hover_text("Use the visible area after navigating the image");
        });
        ui.add_space(4.0);
        let frame_max = self.effective_saturation() as f32;
        ui.add_enabled(
            !self.contrast.auto,
            crate::numeric::slider(
                &mut self.contrast.vmax,
                (self.contrast.vmin + 1.0).min(frame_max)..=frame_max,
                "Foreground",
                Some(0.1),
                true,
            ),
        )
        .on_disabled_hover_text("Turn off “On new frame” to adjust contrast manually")
        .on_hover_text("Pixel value mapped to the brightest colour (white point); capped by the saturation threshold");

        let palette = egui::ComboBox::from_label("Colormap")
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
        self.spotlight(Step::Palette, ui, palette.rect.union(rect));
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
        let header = ui.collapsing("Overlays", |ui| self.overlay_settings(ui));
        self.spotlight(Step::Overlays, ui, header.header_response.rect);
        let header = ui.collapsing("Profiles", |ui| self.profile_settings(ui));
        self.spotlight(Step::Profiles, ui, header.header_response.rect);
        self.metadata_section(ui);
    }

    fn drag_selector(&mut self, ui: &mut Ui) {
        ui.menu_button(format!("{} ⏷", self.right_drag.label()), |ui| {
            for mode in [RightDrag::Foreground, RightDrag::Ruler, RightDrag::LineProfile, RightDrag::Off] {
                if ui.selectable_value(&mut self.right_drag, mode, mode.label()).clicked() {
                    ui.close();
                }
            }
            if self.right_drag == RightDrag::Ruler {
                ui.separator();
                self.ruler.controls(ui);
            }
        })
        .response
        .on_hover_text("Choose the right-drag action over the image. Hold F and left-drag for Foreground in any mode.");
    }

    pub(super) fn profile_settings(&mut self, ui: &mut Ui) {
        settings_group(ui, |ui| {
            collapsible_settings(
                ui,
                "Integral Projection",
                &mut self.overlays.show_projections,
                "Plot row and column intensities for the visible area (Ctrl+I)",
                |ui| {
                    ui.checkbox(&mut self.overlays.projections_log, "Logarithmic scale")
                        .on_hover_text("Make weak peaks easier to see alongside strong peaks");
                    ui.checkbox(&mut self.overlays.projections_mean, "Show mean instead of sum")
                        .on_hover_text("Average the visible intensities in each row and column");
                },
            );
            egui::Color32::from_rgb(255, 190, 60)
        });
        ui.add_space(6.);
        settings_group(ui, |ui| {
            let mut active = self.right_drag == RightDrag::LineProfile;
            collapsible_settings(
                ui,
                "Line Profile",
                &mut active,
                "Assign right-drag to Line Profile. Uncheck to return to Foreground.",
                |ui| {
                    ui.small("Enable Line Profile and right-drag to sample intensities.");
                    self.profile_controls(ui);
                },
            );
            self.right_drag.toggle(RightDrag::LineProfile, active);
            egui::Color32::from_rgb(100, 210, 255)
        });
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
        let frame_max = self.effective_saturation() as f32;
        let vmin_max = (self.contrast.vmax - 1.0).clamp(0.0, frame_max);
        ui.add_enabled(
            !self.contrast.auto,
            crate::numeric::slider(&mut self.contrast.vmin, 0.0..=vmin_max, "Background", Some(0.1), true),
        )
        .on_disabled_hover_text("Turn off “On new frame” to adjust contrast manually")
        .on_hover_text("Pixel value mapped to the darkest colour (black point)");
        ui.add(crate::numeric::slider(&mut self.contrast.gamma_correction, 1.0..=10.0, "Gamma", Some(0.1), false))
            .on_hover_text("Gamma correction applied after the colormap");
        ui.collapsing("Downsampling", |ui| {
            let mode = &mut self.contrast.downsampling;
            egui::ComboBox::from_id_salt("downsampling").selected_text(mode.label()).show_ui(ui, |ui| {
                for option in crate::image_render::Downsampling::ALL {
                    ui.selectable_value(mode, option, option.label()).on_hover_text(option.hint());
                }
            });
            ui.small(mode.hint());
        });
        // Saturation override
        let sat_changed = ui
            .horizontal(|ui| {
                let before = (self.saturation_override_enabled, self.saturation_override_value);
                ui.checkbox(&mut self.saturation_override_enabled, "Force saturation").on_hover_text(
                    "Override the detector-reported saturation threshold used to clip overflowed pixels",
                );
                ui.add_enabled(
                    self.saturation_override_enabled,
                    crate::numeric::entry(&mut self.saturation_override_value, 1..=u16::MAX),
                )
                .on_disabled_hover_text("Enable Force saturation to set a custom threshold")
                .on_hover_text("Saturation threshold (counts); pixels at or above this render as black");
                (self.saturation_override_enabled, self.saturation_override_value) != before
            })
            .inner;
        if sat_changed {
            self.image_texture = crate::image_render::ImageTexture::default();
            let sat = self.effective_saturation();
            if let Some(ref mut frame) = self.frame {
                Arc::make_mut(frame).saturation_value = sat;
                self.profile_analysis = None;
            }
        }

        ui.checkbox(&mut self.contrast.histogram_log, "Log bins")
            .on_hover_text("Scale histogram bar heights logarithmically (display only, does not affect the image)");
        ui.add(crate::numeric::slider(&mut self.contrast.histogram_bins, 32..=512, "Bins", Some(32.), false))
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
            |_| {},
        );
        ui.add_space(6.0);
        overlay_group(
            ui,
            "Resolution rings",
            &mut overlays.show_resolution_rings,
            &mut overlays.ring_color,
            &mut overlays.ring_stroke_width,
            Some(&mut overlays.ring_font_scale),
            |_| {},
        );
        ui.add_space(6.0);
        let mut measuring = self.right_drag == RightDrag::Ruler;
        self.ruler.settings(ui, self.frame.as_deref(), &mut measuring);
        self.right_drag.toggle(RightDrag::Ruler, measuring);
    }

    fn metadata_section(&mut self, ui: &mut Ui) {
        let id = ui.make_persistent_id("Metadata");
        let mut toggle = false;
        let mut header = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| {
                let label = ui
                    .add(egui::Button::new("Metadata").frame(false))
                    .on_hover_text("Show or hide dataset and detector details");
                self.spotlight(Step::Metadata, ui, label.rect);
                toggle = label.clicked();
                ui.add_enabled_ui(self.frame.is_some(), |ui| {
                    let plain = copy_icon(ui, false).clicked();
                    let json = copy_icon(ui, true).clicked();
                    if let Some(frame) = &self.frame {
                        if plain {
                            ui.ctx().copy_text(metadata_text(frame));
                        }
                        if json {
                            ui.ctx().copy_text(metadata_json(frame));
                        }
                    }
                });
            });
        if toggle {
            header.toggle();
        }
        header.body(|ui| self.metadata(ui));
    }

    fn metadata(&self, ui: &mut Ui) {
        let Some(frame) = &self.frame else {
            ui.label("No image loaded.");
            return;
        };
        let meta = &frame.metadata;
        let groups = metadata_groups(frame);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (title, rows) in groups {
            ui.add_space(4.0);
            ui.strong(title);
            ui.separator();
            egui::Grid::new(("metadata", title))
                .num_columns(2)
                .min_col_width(76.)
                .min_row_height(17.)
                .spacing([8., 2.])
                .show(ui, |ui| {
                    for (label, value) in rows {
                        ui.weak(label);
                        let display =
                            if label == "Collected" { crate::text::collection_date(&value) } else { value.clone() };
                        let response = ui.add(egui::Label::new(egui::RichText::new(display).monospace()).truncate());
                        if label == "Energy" && meta.reported_energy_ev().is_none() {
                            response.on_hover_text("Calculated from the incident wavelength");
                        } else {
                            response.on_hover_text(value);
                        }
                        ui.end_row();
                    }
                });
        }
    }
}

fn copy_icon(ui: &mut Ui, json: bool) -> egui::Response {
    let hint = if json { "Copy metadata as JSON" } else { "Copy metadata as plain text" };
    let size = egui::vec2(if json { 42. } else { 24. }, 22.);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), hint));
    let style = ui.style().interact(&response);
    let painter = ui.painter();
    let color = style.fg_stroke.color;
    if response.hovered() || response.has_focus() {
        painter.rect(rect, 4., style.weak_bg_fill, style.bg_stroke, egui::StrokeKind::Inside);
    }
    let origin = rect.left_center() + egui::vec2(5., -7.);
    let stroke = egui::Stroke::new(1.3_f32, color);
    let feedback = response.id.with("copied");
    let now = ui.input(|i| i.time);
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(feedback, now + 1.2));
    }
    let until = ui.data(|d| d.get_temp::<f64>(feedback)).unwrap_or(0.);
    if until > now {
        painter.add(egui::Shape::line(
            vec![origin + egui::vec2(1., 7.), origin + egui::vec2(5., 11.), origin + egui::vec2(14., 2.)],
            egui::Stroke::new(2.0_f32, super::theme::ACCENT),
        ));
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(until - now));
    } else {
        // Draw overlapping sheets without relying on a copy glyph in the system font.
        painter.add(egui::Shape::line(
            vec![
                origin + egui::vec2(2., 10.),
                origin + egui::vec2(0., 10.),
                origin,
                origin + egui::vec2(9., 0.),
                origin + egui::vec2(9., 2.),
            ],
            stroke,
        ));
        painter.rect_stroke(
            egui::Rect::from_min_size(origin + egui::vec2(4., 4.), egui::vec2(10., 11.)),
            2.,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    if json {
        painter.text(
            rect.right_center() - egui::vec2(4., 0.),
            egui::Align2::RIGHT_CENTER,
            "{}",
            egui::FontId::monospace(13.),
            color,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint)
}

fn metadata_text(frame: &crate::frame::Frame) -> String {
    let mut text = String::new();
    for (title, rows) in metadata_groups(frame) {
        text.push_str(&format!("{title}\n"));
        for (label, value) in rows {
            text.push_str(&format!("{label}\t{value}\n"));
        }
        text.push('\n');
    }
    text
}

fn metadata_json(frame: &crate::frame::Frame) -> String {
    let m = &frame.metadata;
    let value = serde_json::json!({
        "acquisition": {
            "name": m.name_pattern.as_deref().and_then(crate::text::display_name),
            "collected": m.data_collection_date,
            "series_id": m.series_id,
            "image_number": m.image_number,
            "exposure_ms": m.exposure_time.map(|v| v * 1000.),
            "images": m.nimages,
            "triggers": m.ntrigger,
        },
        "beam": {
            "energy_kev": m.energy_ev().map(|v| v / 1000.),
            "wavelength_angstrom": m.wavelength.filter(|w| w.is_finite() && *w > 0.),
        },
        "geometry": {
            "distance_mm": m.detector_distance.map(|v| v * 1000.),
            "beam_center_x_px": m.beam_center_x,
            "beam_center_y_px": m.beam_center_y,
        },
        "detector": {
            "model": m.detector_model,
            "width_px": frame.width,
            "height_px": frame.height,
            "pixel_size_x_um": m.pixel_size_x.map(|v| v * 1e6),
            "pixel_size_y_um": m.pixel_size_y.map(|v| v * 1e6),
        }
    });
    format!("{value:#}")
}

type MetadataGroup = (&'static str, Vec<(&'static str, String)>);

fn metadata_groups(frame: &crate::frame::Frame) -> Vec<MetadataGroup> {
    let m = &frame.metadata;
    let mut acquisition = Vec::new();
    if let Some(name) = m.name_pattern.as_deref().and_then(crate::text::display_name) {
        acquisition.push(("Name", name.to_owned()));
    }
    if let Some(date) = &m.data_collection_date {
        acquisition.push(("Collected", date.clone()));
    }
    if let Some(id) = m.series_id {
        acquisition.push(("Series", id.to_string()));
    }
    if let Some(n) = m.image_number {
        acquisition.push(("Image", n.to_string()));
    }
    if let Some(t) = m.exposure_time {
        acquisition.push(("Exposure", format!("{:.3} ms", t * 1000.)));
    }
    if let Some(n) = m.nimages {
        acquisition.push(("Images", n.to_string()));
    }
    if let Some(n) = m.ntrigger {
        acquisition.push(("Triggers", n.to_string()));
    }

    let mut beam = Vec::new();
    if let Some(e) = m.energy_ev() {
        beam.push(("Energy", format!("{:.3} keV", e / 1000.)));
    }
    if let Some(w) = m.wavelength.filter(|v| v.is_finite() && *v > 0.) {
        beam.push(("Wavelength", format!("{w:.6} Å")));
    }

    let mut geometry = Vec::new();
    if let Some(d) = m.detector_distance {
        geometry.push(("Distance", format!("{:.2} mm", d * 1000.)));
    }
    if let Some(x) = m.beam_center_x {
        geometry.push(("Beam X", format!("{x:.2} px")));
    }
    if let Some(y) = m.beam_center_y {
        geometry.push(("Beam Y", format!("{y:.2} px")));
    }

    let mut detector = Vec::new();
    if let Some(model) = &m.detector_model {
        detector.push(("Model", model.clone()));
    }
    detector.push(("Size", format!("{}×{} px", frame.width, frame.height)));
    if let Some(x) = m.pixel_size_x {
        detector.push(("Pixel X", format!("{:.2} µm", x * 1e6)));
    }
    if let Some(y) = m.pixel_size_y {
        detector.push(("Pixel Y", format!("{:.2} µm", y * 1e6)));
    }

    [("Acquisition", acquisition), ("Beam", beam), ("Geometry", geometry), ("Detector", detector)]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

fn settings_group(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> egui::Color32) {
    let group = egui::Frame::new().inner_margin(egui::Margin { left: 11, ..Default::default() }).show(ui, contents);
    let rect = group.response.rect;
    ui.painter().vline(rect.left() + 1.5, rect.y_range(), egui::Stroke::new(3.0, group.inner));
}

fn collapsible_settings(ui: &mut Ui, title: &str, enabled: &mut bool, hint: &str, body: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("settings", title));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
        .show_header(ui, |ui| {
            ui.checkbox(enabled, egui::RichText::new(title).strong()).on_hover_text(hint);
        })
        .body(body);
}

pub(super) fn overlay_group(
    ui: &mut Ui,
    title: &str,
    visible: &mut bool,
    color: &mut egui::Color32,
    width: &mut f32,
    font_scale: Option<&mut f32>,
    extra: impl FnOnce(&mut Ui),
) {
    settings_group(ui, |ui| {
        collapsible_settings(ui, title, visible, &format!("Show or hide {title}"), |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 120.0).clamp(54.0, 100.0);
            egui::Grid::new(title).num_columns(2).min_col_width(62.0).show(ui, |ui| {
                ui.label("Color");
                ui.color_edit_button_srgba(color).on_hover_text(format!("Change the color of {title}"));
                ui.end_row();
                ui.label("Width");
                ui.add(crate::numeric::slider(width, 0.5..=5.0, "", None, false))
                    .on_hover_text(format!("Adjust line thickness for {title}"));
                ui.end_row();
                if let Some(scale) = font_scale {
                    ui.label("Font scale");
                    ui.add(crate::numeric::slider(scale, 0.5..=3.0, "", None, false))
                        .on_hover_text("Resize the measurement labels");
                    ui.end_row();
                }
            });
            extra(ui);
        });
        color.to_opaque()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_formats_keep_text_readable_and_json_numeric() {
        let mut frame = crate::cbf_loader::decode_cbf(&crate::cbf_loader::tests::make_cbf(2, 1, &[1, 2])).unwrap();
        frame.metadata.wavelength = Some(1.);
        frame.metadata.name_pattern = Some("sample 1.cbf".into());
        frame.metadata.series_id = None;
        let stamp = "2025-01-01T10:23:45.678Z";
        frame.metadata.data_collection_date = Some(stamp.into());
        let json: serde_json::Value = serde_json::from_str(&metadata_json(&frame)).unwrap();
        assert_eq!(json["acquisition"]["collected"], stamp);
        assert!(metadata_text(&frame).contains(&format!("Collected\t{stamp}")));
        assert_eq!(json["acquisition"]["name"], "sample 1.cbf");
        assert!(json["acquisition"]["series_id"].is_null());
        assert_eq!(json["detector"]["width_px"], 2);
        assert_eq!(json["beam"]["energy_kev"], 12.39842);
        assert!(metadata_text(&frame).contains("Energy\t12.398 keV"));
    }
}
