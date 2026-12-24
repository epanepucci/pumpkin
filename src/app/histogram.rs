use super::{PumpkinApp, theme};
use crate::contrast::ContrastState;
use egui::{Color32, Rect, Stroke, Ui, pos2};

const LOW: Color32 = Color32::from_rgb(98, 210, 142);
const HIGH: Color32 = Color32::from_rgb(255, 112, 99);

#[derive(Clone, Copy)]
enum Handle {
    Background,
    Foreground,
}

#[derive(Default)]
pub(super) struct Histogram {
    key: Option<(u64, u16, usize)>,
    bins: Vec<u32>,
    drag: Option<Handle>,
}

// Logarithmic intensity spacing keeps weak spots adjustable even when the
// detector's saturation threshold is thousands of times the background.
struct Axis {
    rect: Rect,
    max: f32,
}

impl Axis {
    fn x(&self, value: f32) -> f32 {
        self.rect.left() + self.rect.width() * value.clamp(0., self.max).ln_1p() / self.max.ln_1p()
    }

    fn value(&self, x: f32) -> f32 {
        let t = ((x - self.rect.left()) / self.rect.width()).clamp(0., 1.);
        (self.max.ln_1p() * t).exp_m1().round().min(self.max)
    }

    fn adjust(&self, contrast: &mut ContrastState, handle: Handle, x: f32) {
        let value = self.value(x);
        contrast.auto = false;
        contrast.vmax = contrast.vmax.clamp(1., self.max);
        contrast.vmin = contrast.vmin.clamp(0., contrast.vmax - 1.);
        match handle {
            Handle::Background => contrast.vmin = value.min(contrast.vmax - 1.),
            Handle::Foreground => contrast.vmax = value.max(contrast.vmin + 1.),
        }
    }
}

impl PumpkinApp {
    pub(super) fn histogram(&mut self, ui: &mut Ui) {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 96.), egui::Sense::click_and_drag());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3., theme::CANVAS);
        let Some(frame) = &self.frame else { return };
        let sat = self.effective_saturation().max(1);
        let bins = self.contrast.histogram_bins.max(1);
        let hist = &mut self.histogram;
        let key = (self.frame_generation, sat, bins);
        if hist.key != Some(key) {
            // Count first, then transform at most 65535 values instead of
            // taking the logarithm of every pixel in a detector image.
            let mut counts = vec![0u32; sat as usize];
            for (i, &v) in frame.pixels.iter().enumerate() {
                if v < sat && !frame.is_masked_index(i) {
                    counts[v as usize] += 1;
                }
            }
            hist.bins = vec![0; bins];
            let scale = bins as f32 / (sat as f32).ln_1p();
            for (v, count) in counts.into_iter().enumerate().filter(|(_, n)| *n > 0) {
                let index = ((v as f32).ln_1p() * scale) as usize;
                hist.bins[index.min(bins - 1)] += count;
            }
            hist.key = Some(key);
        }
        let axis = Axis { rect: rect.shrink2(egui::vec2(7., 9.)), max: sat as f32 };
        let plot = axis.rect;
        let height = |n: u32| if self.contrast.histogram_log { (n as f32).ln_1p() } else { n as f32 };
        let peak = height(hist.bins.iter().copied().max().unwrap_or(0).max(1));
        let width = plot.width() / bins as f32;
        for (i, &count) in hist.bins.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let x = plot.left() + i as f32 * width;
            let top = plot.bottom() - plot.height() * height(count) / peak;
            painter.rect_filled(
                Rect::from_min_max(pos2(x, top), pos2(x + width.max(1.), plot.bottom())),
                0.,
                Color32::from_gray(165),
            );
        }

        let low = axis.x(self.contrast.vmin);
        let high = axis.x(self.contrast.vmax);
        if response.drag_started_by(egui::PointerButton::Primary) || response.clicked() {
            let origin = ui.input(|i| i.pointer.press_origin()).or_else(|| response.interact_pointer_pos());
            hist.drag = origin.map(|p| {
                let select_low = if (high - low).abs() < 14. && (p.x - low).abs() < 14. {
                    p.y >= rect.center().y
                } else {
                    (p.x - low).abs() <= (p.x - high).abs()
                };
                if select_low { Handle::Background } else { Handle::Foreground }
            });
        }
        if (response.dragged() || response.clicked() || response.drag_stopped())
            && let (Some(handle), Some(pos)) = (hist.drag, response.interact_pointer_pos())
        {
            axis.adjust(&mut self.contrast, handle, pos.x);
            self.auto_region = false;
        }
        if !response.dragged() {
            hist.drag = None;
        }
        for (value, color, y) in [(self.contrast.vmin, LOW, plot.bottom()), (self.contrast.vmax, HIGH, plot.top())] {
            let x = axis.x(value);
            painter.vline(x, plot.y_range(), Stroke::new(1.5_f32, color));
            painter.circle_filled(pos2(x, y), 5., color);
        }
        let response = response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if let Some(pos) = response.hover_pos() {
            response.on_hover_text(format!(
                "{} counts (log intensity axis)\nDrag green for background or red for foreground.\nDragging switches to manual contrast.",
                axis.value(pos.x)
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logarithmic_handles_round_trip_and_cannot_cross() {
        let axis = Axis { rect: Rect::from_min_max(pos2(12., 0.), pos2(242., 90.)), max: 65535. };
        for v in [0., 1., 10., 4096., 65535.] {
            assert_eq!(axis.value(axis.x(v)), v);
        }
        let mut contrast = ContrastState::default();
        axis.adjust(&mut contrast, Handle::Background, 500.);
        assert_eq!(contrast.vmin, contrast.vmax - 1.);
        axis.adjust(&mut contrast, Handle::Foreground, -1.);
        assert_eq!(contrast.vmax, contrast.vmin + 1.);
        assert!(!contrast.auto);
    }
}
