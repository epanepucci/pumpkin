use std::sync::{Arc, mpsc};

use egui::{Color32, ColorImage, Context, Painter, Pos2, Rect, Response, TextureHandle, TextureOptions, Ui};

use crate::frame::Frame;
use crate::mask_api::{self, DetectorMask};
use crate::monitor::MonitorConfig;
use crate::viewport::ViewState;

const MAX_BRUSH: u32 = 100;
/// Pixels masked on the detector when the mask was downloaded.
const EXISTING_COLOR: [u8; 4] = [230, 60, 60, 150];
/// Pixels added by the user.
const ADDED_COLOR: [u8; 4] = [60, 255, 120, 200];

/// Classification bits from the SIMPLON manual (bit 0, "gap", is not user-assignable).
const CLASSES: [(u32, &str); 4] =
    [(1 << 1, "Dead"), (1 << 2, "Under-responding"), (1 << 3, "Over-responding"), (1 << 4, "Noisy")];

#[derive(Clone, Copy, PartialEq)]
enum Brush {
    Pan,
    Paint,
    Erase,
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    Upload { added: usize, removed: usize, reclassified: usize },
    Discard,
}

enum Reply {
    Downloaded(MonitorConfig, anyhow::Result<DetectorMask>),
    Uploaded(Vec<u32>, anyhow::Result<Option<std::path::PathBuf>>),
}

/// A downloaded mask and the edits made to it.
struct Session {
    /// Where the mask came from; uploads always go back to the same detector.
    cfg: MonitorConfig,
    /// As downloaded. Pixels masked here can never be changed by the brush.
    original: DetectorMask,
    edited: DetectorMask,
    /// What the detector is believed to hold now.
    on_detector: Vec<u32>,
    added: usize,
    unsaved: bool,
    /// One entry per stroke: (pixel index, value before the stroke).
    undo: Vec<Vec<(usize, u32)>>,
    redo: Vec<Vec<(usize, u32)>>,
    stroke: Vec<(usize, u32)>,
    texture: Option<TextureHandle>,
    /// Region (x0, y0, x1, y1) of the texture that is out of date.
    dirty: Option<(u32, u32, u32, u32)>,
    /// All-masked frame shown when no image of the same size is displayed.
    blank: Arc<Frame>,
}

impl Session {
    fn new(cfg: MonitorConfig, mask: DetectorMask) -> Self {
        let n = mask.values.len();
        let blank = Frame {
            pixels: vec![0; n],
            pixel_mask: Some(Arc::from(vec![1u8; n])),
            width: mask.width,
            height: mask.height,
            saturation_value: u16::MAX,
            metadata: Default::default(),
        };
        Self {
            cfg,
            on_detector: mask.values.clone(),
            edited: mask.clone(),
            original: mask,
            added: 0,
            unsaved: false,
            undo: Vec::new(),
            redo: Vec::new(),
            stroke: Vec::new(),
            texture: None,
            dirty: None,
            blank: Arc::new(blank),
        }
    }

    fn set_pixel(&mut self, index: usize, value: u32) {
        let old = std::mem::replace(&mut self.edited.values[index], value);
        self.added = self.added + usize::from(value != 0) - usize::from(old != 0);
        let (x, y) = (index as u32 % self.edited.width, index as u32 / self.edited.width);
        let d = self.dirty.get_or_insert((x, y, x + 1, y + 1));
        *d = (d.0.min(x), d.1.min(y), d.2.max(x + 1), d.3.max(y + 1));
    }

    /// Top-left pixel of a `size`-wide brush centred on image position `pos`.
    fn brush_origin(pos: Pos2, size: u32) -> (i64, i64) {
        let half = (size as f32 - 1.0) * 0.5;
        ((pos.x - half).floor() as i64, (pos.y - half).floor() as i64)
    }

    /// Stamp the brush along the segment `from`..`to` (image coordinates).
    /// `value` 0 erases. Pixels masked in the downloaded mask are left alone, and
    /// painting does not reclassify pixels that were already added.
    fn stamp_line(&mut self, from: Pos2, to: Pos2, size: u32, value: u32) {
        let (w, h) = (self.edited.width as i64, self.edited.height as i64);
        let steps = (to - from).abs().max_elem().ceil().max(1.0) as usize;
        let mut last = None;
        for i in 0..=steps {
            let origin = Self::brush_origin(from + (to - from) * (i as f32 / steps as f32), size);
            if last == Some(origin) {
                continue;
            }
            last = Some(origin);
            let (x0, y0) = origin;
            for y in y0.max(0)..(y0 + size as i64).min(h) {
                for x in x0.max(0)..(x0 + size as i64).min(w) {
                    let index = (y * w + x) as usize;
                    let old = self.edited.values[index];
                    if self.original.values[index] == 0 && (old == 0) != (value == 0) {
                        self.stroke.push((index, old));
                        self.set_pixel(index, value);
                    }
                }
            }
        }
    }

    fn end_stroke(&mut self) {
        if !self.stroke.is_empty() {
            self.redo.clear();
            self.undo.push(std::mem::take(&mut self.stroke));
            self.update_unsaved();
        }
    }

    /// Reverse a stroke in place, keeping the displaced values for the inverse action.
    fn reverse(&mut self, stroke: &mut [(usize, u32)]) {
        stroke.reverse();
        for (index, value) in stroke {
            let displaced = self.edited.values[*index];
            self.set_pixel(*index, *value);
            *value = displaced;
        }
        self.update_unsaved();
    }

    fn undo(&mut self) {
        self.end_stroke();
        if let Some(mut stroke) = self.undo.pop() {
            self.reverse(&mut stroke);
            self.redo.push(stroke);
        }
    }

    fn redo(&mut self) {
        self.end_stroke();
        if let Some(mut stroke) = self.redo.pop() {
            self.reverse(&mut stroke);
            self.undo.push(stroke);
        }
    }

    // Compute once per confirmation, relative to the last successful readback.
    fn upload_summary(&self) -> Confirm {
        let (mut added, mut removed, mut reclassified) = (0, 0, 0);
        for (&old, &new) in self.on_detector.iter().zip(&self.edited.values) {
            match (old, new) {
                (a, b) if a == b => {}
                (0, _) => added += 1,
                (_, 0) => removed += 1,
                _ => reclassified += 1,
            }
        }
        Confirm::Upload { added, removed, reclassified }
    }

    fn update_unsaved(&mut self) {
        self.unsaved = self.edited.values != self.on_detector;
    }

    fn color(&self, index: usize) -> Color32 {
        let [r, g, b, a] = if self.original.values[index] != 0 {
            EXISTING_COLOR
        } else if self.edited.values[index] != 0 {
            ADDED_COLOR
        } else {
            return Color32::TRANSPARENT;
        };
        Color32::from_rgba_unmultiplied(r, g, b, a)
    }

    /// Bring the texture up to date, re-uploading only the region that changed.
    fn texture(&mut self, ctx: &Context) -> egui::TextureId {
        let (w, h) = (self.edited.width, self.edited.height);
        let (x0, y0, x1, y1) = match (&self.texture, self.dirty.take()) {
            (Some(t), None) => return t.id(),
            (Some(_), Some(d)) => d,
            (None, _) => (0, 0, w, h),
        };
        let pixels = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (y as usize) * (w as usize) + x as usize))
            .map(|i| self.color(i))
            .collect();
        let image = ColorImage::new([(x1 - x0) as usize, (y1 - y0) as usize], pixels);
        match &mut self.texture {
            Some(t) => {
                t.set_partial([x0 as usize, y0 as usize], image, TextureOptions::NEAREST);
                t.id()
            }
            None => self.texture.insert(ctx.load_texture("pixel_mask", image, TextureOptions::NEAREST)).id(),
        }
    }
}

/// The "Pixel mask" tool: download the detector's mask, paint on it, upload it back.
pub struct MaskEditor {
    session: Option<Session>,
    brush: Brush,
    brush_size: u32,
    /// Index into `CLASSES` of the value given to painted pixels.
    class: usize,
    /// Draw the mask over the current image rather than on its own.
    over_image: bool,
    /// Previous brush position (image coordinates) while the button is held.
    last_pos: Option<Pos2>,
    /// Description of the network operation in progress.
    busy: Option<&'static str>,
    confirm: Option<Confirm>,
    status: Option<Result<String, String>>,
    fit_requested: bool,
    tx: mpsc::Sender<Reply>,
    rx: mpsc::Receiver<Reply>,
}

impl Default for MaskEditor {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            session: None,
            brush: Brush::Pan,
            brush_size: 1,
            class: 0,
            over_image: true,
            last_pos: None,
            busy: None,
            confirm: None,
            status: None,
            fit_requested: false,
            tx,
            rx,
        }
    }
}

impl MaskEditor {
    /// Collect results of network operations.
    pub fn poll(&mut self) {
        while let Ok(reply) = self.rx.try_recv() {
            self.busy = None;
            match reply {
                Reply::Downloaded(cfg, Ok(mask)) => {
                    let masked = mask.values.iter().filter(|&&v| v != 0).count();
                    self.status =
                        Some(Ok(format!("Downloaded {}×{} mask, {masked} pixels masked", mask.width, mask.height)));
                    self.session = Some(Session::new(cfg, mask));
                    self.last_pos = None;
                    self.fit_requested = true;
                }
                Reply::Downloaded(_, Err(e)) => self.set_error("Download failed", &e),
                Reply::Uploaded(values, Ok(backup)) => {
                    if let Some(s) = &mut self.session {
                        s.on_detector = values;
                        s.update_unsaved();
                    }
                    self.status = Some(Ok(match backup {
                        Some(p) => format!("Uploaded and verified. Previous mask saved to {}", p.display()),
                        None => "The detector already has this mask".to_string(),
                    }));
                }
                Reply::Uploaded(_, Err(e)) => self.set_error("Upload failed", &e),
            }
        }
    }

    fn set_error(&mut self, what: &str, e: &anyhow::Error) {
        let msg = format!("{what}: {e:#}");
        eprintln!("Mask: {msg}");
        self.status = Some(Err(msg));
    }

    fn start_download(&mut self, ctx: &Context, dcu_url: &str) {
        let cfg =
            MonitorConfig { dcu_url: dcu_url.trim_end_matches('/').to_string(), api_version: "1.8.0".to_string() };
        self.busy = Some("Downloading mask…");
        self.status = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        tokio::spawn(async move {
            let result = mask_api::download(&cfg).await;
            let _ = tx.send(Reply::Downloaded(cfg, result));
            ctx.request_repaint();
        });
    }

    fn start_upload(&mut self, ctx: &Context) {
        let Some(s) = &mut self.session else { return };
        s.end_stroke();
        self.last_pos = None;
        let Some(home) = std::env::var_os("HOME") else {
            self.status = Some(Err("Upload failed: HOME is not set, cannot save a backup".to_string()));
            return;
        };
        let dir = std::path::PathBuf::from(home).join(".config").join("pumpkin").join("mask_backups");
        let (cfg, edited) = (s.cfg.clone(), s.edited.clone());
        let mut expected = s.original.clone();
        expected.values.clone_from(&s.on_detector);
        self.busy = Some("Uploading mask…");
        self.status = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        tokio::spawn(async move {
            let result = mask_api::upload(&cfg, &expected, &edited, &dir).await;
            let _ = tx.send(Reply::Uploaded(edited.values, result));
            ctx.request_repaint();
        });
    }

    pub fn unsaved(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.unsaved || !s.stroke.is_empty())
    }

    pub fn source(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.cfg.dcu_url.as_str())
    }

    pub fn toolbar(&mut self, ui: &mut Ui) {
        let Some(s) = &mut self.session else { return };
        let idle = self.busy.is_none() && self.confirm.is_none();
        ui.add_enabled_ui(idle, |ui| {
            ui.selectable_value(&mut self.brush, Brush::Pan, "Pan").on_hover_text("Drag to move the image without editing the mask");
            ui.selectable_value(&mut self.brush, Brush::Paint, "Paint").on_hover_text("Drag to mask pixels with the selected class");
            ui.selectable_value(&mut self.brush, Brush::Erase, "Erase").on_hover_text("Remove your additions while preserving the original detector mask");
            ui.separator();
            if ui.add_enabled(!s.undo.is_empty(), egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
                s.undo();
            }
            if ui.add_enabled(!s.redo.is_empty(), egui::Button::new("Redo")).on_hover_text("Ctrl+Shift+Z").clicked() {
                s.redo();
            }
        });
        ui.label(match self.brush {
            Brush::Pan => "Left-drag to pan",
            Brush::Paint => "Left-drag to paint · Middle-drag to pan",
            Brush::Erase => "Left-drag to erase additions · Middle-drag to pan",
        });
    }

    pub fn show(&mut self, ui: &mut Ui, dcu_url: &str) {
        ui.heading("Detector mask");
        let idle = self.busy.is_none() && self.confirm.is_none();

        if ui
            .add_enabled(idle && !dcu_url.trim().is_empty(), egui::Button::new("Download from detector"))
            .on_hover_text(format!("Read the pixel mask from {dcu_url}"))
            .clicked()
        {
            if self.session.as_ref().is_some_and(|s| s.unsaved) {
                self.confirm = Some(Confirm::Discard);
            } else {
                self.start_download(ui.ctx(), dcu_url);
            }
        }

        if let Some(s) = &mut self.session {
            if s.cfg.dcu_url != dcu_url.trim_end_matches('/') {
                ui.colored_label(
                    Color32::YELLOW,
                    format!("Download source changed to {dcu_url}. Uploads still target {}.", s.cfg.dcu_url),
                );
            }
            ui.separator();
            ui.heading("Brush");
            ui.add_enabled_ui(idle, |ui| {
                ui.add(egui::Slider::new(&mut self.brush_size, 1..=MAX_BRUSH).logarithmic(true).text("Brush (px)")).on_hover_text("Set the brush size in detector pixels");
                egui::ComboBox::from_label("Mark as")
                    .selected_text(CLASSES[self.class].1)
                    .show_ui(ui, |ui| {
                        for (i, (_, label)) in CLASSES.iter().enumerate() {
                            ui.selectable_value(&mut self.class, i, *label);
                        }
                    })
                    .response
                    .on_hover_text("Recorded in the mask; every class has the same effect on the data");
            });
            ui.checkbox(&mut self.over_image, "Show over current image")
                .on_hover_text("Only possible when the image has the same size as the mask");

            let [r, g, b, _] = EXISTING_COLOR;
            ui.colored_label(Color32::from_rgb(r, g, b), "■ Original detector mask");
            let [r, g, b, _] = ADDED_COLOR;
            ui.colored_label(Color32::from_rgb(r, g, b), format!("■ Added: {} pixels", s.added));

            ui.separator();
            if ui
                .add_enabled(idle && s.unsaved, egui::Button::new("Upload to detector…"))
                .on_hover_text("Review changes before writing to the source detector")
                .clicked()
            {
                self.confirm = Some(s.upload_summary());
            }
            if s.unsaved {
                ui.label("Edits stay in memory when you exit the editor. Quitting Pumpkin discards them.");
            }
        } else {
            ui.label("Download the detector mask to start. Existing masked pixels are protected.");
        }

        if let Some(what) = self.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(what);
            });
        }
        match &self.status {
            Some(Ok(msg)) => {
                ui.label(msg);
            }
            Some(Err(msg)) => {
                ui.colored_label(ui.visuals().error_fg_color, msg);
            }
            None => {}
        }
    }

    /// Confirmation dialog, shown on top of everything else.
    pub fn show_confirm(&mut self, ctx: &Context, dcu_url: &str) {
        let Some(confirm) = self.confirm else { return };
        let Some(s) = &self.session else { return };
        let (text, action) = match confirm {
            Confirm::Upload { added, removed, reclassified } => (
                format!(
                    "Replace the pixel mask on {}?\n\nPixels added: {added}\nPixels removed: {removed}\nPixels reclassified: {reclassified}\n\nThe detector keeps the new mask for future collections.",
                    s.cfg.dcu_url
                ),
                "Upload",
            ),
            Confirm::Discard => (
                "Downloading again discards your edits that have not been uploaded.".to_string(),
                "Discard and download",
            ),
        };
        let modal = egui::Modal::new(egui::Id::unique("mask_confirm")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| (ui.button("Cancel").clicked(), ui.button(action).clicked())).inner
        });
        let (cancelled, accepted) = modal.inner;
        if accepted {
            self.confirm = None;
            match confirm {
                Confirm::Upload { .. } => self.start_upload(ctx),
                Confirm::Discard => self.start_download(ctx, dcu_url),
            }
        } else if cancelled || modal.should_close() {
            self.confirm = None;
        }
    }

    /// Put the brush away, keeping whatever it has painted so far.
    pub fn reset_to_pan(&mut self) {
        self.end_stroke();
        self.brush = Brush::Pan;
    }

    pub fn cancel_confirm(&mut self) {
        self.confirm = None;
    }

    /// The frame the viewport should show while the tool is open: `current` if the mask
    /// can be drawn over it, otherwise a blank frame (flagged `true`) of the mask's size.
    pub fn display_frame(&self, current: Option<Arc<Frame>>) -> Option<(Arc<Frame>, bool)> {
        let Some(s) = &self.session else { return current.map(|f| (f, false)) };
        match current {
            Some(f) if self.over_image && (f.width, f.height) == (s.edited.width, s.edited.height) => Some((f, false)),
            _ => Some((s.blank.clone(), true)),
        }
    }

    /// True once after a download, when the view should be fitted to a mask shown on its own.
    pub fn take_fit_request(&mut self) -> bool {
        std::mem::take(&mut self.fit_requested)
    }

    pub fn texture(&mut self, ctx: &Context) -> Option<egui::TextureId> {
        self.session.as_mut().map(|s| s.texture(ctx))
    }

    /// True if the left button edits the mask rather than panning.
    pub fn brush_active(&self) -> bool {
        self.session.is_some() && self.brush != Brush::Pan && self.busy.is_none() && self.confirm.is_none()
    }

    pub fn is_stroking(&self) -> bool {
        self.last_pos.is_some()
    }

    /// Finish the stroke in progress, if any.
    pub fn end_stroke(&mut self) {
        self.last_pos = None;
        if let Some(s) = &mut self.session {
            s.end_stroke();
        }
    }

    pub fn undo(&mut self) {
        if self.busy.is_none() && self.confirm.is_none() && !self.is_stroking() {
            if let Some(s) = &mut self.session {
                s.undo();
            }
        }
    }

    pub fn redo(&mut self) {
        if self.busy.is_none()
            && self.confirm.is_none()
            && !self.is_stroking()
            && let Some(s) = &mut self.session
        {
            s.redo();
        }
    }

    /// Apply brush input from the viewport.
    pub fn handle_input(&mut self, response: &Response, view: &ViewState, origin: Pos2) {
        let held = response.is_pointer_button_down_on() && response.ctx.input(|i| i.pointer.primary_down());
        // A press and release within one UI frame is only visible as a click.
        let tapped = response.clicked() && !self.is_stroking();
        let value = if self.brush == Brush::Paint { CLASSES[self.class].0 } else { 0 };
        if let (true, Some(pos), Some(s)) = (held || tapped, response.interact_pointer_pos(), &mut self.session) {
            let pos = view.screen_to_image(pos, origin);
            s.stamp_line(self.last_pos.unwrap_or(pos), pos, self.brush_size, value);
            self.last_pos = Some(pos);
        }
        if !held {
            self.end_stroke();
        }
    }

    /// Outline the pixels the brush would touch.
    pub fn draw_cursor(&self, painter: &Painter, view: &ViewState, origin: Pos2, hover: Pos2) {
        let (x, y) = Session::brush_origin(view.screen_to_image(hover, origin), self.brush_size);
        let min = view.image_to_screen(Pos2::new(x as f32, y as f32), origin);
        let rect = Rect::from_min_size(min, egui::Vec2::splat(self.brush_size as f32 * view.zoom));
        let color = if self.brush == Brush::Paint { Color32::from_rgb(60, 255, 120) } else { Color32::WHITE };
        painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0_f32, color), egui::StrokeKind::Outside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(values: Vec<u32>, width: u32, height: u32) -> MaskEditor {
        let cfg = MonitorConfig { dcu_url: "http://test".into(), api_version: "1.8.0".into() };
        MaskEditor {
            session: Some(Session::new(cfg, DetectorMask::for_test(values, width, height))),
            brush: Brush::Paint,
            ..Default::default()
        }
    }

    #[test]
    fn paints_only_unmasked_pixels_and_undoes_strokes() {
        let mut e = editor(vec![0, 1, 0, 0, 0], 5, 1);
        let s = e.session.as_mut().unwrap();
        s.stamp_line(Pos2::new(0.5, 0.5), Pos2::new(3.5, 0.5), 1, 16);
        s.end_stroke();
        assert_eq!(s.edited.values, [16, 1, 16, 16, 0]);
        assert_eq!(s.added, 3);
        assert!(s.unsaved);

        // Painting again does not reclassify; erasing spares the detector's own pixels.
        s.stamp_line(Pos2::new(0.5, 0.5), Pos2::new(0.5, 0.5), 1, 2);
        s.end_stroke();
        assert_eq!(s.undo.len(), 1);
        s.stamp_line(Pos2::new(0.5, 0.5), Pos2::new(2.5, 0.5), 1, 0);
        s.end_stroke();
        assert_eq!(s.edited.values, [0, 1, 0, 16, 0]);

        s.undo();
        assert_eq!(s.edited.values, [16, 1, 16, 16, 0]);
        s.undo();
        assert_eq!(s.edited, s.original);
        assert_eq!((s.added, s.unsaved), (0, false));
    }

    #[test]
    fn redo_restores_strokes_and_new_edits_clear_redo() {
        let mut e = editor(vec![0, 1, 0], 3, 1);
        let a = Pos2::new(0.5, 0.5);
        let b = Pos2::new(2.5, 0.5);
        let s = e.session.as_mut().unwrap();
        s.stamp_line(a, b, 1, 16);
        s.end_stroke();
        s.on_detector.clone_from(&s.edited.values);
        s.stamp_line(a, b, 1, 0);
        s.end_stroke();
        e.undo();
        assert!(!e.unsaved());
        e.redo();
        assert!(e.unsaved());
        assert_eq!(e.session.as_ref().unwrap().edited.values, [0, 1, 0]);
        e.undo();
        let s = e.session.as_mut().unwrap();
        s.stamp_line(a, a, 1, 0);
        s.end_stroke();
        assert!(s.redo.is_empty());
        assert!(matches!(s.upload_summary(), Confirm::Upload { added: 0, removed: 1, reclassified: 0 }));
        assert_eq!(s.edited.values, [0, 1, 16]);
    }

    #[test]
    fn reset_to_pan_keeps_the_stroke_in_progress() {
        let mut e = editor(vec![0; 4], 4, 1);
        e.session.as_mut().unwrap().stamp_line(Pos2::new(0.5, 0.5), Pos2::new(1.5, 0.5), 1, 2);
        e.last_pos = Some(Pos2::new(1.5, 0.5));
        e.reset_to_pan();
        assert!(!e.brush_active() && !e.is_stroking());
        let s = e.session.as_ref().unwrap();
        assert_eq!((s.added, s.undo.len(), s.unsaved), (2, 1, true));
    }

    #[test]
    fn brush_covers_size_pixels_and_clips_at_edges() {
        for size in 1..=4 {
            let mut e = editor(vec![0; 100], 10, 10);
            let s = e.session.as_mut().unwrap();
            s.stamp_line(Pos2::new(5.5, 5.5), Pos2::new(5.5, 5.5), size, 2);
            assert_eq!(s.added, (size * size) as usize);
            assert_ne!(s.edited.values[55], 0);
        }
        let mut e = editor(vec![0; 100], 10, 10);
        let s = e.session.as_mut().unwrap();
        s.stamp_line(Pos2::new(-50.0, -50.0), Pos2::new(0.5, 0.5), 3, 2);
        assert_eq!(s.added, 4);
    }

    /// Drive the brush with synthetic pointer events through a real egui pass.
    #[test]
    fn pointer_events_paint_and_texture_updates() {
        let ctx = Context::default();
        let mut e = editor(vec![0; 400], 20, 20);
        let view = ViewState { zoom: 10.0, offset: egui::Vec2::ZERO };
        let button = |x, y, pressed| egui::Event::PointerButton {
            pos: Pos2::new(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let moved = |x, y| egui::Event::PointerMoved(Pos2::new(x, y));
        let mut run = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::Vec2::splat(200.0))),
                events,
                ..Default::default()
            };
            let _ = crate::run_test_ui(&ctx, input, |root| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    let r = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                    e.handle_input(&r, &view, rect.min);
                });
                e.texture(&ctx);
            });
            let s = e.session.as_ref().unwrap();
            (s.added, s.undo.len())
        };
        run(vec![moved(15.0, 15.0)]);
        assert_eq!(run(vec![moved(15.0, 15.0)]), (0, 0)); // hovering paints nothing
        assert_eq!(run(vec![button(15.0, 15.0, true)]), (1, 0));
        assert_eq!(run(vec![moved(65.0, 15.0)]), (6, 0));
        assert_eq!(run(vec![button(65.0, 15.0, false)]), (6, 1));
        assert_eq!(run(vec![moved(150.0, 150.0)]), (6, 1));
        // Press and release in a single UI frame.
        let tap = run(vec![moved(155.0, 155.0), button(155.0, 155.0, true), button(155.0, 155.0, false)]);
        assert_eq!(tap, (7, 2));
        assert_eq!(run(vec![moved(20.0, 180.0)]), (7, 2));
    }
}
