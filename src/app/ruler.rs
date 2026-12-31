//! Detector-plane dimensions. Endpoints are in image coordinates, decoration sizes in screen points.
use crate::{
    frame::{Frame, FrameMetadata},
    viewport::ViewState,
};
use egui::{Color32, CursorIcon, FontId, Painter, PointerButton, Pos2, Rect, Response, Stroke, Ui, vec2};

#[derive(Default)]
pub(super) struct Ruler {
    pub style: Style,
    measurements: Measurements,
}

pub(super) struct Style {
    pub color: Color32,
    pub width: f32,
    pub font_scale: f32,
    pub offset: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self { color: Color32::from_rgb(121, 245, 221), width: 1.4, font_scale: 1., offset: 30. }
    }
}

#[derive(Default)]
struct Measurements {
    dimensions: Vec<[Pos2; 2]>,
    dragging: Option<(usize, usize)>,
}

impl Ruler {
    pub fn clear(&mut self) {
        self.measurements.dimensions.clear();
        self.measurements.dragging = None;
    }

    pub fn controls(&mut self, ui: &mut Ui, active: &mut bool, metadata: Option<&FrameMetadata>) {
        ui.horizontal(|ui| {
            ui.checkbox(active, egui::RichText::new("Ruler").strong())
                .on_hover_text("Right-drag or use R + left-drag to measure distances. Uncheck to return to Foreground. Change appearance in Tools > Preferences > Overlays.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!self.measurements.dimensions.is_empty(), egui::Button::new("Clear"))
                    .on_hover_text("Clear all ruler measurements")
                    .clicked()
                {
                    self.clear();
                }
            });
        });
        if let Some(metadata) = metadata {
            self.measurements.list(ui, metadata);
        }
    }

    fn nearest(&self, pos: Pos2, view: &ViewState, origin: Pos2) -> Option<(usize, usize)> {
        let mut best = None;
        let mut radius = 10.;
        for (i, pair) in self.measurements.dimensions.iter().enumerate() {
            for (j, point) in pair.iter().enumerate() {
                let distance = view.image_to_screen(*point, origin).distance(pos);
                if distance <= radius {
                    best = Some((i, j));
                    radius = distance;
                }
            }
        }
        best
    }

    pub fn interact(&mut self, response: &Response, view: &ViewState, frame: &Frame, button: PointerButton) {
        let origin = response.rect.min;
        let bounds = Rect::from_min_size(Pos2::ZERO, vec2(frame.width as f32, frame.height as f32));
        if let Some(pos) = response.hover_pos() {
            let over_handle = self.nearest(pos, view, origin).is_some();
            response.ctx.set_cursor_icon(if over_handle || self.measurements.dragging.is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            });
        }
        if response.drag_started_by(button)
            && let Some(start) = response.ctx.input(|i| i.pointer.press_origin())
        {
            self.measurements.dragging = self.nearest(start, view, origin).or_else(|| {
                let point = view.screen_to_image(start, origin);
                if !bounds.contains(point) {
                    return None;
                }
                self.measurements.dimensions.push([point, point]);
                Some((self.measurements.dimensions.len() - 1, 1))
            });
        }
        if let Some((i, j)) = self.measurements.dragging {
            if let Some(pos) = response.interact_pointer_pos() {
                self.measurements.dimensions[i][j] = bounds.clamp(view.screen_to_image(pos, origin));
            }
            if !response.dragged_by(button) {
                self.measurements.dragging = None;
                if self.measurements.dimensions[i][0] == self.measurements.dimensions[i][1] {
                    self.measurements.dimensions.remove(i);
                }
            }
        }
    }

    pub fn paint(&self, p: &Painter, view: &ViewState, frame: &Frame) {
        for (i, &pair) in self.measurements.dimensions.iter().enumerate() {
            let [a, b] = pair.map(|point| view.image_to_screen(point, p.clip_rect().min));
            dimension(p, a, b, &self.measurements.caption(i, &frame.metadata), &self.style);
        }
    }
}

impl Measurements {
    fn caption(&self, index: usize, metadata: &FrameMetadata) -> String {
        let text = label(self.dimensions[index], metadata);
        if self.dimensions.len() > 1 { format!("#{}  {text}", index + 1) } else { text }
    }

    fn list(&mut self, ui: &mut Ui, metadata: &FrameMetadata) {
        let mut remove = None;
        for i in 0..self.dimensions.len() {
            ui.horizontal(|ui| {
                if ui.small_button("×").on_hover_text(format!("Remove measurement {}", i + 1)).clicked() {
                    remove = Some(i);
                }
                ui.monospace(self.caption(i, metadata));
            });
        }
        if let Some(i) = remove {
            self.dragging = None;
            self.dimensions.remove(i);
        }
    }
}

fn label([a, b]: [Pos2; 2], metadata: &FrameMetadata) -> String {
    let d = b - a;
    if let (Some(x), Some(y)) = (metadata.pixel_size_x, metadata.pixel_size_y)
        && x.is_finite()
        && y.is_finite()
        && x > 0.
        && y > 0.
    {
        let mm = (d.x as f64 * x).hypot(d.y as f64 * y) * 1000.;
        if mm < 1. { format!("{:.1} µm", mm * 1000.) } else { format!("{mm:.3} mm") }
    } else {
        format!("{:.2} px", d.length())
    }
}

fn dimension(p: &Painter, a: Pos2, b: Pos2, text: &str, style: &Style) {
    let area = p.clip_rect();
    if !area.expand(50.).intersects(Rect::from_two_pos(a, b)) {
        return;
    }
    let ink = style.color;
    let dark = Color32::from_rgb(9, 23, 30);
    let axis = (b - a).normalized();
    let midpoint = a.lerp(b, 0.5);
    let mut normal = vec2(axis.y, -axis.x);
    if normal.y > 0. {
        normal = -normal;
    }
    let offset = style.offset;
    let galley = p.layout_no_wrap(text.into(), FontId::monospace(13. * style.font_scale), ink);
    let size = galley.size() + vec2(14., 8.);
    let short = a.distance(b) < size.x + 28.;
    let label_offset = offset + if short { 19. } else { 0. };
    // Put the dimension on the opposite side if the label would run off the canvas.
    if !area.contains_rect(Rect::from_center_size(midpoint + normal * label_offset, size)) {
        normal = -normal;
    }
    let start = a + normal * offset;
    let end = b + normal * offset;
    let line = |from, to| {
        p.line_segment([from, to], Stroke::new(style.width + 2., dark));
        p.line_segment([from, to], Stroke::new(style.width, ink));
    };
    let extra = if short { axis * 14. } else { egui::Vec2::ZERO };
    line(start - extra, end + extra);
    for (point, tip, inward) in [(a, start, axis), (b, end, -axis)] {
        line(point + normal * 5., tip + normal * 6.);
        let base = tip + inward * if short { -9. } else { 9. };
        p.add(egui::Shape::convex_polygon(vec![tip, base + normal * 3.5, base - normal * 3.5], ink, Stroke::NONE));
        p.circle(point, 5., dark, Stroke::new(style.width.max(1.6), ink));
        p.circle_filled(point, 1.8, ink);
    }
    let center = midpoint + normal * label_offset;
    let mut badge = Rect::from_center_size(center, size);
    if !area.intersects(badge) {
        return;
    }
    let safe = area.shrink2(size * 0.5 + vec2(2., 2.));
    if safe.is_positive() {
        badge = Rect::from_center_size(safe.clamp(center), size);
    }
    p.rect_filled(badge, 4., dark);
    p.galley(badge.center() - galley.size() * 0.5, galley, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Modifiers, RawInput, Sense, pos2};

    #[test]
    fn ruler_row_shows_distances_and_clears_without_changing_tool() {
        let ctx = Context::default();
        let mut ruler = Ruler::default();
        ruler.measurements.dimensions.push([Pos2::ZERO, pos2(3., 4.)]);
        let mut active = true;
        let mut run = |events| {
            crate::run_test_ui(&ctx, RawInput { events, ..Default::default() }, |ui| {
                ui.set_width(240.);
                ruler.controls(ui, &mut active, Some(&FrameMetadata::default()));
            })
        };
        let output = run(vec![]);
        let center = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
                    _ => None,
                })
                .unwrap()
        };
        let pos = center("Clear");
        assert!(pos.x > 200. && (pos.y - center("Ruler").y).abs() < 3.);
        assert!(center("5.00 px").y > pos.y);
        assert!(
            !output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().starts_with("Measurements:")))
        );
        for pressed in [true, false] {
            run(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
            ]);
        }
        assert!(ruler.measurements.dimensions.is_empty() && active);
    }

    #[test]
    fn remove_only_the_clicked_measurement() {
        let ctx = Context::default();
        let pairs = [10., 20., 30.].map(|x| [Pos2::ZERO, pos2(x, 0.)]);
        let mut measurements = Measurements { dimensions: pairs.to_vec(), dragging: None };
        let mut run = |events| {
            crate::run_test_ui(&ctx, RawInput { events, ..Default::default() }, |ui| {
                measurements.list(ui, &FrameMetadata::default());
            })
        };
        let output = run(vec![]);
        let point = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == "×" => Some(t.visual_bounding_rect().center()),
                _ => None,
            })
            .nth(1)
            .unwrap();
        for pressed in [true, false] {
            run(vec![
                Event::PointerMoved(point),
                Event::PointerButton {
                    pos: point,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(measurements.dimensions, [pairs[0], pairs[2]]);
    }

    #[test]
    fn detector_distance_uses_both_pixel_dimensions() {
        let mut metadata =
            FrameMetadata { pixel_size_x: Some(75e-6), pixel_size_y: Some(100e-6), ..Default::default() };
        assert_eq!(label([Pos2::ZERO, pos2(4., 4.)], &metadata), "500.0 µm");
        assert_eq!(label([pos2(40., 40.), Pos2::ZERO], &metadata), "5.000 mm");
        for missing in [None, Some(0.), Some(f64::NAN)] {
            metadata.pixel_size_y = missing;
            assert_eq!(label([Pos2::ZERO, pos2(3., 4.)], &metadata), "5.00 px");
        }
    }

    #[test]
    fn right_drag_creates_then_moves_either_endpoint_after_pan_and_zoom() {
        let ctx = Context::default();
        let frame = Frame {
            width: 200,
            height: 150,
            pixels: vec![0; 30000],
            pixel_mask: None,
            saturation_value: 1000,
            metadata: Default::default(),
        };
        let mut ruler = Ruler::default();
        let drag = |ruler: &mut Ruler, view: &ViewState, from: Pos2, to: Pos2| {
            let pointer = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let origin = pos2(20., 30.);
            let start = view.image_to_screen(from, origin);
            let end = view.image_to_screen(to, origin);
            for events in [
                vec![],
                vec![Event::PointerMoved(start), pointer(start, true)],
                vec![Event::PointerMoved(end)],
                vec![pointer(end, false)],
            ] {
                crate::run_test_ui(&ctx, RawInput { events, ..Default::default() }, |root| {
                    let rect = Rect::from_min_size(origin, vec2(450., 330.));
                    let response = root.allocate_rect(rect, Sense::click_and_drag());
                    ruler.interact(&response, view, &frame, PointerButton::Secondary);
                    ruler.paint(&root.painter_at(rect), view, &frame);
                });
            }
        };
        let a = pos2(30., 40.);
        let b = pos2(120., 80.);
        drag(&mut ruler, &ViewState::default(), a, b);
        assert_eq!(ruler.measurements.dimensions, [[a, b]]);
        let view = ViewState { zoom: 2., offset: vec2(10., 15.) };
        let c = pos2(20., 30.);
        drag(&mut ruler, &view, a, c);
        drag(&mut ruler, &view, b, pos2(220., 80.));
        assert_eq!(ruler.measurements.dimensions, [[c, pos2(200., 80.)]]);
        drag(&mut ruler, &view, a, b);
        assert_eq!(ruler.measurements.dimensions.len(), 2);
        ruler.clear();
        assert!(ruler.measurements.dimensions.is_empty());
    }
}
