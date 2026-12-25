use super::{Cleaner, Painter, Pos2, Rect, Spot, Stroke, TextureId, ease, pos2, scale, vec2};
use egui::{Color32, Shape};
use std::f32::consts::{PI, TAU};

const BLACK: Color32 = Color32::BLACK;
const WHITE: Color32 = Color32::WHITE;

const CAST: f32 = 5.2;
const SAIL: f32 = 2.;

pub(super) fn duration(count: usize) -> f32 {
    CAST * count as f32 + SAIL + 0.7
}

pub(super) fn choose(spots: Vec<Spot>, rect: Rect) -> Vec<Spot> {
    // Candidates arrive strongest first. Prefer open water below the boat.
    let mut catches = Vec::new();
    for spot in &spots {
        if spot.center.y > rect.top() + 0.65 * scale(rect)
            && catches.iter().all(|other: &Spot| other.center.distance(spot.center) > 0.15 * scale(rect))
        {
            catches.push(*spot);
            if catches.len() == 3 {
                break;
            }
        }
    }
    if catches.is_empty() && !spots.is_empty() {
        catches.push(spots[0]);
    }
    catches.sort_by(|a, b| a.center.x.total_cmp(&b.center.x));
    catches
}

pub(super) fn paint(actor: &Cleaner, p: &Painter, spots: &[Spot], texture: TextureId, zoom: f32, t: f32) {
    let rect = p.clip_rect();
    let s = scale(rect);
    let end = CAST * spots.len() as f32;
    let index = ((t / CAST) as usize).min(spots.len() - 1);
    let phase = t - index as f32 * CAST;
    let target = spots[index].center;
    let exit = ease((t - end) / SAIL);
    let berth = |spot: Spot| (spot.center.x - 0.31 * s).clamp(rect.left() + 0.28 * s, rect.right() - 0.34 * s);
    let from = index.checked_sub(1).map_or(rect.left() - 0.58 * s, |i| berth(spots[i]));
    let x = egui::lerp(from..=berth(spots[index]), ease(phase / 1.35));
    let deck = pos2(egui::lerp(x..=rect.right() + 0.4 * s, exit), rect.top() + s * (0.51 + 0.009 * (t * 3.).sin()));
    let shoulder = deck - vec2(0.055, 0.264) * s;
    let bucket = deck + vec2(0.113, -0.06) * s;
    let line = Stroke::new((0.003 * s).max(1.), WHITE);

    // The reflection disappears from the frame as the float dives.
    for (i, spot) in spots[..=index].iter().enumerate() {
        let alpha = ease((t - i as f32 * CAST - 2.73) / 0.15) * (1. - ease((t - end - SAIL) / 0.7));
        p.image(
            texture,
            Rect::from_center_size(spot.center, vec2(13., 13.) * zoom),
            spot.background,
            WHITE.gamma_multiply(alpha),
        );
    }
    if t >= end + SAIL {
        return;
    }
    let cast = ease((phase - 1.25) / 0.72);
    let reel = ease((phase - 2.83) / 1.18);
    let toss = ease((phase - 4.12) / 0.73);
    let bite = ease((phase - 2.28) / 0.44) * (1. - reel);
    let pull = cast * (1. - reel);
    let grip = shoulder + vec2(0.112, 0.015 + 0.035 * pull) * s;
    let tip = grip + vec2(0.19 + 0.105 * pull, -0.19 + 0.135 * pull + 0.025 * bite * (32. * t).sin()) * s;
    let bend = grip.lerp(tip, 0.5) - vec2(0., (0.015 + 0.055 * bite) * s);
    let rod: Vec<_> = (0..=20)
        .map(|n| {
            let u = n as f32 / 20.;
            grip.lerp(bend, u).lerp(bend.lerp(tip, u), u)
        })
        .collect();
    p.add(Shape::line(rod, line));
    let hanging = tip + vec2(0.017 * (t * 5.).sin(), 0.13) * s;
    let hook = hanging.lerp(target, pull) - vec2(0., 0.092 * s * (cast * PI).sin());
    p.line_segment([tip, hook], Stroke::new(1., WHITE));
    p.circle(hook, 0.008 * s, BLACK, line);
    if phase > 1.96 && phase < 3.3 {
        let r = ((phase - 1.96) * 1.6).fract();
        p.circle_stroke(target, r * s * 0.065, Stroke::new(1.5, WHITE.gamma_multiply(1. - r)));
    }
    let caught = hook.lerp(bucket, toss) - vec2(0., 0.14 * s * (PI * toss).sin());
    if phase > 2.73 && toss < 1. {
        let size = ease((phase - 2.73) / 0.36) * (1. - ease((toss - 0.8) / 0.2));
        fish(p, caught, s * size, t);
    }
    actor.figure(p, shoulder, s, 0., 0., [grip, grip + vec2(0.018, -0.025) * s]);
    // Bucket with a curved wire handle and a little splash on landing.
    p.circle_stroke(bucket, 0.051 * s, line);
    p.add(Shape::convex_polygon(
        [(-0.053, 0.), (0.053, 0.), (0.041, 0.082), (-0.041, 0.082)].map(|(x, y)| bucket + vec2(x, y) * s).to_vec(),
        BLACK,
        line,
    ));
    let splash = ((phase - 4.7) / 0.45).clamp(0., 1.);
    if splash > 0. && splash < 1. {
        for k in -2..=2 {
            p.circle_filled(bucket + vec2(0.05 * k as f32 * splash, -0.11 * (splash * PI).sin()) * s, 0.005 * s, WHITE);
        }
    }
    // Planked hull, portholes and trailing ripples.
    p.add(Shape::convex_polygon(
        [(-0.25, -0.01), (0.26, -0.01), (0.19, 0.075), (-0.20, 0.075)].map(|(x, y)| deck + vec2(x, y) * s).to_vec(),
        BLACK,
        line,
    ));
    for k in -1..=1 {
        p.circle_stroke(deck + vec2(0.11 * k as f32, 0.031) * s, 0.017 * s, line);
    }
    for k in 0..3 {
        let u = (t * 0.65 + k as f32 / 3.).fract();
        let a = deck + vec2(-0.19 - u * 0.24, 0.078 + 0.02 * u) * s;
        p.line_segment([a, a + vec2(s * 0.16, 0.)], Stroke::new(1.6, WHITE.gamma_multiply(1. - u)));
    }
}

fn fish(p: &Painter, mouth: Pos2, s: f32, t: f32) {
    let swing = (t * 17.).sin() * 0.55;
    let point = |x: f32, y: f32| mouth + egui::emath::Rot2::from_angle(swing) * vec2(x, y) * s;
    let outline = Stroke::new(1.5, WHITE);
    p.add(Shape::convex_polygon(vec![point(0., 0.077), point(-0.032, 0.108), point(0.032, 0.108)], BLACK, outline));
    p.add(Shape::convex_polygon(
        (0..24)
            .map(|i| {
                let a = i as f32 * TAU / 24.;
                point(0.026 * a.cos(), 0.042 + 0.042 * a.sin())
            })
            .collect(),
        BLACK,
        outline,
    ));
    p.circle_filled(point(0.009, 0.022), 0.005 * s, WHITE);
    for i in -1..=1 {
        p.circle_filled(point(0.011 * i as f32, 0.047), 0.003 * s, WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fish_for_three_separate_reflections_from_left_to_right() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.));
        let spot = |x, y| Spot { center: pos2(x, y), background: Rect::NOTHING };
        let spots = vec![
            spot(400., 10.),
            spot(800., 500.),
            spot(810., 510.),
            spot(200., 600.),
            spot(500., 700.),
            spot(900., 750.),
        ];
        let selected = choose(spots, rect);
        assert_eq!(selected.iter().map(|s| s.center.x).collect::<Vec<_>>(), [200., 500., 800.]);
        assert_eq!(choose(vec![spot(400., 10.)], rect).len(), 1);
        assert!(choose(Vec::new(), rect).is_empty());
    }
}
