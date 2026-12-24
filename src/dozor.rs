use std::path::{Path, PathBuf};

use serde::Deserialize;

// ─── JSON deserialization ─────────────────────────────────────────────────────

#[derive(Deserialize)]
struct RawFrame {
    number: u32,
    #[serde(rename = "dozorScore")]
    score: f64,
    #[serde(rename = "dozorSpotsNumOf")]
    spots: u64,
    #[serde(rename = "dozorVisibleResolution")]
    resolution: f64,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(rename = "imageQualityIndicators")]
    indicators: Vec<RawFrame>,
}

// ─── Public data types ────────────────────────────────────────────────────────

pub struct DozorFrame {
    pub number: u32,
    pub score: f32,
    pub spots: f32,
    pub resolution: f32,
}

pub struct DozorData {
    pub frames: Vec<DozorFrame>,
    // Per-series min/max for normalization.
    pub score_range: (f32, f32),
    pub spots_range: (f32, f32),
    pub resolution_range: (f32, f32),
}

fn value_range(iter: impl Iterator<Item = f32>) -> (f32, f32) {
    let (lo, hi) = iter.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    // Guard against a flat series.
    if (hi - lo).abs() < 1e-6 { (lo - 1.0, hi + 1.0) } else { (lo, hi) }
}

impl DozorData {
    fn build(mut raw: Vec<RawFrame>) -> Self {
        raw.sort_by_key(|r| r.number);
        let frames: Vec<DozorFrame> = raw
            .iter()
            .map(|r| DozorFrame {
                number: r.number,
                score: r.score as f32,
                spots: r.spots as f32,
                resolution: r.resolution as f32,
            })
            .collect();
        let score_range = value_range(frames.iter().map(|f| f.score));
        let spots_range = value_range(frames.iter().map(|f| f.spots));
        let resolution_range = value_range(frames.iter().map(|f| f.resolution));
        Self { frames, score_range, spots_range, resolution_range }
    }
}

// ─── Path finding ─────────────────────────────────────────────────────────────

/// Given a raw master file, derive the path to the PyDozor JSON if it exists.
///
/// Expected raw layout:
///   `…/<date>/raw/<protein>/<sample>/<sample>_<run>_master.h5`
///
/// Corresponding process layout:
///   `…/<date>/process/<protein>/<sample>/xds_<sample>_<run>_*/ControlPyDozor_*/outDataControlPyDozor.json`
pub fn find_dozor_json(master_path: &Path) -> Option<PathBuf> {
    let filename = master_path.file_name()?.to_str()?;
    let dataset = filename.strip_suffix("_master.h5")?; // e.g. "AaIspE-F2X-Entry-H1b_3"

    let sample_dir = master_path.parent()?;
    let sample = sample_dir.file_name()?.to_str()?; // e.g. "AaIspE-F2X-Entry-H1b"

    let protein_dir = sample_dir.parent()?;
    let protein = protein_dir.file_name()?.to_str()?; // e.g. "AaIspE"

    let raw_dir = protein_dir.parent()?;
    if raw_dir.file_name()?.to_str()? != "raw" {
        return None;
    }
    let date_dir = raw_dir.parent()?;

    let proc_sample_dir = date_dir.join("process").join(protein).join(sample);
    find_dozor_in(&proc_sample_dir, dataset)
}

fn find_dozor_in(sample_dir: &Path, dataset: &str) -> Option<PathBuf> {
    let xds_prefix = format!("xds_{dataset}_");
    let mut xds_dirs: Vec<PathBuf> = std::fs::read_dir(sample_dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&xds_prefix) && e.file_type().map(|t| t.is_dir()).unwrap_or(false)
        })
        .map(|e| e.path())
        .collect();
    xds_dirs.sort();

    for xds_dir in &xds_dirs {
        let mut dozor_dirs: Vec<PathBuf> = std::fs::read_dir(xds_dir)
            .ok()?
            .filter_map(|e| e.ok())
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("ControlPyDozor_") && e.file_type().map(|t| t.is_dir()).unwrap_or(false)
            })
            .map(|e| e.path())
            .collect();
        dozor_dirs.sort();

        for dozor_dir in &dozor_dirs {
            let json = dozor_dir.join("outDataControlPyDozor.json");
            if json.exists() {
                return Some(json);
            }
        }
    }
    None
}

// ─── Loading ──────────────────────────────────────────────────────────────────

pub fn load_dozor(path: &Path) -> Option<DozorData> {
    let text = std::fs::read_to_string(path).ok()?;
    let raw: RawFile = serde_json::from_str(&text).ok()?;
    if raw.indicators.is_empty() {
        return None;
    }
    Some(DozorData::build(raw.indicators))
}

// ─── Chart rendering ──────────────────────────────────────────────────────────

const SCORE_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 200, 50); // amber
const SPOTS_COLOR: egui::Color32 = egui::Color32::from_rgb(80, 200, 255); // cyan
const RESOL_COLOR: egui::Color32 = egui::Color32::from_rgb(100, 210, 100); // green

impl DozorData {
    // PyDozor normally starts at 1. Accept explicitly zero-based series too.
    fn base(&self) -> usize {
        usize::from(self.frames.first().is_some_and(|f| f.number != 0))
    }

    fn sample(&self, index: usize) -> Option<&DozorFrame> {
        let number = index + self.base();
        self.frames.binary_search_by_key(&number, |f| f.number as usize).ok().map(|i| &self.frames[i])
    }
}

fn index_at(axis: egui::Rangef, total: usize, x: f32) -> usize {
    let t = ((x - axis.min) / axis.span().max(1.)).clamp(0., 1.);
    (t * total.saturating_sub(1) as f32).round() as usize
}

/// The plot, navigation and slider all use the full, zero-based HDF5 axis.
/// Missing quality samples leave gaps instead of shifting later frames.
pub fn chart(ui: &mut egui::Ui, data: &DozorData, current: usize, total: usize, axis: egui::Rangef) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Dozor quality chart"));
    if rect.height() < 30. || axis.span() < 2. || total == 0 {
        return None;
    }
    // Visible grip over the panel's native top-edge resize target.
    let center = rect.center().x;
    ui.painter().hline(
        center - 24.0..=center + 24.0,
        rect.top() - 5.0,
        egui::Stroke::new(2.0_f32, egui::Color32::GRAY),
    );
    let painter = ui.painter_at(rect);
    let plot = rect.with_min_y(rect.top() + 22.);
    let x = |i: usize| axis.min + axis.span() * i as f32 / total.saturating_sub(1).max(1) as f32;
    let y = |v: f32, (lo, hi): (f32, f32)| plot.bottom() - (v - lo) / (hi - lo) * plot.height();
    let base = data.base();
    let mut segment: [Vec<egui::Pos2>; 3] = Default::default();
    let flush = |segment: &mut [Vec<egui::Pos2>; 3]| {
        for (points, color) in segment.iter_mut().zip([SCORE_COLOR, SPOTS_COLOR, RESOL_COLOR]) {
            if points.len() == 1 {
                painter.circle_filled(points[0], 2., color);
                points.clear();
            } else if !points.is_empty() {
                painter.add(egui::Shape::line(std::mem::take(points), egui::Stroke::new(1.0_f32, color)));
            }
        }
    };
    let mut previous = None;
    for f in &data.frames {
        let index = f.number as usize - base;
        if index >= total {
            break;
        }
        if previous.is_some_and(|prev| prev + 1 != index) {
            flush(&mut segment);
        }
        previous = Some(index);
        let px = x(index);
        segment[0].push(egui::pos2(px, y(f.score, data.score_range)));
        segment[1].push(egui::pos2(px, y(f.spots, data.spots_range)));
        let (lo, hi) = data.resolution_range;
        segment[2].push(egui::pos2(px, y(f.resolution, (hi, lo))));
    }
    flush(&mut segment);
    painter.vline(x(current), plot.y_range(), egui::Stroke::new(1.0_f32, egui::Color32::WHITE));
    let font = egui::FontId::monospace(12.);
    let mut left = rect.left();
    let sample = data.sample(current);
    for (label, color) in [
        (format!("Frame {current}"), egui::Color32::WHITE),
        (sample.map_or("Score –".into(), |f| format!("Score {:.1}", f.score)), SCORE_COLOR),
        (sample.map_or("Spots –".into(), |f| format!("Spots {}", f.spots as u32)), SPOTS_COLOR),
        (sample.map_or("Resolution –".into(), |f| format!("Resolution {:.3} Å", f.resolution)), RESOL_COLOR),
    ] {
        left = painter.text(egui::pos2(left, rect.top()), egui::Align2::LEFT_TOP, label, font.clone(), color).right()
            + 16.;
    }
    let selection = if response.clicked() || response.dragged() {
        response.interact_pointer_pos().map(|p| index_at(axis, total, p.x))
    } else {
        None
    };
    if let Some(pos) = response.hover_pos() {
        let index = index_at(axis, total, pos.x);
        painter.vline(x(index), plot.y_range(), egui::Stroke::new(1.0_f32, egui::Color32::GRAY));
        let text = data.sample(index).map_or_else(
            || format!("Frame {index}\nNo quality data"),
            |f| {
                format!(
                    "Frame {index}  (Dozor {})\nScore {:.1}\nSpots {}\nResolution {:.3} Å",
                    f.number, f.score, f.spots as u32, f.resolution
                )
            },
        );
        response.on_hover_cursor(egui::CursorIcon::Crosshair).on_hover_text(text);
    }
    selection
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chart_uses_dataset_indices_including_gaps() {
        let raw = |number| RawFrame { number, score: 1., spots: 2, resolution: 3. };
        let data = DozorData::build(vec![raw(4), raw(1)]);
        assert_eq!(data.sample(0).unwrap().number, 1);
        assert!(data.sample(1).is_none());
        assert_eq!(data.sample(3).unwrap().number, 4);
        let zero = DozorData::build(vec![raw(0), raw(3)]);
        assert_eq!(zero.sample(3).unwrap().number, 3);
        let axis = egui::Rangef::new(12., 112.);
        assert_eq!(index_at(axis, 11, 42.), 3);
        assert_eq!(index_at(axis, 11, 120.), 10);
        assert_eq!(index_at(axis, 1, 62.), 0);
    }
}
