//! Capture the displayed frame on the UI thread and serialize PNG writes off it.
use super::{PumpkinApp, theme};
use crate::{
    frame::Frame,
    image_render::ToneMapParams,
    png_export::{CropRect, export_png},
    viewport::OverlaySettings,
};
use std::{
    path::PathBuf,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Snapshot {
    frame: Arc<Frame>,
    params: ToneMapParams,
    overlays: OverlaySettings,
    crop: Option<CropRect>,
    scale: u32,
    directory: PathBuf,
}

impl Snapshot {
    fn write(self) -> anyhow::Result<PathBuf> {
        export_png(&self.frame, self.params, &self.overlays, &self.directory, self.crop, self.scale)
    }
}

#[derive(Default)]
pub(super) struct Saves {
    worker: Option<JoinHandle<anyhow::Result<PathBuf>>>,
    queued: Option<Snapshot>,
    notice: Option<(String, Instant)>,
}

impl Saves {
    fn notify(&mut self, text: String) {
        eprintln!("{text}");
        self.notice = Some((text, Instant::now() + Duration::from_secs(4)));
    }

    fn start(&mut self, snapshot: Snapshot) {
        match thread::Builder::new().name("png-export".into()).spawn(move || snapshot.write()) {
            Ok(worker) => self.worker = Some(worker),
            Err(e) => self.notify(format!("Could not start PNG export: {e}")),
        }
    }

    fn poll(&mut self) {
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let result = self.worker.take().unwrap().join();
            match result {
                Ok(Ok(path)) => self.notify(format!("Saved PNG: {}", path.display())),
                Ok(Err(e)) => self.notify(format!("PNG export failed: {e:#}")),
                Err(_) => self.notify("PNG export worker stopped unexpectedly".into()),
            }
            if let Some(next) = self.queued.take() {
                self.start(next);
            }
        }
    }

    pub(super) fn show(&mut self, ctx: &egui::Context) {
        self.poll();
        let now = Instant::now();
        if self.notice.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.notice = None;
        }
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        } else if let Some((_, until)) = &self.notice {
            ctx.request_repaint_after(*until - now);
        } else {
            return;
        }
        egui::Area::new(egui::Id::unique("png_save_status"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0., -34.])
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                theme::notification(ui, |ui| {
                    ui.set_max_width((ctx.content_rect().width() - 48.).clamp(80., 480.));
                    if self.worker.is_some() {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.).color(theme::NOTICE_INK));
                            let label =
                                if self.queued.is_some() { "Saving PNG… (one queued)" } else { "Saving PNG…" };
                            ui.label(egui::RichText::new(label).strong().color(theme::NOTICE_INK));
                        });
                    }
                    if let Some((message, _)) = &self.notice {
                        ui.label(message);
                    }
                });
            });
    }
}

impl Drop for Saves {
    fn drop(&mut self) {
        // Normal shutdown must not truncate an active save or lose the queued frame.
        if let Some(worker) = self.worker.take() {
            if let Ok(Err(e)) = worker.join() {
                eprintln!("PNG export failed: {e:#}");
            }
        }
        if let Some(next) = self.queued.take()
            && let Err(e) = next.write()
        {
            eprintln!("PNG export failed: {e:#}");
        }
    }
}

impl PumpkinApp {
    pub(super) fn save_png(&mut self) {
        let directory = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        self.save_png_to(directory);
    }

    pub(super) fn save_png_to(&mut self, directory: PathBuf) {
        let Some(frame) = &self.frame else { return };
        self.png_saves.poll();
        if self.png_saves.queued.is_some() {
            self.png_saves.notify("PNG queue full. Wait for a save to finish and try again.".into());
            return;
        }
        let crop = match self.output_crop(frame) {
            Ok(crop) => crop,
            Err(why) => {
                self.png_saves.notify(format!("PNG export skipped: {why}"));
                return;
            }
        };
        let snapshot = Snapshot {
            frame: Arc::clone(frame),
            params: self.tone_params(),
            overlays: self.overlays.clone(),
            crop,
            scale: self.save_scale,
            directory,
        };
        if self.png_saves.worker.is_some() {
            self.png_saves.queued = Some(snapshot);
        } else {
            self.png_saves.start(snapshot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_updates_while_worker_is_blocked_and_reports_failure() {
        let (release, wait) = std::sync::mpsc::channel();
        let mut saves = Saves::default();
        saves.worker = Some(thread::spawn(move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            anyhow::bail!("test write error")
        }));
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.global_style_mut(|s| {
            s.animation_time = 0.;
            // Inspect the frame rectangle separately from the popup shadow.
            s.visuals.popup_shadow = Default::default();
        });
        let draw = |saves: &mut Saves| crate::run_test_ui(&ctx, Default::default(), |ui| saves.show(ui.ctx()));
        let contains = |out: egui::FullOutput, label: &str| {
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(label)))
        };
        draw(&mut saves);
        let status = draw(&mut saves);
        release.send(()).unwrap();
        assert!(status.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.stroke == egui::Stroke::new(1., theme::ACCENT) && r.fill == egui::Color32::from_gray(226))));
        assert!(status.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == "Saving PNG…" && t.galley.job.sections[0].format.color == theme::NOTICE_INK)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while saves.worker.is_some() {
            assert!(Instant::now() < deadline);
            draw(&mut saves);
        }
        assert!(contains(draw(&mut saves), "test write error"));
    }
}
