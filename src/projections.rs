//! Intensity profiles across the image: one value per pixel column of the visible
//! region (plotted under the image) and one per pixel row (plotted to its right).

use egui::{Color32, Pos2, Rect, Stroke};

use crate::frame::Frame;
use crate::viewport::ViewState;

/// Height of the bottom plot and width of the right one, in points.
pub const PLOT_SIZE: f32 = 90.0;

/// Column and row profiles of one region of a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Projections {
    /// First column (`x0`) and row (`y0`) of the region.
    pub x0: usize,
    pub y0: usize,
    /// One value per column `x0..x0 + cols.len()`; `None` when every pixel of the
    /// column in the region is masked or saturated.
    pub cols: Vec<Option<f64>>,
    /// One value per row `y0..y0 + rows.len()`, likewise.
    pub rows: Vec<Option<f64>>,
}

/// Profiles of the pixels `x0..x1` × `y0..y1`: the sum (or with `mean`, the mean) of
/// each column and row, leaving out masked pixels and pixels at or above `saturation`.
pub fn compute(frame: &Frame, x0: usize, x1: usize, y0: usize, y1: usize, saturation: u16, mean: bool) -> Projections {
    let w = frame.width as usize;
    let (x1, y1) = (x1.min(w), y1.min(frame.height as usize));
    let (x0, y0) = (x0.min(x1), y0.min(y1));
    let (nx, ny) = (x1 - x0, y1 - y0);
    let mut col_sum = vec![0u64; nx];
    let mut col_n = vec![0u32; nx];
    let mut row_sum = vec![0u64; ny];
    let mut row_n = vec![0u32; ny];
    let mask = frame.pixel_mask.as_deref();
    for (j, y) in (y0..y1).enumerate() {
        let start = y * w + x0;
        let pixels = &frame.pixels[start..start + nx];
        let mask_row = mask.and_then(|m| m.get(start..start + nx));
        let (mut rs, mut rn) = (0u64, 0u32);
        for (i, &v) in pixels.iter().enumerate() {
            if v >= saturation || mask_row.is_some_and(|m| m[i] != 0) {
                continue;
            }
            col_sum[i] += v as u64;
            col_n[i] += 1;
            rs += v as u64;
            rn += 1;
        }
        row_sum[j] = rs;
        row_n[j] = rn;
    }
    let value = |s: u64, n: u32| (n > 0).then(|| if mean { s as f64 / n as f64 } else { s as f64 });
    Projections {
        x0,
        y0,
        cols: col_sum.iter().zip(&col_n).map(|(&s, &n)| value(s, n)).collect(),
        rows: row_sum.iter().zip(&row_n).map(|(&s, &n)| value(s, n)).collect(),
    }
}

/// The pixel columns and rows of a `width` × `height` image that are at least partly
/// visible in `area`, as `(x0, x1, y0, y1)`.
pub fn visible_region(view: &ViewState, area: Rect, width: u32, height: u32) -> (usize, usize, usize, usize) {
    let a = view.screen_to_image(area.min, area.min);
    let b = view.screen_to_image(area.max, area.min);
    let clamp = |v: f32, max: u32| (v.max(0.0) as usize).min(max as usize);
    (
        clamp(a.x.floor(), width),
        clamp(b.x.ceil(), width),
        clamp(a.y.floor(), height),
        clamp(b.y.ceil(), height),
    )
}

/// Largest value of the profile, for its scale.
fn max_of(values: &[Option<f64>]) -> f64 {
    values.iter().flatten().fold(0.0, |m: f64, &v| m.max(v))
}

/// 0..1 position of `v` on a scale up to `max`, linear or logarithmic.
fn scaled(v: f64, max: f64, log: bool) -> f32 {
    if max <= 0.0 {
        return 0.0;
    }
    let t = if log { (1.0 + v).ln() / (1.0 + max).ln() } else { v / max };
    t.clamp(0.0, 1.0) as f32
}

/// Short form of a profile value: 12345 → "12.3k".
pub fn format_value(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.3}G", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.3}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}k", v / 1e3)
    } else if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

/// Step lines for one profile. `pos(k)` gives the screen interval of entry `k` along
/// the image axis; `point(along, t)` places a point at `along` with scaled value `t`.
/// Masked-out entries break the line.
fn step_lines(values: &[Option<f64>], max: f64, log: bool, pos: impl Fn(usize) -> (f32, f32), point: impl Fn(f32, f32) -> Pos2) -> Vec<Vec<Pos2>> {
    let mut lines = Vec::new();
    let mut current = Vec::new();
    for (k, v) in values.iter().enumerate() {
        match v {
            Some(v) => {
                let t = scaled(*v, max, log);
                let (a, b) = pos(k);
                current.push(point(a, t));
                current.push(point(b, t));
            }
            None => {
                if current.len() > 1 {
                    lines.push(std::mem::take(&mut current));
                }
                current.clear();
            }
        }
    }
    if current.len() > 1 {
        lines.push(current);
    }
    lines
}

/// Draw the profiles: columns in `bottom` (lined up with the image above it) and rows
/// in `right` (lined up with the image to its left). `image_origin` is the screen
/// position of the image area's top-left corner. `hover` is the image pixel under the
/// cursor, marked in both plots with its value.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    painter: &egui::Painter,
    p: &Projections,
    view: &ViewState,
    image_origin: Pos2,
    bottom: Rect,
    right: Rect,
    log: bool,
    mean: bool,
    hover: Option<(usize, usize)>,
) {
    let bg = Color32::from_gray(18);
    let line = Stroke::new(1.0_f32, Color32::from_rgb(255, 190, 60));
    let axis = Stroke::new(1.0_f32, Color32::from_gray(70));
    let text = Color32::from_gray(200);
    let font = egui::FontId::monospace(10.0);
    painter.rect_filled(bottom, 0.0, bg);
    painter.rect_filled(right, 0.0, bg);
    painter.rect_filled(Rect::from_min_max(Pos2::new(right.min.x, bottom.min.y), Pos2::new(right.max.x, bottom.max.y)), 0.0, bg);
    painter.hline(bottom.x_range(), bottom.min.y, axis);
    painter.vline(right.min.x, right.y_range(), axis);

    let pad = 4.0;
    let (cmax, rmax) = (max_of(&p.cols), max_of(&p.rows));
    let screen_x = |x: f32| view.image_to_screen(Pos2::new(x, 0.0), image_origin).x;
    let screen_y = |y: f32| view.image_to_screen(Pos2::new(0.0, y), image_origin).y;

    // Columns: values grow upwards from the bottom of the plot.
    let col_clip = painter.with_clip_rect(bottom);
    let h = bottom.height() - 2.0 * pad;
    for pts in step_lines(
        &p.cols,
        cmax,
        log,
        |k| (screen_x((p.x0 + k) as f32), screen_x((p.x0 + k + 1) as f32)),
        |x, t| Pos2::new(x, bottom.max.y - pad - t * h),
    ) {
        col_clip.add(egui::Shape::line(pts, line));
    }
    // Rows: values grow rightwards from the left edge of the plot.
    let row_clip = painter.with_clip_rect(right);
    let w = right.width() - 2.0 * pad;
    for pts in step_lines(
        &p.rows,
        rmax,
        log,
        |k| (screen_y((p.y0 + k) as f32), screen_y((p.y0 + k + 1) as f32)),
        |y, t| Pos2::new(right.min.x + pad + t * w, y),
    ) {
        row_clip.add(egui::Shape::line(pts, line));
    }

    // Scale labels: the largest value of each profile.
    let kind = if mean { "mean" } else { "sum" };
    let scale = if log { ", log" } else { "" };
    col_clip.text(
        Pos2::new(bottom.min.x + pad, bottom.min.y + pad),
        egui::Align2::LEFT_TOP,
        format!("columns {kind}{scale}  max {}", format_value(cmax)),
        font.clone(),
        text,
    );
    let corner = Rect::from_min_max(Pos2::new(right.min.x, bottom.min.y), Pos2::new(right.max.x, bottom.max.y));
    painter.with_clip_rect(corner).text(
        corner.left_top() + egui::vec2(pad, pad),
        egui::Align2::LEFT_TOP,
        format!("rows {kind}\nmax {}", format_value(rmax)),
        font.clone(),
        text,
    );

    // Cursor marker.
    if let Some((hx, hy)) = hover {
        let marker = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 200, 255, 200));
        if let Some(Some(v)) = hx.checked_sub(p.x0).and_then(|k| p.cols.get(k)) {
            let x = screen_x(hx as f32 + 0.5);
            col_clip.vline(x, bottom.y_range(), marker);
            col_clip.text(
                Pos2::new(bottom.max.x - pad, bottom.min.y + pad),
                egui::Align2::RIGHT_TOP,
                format!("x={hx}: {}", format_value(*v)),
                font.clone(),
                text,
            );
        }
        if let Some(Some(v)) = hy.checked_sub(p.y0).and_then(|k| p.rows.get(k)) {
            let y = screen_y(hy as f32 + 0.5);
            row_clip.hline(right.x_range(), y, marker);
            painter.with_clip_rect(corner).text(
                corner.left_bottom() + egui::vec2(pad, -pad),
                egui::Align2::LEFT_BOTTOM,
                format!("y={hy}: {}", format_value(*v)),
                font,
                text,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn frame(width: u32, pixels: Vec<u16>, mask: Option<Vec<u8>>) -> Frame {
        let height = pixels.len() as u32 / width;
        Frame {
            pixels,
            pixel_mask: mask.map(Arc::from),
            width,
            height,
            saturation_value: 100,
            metadata: Default::default(),
        }
    }

    #[test]
    fn sums_and_means_skip_masked_and_saturated_pixels() {
        // 3 x 2:  1  2 100(saturated)
        //         4  5   6(masked)
        let f = frame(3, vec![1, 2, 100, 4, 5, 6], Some(vec![0, 0, 0, 0, 0, 1]));
        let p = compute(&f, 0, 3, 0, 2, f.saturation_value, false);
        assert_eq!(p.cols, vec![Some(5.0), Some(7.0), None]);
        assert_eq!(p.rows, vec![Some(3.0), Some(9.0)]);
        let p = compute(&f, 0, 3, 0, 2, f.saturation_value, true);
        assert_eq!(p.cols, vec![Some(2.5), Some(3.5), None]);
        assert_eq!(p.rows, vec![Some(1.5), Some(4.5)]);
    }

    #[test]
    fn sub_region_and_out_of_range_bounds() {
        let f = frame(3, (0..9).collect(), None);
        let p = compute(&f, 1, 3, 1, 2, 100, false);
        assert_eq!((p.x0, p.y0), (1, 1));
        assert_eq!(p.cols, vec![Some(4.0), Some(5.0)]);
        assert_eq!(p.rows, vec![Some(9.0)]);
        let p = compute(&f, 2, 99, 5, 99, 100, false);
        assert!(p.rows.is_empty());
        assert_eq!(p.cols.len(), 1);
    }

    #[test]
    fn visible_region_follows_zoom_and_pan() {
        let view = ViewState { zoom: 2.0, offset: egui::vec2(10.5, 3.0) };
        let area = Rect::from_min_size(Pos2::new(100.0, 50.0), egui::vec2(40.0, 20.0));
        assert_eq!(visible_region(&view, area, 1000, 1000), (10, 31, 3, 13));
        assert_eq!(visible_region(&view, area, 20, 8), (10, 20, 3, 8));
    }

    #[test]
    fn masked_columns_break_the_line() {
        let vals = [Some(1.0), Some(2.0), None, Some(2.0)];
        let lines = step_lines(&vals, 2.0, false, |k| (k as f32, k as f32 + 1.0), |a, t| Pos2::new(a, t));
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], vec![Pos2::new(0.0, 0.5), Pos2::new(1.0, 0.5), Pos2::new(1.0, 1.0), Pos2::new(2.0, 1.0)]);
        assert_eq!(lines[1], vec![Pos2::new(3.0, 1.0), Pos2::new(4.0, 1.0)]);
    }

    /// Draw the profiles of a 4 x 3 image shown at zoom 10 and check where they land.
    #[test]
    fn plots_line_up_with_the_image() {
        let f = frame(4, vec![0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3], None);
        let p = compute(&f, 0, 4, 0, 3, 100, false);
        let view = ViewState { zoom: 10.0, offset: egui::Vec2::ZERO };
        let origin = Pos2::new(0.0, 0.0);
        let bottom = Rect::from_min_max(Pos2::new(0.0, 30.0), Pos2::new(40.0, 120.0));
        let right = Rect::from_min_max(Pos2::new(40.0, 0.0), Pos2::new(130.0, 30.0));
        let ctx = egui::Context::default();
        let out = crate::run_test_ui(&ctx, Default::default(), |root| {
            egui::CentralPanel::default().show(root, |ui| draw(ui.painter(), &p, &view, origin, bottom, right, false, false, Some((3, 1))));
        });
        let mut lines = Vec::new();
        let mut texts = Vec::new();
        fn walk(s: &egui::Shape, lines: &mut Vec<Vec<Pos2>>, texts: &mut Vec<String>) {
            match s {
                egui::Shape::Path(path) if path.points.len() > 2 => lines.push(path.points.clone()),
                egui::Shape::Text(t) => texts.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, lines, texts)),
                _ => {}
            }
        }
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut lines, &mut texts));
        assert_eq!(lines.len(), 2, "{lines:?}");
        // Columns sum to 0, 3, 6, 9: the last column (x 30..40) is at the top of the plot.
        let cols = &lines[0];
        assert_eq!(cols.first().unwrap().x, 0.0);
        assert_eq!(cols.last().unwrap(), &Pos2::new(40.0, bottom.min.y + 4.0));
        assert_eq!(cols[0].y, bottom.max.y - 4.0);
        // Rows all sum to 6: a vertical line at the right edge of the plot, y 0..30.
        let rows = &lines[1];
        assert!(rows.iter().all(|p| p.x == right.max.x - 4.0), "{rows:?}");
        assert_eq!((rows.first().unwrap().y, rows.last().unwrap().y), (0.0, 30.0));
        for t in ["columns sum  max 9", "rows sum\nmax 6", "x=3: 9", "y=1: 6"] {
            assert!(texts.iter().any(|x| x == t), "{t:?} not in {texts:?}");
        }
    }

    #[test]
    fn formats_and_scales() {
        assert_eq!(format_value(12.0), "12");
        assert_eq!(format_value(2.5), "2.50");
        assert_eq!(format_value(12345.0), "12.3k");
        assert_eq!(format_value(2.5e6), "2.500M");
        assert_eq!(scaled(50.0, 100.0, false), 0.5);
        assert_eq!(scaled(0.0, 100.0, true), 0.0);
        assert_eq!(scaled(100.0, 100.0, true), 1.0);
        assert_eq!(scaled(5.0, 0.0, false), 0.0);
    }
}
