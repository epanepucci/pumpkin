//! Mrs. Pumpkin's F4 cameo. Everything is painted over the viewport, never into the frame.
use super::{PumpkinApp, theme};
use egui::{Color32, Context, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, Ui, pos2, vec2};
use std::f32::consts::{PI, TAU};
use std::hash::{BuildHasher, RandomState};

pub(super) struct Cleaner {
    head: TextureHandle,
    start: f64,
    spots: Option<spots::Routine>,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn head_image() -> Option<egui::ColorImage> {
    let mut head = PumpkinApp::decode_splash_png(include_bytes!("../../artwork/mrs-pumpkin-head-black.png")).ok()?;
    // The portrait is already white on black. Remove only the dark exterior,
    // leaving the face opaque so the diffraction image cannot show through.
    let [w, h] = head.resolution();
    let pixels = head.pixels_mut();
    let mut stack = vec![0];
    while let Some(i) = stack.pop() {
        if pixels[i].a() == 0 || pixels[i].r() >= 100 {
            continue;
        }
        pixels[i] = Color32::TRANSPARENT;
        if i >= w {
            stack.push(i - w);
        }
        if i + w < w * h {
            stack.push(i + w);
        }
        if i % w != 0 {
            stack.push(i - 1);
        }
        if i % w + 1 < w {
            stack.push(i + 1);
        }
    }

    // Average the high-resolution artwork before rendering at cameo size.
    // Color32 stores premultiplied channels, including at transparent edges.
    const SCALE: usize = 6;
    let mut small = egui::ColorImage::filled([w / SCALE, h / SCALE], Color32::TRANSPARENT);
    for (i, pixel) in small.pixels_mut().iter_mut().enumerate() {
        let x = i % (w / SCALE) * SCALE;
        let y = i / (w / SCALE) * SCALE;
        let mut ink = 0;
        let mut alpha = 0;
        for row in y..y + SCALE {
            for p in &pixels[row * w + x..row * w + x + SCALE] {
                ink += p.r() as usize;
                alpha += p.a() as usize;
            }
        }
        let gray = (ink / (SCALE * SCALE)) as u8;
        *pixel = Color32::from_rgba_premultiplied(gray, gray, gray, (alpha / (SCALE * SCALE)) as u8);
    }
    Some(small)
}

impl Cleaner {
    pub(super) fn new(ctx: &Context, app: &PumpkinApp) -> Option<Self> {
        static HEAD: std::sync::OnceLock<Option<egui::ColorImage>> = std::sync::OnceLock::new();
        let head = HEAD.get_or_init(head_image).clone()?;
        // Only scan the frame for routines that need diffraction spots.
        let spots = match RandomState::new().hash_one(()) % 6 {
            0 => None,
            1 => spots::Routine::find(app, spots::Act::Stage),
            2 => spots::Routine::find(app, spots::Act::Fishing),
            3 => spots::Routine::find(app, spots::Act::Constellation),
            4 => spots::Routine::find(app, spots::Act::Falling),
            _ => spots::Routine::find(app, spots::Act::Climbing),
        };
        Some(Self {
            spots,
            head: ctx.load_texture("Mrs. Pumpkin", head, Default::default()),
            start: ctx.input(|i| i.time),
        })
    }

    pub(super) fn uses_spots(&self) -> bool {
        self.spots.is_some()
    }

    pub(super) fn needs_original_texture(&self) -> bool {
        self.spots.as_ref().is_some_and(spots::Routine::needs_original_texture)
    }

    pub(super) fn paint_spots(&self, ui: &Ui, texture: egui::TextureId, image: Rect, app: &PumpkinApp) -> bool {
        let Some(scene) = &self.spots else { return false };
        let t = (ui.input(|i| i.time) - self.start) as f32;
        scene.paint(self, ui, texture, image, app, t)
    }

    pub(super) fn paint_wipe(&self, ui: &Ui, rect: Rect) -> bool {
        if self.spots.is_some() {
            return true;
        }
        let t = (ui.input(|i| i.time) - self.start) as f32;
        if t >= 11. || !rect.is_positive() {
            return false;
        }
        ui.ctx().request_repaint();
        let p = ui.painter_at(rect);
        let (w, h) = (rect.width(), rect.height());
        let s = h.min(w * 1.35);
        let floor = rect.bottom() - s * 0.025;
        let enter = ease(t / 1.3);
        let leave = ease((t - 8.5) / 1.5);
        let progress = ((t - 1.3) / 7.2).clamp(0., 1.);
        let x = rect.left() + egui::lerp(-0.25 * s..=0.235 * s, enter) + (w - 0.455 * s) * progress
            - 0.16 * s * (progress * PI).sin()
            + 0.55 * s * leave;
        let stride = (x - rect.left()) / (0.22 * s) * TAU;
        let bob = 0.008 * s * stride.sin().abs();
        let shoulder = pos2(x, floor - 0.264 * s - bob);
        // Sweep alternating columns. Compute coverage from time, so slow frames never leave holes.
        let columns = (w / (0.18 * s)).ceil().clamp(4., 10.);
        let width = w / columns;
        let pass = progress * columns;
        let col = pass.floor().min(columns - 1.);
        let phase = pass - col;
        let stroke = ease(phase / 0.82);
        let up = col as usize % 2 == 0;
        let edge = rect.left() + width * col;
        let y = rect.top() + h * if up { 1. - stroke } else { stroke };
        let center = edge + width * (0.5 + ease((phase - 0.82) / 0.18) * (columns - col - 1.).min(1.));
        let cloth = pos2(
            center - (1. - enter) * 0.42 * s + leave * 0.42 * s,
            egui::lerp((floor - 0.11 * s)..=y, enter * (1. - leave)),
        );
        let cleared = theme::CANVAS.gamma_multiply(1. - ease((t - 10.2) / 0.8));
        p.rect_filled(Rect::from_min_max(rect.min, pos2(edge, rect.bottom())), 0., cleared);
        let (top, bottom) = if up { (y, rect.bottom()) } else { (rect.top(), y) };
        p.rect_filled(Rect::from_min_max(pos2(edge, top), pos2(edge + width, bottom)), 0., cleared);
        if leave >= 1. {
            return true;
        }

        let ink = Color32::WHITE;
        let line = Stroke::new((s * 0.0035).max(1.), ink);
        // A telescoping handle lets her stand on the bottom edge for the whole wipe.
        let reach = ((cloth.x - x) / (0.05 * s)).clamp(-1., 1.);
        let hand = shoulder + vec2(0.108 * s * reach, (cloth.y - shoulder.y).clamp(-0.022 * s, 0.045 * s));
        p.line_segment([hand, cloth], Stroke::new(0.009 * s, Color32::BLACK));
        p.line_segment([hand, cloth], line);
        self.figure(&p, shoulder, s, stride, 1., [hand, hand + (cloth - hand).normalized() * 0.035 * s]);
        draw_cloth(&p, cloth, width, s, t);
        true
    }
    fn figure(&self, p: &Painter, shoulder: Pos2, s: f32, stride: f32, walking: f32, grips: [Pos2; 2]) {
        let x = shoulder.x;
        let floor = shoulder.y + s * (0.264 + 0.008 * stride.sin().abs());
        let reach = ((grips[0].x - x) / (0.05 * s)).clamp(-1., 1.);
        let ink = Color32::WHITE;
        let line = Stroke::new((s * 0.0035).max(1.), ink);
        let waist = shoulder + vec2(0., 0.085 * s);
        let hem = waist + vec2(0.006 * s * stride.sin(), 0.085 * s);
        p.line_segment([shoulder, waist], line);
        for sign in [-1., 1.] {
            let step = sign * stride.sin();
            let foot = pos2(
                x + s * (0.022 * sign + 0.036 * step),
                floor - s * 0.023 * walking * (sign * stride.cos()).max(0.),
            );
            let leg = hem + vec2(0.013 * s * sign, -0.004 * s);
            let knee = leg.lerp(foot, 0.5) + vec2(0.014 * s * (1. - step.abs()), 0.);
            p.add(Shape::line(vec![leg, knee, foot, foot + vec2(sign * s * 0.017, 0.)], line));
        }
        p.add(Shape::convex_polygon(
            vec![
                waist,
                hem + vec2(0.04 * s, -0.004 * s),
                hem + vec2(0.02 * s, -0.001 * s),
                hem,
                hem + vec2(-0.02 * s, -0.001 * s),
                hem + vec2(-0.04 * s, -0.004 * s),
            ],
            Color32::BLACK,
            line,
        ));
        for grip in grips {
            let elbow = shoulder.lerp(grip, 0.5) + vec2(-0.012 * s * reach, 0.038 * s);
            p.add(Shape::line(vec![shoulder, elbow, grip], line));
            p.circle_filled(grip, 0.007 * s, ink);
        }
        let face = shoulder + vec2(0.006 * s * stride.sin(), -0.074 * s);
        p.image(
            self.head.id(),
            Rect::from_center_size(face, vec2(0.21, 0.21) * s),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

fn draw_cloth(p: &Painter, center: Pos2, width: f32, s: f32, t: f32) {
    let pad = Rect::from_center_size(center, vec2(width + s * 0.012, s * 0.062));
    let white = Color32::WHITE;
    p.rect(pad, 8., Color32::BLACK, Stroke::new(s * 0.003, white), egui::StrokeKind::Inside);
    // A soft, rippling hem hangs over the end of the handle.
    let mut hem: Vec<Pos2> = Vec::new();
    for i in 0..=24 {
        let u = i as f32 / 24.;
        let wave = (u * TAU * 2. + t * 8.).sin();
        let point = pos2(pad.left() + u * pad.width(), pad.bottom() + s * (0.01 + 0.009 * wave));
        if let Some(&prev) = hem.last() {
            p.add(Shape::convex_polygon(
                vec![pos2(prev.x, center.y), pos2(point.x, center.y), point, prev],
                Color32::BLACK,
                Stroke::NONE,
            ));
        }
        hem.push(point);
    }
    p.add(Shape::line(hem, Stroke::new(s * 0.003, white)));
    for side in [-1., 1.] {
        p.hline(pad.x_range().shrink(4.), center.y + side * 0.019 * s, (s * 0.004, white));
    }
    for i in 0..3 {
        let phase = (t * 1.8 + i as f32 / 3.).fract();
        let star = pad.left_top() + vec2(width * (0.15 + 0.35 * i as f32), -s * (0.012 + phase * 0.045));
        let r = s * 0.012 * (phase * PI).sin();
        p.hline(star.x - r..=star.x + r, star.y, (1.5, white));
        p.vline(star.x, star.y - r..=star.y + r, (1.5, white));
    }
}

mod spots;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_has_white_lines_on_a_dark_face_and_transparent_exterior() {
        let head = head_image().unwrap();
        let [w, h] = head.resolution();
        let pixels = head.pixels();
        assert_eq!(pixels[0], Color32::TRANSPARENT);
        let face = pixels[h / 2 * w + w / 2];
        assert!(face.a() == 255 && face.r() < 32);
        assert!(pixels.iter().any(|p| p.r() > 230 && p.a() == 255));
    }
}
