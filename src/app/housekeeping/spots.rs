use super::{Cleaner, PumpkinApp, ease, theme};
use crate::{frame::Frame, viewport::ViewState};
use egui::{Color32, Painter, Pos2, Rect, Stroke, TextureId, Ui, pos2, vec2};
use std::f32::consts::TAU;

mod climbing;
mod constellation;
mod falling;
mod fishing;

const SCRUB: f32 = 1.35;
const EXIT: f32 = 2.2;

struct Visit {
    spot: Spot,
    stage: Pos2,
    stance: f32,
    shift: f32,
    start: f32,
    arrival: f32,
}

pub(super) enum Act {
    Stage,
    Fishing,
    Constellation,
    Falling,
    Climbing,
}

enum Scene {
    Constellation(constellation::Chart),
    Stage(Vec<Visit>),
    Fishing(Vec<Spot>),
    Falling(Vec<Spot>),
    Climbing(climbing::Climb),
}

pub(super) struct Routine {
    scene: Scene,
    viewport: Rect,
    image: Rect,
    generation: u64,
}

#[derive(Clone, Copy)]
struct Spot {
    center: Pos2,
    background: Rect,
}

// Look for compact peaks with bright neighbours, ignoring masked and saturated pixels.
fn targets(frame: &Frame, view: &ViewState, rect: Rect, threshold: f32) -> Vec<Spot> {
    let (x0, x1, y0, y1) = crate::projections::visible_region(view, rect, frame.width, frame.height);
    let w = frame.width as usize;
    let mut candidates = Vec::new();
    let size = vec2(frame.width as f32, frame.height as f32);
    let valid = |i: usize| !frame.is_masked_index(i) && !frame.is_saturated(frame.pixels[i]);
    let minimum = threshold.max(12.) as u16;
    for y in y0 + 8..y1.saturating_sub(8) {
        for x in x0 + 8..x1.saturating_sub(8) {
            let i = y * w + x;
            let peak = frame.pixels[i];
            if peak < minimum {
                continue;
            }
            if !valid(i) {
                continue;
            }
            let near = [i - 1, i + 1, i - w, i + w];
            if near.iter().any(|&j| frame.pixels[j] > peak) {
                continue;
            }
            let ring = [i - 7, i + 7, i - 7 * w, i + 7 * w];
            if !ring.iter().all(|&j| valid(j)) {
                continue;
            }
            let mut samples = ring.map(|j| frame.pixels[j]);
            samples.sort_unstable();
            let bg = samples[2];
            let score = peak.saturating_sub(bg);
            if score < 8 + bg / 2 {
                continue;
            }
            if near.iter().filter(|&&j| valid(j) && frame.pixels[j] > bg + (score / 12).max(1)).count() < 2 {
                continue;
            }
            // Borrow a quiet patch of the same detector module, avoiding gaps and adjacent peaks.
            let source = [(-16, 0), (16, 0), (0, -16), (0, 16), (-16, -16), (16, 16), (16, -16), (-16, 16)]
                .into_iter()
                .find_map(|(dx, dy)| {
                    let (sx, sy) = (x.checked_add_signed(dx)?, y.checked_add_signed(dy)?);
                    if sx < 6 || sy < 6 || sx + 6 >= w || sy + 6 >= frame.height as usize {
                        return None;
                    }
                    for j in sy - 6..=sy + 6 {
                        for k in j * w + sx - 6..=j * w + sx + 6 {
                            if !valid(k) || frame.pixels[k] > bg + (score / 3).max(8) {
                                return None;
                            }
                        }
                    }
                    Some(pos2(sx as f32 + 0.5, sy as f32 + 0.5))
                });
            if let Some(source) = source {
                let center = view.image_to_screen(pos2(x as f32 + 0.5, y as f32 + 0.5), rect.min);
                let background = Rect::from_center_size((source.to_vec2() / size).to_pos2(), vec2(13., 13.) / size);
                candidates.push((score, x, y, Spot { center, background }));
            }
        }
    }
    // Several local maxima can belong to one reflection. A single rag pass covers
    // the 13 x 13 pixels around the strongest one.
    candidates.sort_unstable_by_key(|c| std::cmp::Reverse(c.0));
    let mut covered = vec![false; (x1 - x0) * (y1 - y0)];
    let mut spots = Vec::new();
    for (_, x, y, spot) in candidates {
        if covered[(y - y0) * (x1 - x0) + x - x0] {
            continue;
        }
        spots.push(spot);
        for row in y - 6..=y + 6 {
            let start = (row - y0) * (x1 - x0) + x - x0 - 6;
            covered[start..start + 13].fill(true);
        }
    }
    spots
}

fn scale(rect: Rect) -> f32 {
    (rect.height() * 0.62).min(rect.width() * 0.95)
}

// Work down one suspended section at a time. At each stop the deck stays put
// while she walks between all the spots within arm's reach.
fn route(mut spots: Vec<Spot>, rect: Rect) -> Vec<Visit> {
    let s = scale(rect);
    let lanes = (rect.width() / (0.42 * s)).ceil();
    let width = rect.width() / lanes;
    let section = |spot: &Spot| {
        let delta = spot.center - rect.min;
        ((delta.x / width).floor() as usize, (delta.y / (0.14 * s)).floor() as usize)
    };
    spots.sort_by(|a, b| section(a).cmp(&section(b)).then(a.center.x.total_cmp(&b.center.x)));
    let mut visits: Vec<Visit> = Vec::new();
    for spot in spots {
        let (lane, row) = section(&spot);
        let mut stage = rect.min + vec2((lane as f32 + 0.5) * width, (row as f32 + 0.5) * 0.14 * s + 0.264 * s);
        // Keep the rig inside the viewport. Slide the image just enough for
        // the top and bottom rows to be reachable from the deck.
        stage.x = stage.x.clamp(rect.left() + 0.36 * s, rect.right() - 0.36 * s);
        let y = stage.y.clamp(rect.top() + 0.46 * s, rect.bottom() - 0.045 * s);
        let shift = y - stage.y;
        stage.y = y;
        let dx = spot.center.x - stage.x;
        let stance = dx + if dx < 0. { 0.13 * s } else { -0.13 * s };
        let (start, travel) = match visits.last() {
            None => (0., 2.2),
            Some(prev) => {
                let travel = if prev.stage.x != stage.x {
                    3.8
                } else {
                    0.42 + (prev.stage.y - stage.y).abs() / s + 1.4 * (prev.stance - stance).abs() / s
                };
                (prev.arrival + SCRUB, travel)
            }
        };
        visits.push(Visit { spot, stage, stance, shift, start, arrival: start + travel });
    }
    visits
}

fn stage_position(from: Pos2, to: Pos2, top: f32, travel: f32) -> Pos2 {
    if from.x == to.x {
        return from.lerp(to, ease(travel));
    }
    let lift = ease(travel / 0.4);
    let cross = ease((travel - 0.4) / 0.2);
    let lower = ease((travel - 0.6) / 0.4);
    pos2(egui::lerp(from.x..=to.x, cross), egui::lerp(egui::lerp(from.y..=top, lift)..=to.y, lower))
}

fn draw_stage(p: &Painter, deck: Pos2, top: f32, s: f32) {
    let white = Color32::WHITE;
    let line = Stroke::new((0.0035 * s).max(1.), white);
    let rail = deck.y - 0.12 * s;
    let half = 0.32 * s;
    for side in [-1., 1.] {
        let x = deck.x + side * half;
        p.vline(x, top..=deck.y, line);
        p.circle(pos2(x, rail), 0.018 * s, Color32::BLACK, line);
        p.circle_filled(pos2(x, rail), 0.006 * s, white);
        p.line_segment([pos2(x, rail), pos2(x - side * 0.07 * s, deck.y)], line);
    }
    p.hline(deck.x - half..=deck.x + half, rail, line);
    p.rect(
        Rect::from_center_size(deck + vec2(0., 0.014 * s), vec2(0.69, 0.028) * s),
        3.,
        Color32::BLACK,
        line,
        egui::StrokeKind::Inside,
    );
    for n in -7..=7 {
        let a = deck + vec2(n as f32 * 0.042 * s, 0.004 * s);
        p.line_segment([a, a + vec2(-0.015, 0.019) * s], line);
    }
}

impl Routine {
    pub(super) fn needs_original_texture(&self) -> bool {
        !matches!(self.scene, Scene::Falling(_) | Scene::Climbing(_))
    }

    pub(super) fn find(app: &PumpkinApp, act: Act) -> Option<Self> {
        let frame = app.frame.as_ref()?;
        let viewport = app.last_viewport_rect;
        if !viewport.is_positive() || app.movie_playing {
            return None;
        }
        let image = Rect::from_min_size(
            app.view.image_to_screen(Pos2::ZERO, viewport.min),
            vec2(frame.width as f32, frame.height as f32) * app.view.zoom,
        );
        let targets =
            targets(frame, &app.view, viewport, app.contrast.vmin + 0.7 * (app.contrast.vmax - app.contrast.vmin));
        if targets.is_empty() {
            return None;
        }
        let scene = match act {
            Act::Climbing => Scene::Climbing(climbing::Climb::new(&targets, viewport)),
            Act::Falling => Scene::Falling(targets),
            Act::Stage => Scene::Stage(route(targets, viewport)),
            Act::Fishing => Scene::Fishing(fishing::choose(targets, viewport)),
            Act::Constellation => {
                Scene::Constellation(constellation::Chart::new(&targets, viewport, frame.metadata.wavelength)?)
            }
        };
        Some(Self { scene, viewport, image, generation: app.frame_generation })
    }

    pub(super) fn paint(
        &self,
        actor: &Cleaner,
        ui: &Ui,
        texture: TextureId,
        image: Rect,
        app: &PumpkinApp,
        t: f32,
    ) -> bool {
        let rect = self.viewport;
        if rect != app.last_viewport_rect || image != self.image || self.generation != app.frame_generation {
            return false;
        }
        let duration = match &self.scene {
            Scene::Constellation(chart) => chart.duration(),
            Scene::Climbing(climb) => climb.duration(),
            Scene::Falling(_) => falling::DURATION,
            Scene::Stage(visits) => visits.last().unwrap().arrival + SCRUB + EXIT + 0.8,
            Scene::Fishing(spots) => fishing::duration(spots.len()),
        };
        if t >= duration {
            return false;
        }
        ui.ctx().request_repaint();
        let p = ui.painter_at(rect);
        let draw_image = |image| {
            p.rect_filled(rect, 0., theme::CANVAS);
            p.image(texture, image, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Color32::WHITE);
        };
        let visits = match &self.scene {
            Scene::Constellation(chart) => {
                draw_image(image);
                chart.paint(actor, &p, t);
                return true;
            }
            Scene::Fishing(spots) => {
                draw_image(image);
                fishing::paint(actor, &p, spots, texture, app.view.zoom, t);
                return true;
            }
            Scene::Climbing(climb) => {
                draw_image(image);
                climb.paint(actor, &p, t);
                return true;
            }
            Scene::Falling(spots) => {
                draw_image(image);
                falling::paint(&p, spots, texture, image, app.view.zoom, t);
                return true;
            }
            Scene::Stage(visits) => visits,
        };
        let end = visits.last().unwrap().arrival + SCRUB;
        let s = scale(rect);
        let top = rect.top() - 0.05 * s;
        let index = visits.partition_point(|v| v.start <= t).saturating_sub(1);
        let visit = &visits[index];
        let phase = t - visit.arrival;
        let travel = ((t - visit.start) / (visit.arrival - visit.start)).clamp(0., 1.);
        let prev = index.checked_sub(1).map(|i| &visits[i]);
        let from = prev.map_or(pos2(visit.stage.x, top), |v| v.stage);
        let mut deck = stage_position(from, visit.stage, top, travel);
        let exit = ease((t - end) / EXIT);
        deck.y = egui::lerp(deck.y..=top, exit);
        let sway = (travel * TAU).sin() * 0.012 * s;
        deck.x += sway;
        let shift = vec2(0., egui::lerp(prev.map_or(0., |v| v.shift)..=visit.shift, ease(travel)) * (1. - exit));
        // The underlying detector texture is never modified. Batch the cleaned
        // patches so long sequences don't require a draw call per reflection.
        draw_image(image.translate(shift));
        let mut cleaned = egui::Mesh::with_texture(texture);
        let opacity = 1. - ease((t - end - EXIT) / 0.8);
        for v in &visits[..=index] {
            let fade = ease((t - v.arrival - 0.32) / 0.64) * opacity;
            if fade > 0. {
                let patch = Rect::from_center_size(v.spot.center + shift, vec2(13., 13.) * app.view.zoom);
                cleaned.add_rect_with_uv(patch, v.spot.background, Color32::WHITE.gamma_multiply(fade));
            }
        }
        p.add(cleaned);
        if deck.y <= rect.top() - 0.04 * s {
            return true;
        }
        draw_stage(&p, deck, rect.top(), s);
        let old = prev.map_or(visit.stance, |v| v.stance);
        let steps = ((visit.stance - old) / (0.18 * s)).round();
        let stride = TAU * steps * ease(travel);
        let shoulder =
            deck + vec2(egui::lerp(old..=visit.stance, ease(travel)), -s * (0.264 + 0.008 * stride.sin().abs()));
        let facing = |v: &Visit| (v.spot.center.x - v.stage.x - v.stance).signum();
        let side = egui::lerp(prev.map_or(facing(visit), facing)..=facing(visit), ease(travel));
        let arm = ease(phase / 0.22) * (1. - ease((phase - 1.08) / 0.27));
        let angle = ease((phase - 0.2) / 0.9) * TAU * 2.;
        let rest = shoulder + vec2(0.085 * side, 0.085) * s;
        let rag = rest.lerp(visit.spot.center + shift + vec2(angle.sin(), 0.6 * (2. * angle).sin()) * 0.025 * s, arm);
        let grip = shoulder + vec2(-0.075 * side, 0.105) * s;
        actor.figure(&p, shoulder, s, stride, (travel * std::f32::consts::PI).sin(), [rag, grip]);
        super::draw_cloth(&p, rag, 0.065 * s, 0.86 * s, t);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_each_section_before_moving_the_stage() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000., 750.));
        let spots = [(970., 30.), (22., 735.), (80., 24.), (25., 22.), (460., 180.), (32., 210.)]
            .map(|(x, y)| Spot { center: pos2(x, y), background: Rect::NOTHING });
        let visits = route(spots.to_vec(), rect);
        assert_eq!(visits.iter().map(|v| v.spot.center.x).collect::<Vec<_>>(), [25., 80., 32., 22., 460., 970.]);
        assert_eq!(visits[0].stage, visits[1].stage);
        let s = scale(rect);
        for v in &visits {
            assert!((v.spot.center.y + v.shift - (v.stage.y - 0.264 * s)).abs() <= 0.071 * s);
            assert!(rect.contains(v.stage + vec2(-0.345 * s, 0.028 * s)));
            assert!(rect.contains(v.stage + vec2(0.345 * s, 0.028 * s)));
        }
        for pair in visits.windows(2) {
            assert_eq!(pair[1].start, pair[0].arrival + SCRUB);
            if pair[0].stage.x != pair[1].stage.x {
                assert!(stage_position(pair[0].stage, pair[1].stage, -20., 0.5).y < 0.);
            }
        }
    }

    #[test]
    fn choose_visible_clusters_not_hot_pixels_masks_or_saturation() {
        let rect = Rect::from_min_size(pos2(12., 15.), vec2(128., 96.));
        let view = ViewState::default();
        let mut frame = Frame {
            width: 128,
            height: 96,
            pixels: vec![3; 128 * 96],
            metadata: Default::default(),
            saturation_value: 1000,
            pixel_mask: None,
        };
        frame.pixels[128 * 12 + 14] = 900;
        assert!(targets(&frame, &view, rect, 12.).is_empty());
        for (x, y, v) in [(20, 30, 1000), (45, 30, 140), (45, 65, 350), (75, 65, 200)] {
            let i = y * 128 + x;
            frame.pixels[i] = v;
            frame.pixels[i - 1] = 60;
            frame.pixels[i + 1] = 60;
        }
        let mut mask = vec![0; 128 * 96];
        mask[65 * 128 + 75] = 1;
        frame.pixel_mask = Some(mask.into());
        let found = targets(&frame, &view, rect, 12.);
        assert_eq!(found.len(), 2);
        let found = route(found, rect).into_iter().map(|v| v.spot).collect::<Vec<_>>();
        assert_eq!(found[0].center, rect.min + vec2(45.5, 30.5));
        let zoomed = ViewState { zoom: 2., offset: vec2(60., 0.) };
        assert!(targets(&frame, &zoomed, rect, 12.).is_empty());
    }
}
