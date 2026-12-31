//! A guided walk through the real controls. The image examples have their own
//! view transform and pointer, never synthetic input events.
use super::{PumpkinApp, ViewState, theme};
use egui::{Align, Align2, Color32, Context, Key, Pos2, Rect, Ui, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    File,
    Browser,
    View,
    Image,
    Detector,
    Tools,
    Inspector,
    Interaction,
    Contrast,
    Palette,
    Overlays,
    Profiles,
    Metadata,
    Timeline,
    Status,
    Zoom,
    Pan,
    Loupe,
}

use Step::*;

impl Step {
    fn description(self) -> (&'static str, &'static str, &'static str) {
        match self {
            File => (
                "Open a dataset",
                "Ctrl+O",
                "Choose an HDF5 master, linked data file or numbered CBF image. File also contains Save PNG and Copy image.",
            ),
            Browser => (
                "Browse scans",
                "Browser",
                "Open the left panel to find datasets and recent scans. Use the star beside a scan to bookmark it.",
            ),
            View => (
                "Make room for the image",
                "Tab",
                "View controls the side panels and zoom. Press Tab to hide the controls, then Tab again to restore them.",
            ),
            Image => (
                "Adjust the display",
                "Image",
                "Find contrast, overlays and profiles here even when the Inspector is closed. Pixel tooltip adds a readout beside the pointer.",
            ),
            Tools => (
                "Personalise the viewer",
                "Tools",
                "Preferences controls wheel zoom speed and the pixel tooltip. Detector installations may also offer the pixel mask editor.",
            ),
            Detector => (
                "Monitor a detector",
                "Detector",
                "Connection starts live monitoring. Watch the status beside Inspector to distinguish live frames, history and saved files.",
            ),
            Inspector => (
                "Open the Inspector",
                "Inspector",
                "This button toggles the right panel. The tour will show its controls even if you usually keep it closed.",
            ),
            Interaction => (
                "Choose a mouse tool",
                "Right-drag",
                "Adjust Foreground, measure with Ruler or sample a Line Profile. Hold F and left-drag to adjust Foreground in any mode.",
            ),
            Contrast => (
                "Find weak spots",
                "Contrast",
                "Full image sets contrast from the whole frame. Visible area uses the current view. Lower Foreground to reveal weaker spots without changing counts.",
            ),
            Palette => (
                "Choose a colour scale",
                "Colormap",
                "The strip previews how counts map to colours. Try Grayscale for a neutral view or Inferno to distinguish intensity ranges.",
            ),
            Overlays => (
                "Locate reflections",
                "Overlays",
                "Show the beam centre or resolution rings when geometry is available. Expand a row to change its style.",
            ),
            Profiles => (
                "Compare intensities",
                "Ctrl+I",
                "Toggle Integral Projection to plot rows and columns. For a single row of spots, select Line Profile and right-drag across it.",
            ),
            Metadata => (
                "Check the experiment",
                "Metadata",
                "Expand Metadata for beam, detector and acquisition details. The copy buttons export available values as plain text or JSON.",
            ),
            Timeline => (
                "Browse the series",
                "Ctrl+G",
                "Hover over the timeline to preview a position. Drag to browse frames or use Go to for a frame or available scan angle.",
            ),
            Status => (
                "Read detector pixels",
                "Hover",
                "Point at the image to read coordinates, counts and available resolution here. Click the zoom percentage to fit the image or view it at 1:1.",
            ),
            Zoom => (
                "Zoom around a point",
                "Scroll wheel",
                "Watch the image enlarge around the pointer. The detector pixel under it stays fixed. Ctrl+0 fits the whole frame.",
            ),
            Pan => (
                "Move across the image",
                "Left-drag",
                "Hold the left button and drag. The same point on the image follows the pointer while the zoom stays fixed.",
            ),
            Loupe => (
                "Inspect individual pixels",
                "Hold Z",
                "Move the pointer with Z held down to see original pixels and counts. Release Z to close the loupe. Ending the tour restores your view.",
            ),
        }
    }

    pub(super) fn in_inspector(self) -> bool {
        matches!(self, Interaction | Contrast | Palette | Overlays | Profiles | Metadata)
    }

    pub(super) fn demo(self) -> bool {
        matches!(self, Zoom | Pan | Loupe)
    }
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Next,
    Back,
    Exit,
    Play,
}

pub(super) struct Tour {
    steps: Vec<Step>,
    index: usize,
    started: f64,
    playing: bool,
    action: Action,
    target: Option<Rect>,
    pointer: Option<Pos2>,
}

impl PumpkinApp {
    pub(super) fn start_tour(&mut self, ctx: &Context) {
        if self.mask_return_view.is_some() {
            return;
        }
        self.help_tab = None;
        self.cleaner = None;
        let mut steps = vec![File];
        if self.data_browser.is_some() {
            steps.push(Browser);
        }
        steps.extend([
            View,
            Image,
            Detector,
            Tools,
            Inspector,
            Interaction,
            Contrast,
            Palette,
            Overlays,
            Profiles,
            Metadata,
        ]);
        if self.file_series.as_ref().is_some_and(|s| s.len() > 1) {
            steps.push(Timeline);
        }
        if self.frame.is_some() {
            steps.extend([Status, Zoom, Pan, Loupe]);
        }
        self.tour = Some(Tour {
            steps,
            index: 0,
            started: ctx.input(|i| i.time),
            playing: false,
            action: Action::None,
            target: None,
            pointer: None,
        });
        ctx.request_repaint();
    }

    pub(super) fn spotlight(&mut self, step: Step, ui: &Ui, rect: Rect) {
        if let Some(tour) = &mut self.tour
            && tour.step() == step
        {
            if step.in_inspector() && !ui.clip_rect().contains_rect(rect) {
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
            tour.target = Some(rect.intersect(ui.clip_rect()));
        }
    }

    pub(super) fn demonstrating(&self) -> bool {
        self.tour.as_ref().is_some_and(|t| t.step().demo()) && self.frame.is_some()
    }
}

impl Tour {
    pub(super) fn step(&self) -> Step {
        self.steps[self.index]
    }

    pub(super) fn prepare(&mut self, ctx: &Context) {
        self.target = None;
        self.pointer = None;
        // Reserve navigation for the tour, including arrows over a file timeline.
        ctx.input_mut(|input| {
            input.events.retain(|event| match event {
                egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    if *key == Key::Q && modifiers.command {
                        return true;
                    }
                    if !repeat && modifiers.is_none() {
                        self.action = match key {
                            Key::Escape => Action::Exit,
                            Key::ArrowLeft => Action::Back,
                            Key::ArrowRight | Key::Enter => Action::Next,
                            Key::Space => Action::Play,
                            _ => return false,
                        };
                    }
                    false
                }
                egui::Event::Copy => false,
                _ => true,
            });
        });
    }

    pub(super) fn preview(&mut self, ctx: &Context, rect: Rect, width: u32, height: u32) -> ViewState {
        let mut view = ViewState::default();
        view.fit_to(width as f32, height as f32, rect);
        // Leave room below the viewport zoom limit even for tiny test images.
        if view.zoom > 24.0 {
            view.zoom_around(rect.center(), rect.min, 24.0 / view.zoom);
        }
        let elapsed = ctx.input(|i| i.time - self.started) as f32;
        let t = ((elapsed - 0.4) / 2.5).clamp(0., 1.);
        let t = t * t * (3. - 2. * t);
        let size = vec2(width as f32, height as f32) * view.zoom;
        let focal = rect.center() - size * 0.09;
        let mut pointer = focal;
        match self.step() {
            Zoom | Pan => {
                let amount = if self.step() == Pan { 1. } else { t };
                view.zoom_around(focal, rect.min, 1. + 1.5 * amount);
                if self.step() == Pan {
                    let delta = vec2(size.x * 0.22, size.y * 0.12) * t;
                    view.offset -= delta / view.zoom;
                    pointer += delta;
                }
            }
            Loupe => pointer.x += size.x * 0.17 * t,
            _ => unreachable!(),
        }
        if t < 1. {
            ctx.request_repaint();
        }
        self.pointer = Some(pointer);
        self.target = Some(rect);
        view
    }

    pub(super) fn pointer(&self) -> Option<Pos2> {
        self.pointer
    }

    // Returns true when the tour has finished.
    pub(super) fn show(&mut self, ctx: &Context) -> bool {
        let screen = ctx.content_rect();
        let step = self.step();
        let Some(target) = self.target.filter(|r| r.is_positive()) else {
            // A target may disappear after a remote dataset change, or be
            // outside the scroll area until the next layout pass.
            if self.started + 0.6 < ctx.input(|i| i.time) && matches!(self.action, Action::None) {
                self.action = Action::Next;
            }
            // Keep the backdrop active while a scrolled control comes into view.
            egui::Modal::new(egui::Id::unique("app_tour")).frame(egui::Frame::NONE).show(ctx, |_| {});
            ctx.request_repaint();
            return self.advance(ctx);
        };
        let width = 350_f32.min((screen.width() - 32.).max(1.));
        let x = if step.in_inspector() { target.left() - width - 28. } else { target.center().x - width / 2. }
            .clamp(screen.left() + 12., (screen.right() - width - 12.).max(screen.left() + 12.));
        let y = if step.demo() {
            screen.bottom() - 193.
        } else if step.in_inspector() {
            target.center().y - 80.
        } else if target.center().y > screen.center().y {
            target.top() - 190.
        } else {
            target.bottom() + 18.
        };
        let pos = pos2(x, y.clamp(screen.top() + 10., (screen.bottom() - 180.).max(screen.top() + 10.)));
        let id = egui::Id::unique("app_tour");
        let area = egui::Modal::default_area(id).anchor(Align2::LEFT_TOP, pos - screen.min);
        egui::Modal::new(id).area(area).backdrop_color(Color32::TRANSPARENT).frame(egui::Frame::NONE).show(ctx, |ui| {
            let p = ui.painter().with_clip_rect(screen);
            let mut hole = target.expand(3.).intersect(screen);
            if step.demo() {
                // Keep the live pixel readout and demo zoom visible below the card.
                hole.max.y = screen.bottom();
            }
            for rect in [
                screen.with_max_y(hole.top()),
                screen.with_min_y(hole.bottom()),
                hole.with_min_x(screen.left()).with_max_x(hole.left()),
                hole.with_max_x(screen.right()).with_min_x(hole.right()),
            ] {
                p.rect_filled(rect, 0., Color32::from_black_alpha(155));
            }
            if let Some(pointer) = self.pointer {
                p.circle_stroke(pointer, 9., (4., Color32::BLACK));
                p.circle_stroke(pointer, 9., (2., theme::ACCENT));
                p.circle_filled(pointer, 2., Color32::WHITE);
            } else {
                p.rect_stroke(hole, 4., (2., theme::ACCENT), egui::StrokeKind::Inside);
            }
            egui::Frame::popup(ui.style()).inner_margin(14).stroke((1., theme::ACCENT)).show(ui, |ui| {
                ui.set_width(width - 30.);
                let (title, gesture, text) = step.description();
                ui.horizontal(|ui| {
                    ui.colored_label(theme::ACCENT, format!("APP TOUR   {} / {}", self.index + 1, self.steps.len()));
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.monospace(gesture);
                    });
                });
                ui.heading(title);
                ui.label(text);
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    if ui.button("Exit").on_hover_text("End tour (Esc)").clicked() {
                        self.action = Action::Exit;
                    }
                    if ui
                        .button(if self.playing { "Pause tour" } else { "Play tour" })
                        .on_hover_text("Toggle automatic steps (Space)")
                        .clicked()
                    {
                        self.action = Action::Play;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let next = if self.index + 1 == self.steps.len() { "Finish" } else { "Next" };
                        if ui.button(next).on_hover_text("Next step (Right arrow)").clicked() {
                            self.action = Action::Next;
                        }
                        if ui
                            .add_enabled(self.index > 0, egui::Button::new("Back"))
                            .on_hover_text("Previous step (Left arrow)")
                            .clicked()
                        {
                            self.action = Action::Back;
                        }
                    });
                });
            });
        });
        self.advance(ctx)
    }

    fn advance(&mut self, ctx: &Context) -> bool {
        let now = ctx.input(|i| i.time);
        if self.playing {
            let remaining = 7.0 - (now - self.started);
            if remaining <= 0. && matches!(self.action, Action::None) {
                self.action = Action::Next;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(remaining.max(0.)));
            }
        }
        match std::mem::take(&mut self.action) {
            Action::None => return false,
            Action::Exit => return true,
            Action::Play => self.playing = !self.playing,
            Action::Back => self.index = self.index.saturating_sub(1),
            Action::Next => self.index += 1,
        }
        self.started = now;
        ctx.request_repaint();
        self.index == self.steps.len()
    }
}
