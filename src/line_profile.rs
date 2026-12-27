//! Line profiles use detector coordinates, with pixel (i,j) centred at (i+0.5,j+0.5).
use crate::{frame::Frame, geometry::Geometry};
use egui::{Pos2, Vec2, pos2};
pub mod export;
mod period;
mod row;
pub use period::Fit;

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
pub struct Settings {
    pub lattice: bool,
    pub refine: bool,
    pub corridor: u32,
    pub snr: u32,
    pub separation: u32,
    pub missing: bool,
    pub subtract: bool,
    pub markers: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lattice: true,
            refine: true,
            corridor: 10,
            snr: 4,
            separation: 3,
            missing: true,
            subtract: false,
            markers: true,
        }
    }
}

pub struct PeakInfo {
    pub sample: usize,
    pub snr: f32,
    pub resolution: Option<f64>,
    pub crossings: Option<[f32; 2]>,
}

impl PeakInfo {
    pub fn fwhm(&self) -> Option<f32> {
        self.crossings.map(|[l, r]| r - l)
    }
}

impl Analysis {
    pub fn accepted(&self, i: usize) -> bool {
        self.fit.as_ref().is_none_or(|f| f.accepted[i])
    }

    pub fn mean_width(&self) -> Option<f32> {
        let mut n = 0;
        let mut sum = 0.;
        for (i, p) in self.details.iter().enumerate() {
            if self.accepted(i)
                && let Some(w) = p.fwhm()
            {
                sum += w;
                n += 1;
            }
        }
        (n > 0).then(|| sum / n as f32)
    }

    pub fn point(&self, d: f32) -> Pos2 {
        self.line[0] + (self.line[1] - self.line[0]).normalized() * d
    }
}

pub struct Analysis {
    pub original: [Pos2; 2],
    pub width: u32,
    pub settings: Settings,
    pub raw: Vec<f32>,
    pub background: Vec<f32>,
    pub details: Vec<PeakInfo>,
    pub line: [Pos2; 2],
    pub peaks: Vec<f32>,
    pub rejected: Vec<Pos2>,
    pub fit: Option<Fit>,
    pub refined: bool,
    pub gaps: usize,
    pub pairs: Vec<Option<f64>>,
}

fn pixel(frame: &Frame, x: i32, y: i32) -> Option<f32> {
    if x < 0 || y < 0 || x >= frame.width as i32 || y >= frame.height as i32 {
        return None;
    }
    let i = y as usize * frame.width as usize + x as usize;
    let value = frame.pixels[i];
    (!frame.is_masked_index(i) && !frame.is_saturated(value)).then_some(value as f32)
}

fn interpolate(frame: &Frame, p: Pos2) -> Option<f32> {
    if p.x < 0. || p.y < 0. || p.x >= frame.width as f32 || p.y >= frame.height as f32 {
        return None;
    }
    let x = (p.x - 0.5).floor() as i32;
    let y = (p.y - 0.5).floor() as i32;
    let a = p.x - 0.5 - x as f32;
    let b = p.y - 0.5 - y as f32;
    let mut sum = 0.;
    let mut coverage = 0.;
    for (i, wx) in [(x, 1. - a), (x + 1, a)] {
        for (j, wy) in [(y, 1. - b), (y + 1, b)] {
            let weight = wx * wy;
            if weight > 0.
                && let Some(v) = pixel(frame, i, j)
            {
                sum += weight * v;
                coverage += weight;
            }
        }
    }
    (coverage >= 0.5).then(|| sum / coverage)
}

/// An incomplete cross-section is a gap, never a zero-count measurement.
pub fn sample(frame: &Frame, start: Pos2, end: Pos2, width: u32) -> Vec<f32> {
    let len = start.distance(end);
    if len < 1. {
        return vec![];
    }
    let n = len.round() as usize;
    let normal = (end - start).normalized().rot90();
    (0..=n)
        .map(|i| {
            let p = start.lerp(end, i as f32 / n as f32);
            (0..width)
                .map(|k| interpolate(frame, p + normal * (k as f32 - (width - 1) as f32 * 0.5)))
                .sum::<Option<f32>>()
                .unwrap_or(f32::NAN)
        })
        .collect()
}

fn median(values: &mut [f32]) -> f32 {
    let n = values.len() / 2;
    *values.select_nth_unstable_by(n, f32::total_cmp).1
}

// Robust running baseline and local noise, with a Poisson floor for sparse counts.
fn background(data: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let mut window = Vec::with_capacity(31);
    (0..data.len())
        .map(|i| {
            window.clear();
            window
                .extend(data[i.saturating_sub(15)..(i + 16).min(data.len())].iter().copied().filter(|v| v.is_finite()));
            if window.is_empty() {
                return (0., 1.);
            }
            let bg = median(&mut window);
            for v in &mut window {
                *v = (*v - bg).abs();
            }
            (bg, (1.4826 * median(&mut window)).max(bg.sqrt()).max(1.))
        })
        .unzip()
}

// Interpolate both edges on the background-corrected trace. A missing
// sample or a second rise before half height makes that edge ambiguous.
fn half_height(signal: &[f32], i: usize, scale: f32) -> Option<[f32; 2]> {
    let half = signal[i] * 0.5;
    let edge = |step: isize| {
        let mut j = i;
        loop {
            let k = j.checked_add_signed(step)?;
            let next = *signal.get(k)?;
            if !next.is_finite() || next > signal[j] {
                return None;
            }
            if next <= half {
                let t = (signal[j] - half) / (signal[j] - next);
                return Some((j as f32 + step as f32 * t) * scale);
            }
            j = k;
        }
    };
    Some([edge(-1)?, edge(1)?])
}

fn detect(raw: &[f32], signal: &[f32], noise: &[f32], snr: f32, separation: f32) -> Vec<(f32, usize)> {
    let mut peaks = Vec::new();
    for (i, &v) in signal.iter().enumerate() {
        if !v.is_finite() || v < snr * noise[i] {
            continue;
        }
        let l = if i == 0 { 0. } else { signal[i - 1] };
        let r = signal.get(i + 1).copied().unwrap_or(0.);
        if !(v > l && v >= r) {
            continue;
        }
        let radius = separation.ceil() as usize;
        let low = |s: &[f32]| s.iter().copied().take_while(|x| x.is_finite()).fold(v, f32::min);
        let left =
            signal[i.saturating_sub(radius)..i].iter().rev().copied().take_while(|x| x.is_finite()).fold(v, f32::min);
        let right = low(&signal[i + 1..(i + 1 + radius).min(signal.len())]);
        if i > 0 && i + 1 < signal.len() && v - left.max(right) < snr * noise[i] * 0.5 {
            continue;
        }
        // Subpixel centre of the peak core. Avoid pulling clipped endpoints inward.
        let extent = (radius / 2).clamp(2, 3).min(i).min(signal.len() - 1 - i);
        let mut moment = 0.;
        let mut total = 0.;
        for j in i - extent..=i + extent {
            let weight = (raw[j] - (raw[i] - v)).max(0.);
            moment += (j as f32 - i as f32) * weight;
            total += weight;
        }
        let shift = (moment / total).clamp(-0.5, 0.5);
        peaks.push((i as f32 + shift, v, i));
    }
    peaks.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
    let mut selected: Vec<(f32, usize)> = Vec::new();
    for (x, _, i) in peaks {
        if selected.iter().all(|&(p, _)| (p - x).abs() >= separation) {
            selected.push((x, i));
        }
    }
    selected.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    selected
}

// Scattering vector in reciprocal Å, without the 2π factor.
fn q(frame: &Frame, p: Pos2) -> Option<[f64; 3]> {
    let g = Geometry::from_metadata(&frame.metadata)?;
    let py = frame.metadata.pixel_size_y.unwrap_or(g.pixel_size);
    if py <= 0. {
        return None;
    }
    let x = (p.x as f64 - g.beam_center.0) * g.pixel_size;
    let y = (p.y as f64 - g.beam_center.1) * py;
    let length = x.hypot(y).hypot(g.distance);
    let q = [x / length, y / length, g.distance / length - 1.].map(|c| c / g.wavelength);
    q.iter().all(|v| v.is_finite()).then_some(q)
}

pub fn analyze(frame: &Frame, original: [Pos2; 2], width: u32, cfg: Settings) -> (Vec<f32>, Analysis) {
    let (line, mut rejected) = if cfg.lattice && cfg.refine && original[0].distance(original[1]) >= 3. {
        row::refine(frame, original, cfg)
    } else {
        (original, vec![])
    };
    let [a, b] = line;
    let raw = sample(frame, a, b, width);
    let gaps = raw.iter().filter(|v| !v.is_finite()).count();
    let (bg, noise) = background(&raw);
    let signal: Vec<_> = raw.iter().zip(&bg).map(|(v, b)| v - b).collect();
    let scale = a.distance(b) / raw.len().saturating_sub(1).max(1) as f32;
    let detected = detect(&raw, &signal, &noise, cfg.snr as f32, cfg.separation as f32 / scale.max(0.5));
    let peaks: Vec<_> = detected.iter().map(|&(x, _)| x * scale).collect();
    let direction = (b - a).normalized();
    let vectors: Vec<_> = peaks.iter().map(|&x| q(frame, a + direction * x)).collect();
    let details = detected
        .iter()
        .zip(&vectors)
        .map(|(&(_, i), v)| PeakInfo {
            sample: i,
            snr: signal[i] / noise[i],
            crossings: half_height(&signal, i, scale),
            resolution: v.and_then(|q| {
                let norm = q[0].hypot(q[1]).hypot(q[2]);
                (norm > 0.).then(|| norm.recip())
            }),
        })
        .collect();
    let pairs = vectors
        .windows(2)
        .map(|pair| {
            let (u, v) = (pair[0]?, pair[1]?);
            let delta = (u[0] - v[0]).hypot(u[1] - v[1]).hypot(u[2] - v[2]);
            (delta > 0.).then(|| delta.recip())
        })
        .collect();
    let fit = if cfg.lattice { period::fit(&peaks, &vectors, &signal, scale, cfg) } else { None };
    if let Some(f) = &fit {
        for (&x, &keep) in peaks.iter().zip(&f.accepted) {
            if !keep {
                rejected.push(a + direction * x);
            }
        }
    }
    (
        if cfg.subtract { signal } else { raw.clone() },
        Analysis {
            original,
            width,
            settings: cfg,
            raw,
            background: bg,
            details,
            line,
            peaks,
            rejected,
            fit,
            refined: line != original,
            gaps,
            pairs,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::FrameMetadata;
    fn frame() -> Frame {
        Frame {
            width: 160,
            height: 80,
            pixels: vec![10; 160 * 80],
            pixel_mask: None,
            saturation_value: 65535,
            metadata: FrameMetadata {
                beam_center_x: Some(80.5),
                beam_center_y: Some(-459.5),
                detector_distance: Some(0.2),
                wavelength: Some(1.),
                pixel_size_x: Some(75e-6),
                pixel_size_y: Some(75e-6),
                ..Default::default()
            },
        }
    }
    fn add(f: &mut Frame, x: usize, y: usize, amp: u16) {
        for j in y - 2..=y + 2 {
            for i in x - 2..=x + 2 {
                let r2 = i.abs_diff(x).pow(2) + j.abs_diff(y).pow(2);
                f.pixels[j * 160 + i] += (amp as f32 * (-0.5 * r2 as f32).exp()).round() as u16;
            }
        }
    }

    #[test]
    fn width_interpolates_half_height_and_rejects_gaps_clipping_and_overlap() {
        let trace = [0., 4., 8., 10., 6., 2., 0.];
        assert_eq!(half_height(&trace, 3, 2.), Some([2.5, 8.5]));
        assert!(half_height(&trace[2..], 1, 1.).is_none());
        assert!(half_height(&[0., 10., f32::NAN, 0.], 1, 1.).is_none());
        assert!(half_height(&[0., 10., 7., 9., 0.], 1, 1.).is_none());
    }

    #[test]
    fn background_display_does_not_change_peak_widths() {
        let mut f = frame();
        for x in [20, 40, 60, 80] {
            add(&mut f, x, 40, 500);
        }
        let line = [pos2(4.5, 40.5), pos2(100.5, 40.5)];
        let (_, a) = analyze(&f, line, 3, Settings::default());
        let (_, b) = analyze(&f, line, 3, Settings { subtract: true, ..Default::default() });
        let w = a.mean_width().unwrap();
        assert!((w - 2.45).abs() < 0.04);
        assert_eq!(b.mean_width(), Some(w));
        assert!(a.fit.unwrap().period_se < 0.001);
    }

    #[test]
    fn export_preserves_missing_samples_peak_details_and_results() {
        use export::Format;
        let mut f = frame();
        for x in [20, 40, 60, 100, 120] {
            add(&mut f, x, 40, 300);
        }
        f.pixels[40 * 160 + 80] = u16::MAX;
        let (_, a) = analyze(&f, [pos2(5.5, 40.5), pos2(134.5, 40.5)], 3, Settings::default());
        let dir = std::env::temp_dir().join(format!("pumpkin-peak-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let json = export::save(&a, &f, Format::Json, &dir).unwrap();
        let next = export::save(&a, &f, Format::Json, &dir).unwrap();
        assert_ne!(json, next);
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
        let records = doc["records"].as_array().unwrap();
        assert_eq!(records[75]["valid"], false);
        assert!(records[75]["raw_counts"].is_null());
        assert!(records.iter().any(|r| r["type"] == "predicted"));
        assert!(records.iter().any(|r| r["type"] == "peak" && r["fwhm_px"].is_number()));
        assert!(records.last().unwrap()["repeat_se_A"].is_number());
        let csv = export::save(&a, &f, Format::Csv, &dir).unwrap();
        let text = std::fs::read_to_string(&csv).unwrap();
        let columns = text.lines().next().unwrap().split(',').count();
        assert!(text.lines().all(|s| s.split(',').count() == columns));
        assert_eq!(text.lines().count(), records.len() + 1);
        assert!(!text.contains("NaN"));
        for path in [json, next, csv] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn tangential_equal_resolution_pair_has_finite_repeat() {
        let mut f = frame();
        add(&mut f, 70, 40, 100);
        add(&mut f, 90, 40, 200);
        let (_, a) = analyze(&f, [pos2(54.5, 40.5), pos2(106.5, 40.5)], 3, Settings::default());
        assert!(a.fit.is_none());
        assert!((a.pairs[0].unwrap() - 135.658).abs() < 0.01);
    }

    #[test]
    fn finds_weak_peaks_and_missing_order_after_row_refinement() {
        let mut f = frame();
        for x in [20, 40, 60, 100, 120, 140] {
            add(&mut f, x, 40, if x == 20 { 9000 } else { 60 });
        }
        add(&mut f, 53, 47, 300);
        let line = [pos2(8.5, 35.5), pos2(151.5, 43.5)];
        let (_, a) = analyze(&f, line, 3, Settings::default());
        assert!(a.refined);
        assert!(a.line.iter().all(|p| (p.y - 40.5).abs() < 0.1));
        assert!(!a.rejected.is_empty());
        let fit = a.fit.unwrap();
        assert_eq!(fit.accepted.iter().filter(|&&b| b).count(), 6);
        assert_eq!(fit.missing.len(), 1);
        assert!((fit.period - 20.).abs() < 0.05);
        assert!((fit.repeat.unwrap() - 135.66).abs() < 0.1);
        let (_, manual) = analyze(&f, line, 3, Settings { lattice: false, ..Default::default() });
        assert_eq!(manual.line, line);
        assert!(manual.fit.is_none());
    }

    #[test]
    fn gaps_are_not_signal_and_even_bands_are_centered() {
        let mut f = frame();
        for y in 0..80 {
            f.pixels[y * 160..(y + 1) * 160].fill(y as u16);
        }
        f.pixels[40 * 160 + 45] = 65535;
        let mut mask = vec![0; 160 * 80];
        mask[40 * 160 + 46] = 1;
        f.pixel_mask = Some(mask.into());
        let data = sample(&f, pos2(44.5, 40.5), pos2(47.5, 40.5), 1);
        assert_eq!(data[0], 40.);
        assert!(data[1].is_nan() && data[2].is_nan());
        assert_eq!(sample(&f, pos2(20.5, 40.5), pos2(24.5, 40.5), 2), vec![80.; 5]);
    }

    #[test]
    fn multiple_periods_without_geometry_and_no_twelve_peak_cutoff() {
        let mut f = frame();
        f.metadata = Default::default();
        for x in (10..151).step_by(10) {
            add(&mut f, x, 40, 120);
        }
        let (_, a) = analyze(&f, [pos2(154.5, 40.5), pos2(4.5, 40.5)], 3, Settings::default());
        assert_eq!(a.peaks.len(), 15);
        let fit = a.fit.unwrap();
        assert!((fit.period - 10.).abs() < 0.01);
        assert!(fit.repeat.is_none());
    }

    #[test]
    fn fitted_row_rejects_unrelated_peaks_and_respects_missing_option() {
        let mut f = frame();
        for x in [20, 40, 60, 73, 100, 120, 140] {
            add(&mut f, x, 40, 100);
        }
        let line = [pos2(5.5, 40.5), pos2(154.5, 40.5)];
        let (_, a) = analyze(&f, line, 3, Settings::default());
        let fit = a.fit.unwrap();
        assert!((fit.period - 20.).abs() < 0.1);
        assert!(!fit.accepted[3]);
        assert_eq!(fit.missing.len(), 1);
        let (_, b) = analyze(&f, line, 3, Settings { missing: false, ..Default::default() });
        assert!(b.fit.is_none_or(|fit| fit.missing.is_empty()));
    }

    #[test]
    fn vertical_row_uses_y_pitch_and_energy_fallback() {
        let mut f = frame();
        f.metadata.beam_center_y = Some(40.5);
        f.metadata.pixel_size_y = Some(150e-6);
        f.metadata.wavelength = None;
        f.metadata.incident_energy = Some(crate::frame::HC_EV_ANGSTROM);
        for y in [10, 30, 50, 70] {
            add(&mut f, 80, y, 200);
        }
        let line = [pos2(78.5, 3.5), pos2(83.5, 76.5)];
        let (_, a) = analyze(&f, line, 3, Settings::default());
        assert!((a.fit.unwrap().repeat.unwrap() - 66.68).abs() < 0.1);
    }

    #[test]
    fn ignores_flat_profiles_and_detects_spaced_peaks() {
        let mut data = vec![0.; 80];
        let noise = vec![1.; 80];
        assert!(detect(&data, &data, &noise, 4., 3.).is_empty());
        for x in [18, 42, 65] {
            data[x] = 100.;
        }
        assert_eq!(detect(&data, &data, &noise, 4., 3.), vec![(18., 18), (42., 42), (65., 65)]);
    }
}
