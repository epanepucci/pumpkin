use super::{FileSeries, PumpkinApp};
use crate::rotation::Rotation;
use egui::{Context, Key};

pub(super) fn frame_label(series: &FileSeries, i: usize, group: usize) -> String {
    match series {
        FileSeries::Cbf(s) => format!("CBF #{}", s.files[i].0),
        FileSeries::Hdf5(_, n) if group > 1 => format!("Frames {i}–{}", (i + group).min(*n) - 1),
        _ => format!("Frame {i}"),
    }
}

pub(super) fn preview(series: &FileSeries, rotation: Option<&Rotation>, index: usize, group: usize) -> String {
    let i = index / group * group;
    let mut text = frame_label(series, i, group);
    if let Some(r) = rotation {
        text.push_str(" · ");
        text.push_str(&r.label(i));
    }
    text
}

fn destination(
    series: &FileSeries,
    rotation: Option<&Rotation>,
    current: usize,
    angle_mode: bool,
    input: &str,
) -> Result<usize, &'static str> {
    let input = input.trim();
    let relative = !angle_mode && input.starts_with(['+', '-']);
    let suffix = input.strip_suffix(['°', 'd', 'D']);
    if angle_mode || suffix.is_some() {
        let r = rotation.ok_or("No rotation data for this series")?;
        let value = suffix.unwrap_or(input).trim();
        let mut degrees = value.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or("Enter an angle in degrees")?;
        if relative {
            degrees += r.start(current);
        }
        return r.locate(degrees, current).ok_or("No image covers this angle");
    }
    if relative {
        let delta = input.parse::<isize>().map_err(|_| "Enter a signed frame count")?;
        return current.checked_add_signed(delta).filter(|&i| i < series.len()).ok_or("Outside the series");
    }
    let n = input.parse::<usize>().map_err(|_| "Enter a frame number or an angle ending in d or °")?;
    match series {
        FileSeries::Cbf(s) => s.files.binary_search_by_key(&n, |f| f.0).map_err(|_| "CBF image number not found"),
        FileSeries::Hdf5(_, total) => (n < *total).then_some(n).ok_or("Frame index outside the series"),
    }
}

impl PumpkinApp {
    pub(super) fn goto_frame(&mut self, ctx: &Context) {
        let Some(series) = &self.file_series else {
            self.show_goto_frame = false;
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut target = None;
        let rotation = self.rotation.as_ref();
        egui::Window::new("Go to").collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
            ui.set_width(310.);
            ui.horizontal(|ui| {
                let frame = ui.selectable_value(&mut self.goto_angle, false, "Frame");
                let angle = ui
                    .add_enabled(rotation.is_some(), egui::Button::selectable(self.goto_angle, "Angle"))
                    .on_disabled_hover_text("No rotation metadata for this series");
                if angle.clicked() {
                    self.goto_angle = true;
                }
                if frame.clicked() || angle.clicked() {
                    self.goto_frame_needs_focus = true;
                }
            });
            if self.goto_angle
                && let Some(r) = rotation
            {
                ui.label(format!("Angle in degrees · {:.4}° to {:.4}°", r.bounds.0, r.bounds.1));
            } else {
                ui.label(if matches!(series, FileSeries::Cbf(_)) {
                    "CBF image number"
                } else {
                    "Frame index (from 0)"
                });
            }
            let response = ui.add(egui::TextEdit::singleline(&mut self.goto_frame_input).desired_width(f32::INFINITY));
            if self.goto_frame_needs_focus {
                response.request_focus();
                self.goto_frame_needs_focus = false;
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let result = destination(series, rotation, self.frame_index, self.goto_angle, &self.goto_frame_input);
            let group = self.hdf5_grouping.max(1);
            if self.goto_frame_input.trim().is_empty() {
                ui.small(if self.goto_angle {
                    "Signed values are absolute angles."
                } else if rotation.is_some() {
                    "42.3d for an angle · +90d or -10 for relative jumps"
                } else {
                    "Use +10 or -10 for relative jumps."
                });
            } else {
                match result {
                    Ok(i) => {
                        ui.strong(preview(series, rotation, i, group));
                    }
                    Err(e) => {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(result.is_ok(), egui::Button::new("Go")).clicked() || enter {
                    if let Ok(i) = result {
                        target = Some(i / group * group)
                    } else {
                        self.goto_frame_needs_focus = true;
                    }
                }
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
        });
        self.show_goto_frame = open && !cancel && target.is_none();
        if let Some(i) = target {
            self.frame_index = i;
            self.request_frame(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_shortcuts_and_group_previews() {
        let series = FileSeries::Hdf5("sample.h5".into(), 500);
        let r =
            Rotation::new("ω", (0..500).map(|i| i as f64 / 10.).collect(), (1..=500).map(|i| i as f64 / 10.).collect())
                .unwrap();
        let go = |text| destination(&series, Some(&r), 410, false, text);
        assert_eq!(go("423"), Ok(423));
        assert_eq!(go("42.35°"), Ok(423));
        assert_eq!(go("+1.3d"), Ok(423));
        assert_eq!(go("-10d"), Ok(310));
        assert_eq!(go("-10"), Ok(400));
        assert_eq!(go("+50"), Ok(460));
        assert!(go("500").is_err());
        assert!(go("NaNd").is_err());
        assert_eq!(preview(&series, Some(&r), 423, 10), "Frames 420–429 · ω 42.00°");
        assert_eq!(preview(&series, Some(&r), 423, 1), "Frame 423 · ω 42.30°");
        assert!(destination(&series, None, 0, false, "20d").is_err());
        let negative = Rotation::new("ω", vec![-11., -10.], vec![-10., -9.]).unwrap();
        assert_eq!(destination(&series, Some(&negative), 0, true, "-10"), Ok(1));
    }

    #[test]
    fn cbf_frame_numbers_are_not_positions() {
        let files = [3, 5, 6].map(|n| (n, Default::default())).to_vec();
        let series = FileSeries::Cbf(std::sync::Arc::new(crate::cbf_loader::CbfSeries { files }));
        let go = |text| destination(&series, None, 0, false, text);
        assert_eq!(go("5"), Ok(1));
        assert_eq!(go("+1"), Ok(1));
        assert!(go("4").is_err());
        assert_eq!(preview(&series, None, 1, 1), "CBF #5");
    }
}
