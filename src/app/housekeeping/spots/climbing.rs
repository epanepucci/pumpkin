use super::{Cleaner, Painter, Pos2, Rect, Spot, ease, pos2, vec2};
use egui::{Color32, Mesh, Shape, Stroke, Vec2, emath::Rot2};
use std::hash::{BuildHasher, RandomState};

const STEP: f32 = 0.82;
const CHALK: f32 = 2.1;
const FALL: f32 = 1.65;
const WHITE: Color32 = Color32::WHITE;

#[derive(Clone, Copy)]
struct Pose {
    shoulder: Pos2,
    hands: [Pos2; 2],
    feet: [Pos2; 2],
}

struct Move {
    start: f32,
    from: Pose,
    to: Pose,
    side: usize,
    chalk: bool,
}

pub(super) struct Climb {
    size: f32,
    moves: Vec<Move>,
    slip: bool,
}

impl Climb {
    pub(super) fn new(spots: &[Spot], rect: Rect) -> Self {
        Self::plan(spots, rect, RandomState::new().hash_one(()))
    }

    fn plan(spots: &[Spot], rect: Rect, seed: u64) -> Self {
        let size = (rect.height() * 0.48).min(rect.width() * 1.2);
        let steps = ((rect.height() / size + 0.56) / 0.072).ceil() as usize;
        let slip = seed % 3 == 0;
        let count = if slip { 15 + (seed / 3 % 10) as usize } else { steps };
        let shoulder = rect.center_bottom() + vec2(0., 0.18 * size);
        let mut pose = Pose {
            shoulder,
            hands: [-1., 1.].map(|d| shoulder + vec2(d * 0.13, -0.03) * size),
            feet: [-1., 1.].map(|d| shoulder + vec2(d * 0.07, 0.23) * size),
        };
        // Snap to real reflections where available. Sparse frames still have a traversable route.
        let hold = |target: Pos2| {
            spots
                .iter()
                .map(|s| s.center)
                .filter(|p| p.distance(target) < 0.032 * size)
                .min_by(|a, b| a.distance_sq(target).total_cmp(&b.distance_sq(target)))
                .unwrap_or(target)
        };
        let mut moves = Vec::new();
        let mut start = 0.;
        for i in 0..count {
            let side = i % 2;
            let sign = if side == 0 { -1. } else { 1. };
            let from = pose;
            let n = (i + 1) as f32;
            pose.shoulder = shoulder + vec2(0.105 * (n * 0.32).sin(), -0.072 * n) * size;
            pose.hands[side] = hold(pose.shoulder + vec2(sign * 0.13, -0.05) * size);
            pose.feet[1 - side] = hold(pose.shoulder + vec2(-sign * 0.07, 0.20) * size);
            let chalk = i >= 7 && (i - 7) % 7 == 0 && i + 6 < steps;
            moves.push(Move { start, from, to: pose, side, chalk });
            start += STEP + if chalk { CHALK } else { 0. };
        }
        Self { size, moves, slip }
    }

    pub(super) fn duration(&self) -> f32 {
        let last = self.moves.last().unwrap();
        last.start + if last.chalk { CHALK } else { 0. } + if self.slip { FALL } else { STEP }
    }

    pub(super) fn paint(&self, actor: &Cleaner, p: &Painter, t: f32) {
        let i = self.moves.partition_point(|m| m.start <= t).saturating_sub(1);
        let m = &self.moves[i];
        let s = self.size;
        let age = t - m.start;
        let phase = (age - if m.chalk { CHALK } else { 0. }) / STEP;
        let miss = self.slip && i + 1 == self.moves.len();
        let side = m.side;
        let sign = if side == 0 { -1. } else { 1. };
        let mut pose = m.from;
        // Reach, lift the opposite foot, then push up with both holds planted.
        let reach = ease(phase / 0.42);
        let lift = ease((phase - 0.24) / 0.38);
        pose.hands[side] =
            pose.hands[side].lerp(m.to.hands[side], reach) + vec2(sign * 0.12 * reach * (1. - reach), 0.) * s;
        pose.feet[1 - side] =
            pose.feet[1 - side].lerp(m.to.feet[1 - side], lift) - vec2(sign * 0.16 * lift * (1. - lift), 0.) * s;
        let mut angle = 0.;
        if miss {
            let slip = ease((phase - 0.54) / 0.22);
            pose.feet[1 - side] += vec2(-sign * 0.08, 0.14) * s * slip;
            let fall = ((phase - 0.76) * STEP).max(0.);
            let release = ease(fall / 0.22);
            angle = sign * fall * 2.8;
            pose.shoulder += vec2(-sign * 0.18 * fall * s, 1.65 * p.clip_rect().height() * fall * fall);
            for (j, d) in [-1., 1.].into_iter().enumerate() {
                let wave = (fall * 22.).sin() * d;
                pose.hands[j] = pose.hands[j].lerp(pose.shoulder + vec2(d * 0.16, -0.04 + wave * 0.09) * s, release);
                pose.feet[j] = pose.feet[j].lerp(pose.shoulder + vec2(d * 0.10, 0.25 + wave * 0.035) * s, release);
            }
        } else {
            pose.shoulder = pose.shoulder.lerp(m.to.shoulder, ease((phase - 0.45) / 0.55));
        }
        let bag = pose.shoulder + vec2(0.062, 0.104) * s;
        if m.chalk && phase < 0. {
            let dip = ease(age / 0.55) * (1. - ease((age - 1.14) / 0.84));
            pose.hands[1] = pose.hands[1].lerp(bag + vec2(0., 0.012 * (age * 21.).sin()) * s, dip);
            let puff = ((age - 1.06) / 0.9).clamp(0., 1.);
            if puff > 0. {
                for k in 0..28 {
                    let a = k as f32 * 2.4;
                    let drift = vec2(0.04 + 0.077 * a.cos(), -0.105 + 0.06 * a.sin());
                    p.circle_filled(bag + drift * puff * s, (0.003 * s).max(1.), WHITE.gamma_multiply(1. - puff));
                }
            }
        }
        pose.draw(actor, p, s, angle);
    }
}

impl Pose {
    fn draw(self, actor: &Cleaner, p: &Painter, s: f32, angle: f32) {
        let rot = Rot2::from_angle(angle);
        let root = self.shoulder;
        let point = |x, y| root + rot * vec2(x, y) * s;
        let rotate = |v: Pos2| root + rot * (v - root);
        let line = Stroke::new((0.004 * s).max(1.), WHITE);
        let waist = point(0., 0.085);
        p.line_segment([root, waist], line);
        for (i, d) in [-1., 1.].into_iter().enumerate() {
            let hip = point(d * 0.014, 0.155);
            let foot = rotate(self.feet[i]);
            let knee = joint(hip, foot, 0.077 * s, d);
            p.add(Shape::line(vec![hip, knee, foot, foot + rot * vec2(d * 0.022, 0.) * s], line));
        }
        p.add(Shape::convex_polygon(vec![waist, point(0.044, 0.17), point(-0.044, 0.17)], Color32::BLACK, line));
        // Belt loop and open, round-bottomed chalk pouch.
        p.line_segment([waist, point(0.061, 0.10)], line);
        p.add(Shape::convex_polygon(
            vec![point(0.037, 0.10), point(0.087, 0.10), point(0.082, 0.145), point(0.062, 0.151), point(0.042, 0.145)],
            Color32::BLACK,
            line,
        ));
        p.line_segment([point(0.038, 0.111), point(0.086, 0.111)], line);
        for (i, d) in [-1., 1.].into_iter().enumerate() {
            let hand = rotate(self.hands[i]);
            let elbow = joint(root, hand, 0.10 * s, -d);
            p.add(Shape::line(vec![root, elbow, hand], line));
            p.circle_filled(hand, 0.008 * s, WHITE);
        }
        let mut face = Mesh::with_texture(actor.head.id());
        face.add_rect_with_uv(
            Rect::from_center_size(root - vec2(0., 0.074) * s, Vec2::splat(0.21 * s)),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            WHITE,
        );
        face.rotate(rot, root);
        p.add(face);
    }
}

// Two equal-length segments with a fixed bend direction for each limb.
fn joint(a: Pos2, b: Pos2, length: f32, side: f32) -> Pos2 {
    let delta = b - a;
    let bend = (length * length - delta.length_sq() * 0.25).max(0.).sqrt();
    a.lerp(b, 0.5) + delta.normalized().rot90() * (side * bend)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crosses_viewport_with_chalk_breaks_and_planted_holds() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(900., 700.));
        let climb = Climb::plan(&[], rect, 1);
        assert!(!climb.slip);
        assert!(climb.moves.iter().filter(|m| m.chalk).count() >= 2);
        for m in &climb.moves {
            assert_eq!(m.from.hands[1 - m.side], m.to.hands[1 - m.side]);
            assert_eq!(m.from.feet[m.side], m.to.feet[m.side]);
        }
        let last = climb.moves.last().unwrap();
        assert!(last.to.shoulder.y + 0.30 * climb.size < rect.top());
        let fall = Climb::plan(&[], rect, 0);
        assert!(fall.slip && fall.duration() < climb.duration());
        assert!(fall.moves.iter().any(|m| m.chalk));
    }
}
