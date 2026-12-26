use super::{Cleaner, Painter, Pos2, Rect, Spot, ease, pos2, scale, vec2};
use egui::{Align2, Color32, FontId, Stroke};
use std::f32::consts::{PI, TAU};
use std::hash::{BuildHasher, RandomState};

const ENTRANCE: f32 = 2.;
const STEP: f32 = 1.1;

const FIGURES_PER_VISIT: usize = 5;
const NAMES: [&str; 17] = [
    "Bragg Major",
    "Laue Borealis",
    "Cassiopeia Reciproca",
    "Ewald Minor",
    "Debye Australis",
    "Ursa Mosaica",
    "Patterson's Belt",
    "Canis Miller",
    "Alpha Centrosymmetri",
    "Corona Bravais",
    "Triclinium Australe",
    "R-Free Major",
    "Wilson's Plough",
    "Beamstop Nebula",
    "Andromeda Anomala",
    "The Great Synchrotron Bear",
    "Cryo Borealis",
];

pub(super) struct Chart {
    figures: Vec<Figure>,
}

struct Figure {
    start: f32,
    finish: f32,
    last: bool,
    stars: Vec<Pos2>,
    name: &'static str,
    caption: String,
}

impl Chart {
    pub(super) fn new(spots: &[Spot], rect: Rect, wavelength: Option<f64>) -> Option<Self> {
        let sky = Rect::from_min_max(rect.min + rect.size() * 0.06, rect.max - rect.size() * vec2(0.06, 0.32));
        // Each strip is ordered by brightness. Use fresh reflections first,
        // borrowing earlier ones only when the field is sparse.
        let mut bins: [Vec<Pos2>; 7] = Default::default();
        for spot in spots {
            if sky.contains(spot.center) {
                let bin = ((spot.center.x - sky.left()) / sky.width() * 7.) as usize;
                bins[bin.min(6)].push(spot.center);
            }
        }
        let mut figures = Vec::new();
        let mut start = ENTRANCE;
        let random = RandomState::new();
        let mut names = NAMES;
        names.sort_unstable_by_key(|name| random.hash_one(name));
        for (round, name) in names.into_iter().take(FIGURES_PER_VISIT).enumerate() {
            let mut stars: Vec<_> = bins.iter().filter_map(|bin| bin.get(round).copied()).collect();
            if stars.len() < 3 {
                for bin in &bins {
                    if !bin.is_empty() && bin.len() <= round {
                        stars.push(bin[round % bin.len()]);
                    }
                }
                stars.sort_by(|a, b| a.x.total_cmp(&b.x));
            }
            if stars.len() < 3 {
                return None;
            }
            // When every strip is exhausted, trace a different path through the stars.
            if round > 0 && bins.iter().all(|bin| bin.len() <= round) {
                let n = stars.len();
                stars.rotate_left(round % n);
                if round >= n {
                    stars.swap(0, 1);
                }
            }
            let mut caption = format!("{} reflections", stars.len());
            if let Some(w) = wavelength.filter(|w| w.is_finite() && *w > 0.) {
                caption.push_str(&format!("   ·   {w:.4} Å"));
            }
            let finish = start + stars.len() as f32 * STEP;
            figures.push(Figure { start, finish, last: round + 1 == FIGURES_PER_VISIT, stars, name, caption });
            start = finish + 4.;
        }
        Some(Self { figures })
    }

    pub(super) fn duration(&self) -> f32 {
        self.figures.last().unwrap().finish + 6.
    }

    fn current(&self, t: f32) -> &Figure {
        let next = self.figures.partition_point(|f| f.start <= t + 0.6);
        &self.figures[next.saturating_sub(1)]
    }

    pub(super) fn paint(&self, actor: &Cleaner, p: &Painter, t: f32) {
        let figure = self.current(t);
        let finish = figure.finish;
        let end = self.duration();
        let rect = p.clip_rect();
        let s = scale(rect);
        let night = 1. - ease(t - end + 1.);
        let fade = if figure.last { night } else { 1. - ease((t - finish - 2.6) / 0.8) };
        let white = Color32::WHITE.gamma_multiply(fade);
        let blue = Color32::from_rgb(152, 215, 255).gamma_multiply(fade);
        p.rect_filled(rect, 0., Color32::from_rgb(3, 8, 24).gamma_multiply(0.66 * ease(t / 1.7) * night));
        let enter = ease(t / ENTRANCE);
        let leave = ease((t - end + 2.8) / 2.);
        let x = rect.left() + s * (-0.24 + 0.46 * enter - 0.55 * leave);
        let stride = TAU * (2. * enter - 2. * leave);
        let shoulder = pos2(x, rect.bottom() - s * (0.305 + 0.008 * stride.sin().abs()));
        let drawing = ((t - figure.start) / STEP).clamp(0., figure.stars.len() as f32);
        let index = (drawing as usize).min(figure.stars.len() - 1);
        let u = ease((drawing - index as f32) / 0.78);
        let target = figure.stars[index];
        let previous = figure.stars[index.saturating_sub(1)];
        let aim = previous.lerp(target, u);
        let lift = ease((t - figure.start + 0.6) / 0.6) * (1. - ease((t - finish) / 0.7));
        let grip = shoulder + vec2(0.113, 0.064 - 0.103 * lift) * s;
        let direction = (aim - grip).normalized();
        let tip = grip
            + egui::lerp(
                vec2(0.13, 0.03)..=vec2(direction.x.max(0.18), direction.y.min(-0.15)).normalized() * 0.15,
                lift,
            ) * s;
        let cursor = if index == 0 { tip.lerp(target, u) } else { aim };
        let stroke = Stroke::new((s * 0.0035).max(1.), Color32::WHITE);
        for i in 0..=index {
            if i > 0 {
                let end = if i == index { cursor } else { figure.stars[i] };
                let segment = [figure.stars[i - 1], end];
                p.line_segment(segment, Stroke::new(5., blue.gamma_multiply(0.22)));
                p.line_segment(segment, Stroke::new(1.5, blue));
            }
            let age = drawing - i as f32;
            if age > 0.65 {
                let r = s * 0.018 * ease((age - 0.65) / 0.15) * (1. + 0.2 * (t * 4. + i as f32).sin());
                star(p, figure.stars[i], r, white);
            }
        }
        if lift > 0. {
            p.line_segment([tip, cursor], Stroke::new(1., blue.gamma_multiply(0.48 * lift)));
            star(p, cursor, s * 0.021 * lift, white);
        }
        actor.figure(
            p,
            shoulder,
            s,
            stride,
            (enter * PI).sin().max((leave * PI).sin()),
            [grip, shoulder + vec2(-0.065, 0.09) * s],
        );
        p.line_segment([grip, tip], stroke);
        star(p, tip, 0.015 * s, Color32::WHITE);
        let reveal = ease((t - finish) / 0.8);
        if reveal > 0. {
            let center = rect.min + rect.size() * vec2(0.58, 0.84);
            let size = (0.063 * s).clamp(12., 34.);
            p.text(
                center,
                Align2::CENTER_BOTTOM,
                figure.name,
                FontId::proportional(size),
                white.gamma_multiply(reveal),
            );
            p.text(
                center + vec2(0., 4.),
                Align2::CENTER_TOP,
                &figure.caption,
                FontId::monospace(size * 0.48),
                blue.gamma_multiply(reveal),
            );
        }
    }
}

fn star(p: &Painter, center: Pos2, r: f32, color: Color32) {
    p.circle_filled(center, r * 1.45, color.gamma_multiply(0.1));
    p.circle_filled(center, r * 0.36, color);
    for i in 0..4 {
        let ray = egui::Vec2::angled(i as f32 * TAU / 8.) * r * if i % 2 == 0 { 1. } else { 0.56 };
        p.line_segment([center - ray, center + ray], Stroke::new(1.5, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_visit_draws_five_named_constellations_with_fresh_stars() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.));
        let spots: Vec<_> = (0..5)
            .flat_map(|row| {
                (0..7).map(move |col| Spot {
                    center: pos2(100. + col as f32 * 130., 100. + row as f32 * 80.),
                    background: Rect::NOTHING,
                })
            })
            .collect();
        let chart = Chart::new(&spots, rect, None).unwrap();
        assert_eq!(chart.figures.len(), 5);
        for (i, figure) in chart.figures.iter().enumerate() {
            assert!(NAMES.contains(&figure.name));
            assert!(chart.figures[..i].iter().all(|earlier| earlier.name != figure.name));
            assert_eq!(chart.current(figure.finish + 1.).name, figure.name);
            assert_eq!(figure.last, i == 4);
            assert_eq!(figure.stars.len(), 7);
            assert!(figure.stars.iter().all(|p| p.y == 100. + i as f32 * 80.));
        }
        assert!(chart.duration() > chart.figures[4].finish + 4.);
    }

    #[test]
    fn connect_distinct_reflections_in_screen_order() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.));
        let spots = [(850., 200.), (100., 150.), (110., 200.), (420., 300.), (660., 770.)]
            .map(|(x, y)| Spot { center: pos2(x, y), background: Rect::NOTHING });
        assert!(Chart::new(&spots[..3], rect, None).is_none());
        let chart = Chart::new(&spots, rect, Some(1.2345)).unwrap();
        assert_eq!(chart.figures.len(), 5);
        for (i, figure) in chart.figures.iter().enumerate() {
            assert!(chart.figures[..i].iter().all(|earlier| earlier.stars != figure.stars));
            assert!(figure.stars.iter().all(|star| spots.iter().any(|spot| *star == spot.center)));
        }
        assert_eq!(chart.figures[0].stars, [spots[1].center, spots[3].center, spots[0].center]);
        assert_eq!(chart.figures[0].caption, "3 reflections   ·   1.2345 Å");
        assert_eq!(Chart::new(&spots, rect, None).unwrap().figures[0].caption, "3 reflections");
    }
}
