use super::{PumpkinApp, line_profile};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, Ui, pos2, vec2};
use line_profile::{Analysis, export};

#[derive(Default)]
pub(super) struct ProfileUi {
    pub(super) place_window: bool,
    pinned: Option<usize>,
    pub(super) highlight: Option<usize>,
    message: Option<String>,
}

fn uncertainty(value: f64, se: f64, unit: &str) -> String {
    if se < 0.005 { format!("{value:.2} {unit} (SE <0.005)") } else { format!("{value:.2} ± {se:.2} {unit}") }
}

const OBSERVED: Color32 = Color32::from_rgb(255, 200, 50);
const PREDICTED: Color32 = Color32::from_rgb(117, 231, 206);
const REJECTED: Color32 = Color32::from_rgb(245, 120, 100);
const TRACE: Color32 = Color32::from_rgb(100, 210, 255);

// Test the two screen axes and the normal to the line, so a diagonal
// selection can still leave space in the corners of its bounding box.
fn overlaps_line(rect: Rect, [a, b]: [Pos2; 2], margin: f32) -> bool {
    let rect = rect.expand(margin);
    let normal = (b - a).rot90();
    rect.intersects(Rect::from_two_pos(a, b))
        && (rect.center() - a).dot(normal).abs() <= rect.size().dot(normal.abs()) * 0.5
}

fn profile_corner(bounds: Rect, size: egui::Vec2, line: [Pos2; 2], margin: f32) -> Option<Rect> {
    [Align2::RIGHT_BOTTOM, Align2::LEFT_BOTTOM, Align2::RIGHT_TOP, Align2::LEFT_TOP]
        .map(|corner| corner.align_size_within_rect(size, bounds))
        .into_iter()
        .filter(|r| bounds.contains_rect(*r) && !overlaps_line(*r, line, margin))
        .max_by(|a, b| a.distance_to_pos(line[0]).total_cmp(&b.distance_to_pos(line[0])))
}

impl PumpkinApp {
    pub(super) fn clear_profile(&mut self) {
        if self.shortcut_result == Some(super::RightDrag::LineProfile) {
            self.shortcut_result = None;
        }
        self.profile_ui = Default::default();
        self.profile_analysis = None;
        self.profile_dragging = false;
        self.line_profile_start = None;
        self.line_profile_end = None;
        self.line_profile_data.clear();
    }

    pub(super) fn refresh_profile(&mut self) {
        let (Some(frame), Some(a), Some(b)) = (self.frame.as_deref(), self.line_profile_start, self.line_profile_end)
        else {
            return;
        };
        self.profile_ui = Default::default();
        if self.profile_dragging {
            self.line_profile_data = line_profile::sample(frame, a, b, self.line_profile_width);
        } else {
            let (data, analysis) = line_profile::analyze(frame, [a, b], self.line_profile_width, self.profile_settings);
            self.line_profile_data = data;
            self.profile_analysis = Some(analysis);
        }
    }

    pub(super) fn profile_controls(&mut self, ui: &mut Ui) {
        let cfg = &mut self.profile_settings;
        let before = (*cfg, self.line_profile_width);
        let entry = |ui: &mut Ui, label: &str, value: &mut u32, max, hint: &str| {
            ui.horizontal(|ui| {
                ui.label(label);
                ui.add(crate::numeric::entry(value, 1..=max)).on_hover_text(hint);
            });
        };
        entry(ui, "Width (px)", &mut self.line_profile_width, 200, "Width of the integration band in detector pixels");
        ui.checkbox(&mut cfg.lattice, "Lattice analysis")
            .on_hover_text("Fit a repeating sequence after releasing the mouse");
        if cfg.lattice {
            ui.checkbox(&mut cfg.refine, "Refine row direction")
                .on_hover_text("Fit nearby spot centres, or uncheck to restore your original line");
            if cfg.refine {
                entry(
                    ui,
                    "Half-width (px)",
                    &mut cfg.corridor,
                    80,
                    "Search for reflections this far on either side of the drawn line",
                );
            }
            ui.checkbox(&mut cfg.missing, "Allow missing spots")
                .on_hover_text("Allow unoccupied positions between observed peaks");
        }
        ui.checkbox(&mut cfg.subtract, "Subtract background")
            .on_hover_text("Plot counts above the local median. Detection always uses the corrected signal");
        ui.checkbox(&mut cfg.markers, "Show spot markers")
            .on_hover_text("Show detected and predicted positions on the image");
        ui.separator();
        super::preferences::heading(ui, "Peak detection");
        entry(ui, "Minimum SNR", &mut cfg.snr, 100, "Minimum peak height in units of estimated local noise");
        entry(
            ui,
            "Separation (px)",
            &mut cfg.separation,
            200,
            "Minimum distance between peak centres in detector pixels",
        );
        if before != (*cfg, self.line_profile_width) {
            self.refresh_profile();
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn show_line_profile_window(&mut self, ctx: &egui::Context) {
        if self.line_profile_data.is_empty() {
            return;
        }
        let (Some(a), Some(b)) = (self.line_profile_start, self.line_profile_end) else { return };
        let viewport = self.last_viewport_rect;
        let line = self
            .profile_analysis
            .as_ref()
            .map_or([a, b], |result| result.line)
            .map(|p| self.view.image_to_screen(p, viewport.min));
        let margin = 16. + self.line_profile_width as f32 * self.view.zoom * 0.5;
        if self.profile_dragging {
            // Painting directly keeps pointer input with the image, even on a second drag.
            let size = (viewport.size() * 0.35).min(vec2(320., 140.));
            if size.x >= 180.
                && size.y >= 90.
                && let Some(rect) = profile_corner(viewport.shrink(8.), size, line, margin)
            {
                let painter = ctx
                    .layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("profile_preview")))
                    .with_clip_rect(rect);
                painter.rect_filled(rect, 4., Color32::from_black_alpha(220));
                let area = Rect::from_min_max(rect.min + vec2(56., 12.), rect.max - vec2(12., 22.));
                plot(&painter, area, &self.line_profile_data, None, None);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.clear_profile();
            }
            return;
        }

        let title = "Line Profile";
        let id = egui::Id::unique(title);
        let mut window = egui::Window::new(title);
        if std::mem::take(&mut self.profile_ui.place_window) {
            let previous = ctx.memory(|m| m.area_rect(id));
            let bounds = ctx.content_rect().shrink(8.);
            let size = previous.map_or(vec2(620., 380.), |rect| rect.size()).min(bounds.size());
            if previous.is_none_or(|r| overlaps_line(r, line, margin))
                && let Some(rect) = profile_corner(bounds, size, line, margin)
                    .or_else(|| profile_corner(bounds, size, [line[0]; 2], 8.))
            {
                window = window.current_pos(rect.min);
            }
        }
        let mut open = true;
        window.id(id).resizable(true).default_size([600., 325.]).min_size([385., 275.]).open(&mut open).show(
            ctx,
            |ui| {
                if let Some(result) = &self.profile_analysis {
                    result.summary(ui, self.profile_settings.lattice);
                    ui.horizontal_wrapped(|ui| {
                        for (label, format) in [("CSV", export::Format::Csv), ("JSON", export::Format::Json)] {
                            if ui
                                .small_button(label)
                                .on_hover_text("Save profile and analysis in your home directory")
                                .clicked()
                                && let Some(frame) = self.frame.as_deref()
                            {
                                let dir = std::env::var_os("HOME")
                                    .map(std::path::PathBuf::from)
                                    .unwrap_or_else(|| ".".into());
                                self.profile_ui.message = Some(match export::save(result, frame, format, &dir) {
                                    Ok(path) => format!("Saved {}", path.display()),
                                    Err(e) => format!("Export failed: {e}"),
                                });
                            }
                        }
                        if let Some(message) = &self.profile_ui.message {
                            ui.small(message);
                        } else {
                            ui.small("Hover to inspect · click to pin or release");
                        }
                    });
                }
                let mut size = ui.available_size();
                size.y = (size.y - 46.).max(70.);
                let (resp, painter) = ui.allocate_painter(size, egui::Sense::click());
                let area = Rect::from_min_max(resp.rect.min + vec2(56., 24.), resp.rect.max - vec2(10., 20.));
                let hovered = self.profile_analysis.as_ref().and_then(|a| {
                    let pointer = resp.hover_pos()?;
                    if !area.is_positive() || pointer.x < area.left() || pointer.x > area.right() {
                        return None;
                    }
                    let d = (pointer.x - area.left()) / area.width() * a.line[0].distance(a.line[1]);
                    a.peaks
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| (**a - d).abs().total_cmp(&(**b - d).abs()))
                        .map(|(i, _)| i)
                });
                let state = &mut self.profile_ui;
                if resp.clicked() {
                    state.pinned = hovered.filter(|i| Some(*i) != state.pinned);
                }
                let active = state.pinned.or(hovered);
                if state.highlight != active {
                    state.highlight = active;
                    ctx.request_repaint();
                }
                painter.rect_filled(resp.rect, 3., Color32::from_black_alpha(205));
                plot(&painter, area, &self.line_profile_data, self.profile_analysis.as_ref(), active);
                if let (Some(a), Some(i)) = (&self.profile_analysis, active) {
                    let m = &a.details[i];
                    let d = a.peaks[i];
                    let pos = a.point(d);
                    let status = if !a.accepted(i) {
                        "rejected"
                    } else if a.fit.is_some() {
                        "accepted"
                    } else {
                        "detected"
                    };
                    let width = m.fwhm().map_or("unavailable".into(), |w| format!("{w:.2} px"));
                    let resolution = m.resolution.map_or(String::new(), |v| format!(" · d {v:.2} Å"));
                    ui.small(format!(
                        "{}Peak {} · {status} · {d:.2} px · ({:.1}, {:.1}){resolution}",
                        if state.pinned.is_some() { "Pinned · " } else { "" },
                        i + 1,
                        pos.x,
                        pos.y
                    ));
                    ui.small(format!(
                        "FWHM {width} · SNR {:.1} · {:.1} counts · background {:.1}",
                        m.snr, a.raw[m.sample], a.background[m.sample]
                    ));
                }
            },
        );
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.clear_profile();
        }
    }
}

impl Analysis {
    fn summary(&self, ui: &mut Ui, lattice: bool) {
        if let Some(f) = &self.fit {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("Period {}", uncertainty(f.period as f64, f.period_se, "px")))
                    .on_hover_text("One standard error of the fitted slope, conditional on the assigned orders");
                if let (Some(d), Some(se)) = (f.repeat, f.repeat_se) {
                    ui.colored_label(PREDICTED, format!("Repeat {}", uncertainty(d, se, "Å"))).on_hover_text(
                        "Fit standard error only. Calibration and systematic absences can change the estimate.",
                    );
                    ui.label(format!("Δq {:.5} /Å", d.recip()));
                } else {
                    ui.small("Geometry unavailable");
                }
                ui.label(format!("RMS {:.2} px", f.rms));
            });
        } else if lattice {
            ui.small("No consistent repeat found. Include at least three regularly spaced reflections.");
        }
        ui.horizontal_wrapped(|ui| {
            let (accepted, missing) = self
                .fit
                .as_ref()
                .map_or((self.peaks.len(), 0), |f| (f.accepted.iter().filter(|&&b| b).count(), f.missing.len()));
            ui.colored_label(OBSERVED, format!("{accepted} peaks"));
            if let Some(mean) = self.mean_width() {
                ui.label(format!("Mean FWHM {mean:.2} px"))
                    .on_hover_text("Mean full width at half maximum for retained peaks with two valid crossings");
            }
            if missing > 0 {
                ui.colored_label(PREDICTED, format!("{missing} predicted"));
            }
            if !self.rejected.is_empty() {
                ui.colored_label(REJECTED, format!("{} rejected", self.rejected.len()));
            }
            if self.refined {
                ui.small("Row refined");
            }
            if self.gaps > 0 {
                ui.small(format!("{} invalid samples", self.gaps));
            }
        });
    }

    pub(super) fn markers(&self, p: &Painter, active: Option<usize>, screen: impl Fn(Pos2) -> Pos2) {
        let [a, b] = self.line;
        let u = (b - a).normalized();
        for (i, &x) in self.peaks.iter().enumerate() {
            if self.fit.as_ref().is_none_or(|f| f.accepted[i]) {
                let center = screen(a + u * x);
                p.circle_stroke(center, 6., (3.5, Color32::BLACK));
                p.circle_stroke(center, 6., (1.5, OBSERVED));
            }
        }
        if let Some(f) = &self.fit {
            for &x in &f.missing {
                p.circle_stroke(screen(a + u * x), 5., (1.5, PREDICTED));
            }
        }
        if let Some(i) = active {
            let center = screen(self.point(self.peaks[i]));
            p.circle_stroke(center, 11., (4., Color32::BLACK));
            p.circle_stroke(center, 11., (2., Color32::WHITE));
        }
        for &v in &self.rejected {
            let c = screen(v);
            for d in [vec2(3., 3.), vec2(3., -3.)] {
                p.line_segment([c - d, c + d], (3.4, Color32::BLACK));
                p.line_segment([c - d, c + d], (1.4, REJECTED));
            }
        }
    }
}

fn plot(p: &Painter, area: Rect, data: &[f32], analysis: Option<&Analysis>, active: Option<usize>) {
    if data.len() < 2 {
        return;
    }
    if !area.is_positive() {
        return;
    }
    let lo = data.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = data.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let font = FontId::monospace(10.);
    if !lo.is_finite() {
        p.text(area.center(), Align2::CENTER_CENTER, "No valid samples", font, Color32::GRAY);
        return;
    }
    let n = (data.len() - 1) as f32;
    let length = analysis.map_or(n, |r| r.line[0].distance(r.line[1]));
    let x = |d: f32| area.left() + area.width() * d / length;
    let y = |v: f32| area.bottom() - (v - lo) * area.height() / (hi - lo).max(1.);
    for v in [lo, hi] {
        p.text(
            pos2(area.left() - 3., y(v)),
            Align2::RIGHT_CENTER,
            format!("{v:.0}"),
            font.clone(),
            Color32::LIGHT_GRAY,
        );
        p.hline(area.x_range(), y(v), (1., Color32::DARK_GRAY));
    }
    for (d, align) in [(0., Align2::LEFT_TOP), (length, Align2::RIGHT_TOP)] {
        p.text(pos2(x(d), area.bottom() + 3.), align, format!("{d:.1} px"), font.clone(), Color32::LIGHT_GRAY);
    }
    if let Some(r) = analysis {
        if let Some(f) = &r.fit {
            let count = f.accepted.iter().filter(|&&b| b).count() + f.missing.len();
            for k in 0..count {
                let xx = x(f.origin + k as f32 * f.period);
                p.vline(xx, area.y_range(), (1., PREDICTED.gamma_multiply(0.5)));
            }
            for &d in &f.missing {
                p.circle_stroke(pos2(x(d), area.top() - 8.), 4., (1.5, PREDICTED));
            }
        } else {
            for (pair, repeat) in r.peaks.windows(2).zip(&r.pairs) {
                let (a, b) = (x(pair[0]), x(pair[1]));
                if b - a < 76. {
                    continue;
                }
                let text = repeat.map_or_else(|| format!("{:.1} px", pair[1] - pair[0]), |d| format!("{d:.1} Å"));
                p.text(
                    pos2((a + b) / 2., area.top() - 4.),
                    Align2::CENTER_BOTTOM,
                    text,
                    font.clone(),
                    Color32::LIGHT_GRAY,
                );
            }
        }
        for (i, &d) in r.peaks.iter().enumerate() {
            let c = if r.fit.as_ref().is_none_or(|f| f.accepted[i]) { OBSERVED } else { REJECTED };
            let v = data[r.details[i].sample];
            p.line_segment([pos2(x(d), area.top() - 7.), pos2(x(d), area.top())], (2., c));
            p.circle_filled(pos2(x(d), y(v)), 3., c);
        }
    }
    let mut pts = vec![];
    for (i, &v) in data.iter().chain(std::iter::once(&f32::NAN)).enumerate() {
        if v.is_finite() {
            pts.push(pos2(x(i as f32 / n * length), y(v)));
        } else if !pts.is_empty() {
            p.add(egui::Shape::line(std::mem::take(&mut pts), Stroke::new(1.5, TRACE)));
        }
    }

    if let (Some(a), Some(i)) = (analysis, active) {
        let m = &a.details[i];
        p.vline(x(a.peaks[i]), area.y_range(), (1.5, Color32::WHITE));
        if let Some([l, r]) = m.crossings {
            let half = (a.raw[m.sample] - a.background[m.sample]) * 0.5;
            let edge = |d: f32| {
                let s = (d / length * n).clamp(0., n);
                let j = s.floor() as usize;
                let k = s.ceil() as usize;
                let baseline =
                    if a.settings.subtract { 0. } else { egui::lerp(a.background[j]..=a.background[k], s.fract()) };
                pos2(x(d), y(half + baseline))
            };
            let ends = [edge(l), edge(r)];
            p.line_segment(ends, (2., Color32::WHITE));
            for e in ends {
                p.vline(e.x, e.y - 4. ..=e.y + 4., (1.5, Color32::WHITE));
            }
        }
    }
}
