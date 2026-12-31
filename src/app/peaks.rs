//! Full-frame peak search. Intensities are detector counts, independent of display settings.
use super::PumpkinApp;
use crate::frame::Frame;
use egui::{Align2, Color32, FontId, Pos2, Ui, pos2, vec2};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, VecDeque},
    sync::{Arc, mpsc},
};

const MAX_ROWS: usize = 1_000_000;
const INK: Color32 = Color32::from_rgb(255, 112, 192);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Peak {
    x: u32,
    y: u32,
    counts: u16,
}

impl Peak {
    fn center(self) -> Pos2 {
        pos2(self.x as f32 + 0.5, self.y as f32 + 0.5)
    }
}

fn neighbors(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    (y.saturating_sub(1)..=(y + 1).min(h - 1))
        .flat_map(move |row| (x.saturating_sub(1)..=(x + 1).min(w - 1)).map(move |col| row * w + col))
        .filter(move |&j| j != i)
}

fn find(frame: &Frame, limit: usize) -> Vec<Peak> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let pixels = &frame.pixels;
    let mut best = BinaryHeap::new();
    // One bit per pixel, allocated only if the frame has tied maxima.
    let mut visited = Vec::<u64>::new();
    let mark = |bits: &mut [u64], i: usize| {
        let word = &mut bits[i / 64];
        let bit = 1 << (i % 64);
        let new = *word & bit == 0;
        *word |= bit;
        new
    };
    let mut queue = VecDeque::new();
    for (i, &counts) in pixels.iter().enumerate() {
        // The heap root is the weakest retained peak. Earlier pixels win ties.
        if counts == 0
            || frame.is_saturated(counts)
            || (best.len() == limit && best.peek().is_some_and(|&(Reverse(min), _)| counts <= min))
            || frame.is_masked_index(i)
        {
            continue;
        }
        // A saturated neighbor still rules out a local maximum on its shoulder.
        // Only the first pixel of a plateau can enter the heap.
        let mut flat = false;
        let mut lower = false;
        if neighbors(i, w, h).any(|j| {
            if frame.is_masked_index(j) {
                return false;
            }
            if pixels[j] < counts {
                lower = true;
                return false;
            }
            flat |= pixels[j] == counts;
            pixels[j] > counts || j < i
        }) {
            continue;
        }
        if flat {
            // Check the entire connected plateau, including distant brighter shoulders.
            if visited.is_empty() {
                visited.resize(pixels.len().div_ceil(64), 0);
            }
            if !mark(&mut visited, i) {
                continue;
            }
            let mut higher = false;
            queue.push_back(i);
            while let Some(k) = queue.pop_front() {
                for j in neighbors(k, w, h) {
                    if frame.is_masked_index(j) {
                        continue;
                    }
                    if pixels[j] == counts {
                        if mark(&mut visited, j) {
                            queue.push_back(j);
                        }
                    } else {
                        higher |= pixels[j] > counts;
                        lower |= pixels[j] < counts;
                    }
                }
            }
            if higher {
                continue;
            }
        }
        if !lower {
            continue;
        }
        if best.len() == limit {
            best.pop();
        }
        best.push((Reverse(counts), i));
    }
    best.into_sorted_vec()
        .into_iter()
        .map(|(Reverse(counts), i)| Peak { x: (i % w) as u32, y: (i / w) as u32, counts })
        .collect()
}

struct Results {
    limit: usize,
    rows: Vec<Peak>,
}

struct Search {
    receiver: mpsc::Receiver<Results>,
    obsolete: bool,
}

pub(super) struct PeakFinder {
    enabled: bool,
    limit: usize,
    search: Option<Search>,
    results: Option<Results>,
    selected: Option<usize>,
    focus: Option<Pos2>,
}

impl Default for PeakFinder {
    fn default() -> Self {
        Self { enabled: false, limit: 200, search: None, results: None, selected: None, focus: None }
    }
}

impl PeakFinder {
    pub(super) fn invalidate(&mut self) {
        self.results = None;
        self.selected = None;
        self.focus = None;
        if let Some(search) = &mut self.search {
            search.obsolete = true;
        }
    }

    // Keep at most one frame in flight even when browsing or monitoring rapidly.
    fn update(&mut self, ctx: &egui::Context, frame: &Arc<Frame>) {
        if let Some(search) = &self.search {
            match search.receiver.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(results) if !search.obsolete => self.results = Some(results),
                _ => {}
            }
            self.search = None;
        }
        if self.results.as_ref().is_some_and(|r| r.limit >= self.limit || r.rows.len() < r.limit) {
            return;
        }
        let limit = self.limit.max(256).next_power_of_two();
        let (sender, receiver) = mpsc::channel();
        let frame = Arc::clone(frame);
        let ctx = ctx.clone();
        rayon::spawn(move || {
            let rows = find(&frame, limit);
            let _ = sender.send(Results { limit, rows });
            ctx.request_repaint();
        });
        self.search = Some(Search { receiver, obsolete: false });
    }

    pub(super) fn controls(&mut self, ui: &mut Ui, frame: Option<&Arc<Frame>>) -> Color32 {
        if ui
            .checkbox(&mut self.enabled, egui::RichText::new("Peak Finder").strong())
            .on_hover_text("List local maxima by pixel counts across the whole frame")
            .changed()
        {
            self.selected = None;
        }
        if !self.enabled {
            return INK;
        }
        ui.horizontal(|ui| {
            ui.label("Peaks");
            if ui.add_enabled(self.limit > 1, egui::Button::new("−")).on_hover_text("List one fewer peak").clicked() {
                self.limit -= 1;
            }
            ui.add(crate::numeric::entry(&mut self.limit, 1..=MAX_ROWS))
                .on_hover_text("Maximum number of peaks to list");
            if ui
                .add_enabled(self.limit < MAX_ROWS, egui::Button::new("+"))
                .on_hover_text("List one more peak")
                .clicked()
            {
                self.limit += 1;
            }
        });
        if self.selected.is_some_and(|i| i >= self.limit) {
            self.selected = None;
        }
        let Some(frame) = frame else {
            ui.small("Load a frame to find peaks.");
            return INK;
        };
        self.update(ui.ctx(), frame);
        if self.search.is_some() {
            ui.small("Finding peaks…");
        }
        if let Some(results) = &self.results {
            let n = self.limit.min(results.rows.len());
            if n == 0 {
                ui.small("No peaks found.");
                return INK;
            }
            ui.spacing_mut().item_spacing.y = 1.;
            let height = ui.text_style_height(&egui::TextStyle::Monospace) + 5.;
            let width = ui.available_width() - ui.spacing().scroll.allocated_width();
            let row = |ui: &mut Ui, fields: [&str; 4], selected: bool, sense| {
                let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
                let style = ui.style().interact_selectable(&response, selected);
                if selected || response.hovered() {
                    ui.painter().rect_filled(rect, 2., style.bg_fill);
                }
                for (field, fraction) in fields.into_iter().zip([0.21, 0.45, 0.69, 0.98]) {
                    ui.painter().text(
                        pos2(rect.left() + fraction * width, rect.center().y),
                        Align2::RIGHT_CENTER,
                        field,
                        FontId::monospace(12.),
                        style.text_color(),
                    );
                }
                response
            };
            row(ui, ["#", "X", "Y", "Counts"], false, egui::Sense::hover())
                .on_hover_text("Zero-based detector pixels and peak counts");
            egui::ScrollArea::vertical().id_salt("peak_rows").max_height(220.).show_rows(ui, height, n, |ui, range| {
                for i in range {
                    let p = results.rows[i];
                    let response = row(
                        ui,
                        [&(i + 1).to_string(), &p.x.to_string(), &p.y.to_string(), &p.counts.to_string()],
                        self.selected == Some(i),
                        egui::Sense::click(),
                    )
                    .on_hover_text("Click to highlight. Double-click to center at 200%.");
                    if response.clicked() {
                        if (response.double_clicked() || response.triple_clicked()) && self.selected == Some(i) {
                            self.focus = Some(p.center());
                        }
                        self.selected = Some(i);
                    }
                }
            });
        }
        INK
    }

    pub(super) fn paint(&self, painter: &egui::Painter, view: &crate::viewport::ViewState, origin: Pos2) {
        if let Some(i) = self.selected
            && let Some(results) = &self.results
        {
            let pos = view.image_to_screen(results.rows[i].center(), origin);
            let radius = (view.zoom * 0.8 + 5.).max(10.);
            painter.circle_stroke(pos, radius, (4., Color32::BLACK));
            painter.circle_stroke(pos, radius, (2., INK));
        }
    }
}

impl PumpkinApp {
    pub(super) fn focus_peak(&mut self, viewport: egui::Rect) -> bool {
        let Some(center) = self.peak_finder.focus.take() else { return false };
        self.view.zoom = 2.;
        self.view.offset = center.to_vec2() - viewport.size() / (2. * self.view.zoom);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, pixels: &[u16]) -> Frame {
        Frame {
            width,
            height: pixels.len() as u32 / width,
            pixels: pixels.to_vec(),
            saturation_value: 100,
            pixel_mask: None,
            metadata: Default::default(),
        }
    }

    #[test]
    fn ranks_valid_maxima_and_breaks_ties_in_detector_order() {
        let mut f = frame(5, &[25, 0, 25, 0, 99, 0, 0, 0, 0, 0, 100, 0, 10, 0, 80, 90, 0, 0, 20, 0]);
        f.pixel_mask = Some(Arc::from([0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        let peaks = find(&f, 200);
        assert_eq!(
            peaks,
            [Peak { x: 4, y: 2, counts: 80 }, Peak { x: 0, y: 0, counts: 25 }, Peak { x: 2, y: 0, counts: 25 },]
        );
        assert_eq!(find(&f, 2), peaks[..2]);
    }

    #[test]
    fn plateaus_count_once_and_must_exceed_their_entire_boundary() {
        assert!(find(&frame(3, &[7; 9]), 10).is_empty());
        assert!(find(&frame(3, &[0; 9]), 10).is_empty());
        assert_eq!(find(&frame(5, &[0, 8, 8, 8, 9]), 10), [Peak { x: 4, y: 0, counts: 9 }]);
        assert_eq!(find(&frame(3, &[7, 0, 7, 0, 7, 0]), 10), [Peak { x: 0, y: 0, counts: 7 }]);
    }

    #[test]
    fn growing_the_limit_keeps_the_strongest_rows_in_order() {
        let mut pixels = vec![0; 600];
        for i in 0..300 {
            pixels[2 * i] = (i + 1) as u16;
        }
        let mut f = frame(600, &pixels);
        f.saturation_value = 1000;
        let first = find(&f, 200);
        let more = find(&f, 275);
        assert_eq!(first.len(), 200);
        assert_eq!(more.len(), 275);
        assert_eq!(first, more[..200]);
        assert_eq!(first[0].counts, 300);
        assert_eq!(more[274].counts, 26);
        f.saturation_value = 50;
        assert_eq!(find(&f, 200)[0].counts, 49);
    }

    #[test]
    fn stale_search_cannot_replace_current_results() {
        let ctx = egui::Context::default();
        let mut finder = PeakFinder::default();
        assert_eq!(finder.limit, 200);
        finder.update(&ctx, &Arc::new(frame(2, &[9, 0])));
        finder.invalidate();
        let current = Arc::new(frame(2, &[0, 5]));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while finder.results.is_none() {
            finder.update(&ctx, &current);
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(finder.results.unwrap().rows, [Peak { x: 1, y: 0, counts: 5 }]);
    }
}
