//! Rotation metadata indexed by position in the file series, independent of pixel loading.
pub struct Rotation {
    axis: &'static str,
    starts: Vec<f64>,
    ends: Vec<f64>,
    travel: Vec<f64>,
    precision: usize,
    pub bounds: (f64, f64),
}

impl Rotation {
    pub fn new(axis: &'static str, starts: Vec<f64>, ends: Vec<f64>) -> Option<Self> {
        if starts.len() < 2 || starts.len() != ends.len() || !starts.iter().chain(&ends).all(|x| x.is_finite()) {
            return None;
        }
        let mut travel = vec![0.];
        let mut smallest = f64::INFINITY;
        for pair in starts.windows(2) {
            let step = (pair[1] - pair[0]).abs();
            if step > 0. {
                smallest = smallest.min(step);
            }
            travel.push(travel.last()? + step);
        }
        if !smallest.is_finite() {
            return None;
        }
        let mut bounds = (f64::INFINITY, f64::NEG_INFINITY);
        for &v in starts.iter().chain(&ends) {
            bounds = (bounds.0.min(v), bounds.1.max(v));
        }
        let precision = (-smallest.log10()).ceil().clamp(2., 6.) as usize;
        // Preserve fractional offsets, ignoring roundoff in float32 detector metadata.
        let precision = (precision..=6)
            .find(|&n| {
                starts.iter().all(|&v| {
                    let scale = 10f64.powi(n as i32);
                    ((v * scale).round() / scale - v).abs() <= Self::epsilon(v)
                })
            })
            .unwrap_or(6);
        Some(Self { axis, starts, ends, travel, precision, bounds })
    }

    fn epsilon(x: f64) -> f64 {
        (x.abs() * f32::EPSILON as f64 * 0.55).max(1e-8)
    }

    pub fn label(&self, i: usize) -> String {
        format!("{} {:.*}°", self.axis, self.precision, self.starts[i])
    }

    pub fn start(&self, i: usize) -> f64 {
        self.starts[i]
    }

    // Intervals include their start and exclude the next boundary. Give exact
    // starts priority and prefer the closest occurrence on repeated sweeps.
    pub fn locate(&self, angle: f64, current: usize) -> Option<usize> {
        let eps = Self::epsilon(angle);
        self.starts
            .iter()
            .zip(&self.ends)
            .enumerate()
            .filter_map(|(i, (&start, &end))| {
                let exact = (angle - start).abs() <= eps;
                let inside = angle > start.min(end) && angle < start.max(end) && (angle - end).abs() > eps;
                (exact || inside).then_some((!exact, i.abs_diff(current), i))
            })
            .min()
            .map(|v| v.2)
    }

    // Page in acquisition order, even for clockwise scans or direction changes.
    pub fn page(&self, current: usize, group: usize, degrees: f64, forward: bool) -> usize {
        let start = current / group * group;
        let last = (self.starts.len() - 1) / group * group;
        let target = self.travel[start] + if forward { degrees } else { -degrees };
        let upper = self.travel.partition_point(|&v| v < target).div_ceil(group).saturating_mul(group).min(last);
        let lower = upper.saturating_sub(group);
        let nearby =
            if (self.travel[lower] - target).abs() < (self.travel[upper] - target).abs() { lower } else { upper };
        if forward { nearby.max(start + group).min(last) } else { nearby.min(start.saturating_sub(group)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intervals_reverse_gaps_and_repeated_starts() {
        let r = Rotation::new("ω", vec![361., 360., 358., 357.5, 360.], vec![360., 359., 357.5, 357., 359.]).unwrap();
        assert_eq!(r.locate(360., 0), Some(1));
        assert_eq!(r.locate(360., 4), Some(4));
        assert_eq!(r.locate(358.5, 2), None);
        assert_eq!(r.locate(357.8, 0), Some(2));
        assert_eq!(r.locate(1., 0), None);
        assert_eq!(r.page(0, 1, 3., true), 2);
        assert_eq!(r.page(2, 2, 0.1, false), 0);
        assert_eq!(r.page(0, 2, 90., true), 4);
        assert_eq!(r.page(4, 2, 90., true), 4);
    }
    #[test]
    fn float_boundaries_and_stills() {
        let r =
            Rotation::new("ω", vec![42., 42.1f32 as f64, 42.2f32 as f64], vec![42.1f32 as f64, 42.2f32 as f64, 42.3])
                .unwrap();
        assert_eq!(r.locate(42.2, 1), Some(2));
        assert_eq!(r.label(1), "ω 42.10°");
        assert!(Rotation::new("ω", vec![0.; 3], vec![0.; 3]).is_none());
    }
}
