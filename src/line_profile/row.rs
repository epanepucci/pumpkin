use super::{Frame, Pos2, Settings, Vec2, median, period::regression, pixel, pos2};

// Estimate a subpixel centre over the local pedestal. Require neighbouring signal
// so that an isolated hot pixel cannot steer the fitted row.
fn spot(frame: &Frame, x: i32, y: i32, snr: f32) -> Option<(Pos2, f32)> {
    let v = pixel(frame, x, y)?;
    if v < snr {
        return None;
    }
    let mut ring = [0.; 8];
    for (i, (dx, dy)) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)].into_iter().enumerate()
    {
        if pixel(frame, x + dx, y + dy)? > v {
            return None;
        }
        ring[i] = pixel(frame, x + 4 * dx, y + 4 * dy)?;
    }
    let bg = median(&mut ring);
    if v - bg < snr * bg.sqrt().max(1.) {
        return None;
    }
    let mut moment = Vec2::ZERO;
    let mut total = 0.;
    let mut support = 0;
    for dy in -2..=2 {
        for dx in -2..=2 {
            let w = (pixel(frame, x + dx, y + dy)? - bg).max(0.);
            if w >= (0.1 * (v - bg)).max(1.) {
                support += 1
            }
            moment += egui::vec2(dx as f32, dy as f32) * w;
            total += w;
        }
    }
    (support >= 3).then(|| (pos2(x as f32 + 0.5, y as f32 + 0.5) + moment / total, v - bg))
}

pub(super) fn refine(frame: &Frame, line: [Pos2; 2], cfg: Settings) -> ([Pos2; 2], Vec<Pos2>) {
    let [a, b] = line;
    let len = a.distance(b);
    let u = (b - a) / len;
    let normal = u.rot90();
    let radius = cfg.corridor as f32;
    let mut spots = Vec::new();
    // Visit the strip along its dominant detector axis, once per detector pixel.
    let swap = u.y.abs() > u.x.abs();
    let axes = |p: Pos2| if swap { pos2(p.y, p.x) } else { p };
    let (start, end) = (axes(a), axes(b));
    let span = radius * std::f32::consts::SQRT_2;
    for x in (start.x.min(end.x) - span).floor() as i32..=(start.x.max(end.x) + span).ceil() as i32 {
        let center = start.y + (x as f32 + 0.5 - start.x) * (end.y - start.y) / (end.x - start.x);
        for y in (center - span).floor() as i32..=(center + span).ceil() as i32 {
            let (x, y) = if swap { (y, x) } else { (x, y) };
            if let Some((p, strength)) = spot(frame, x, y, cfg.snr as f32) {
                let t = (p - a).dot(u);
                let h = (p - a).dot(normal);
                if (-0.5..=len + 0.5).contains(&t) && h.abs() <= radius {
                    spots.push((t, h, strength, p));
                }
            }
        }
    }
    spots.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
    let mut points: Vec<(f32, f32)> = vec![];
    for (t, h, _, _) in &spots {
        if points.iter().all(|&(x, y)| (x - t).hypot(y - h) >= cfg.separation as f32) {
            points.push((*t, *h));
            if points.len() == 128 {
                break;
            }
        }
    }
    // Deterministic consensus over the strongest spots. Do not extrapolate
    // beyond the search corridor or steer the row from a tiny cluster.
    let mut best = 2;
    let mut error = f32::INFINITY;
    let mut result = None;
    for (i, &(x, y)) in points.iter().enumerate() {
        for &(t, h) in &points[i + 1..] {
            if (t - x).abs() < len * 0.25 {
                continue;
            }
            let slope = (h - y) / (t - x);
            let offset = y - x * slope;
            let mut n = 0;
            let mut cost = 0.;
            for &(s, r) in &points {
                let e = (r - offset - s * slope).abs();
                if e <= 1.5 {
                    n += 1;
                    cost += e * e + 0.04 * r * r;
                }
            }
            if n >= 3 && (n > best || n == best && cost < error) {
                best = n;
                error = cost;
                result = Some((offset, slope));
            }
        }
    }
    let Some((offset, slope)) = result else { return (line, vec![]) };
    points.retain(|&(s, r)| (r - offset - s * slope).abs() <= 1.5);
    let Some((left, k)) = regression(&points) else { return (line, vec![]) };
    let right = left + k * len;
    if left.abs().max(right.abs()) > radius {
        return (line, vec![]);
    }
    let rejected = spots.into_iter().filter(|(s, h, _, _)| (h - left - s * k).abs() > 1.5).map(|v| v.3).collect();
    ([a + normal * left, b + normal * right], rejected)
}
