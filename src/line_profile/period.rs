use super::Settings;

pub struct Fit {
    pub origin: f32,
    pub period: f32,
    pub accepted: Vec<bool>,
    pub missing: Vec<f32>,
    pub rms: f32,
    pub repeat: Option<f64>,
    pub period_se: f64,
    pub repeat_se: Option<f64>,
}

pub(super) fn regression(points: &[(f32, f32)]) -> Option<(f32, f32)> {
    let n = points.len() as f32;
    let mx = points.iter().map(|p| p.0).sum::<f32>() / n;
    let my = points.iter().map(|p| p.1).sum::<f32>() / n;
    let variance = points.iter().map(|p| (p.0 - mx).powi(2)).sum::<f32>();
    if variance <= 0. {
        return None;
    }
    let slope = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f32>() / variance;
    Some((my - slope * mx, slope))
}

// Ordinary least squares with a free intercept. Errors are conditional on the
// selected peaks and their assigned orders, excluding geometry calibration.
fn slope_error(orders: &[(usize, i32)], value: impl Fn(usize) -> f64, slope: f64) -> f64 {
    let count = orders.len() as f64;
    let mean_n = orders.iter().map(|p| p.1 as f64).sum::<f64>() / count;
    let mean_v = orders.iter().map(|p| value(p.0)).sum::<f64>() / count;
    let mut ss = 0.;
    let mut residual = 0.;
    for &(i, n) in orders {
        let dn = n as f64 - mean_n;
        ss += dn * dn;
        residual += (value(i) - mean_v - slope * dn).powi(2);
    }
    (residual / ((count - 2.) * ss)).sqrt()
}

// Fit a vector slope against integer order, allowing an arbitrary reciprocal origin.
fn repeat(orders: &[(usize, i32)], vectors: &[Option<[f64; 3]>]) -> Option<(f64, f64)> {
    let mean = orders.iter().map(|p| p.1 as f64).sum::<f64>() / orders.len() as f64;
    let mut numerator = [0.; 3];
    let mut variance = 0.;
    for &(i, n) in orders {
        let dn = n as f64 - mean;
        variance += dn * dn;
        for (sum, q) in numerator.iter_mut().zip(vectors[i]?) {
            *sum += dn * q;
        }
    }
    let norm = numerator.iter().map(|v| v * v).sum::<f64>().sqrt();
    if norm <= 0. {
        return None;
    }
    // Project the residual covariance onto the fitted direction for the
    // uncertainty in |Δq|, then propagate through its reciprocal.
    let axis = numerator.map(|c| c / norm);
    let projected = |i: usize| vectors[i].unwrap().iter().zip(axis).map(|(a, b)| a * b).sum();
    let d = variance / norm;
    let se = slope_error(orders, projected, d.recip()) * d * d;
    Some((d, se))
}

fn correlation(signal: &[f32], lag: usize) -> f32 {
    if lag == 0 || lag >= signal.len() {
        return 0.;
    }
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (&a, &b) in signal.iter().zip(&signal[lag..]) {
        if a.is_finite() && b.is_finite() {
            ab += a * b;
            aa += a * a;
            bb += b * b;
        }
    }
    ab / (aa * bb).sqrt().max(1.)
}

fn assign(peaks: &[f32], origin: f32, period: f32) -> Vec<(usize, i32)> {
    let tolerance = (period * 0.1).clamp(0.65, 2.);
    let mut matches: Vec<(usize, i32)> = Vec::new();
    for (i, &x) in peaks.iter().enumerate() {
        let n = ((x - origin) / period).round() as i32;
        let expected = origin + n as f32 * period;
        if (x - expected).abs() > tolerance {
            continue;
        }
        if let Some(&(last, order)) = matches.last()
            && n == order
        {
            if (peaks[last] - expected).abs() <= (x - expected).abs() {
                continue;
            }
            matches.pop();
        }
        matches.push((i, n));
    }
    matches
}

pub(super) fn fit(
    peaks: &[f32],
    vectors: &[Option<[f64; 3]>],
    signal: &[f32],
    scale: f32,
    cfg: Settings,
) -> Option<Fit> {
    if peaks.len() < 3 {
        return None;
    }
    // Vote in half-pixel bins. Nearby pairs constrain periods even when orders are absent.
    let mut votes = vec![(0usize, 0.); (2. * peaks[peaks.len() - 1]).ceil() as usize + 2];
    for (i, &x) in peaks.iter().enumerate() {
        for (j, &y) in peaks[i + 1..].iter().take(8).enumerate() {
            for order in j + 1..=j + if cfg.missing { 4 } else { 1 } {
                let p = (y - x) / order as f32;
                if p + 0.1 < cfg.separation as f32 {
                    continue;
                }
                let bin = &mut votes[(2. * p).round() as usize];
                bin.0 += 1;
                bin.1 += p;
            }
        }
    }
    votes.sort_unstable_by_key(|v| std::cmp::Reverse(v.0));
    let mut best = None;
    let mut best_score = 0.;
    for (count, sum) in votes.into_iter().take(32).take_while(|v| v.0 > 0) {
        let candidate = sum / count as f32;
        let corr = correlation(signal, (candidate / scale).round() as usize);
        for &seed in peaks.iter().step_by(peaks.len().div_ceil(12)) {
            let (mut origin, mut period) = (seed, candidate);
            for _ in 0..3 {
                let points: Vec<_> = assign(peaks, origin, period).iter().map(|&(i, n)| (n as f32, peaks[i])).collect();
                if points.len() < 3 {
                    break;
                }
                if let Some(line) = regression(&points) {
                    (origin, period) = line;
                }
            }
            let orders = assign(peaks, origin, period);
            if orders.len() < 3 || orders.len() * 2 < peaks.len() {
                continue;
            }
            let first = orders[0].1;
            let last = orders.last().unwrap().1;
            let gaps = (last - first + 1) as usize - orders.len();
            if gaps > orders.len() || (!cfg.missing && gaps > 0) {
                continue;
            }
            let rms = (orders.iter().map(|&(i, n)| (peaks[i] - origin - period * n as f32).powi(2)).sum::<f32>()
                / orders.len() as f32)
                .sqrt();
            let score = orders.len() as f32 - 0.55 * gaps as f32 - 0.8 * rms + 0.4 * corr;
            if score <= best_score {
                continue;
            }
            best_score = score;
            let mut accepted = vec![false; peaks.len()];
            for &(i, _) in &orders {
                accepted[i] = true
            }
            let missing =
                orders.windows(2).flat_map(|w| w[0].1 + 1..w[1].1).map(|n| origin + period * n as f32).collect();
            let (repeat, repeat_se) = repeat(&orders, vectors).unzip();
            best = Some(Fit {
                origin: origin + first as f32 * period,
                period,
                accepted,
                missing,
                rms,
                period_se: slope_error(&orders, |i| peaks[i] as f64, period as f64),
                repeat,
                repeat_se,
            });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_errors_use_assigned_orders_and_projected_residuals() {
        let orders = [(0, 0), (1, 1), (2, 3), (3, 4)];
        let residuals = [1., -1., -1., 1.];
        let vectors = orders.map(|(i, n)| Some([0.005 * n as f64 + residuals[i] * 0.0001, 0.002, 0.]));
        let (d, se) = repeat(&orders, &vectors).unwrap();
        assert!((d - 200.).abs() < 1e-8);
        // Four residuals of magnitude 0.0001, two degrees of freedom, Sxx=10.
        assert!((se - 4. / 5f64.sqrt()).abs() < 1e-8);
        assert!(repeat(&orders, &[None; 4]).is_none());
    }
}
