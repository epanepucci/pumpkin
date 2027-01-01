use super::*;
use annotations::{Book, Revision};
use std::collections::BTreeMap;

pub const LABEL_ORANGE: egui::Color32 = egui::Color32::from_rgb(255, 165, 60);

#[derive(Default)]
pub struct Journal {
    pub book: Book,
    pub status: String,
    pub failure: Option<String>,
    pub counts: Vec<(String, usize)>,
    pub loaded: bool,
    expand_for: Option<String>,
    draft: Option<Draft>,
    pending: BTreeMap<String, Revision>,
    saved_name: String,
}
struct Draft {
    path: PathBuf,
    key: String,
    note: String,
    parents: Vec<String>,
    tag: String,
    dirty: Option<Instant>,
}
pub fn identity(path: &Path) -> String {
    db::identity(&std::path::absolute(path).unwrap_or_else(|_| path.to_owned()))
}
pub fn request(ctx: &egui::Context, path: PathBuf) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("annotation request"), path));
}
impl Journal {
    pub fn label_text(&self, label: &str, text: String) -> egui::RichText {
        let key = db::fold(label);
        let text = egui::RichText::new(text);
        if let Some(rgb) =
            self.book.current("palette").find(|r| r.field == key).and_then(|r| r.value.parse::<u32>().ok())
        {
            let [_, red, green, blue] = rgb.to_be_bytes();
            text.color(egui::Color32::from_rgb(red, green, blue))
        } else {
            text
        }
    }
    pub fn editing(&self) -> bool {
        self.draft.is_some()
    }
    pub(super) fn update(&mut self, mut next: Book) {
        self.loaded = true;
        self.pending.retain(|id, r| !next.history.get(&r.dataset).is_some_and(|rs| rs.iter().any(|v| v.id == *id)));
        for r in self.pending.values() {
            next.push(r.clone());
        }
        self.counts = next.counted_labels();
        self.book = next;
    }
    fn send(&mut self, tx: &mpsc::Sender<Command>, r: Revision) {
        if tx.send(Command::Edit(r.clone())).is_err() {
            self.status = "Save failed. Catalogue unavailable.".into();
        }
        self.pending.insert(r.id.clone(), r.clone());
        self.book.push(r);
        self.counts = self.book.counted_labels();
    }
    fn change(&mut self, tx: &mpsc::Sender<Command>, key: &str, field: &str, value: String) {
        match Revision::new(key, field, value, self.book.heads(key, field)) {
            Ok(r) => self.send(tx, r),
            Err(e) => self.status = e.to_string(),
        }
    }
    pub(super) fn flush(&mut self, tx: &mpsc::Sender<Command>) {
        if let Some(d) = &mut self.draft
            && d.dirty.is_some()
        {
            match Revision::new(&d.key, "note", d.note.clone(), d.parents.clone()) {
                Ok(r) => {
                    d.parents = vec![r.id.clone()];
                    d.dirty = None;
                    self.send(tx, r);
                }
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub fn dataset_opened(&mut self, path: &Path) {
        self.expand_for = Some(identity(path));
    }

    // The catalogue can finish loading after the file. Consume the request only
    // once the annotation is visible, so manual collapse survives later updates.
    pub fn take_auto_expand(&mut self) -> Option<bool> {
        let key = self.expand_for.as_deref()?;
        if self
            .book
            .current(key)
            .any(|r| (r.field == "note" || r.field.starts_with("tag:")) && !r.value.trim().is_empty())
        {
            self.expand_for = None;
            Some(true)
        } else {
            None
        }
    }

    pub fn sidebar_summary(&self, ui: &mut egui::Ui, path: &Path) {
        let key = identity(path);
        let labels = self.book.tags(&key).into_values().collect::<Vec<_>>().join(", ");
        if !labels.is_empty() {
            ui.colored_label(LABEL_ORANGE, labels);
        }
        if let Some(note) = self.book.current(&key).find(|r| r.field == "note" && !r.value.is_empty()) {
            ui.label(&note.value);
        }
    }

    pub fn summary(&self, path: &Path) -> String {
        let key = identity(path);
        let mut parts: Vec<_> = self.book.tags(&key).values().map(|v| format!("[{v}]")).collect();
        if let Some(note) = self.book.current(&key).find(|r| r.field == "note" && !r.value.is_empty()) {
            parts.push(note.value.lines().next().unwrap_or_default().chars().take(96).collect());
        }
        parts.join(" ")
    }
    pub(super) fn saved(&mut self, ui: &mut egui::Ui, tx: &mpsc::Sender<Command>, input: &str) -> Option<String> {
        let mut load = None;
        egui::Popup::menu(&ui.button("Saved")).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(
            |ui| {
                let entries: Vec<_> = self.book.current("").filter(|r| !r.value.is_empty()).cloned().collect();
                for r in entries {
                    ui.horizontal(|ui| {
                        if ui.button(&r.field).on_hover_text(&r.value).clicked() {
                            load = Some(r.value.clone());
                            ui.close();
                        }
                        if ui.small_button("×").on_hover_text("Remove saved search").clicked() {
                            self.change(tx, "", &r.field, String::new());
                        }
                    });
                }
                ui.separator();
                ui.add(egui::TextEdit::singleline(&mut self.saved_name).hint_text("Search name").desired_width(150.));
                let name = self.saved_name.trim().to_owned();
                let valid =
                    self.loaded && !name.is_empty() && !input.trim().is_empty() && expression::parse(input).is_ok();
                if ui.add_enabled(valid, egui::Button::new("Save current search")).clicked() {
                    self.change(tx, "", &name, input.to_owned());
                    self.saved_name.clear();
                    ui.close();
                }
                ui.weak(&self.status);
            },
        );
        load
    }
    pub(super) fn show(&mut self, ctx: &egui::Context, tx: &mpsc::Sender<Command>) {
        if !self.loaded {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if let Some(error) = self.failure.clone() {
            egui::Window::new("Annotation save failed").collapsible(false).show(ctx, |ui| {
                ui.label(error);
                ui.label("Keep Pumpkin open until these edits are saved.");
                if ui.button("Retry").clicked() {
                    self.failure = None;
                    for change in self.pending.values() {
                        let _ = tx.send(Command::Edit(change.clone()));
                    }
                }
            });
        }
        if self.loaded
            && let Some(path) = ctx.data_mut(|d| d.remove_temp::<PathBuf>(egui::Id::unique("annotation request")))
        {
            self.flush(tx);
            let key = identity(&path);
            let previous = self.book.current(&key).find(|r| r.field == "note");
            let note = previous.map(|r| r.value.clone()).unwrap_or_default();
            let parents = previous.map(|r| vec![r.id.clone()]).unwrap_or_default();
            self.draft = Some(Draft { path, key, note, parents, tag: String::new(), dirty: None });
        }
        let Some(mut d) = self.draft.take() else { return };
        let mut open = true;
        ctx.request_repaint_after(Duration::from_millis(350));
        egui::Window::new("Notes and labels").open(&mut open).default_width(380.).vscroll(true).show(ctx, |ui| {
            ui.strong(d.path.file_name().unwrap_or_default().to_string_lossy())
                .on_hover_text(d.path.display().to_string());
            ui.horizontal_wrapped(|ui| {
                for (key, label) in self.book.tags(&d.key) {
                    let button = ui
                        .small_button(self.label_text(&label, format!("{label} ×")))
                        .on_hover_text("Click to remove. Right-click to choose a colour for this label.");
                    button.context_menu(|ui| {
                        for (name, rgb) in [
                            ("Default", 0u32),
                            ("Green", 0x7cd4a3),
                            ("Blue", 0x8bbef8),
                            ("Gold", 0xf5c661),
                            ("Rose", 0xf4929b),
                            ("Lilac", 0xcfa2ee),
                        ] {
                            if ui.button(name).clicked() {
                                self.change(
                                    tx,
                                    "palette",
                                    &db::fold(&label),
                                    if rgb == 0 { String::new() } else { rgb.to_string() },
                                );
                                ui.close();
                            }
                        }
                    });
                    if button.clicked() {
                        self.change(tx, &d.key, &key, String::new());
                    }
                }
            });
            let mut add = false;
            let label_id = egui::Id::unique("add dataset label");
            ui.horizontal(|ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut d.tag)
                        .id(label_id)
                        .desired_width(200.)
                        .hint_text("New or existing label"),
                );
                add = ui.button("Add label").clicked()
                    || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            });
            if !d.tag.trim().is_empty() {
                let prefix = db::fold(d.tag.trim());
                ui.horizontal_wrapped(|ui| {
                    for label in self.book.labels().values().filter(|s| db::fold(s).contains(&prefix)).take(6) {
                        if ui.small_button(label).clicked() {
                            d.tag = label.clone();
                            add = true;
                        }
                    }
                });
                if add && !d.tag.contains('"') {
                    self.change(tx, &d.key, &format!("tag:{}", db::fold(d.tag.trim())), d.tag.trim().to_string());
                    d.tag.clear();
                    ui.memory_mut(|m| m.request_focus(label_id));
                } else if d.tag.contains('"') {
                    ui.label("Remove quotation marks from the label.");
                }
            }
            ui.separator();
            let heads = self.book.heads(&d.key, "note");
            let conflict = heads != d.parents;
            if conflict {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Another revision exists. Review both versions before merging.",
                );
                for r in self.book.current(&d.key).filter(|r| r.field == "note" && !d.parents.contains(&r.id)) {
                    ui.group(|ui| {
                        ui.label(if r.value.is_empty() { "(cleared)" } else { &r.value });
                    });
                }
            }
            ui.label("Notes");
            if ui.add(egui::TextEdit::multiline(&mut d.note).desired_rows(6).desired_width(f32::INFINITY)).changed() {
                d.dirty = Some(Instant::now());
            }
            if conflict && ui.button("Use editor text as merged note").clicked() {
                d.parents = heads;
                d.dirty = Some(Instant::now() - Duration::from_secs(1));
            }
            ui.collapsing("Revision history", |ui| {
                for r in self.book.history.get(&d.key).into_iter().flatten().rev().filter(|r| r.field == "note") {
                    if let Some(time) = chrono::DateTime::from_timestamp_millis(r.time) {
                        ui.weak(time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string());
                    }
                    ui.label(if r.value.is_empty() { "(cleared)" } else { &r.value });
                    if ui.small_button("Copy into editor").clicked() {
                        d.note = r.value.clone();
                        d.dirty = Some(Instant::now());
                    }
                    ui.separator();
                }
            });
            ui.weak(if d.dirty.is_some() {
                "Editing…"
            } else if !self.pending.is_empty() {
                "Saving…"
            } else {
                &self.status
            });
        });
        let save = d.dirty.is_some_and(|t| t.elapsed() >= Duration::from_millis(700));
        self.draft = Some(d);
        if save || !open {
            self.flush(tx);
        }
        if !open {
            self.draft = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations_expand_once_per_open_even_when_loaded_late() {
        let path = Path::new("sample_master.h5");
        for field in ["note", "tag:reference"] {
            let mut journal = Journal::default();
            journal.dataset_opened(path);
            assert_eq!(journal.take_auto_expand(), None);
            let mut book = Book::default();
            let edit = Revision::new(&identity(path), field, "reference".into(), vec![]).unwrap();
            book.push(edit.clone());
            journal.update(book);
            assert_eq!(journal.take_auto_expand(), Some(true));
            assert_eq!(journal.take_auto_expand(), None);
            journal.dataset_opened(Path::new("other_master.h5"));
            assert_eq!(journal.take_auto_expand(), None);
            journal.dataset_opened(path);
            assert_eq!(journal.take_auto_expand(), Some(true));
            journal.book.push(Revision::new(&identity(path), field, String::new(), vec![edit.id]).unwrap());
            journal.dataset_opened(path);
            assert_eq!(journal.take_auto_expand(), None);
        }
    }

    #[test]
    fn enter_keeps_label_focus_for_next_tag() {
        let ctx = egui::Context::default();
        let (tx, _rx) = mpsc::channel();
        let mut journal = Journal { loaded: true, ..Default::default() };
        let path = PathBuf::from("sample_master.h5");
        request(&ctx, path.clone());
        let mut pass = |events| {
            let input = egui::RawInput { events, ..Default::default() };
            let _ = crate::run_test_ui(&ctx, input, |_| journal.show(&ctx, &tx));
        };
        pass(vec![]);
        let id = egui::Id::unique("add dataset label");
        ctx.memory_mut(|m| m.request_focus(id));
        for name in ["reference", "processed"] {
            pass(vec![egui::Event::Text(name.into())]);
            pass(
                [true, false]
                    .map(|pressed| egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    })
                    .to_vec(),
            );
            assert!(ctx.memory(|m| m.has_focus(id)));
        }
        let labels = journal.book.tags(&identity(&path)).into_values().collect::<Vec<_>>();
        assert_eq!(labels, ["processed", "reference"]);
    }
}
