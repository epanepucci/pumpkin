use super::{Color32, Painter, Rect, Spot, TextureId, ease, vec2};

pub(super) const DURATION: f32 = 6.;
const DROP_TIME: f32 = 1.6;
const RESTITUTION: f32 = 0.32;

// Solve each arc from elapsed time so a slow repaint cannot skip a collision.
fn displacement(distance: f32, height: f32, t: f32) -> f32 {
    let half_g = height / DROP_TIME.powi(2);
    let impact = (distance / half_g).sqrt();
    if t <= impact {
        return half_g * t.max(0.).powi(2);
    }
    let mut elapsed = t - impact;
    let mut flight = 2. * impact * RESTITUTION;
    for _ in 0..3 {
        if elapsed < flight {
            return distance - half_g * elapsed * (flight - elapsed);
        }
        elapsed -= flight;
        flight *= RESTITUTION;
    }
    distance
}

pub(super) fn paint(p: &Painter, spots: &[Spot], texture: TextureId, image: Rect, zoom: f32, t: f32) {
    let viewport = p.clip_rect();
    let tint = Color32::WHITE.gamma_multiply(1. - ease((t - DURATION + 0.8) / 0.8));
    let mut patches = egui::Mesh::with_texture(texture);
    let mut falling = egui::Mesh::with_texture(texture);
    let diameter = (7. * zoom).max(3.);
    let floor = viewport.bottom() - diameter * 0.5;
    for (i, spot) in spots.iter().enumerate() {
        // Stagger the release without changing its timing between repaints.
        let delay = 0.2 + (i as f32 * 0.618034).fract() * 1.2;
        if t <= delay {
            continue;
        }
        let distance = (floor - spot.center.y).max(0.);
        let dy = displacement(distance, viewport.height(), t - delay);
        let patch = Rect::from_center_size(spot.center, vec2(1., 1.) * (13. * zoom).max(diameter));
        patches.add_rect_with_uv(patch, spot.background, tint);
        // Carry the actual reflection, including its current colormap and contrast.
        let uv = Rect::from_center_size(
            ((spot.center - image.min) / image.size()).to_pos2(),
            vec2(7., 7.) * zoom / image.size(),
        );
        let dest = Rect::from_center_size(spot.center + vec2(0., dy), vec2(diameter, diameter));
        falling.add_rect_with_uv(dest, uv, tint);
    }
    // Cover every original before drawing any moving spot across its path.
    p.add(patches);
    p.add(falling);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerates_then_bounces_and_settles() {
        let y = |t| displacement(250., 1000., t);
        assert_eq!(y(0.), 0.);
        assert!(y(0.6) - y(0.4) > y(0.4) - y(0.2));
        let impact = DROP_TIME / 2.;
        assert!((y(impact) - 250.).abs() < 0.001);
        let first = y(impact * (1. + RESTITUTION));
        let second = y(impact * (1. + 2. * RESTITUTION + RESTITUTION.powi(2)));
        assert!(first < second && second < 250.);
        assert!((0..400).all(|i| (0.0..=250.).contains(&y(i as f32 / 100.))));
        assert_eq!(y(4.), 250.);
        assert_eq!(displacement(0., 1000., 1.), 0.);
    }
}
