use super::*;
use crate::{bookmarks::Bookmarks, numeric::entry};
use search::{FIELDS, PAGE, Range, TEXT};

fn choose(ui: &mut egui::Ui, id: &str, current: &mut usize, labels: &[&str]) {
    egui::ComboBox::from_id_salt(id).selected_text(labels[*current]).show_ui(ui, |ui| {
        for (i, label) in labels.iter().enumerate() {
            ui.selectable_value(current, i, *label);
        }
    });
}

#[derive(Default)]
pub(super) struct Bar {
    input: String,
    advanced: bool,
    pub focus: bool,
    detectors: Vec<(String, usize)>,
    highlight: usize,
    dismissed: bool,
    problem: String,
}

fn search_tips(ui: &mut egui::Ui) {
    ui.strong("Start typing");
    ui.label("Try lysozyme jungfrau or a quoted phrase. Words match paths, samples, detectors, labels and notes. All terms must match.");
    ui.monospace("exposure:<5ms images:>1000");
    ui.monospace("energy:12.67keV kappa:0");
    ui.label("Use Filters for units, tolerances and calendar dates. Click a chip to remove it.");
    ui.strong("Dates");
    ui.monospace("since 10 weeks");
    ui.monospace("before:2026-10-01");
    ui.label("Try yesterday, last month or 10 months ago. Check the date preview before saving.");
    ui.strong("Organize");
    ui.label("Right-click a result to edit notes and labels. Use Saved to keep a search.");
    ui.monospace("tag:reference -tag:processed");
    ui.monospace("is:starred has:notes");
    ui.monospace("has:labels -has:notes");
    ui.label("Use arrow keys and Tab or Enter to complete. Escape dismisses suggestions.");
}

impl Bar {
    fn parse(&mut self, q: &mut Query) {
        match expression::parse(&self.input) {
            Ok(mut parsed) => {
                parsed.sort = q.sort;
                *q = parsed;
                self.problem.clear();
            }
            Err(e) => self.problem = e.to_string(),
        }
    }
    fn suggestions(&self, journal: &editor::Journal) -> Vec<(String, String)> {
        let partial = self.input.split_whitespace().last().unwrap_or_default();
        if partial.is_empty() || self.input.ends_with(char::is_whitespace) {
            return vec![];
        }
        let key = db::fold(partial.trim_start_matches('-'));
        let mut out = Vec::new();
        for s in expression::TEXT
            .into_iter()
            .chain(expression::NUM)
            .map(|s| format!("{s}:"))
            .chain(expression::MORE.map(str::to_owned))
        {
            if s.starts_with(&key) && s != key {
                out.push((s.clone(), s));
            }
        }
        if let Some((i, name)) = expression::NUM.iter().enumerate().find(|(_, name)| key == format!("{name}:")) {
            for (op, label) in [(">", "Above"), ("<", "Below"), (">=", "At least"), ("<=", "At most")] {
                out.push((format!("{label} · {}", FIELDS[i].0), format!("{name}:{op}")));
            }
        }
        let tags = journal.counts.clone();
        for (k, list) in [("tag", tags), ("detector", self.detectors.clone())] {
            let prefix = format!("{k}:");
            let part = key.strip_prefix(&prefix).unwrap_or(&key);
            if key.contains(':') && !key.starts_with(&prefix) {
                continue;
            }
            for (label, count) in list {
                if db::fold(&label).contains(part.trim_matches('"')) {
                    let value = format!("{prefix}{}", expression::quote(&label));
                    if value != partial {
                        out.push((format!("{k} · {label} ({count})"), value));
                    }
                }
            }
        }
        if ["since:", "after:", "before:", "on:"].contains(&key.as_str()) {
            for item in ["today", "yesterday", "10 weeks ago", "last month"] {
                out.push((item.into(), format!("{key}{}", expression::quote(item))));
            }
        }
        if key.len() == 4 && key.bytes().all(|c| c.is_ascii_digit()) {
            out.push((format!("Year {key}"), format!("on:{key}")));
        }
        out.truncate(6);
        out
    }
    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        q: &mut Query,
        hints: &mut bool,
        inline: bool,
        journal: &mut editor::Journal,
        tx: &mpsc::Sender<Command>,
    ) {
        let id = egui::Id::unique("catalogue search");
        let mut select = None;
        let mut move_cursor = false;
        let focused = ui.memory(|m| m.has_focus(id));
        let suggestions = if focused && !self.dismissed { self.suggestions(journal) } else { vec![] };
        if !suggestions.is_empty() {
            let len = suggestions.len();
            self.highlight = self.highlight.min(len - 1);
            ui.input_mut(|i| {
                use egui::{Key, Modifiers};
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    self.highlight = (self.highlight + 1) % len;
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    self.highlight = (self.highlight + len - 1) % len;
                }
                if i.consume_key(Modifiers::NONE, Key::Escape) {
                    self.dismissed = true;
                }
                if i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab) {
                    select = Some(suggestions[self.highlight].1.clone());
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Search");
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .id(id)
                    .desired_width((ui.available_width() - 220.).max(150.))
                    .hint_text("Name, date, detector or tag…"),
            );
            if self.focus {
                response.request_focus();
                self.focus = false;
            }
            if response.changed() {
                self.highlight = 0;
                self.dismissed = false;
                self.parse(q);
            }
            ui.toggle_value(&mut self.advanced, "Filters")
                .on_hover_text("Edit individual conditions and choose dates.");
            if let Some(input) = journal.saved(ui, tx, &self.input) {
                self.input = input;
                self.parse(q);
                self.dismissed = true;
            }
            ui.toggle_value(hints, "Tips");
            if ui.button("Clear").clicked() {
                self.input.clear();
                *q = Query::default();
                self.problem.clear();
                self.focus = true;
            }
        });
        if !self.dismissed && focused && !suggestions.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (i, (label, s)) in suggestions.iter().enumerate() {
                    if ui.selectable_label(i == self.highlight, label).clicked() {
                        select = Some(s.clone());
                    }
                }
            });
        }
        if let Some(s) = select {
            let offset = self
                .input
                .rfind(char::is_whitespace)
                .map_or(0, |n| n + self.input[n..].chars().next().unwrap().len_utf8());
            let negative = self.input[offset..].starts_with('-');
            self.input.truncate(offset);
            if negative {
                self.input.push('-');
            }
            self.input += &s;
            if !s.ends_with(':') {
                self.input.push(' ');
            }
            self.parse(q);
            self.highlight = 0;
            self.dismissed = false;
            move_cursor = true;
        }
        if move_cursor {
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(
                    self.input.chars().count(),
                ))));
                state.store(ui.ctx(), id);
            }
            ui.memory_mut(|m| m.request_focus(id));
        }
        if self.problem.is_empty() {
            let mut parts = expression::parts(q);
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (i, part) in parts.iter().enumerate() {
                    if ui.small_button(format!("{part} ×")).on_hover_text("Remove condition").clicked() {
                        remove = Some(i);
                    }
                }
            });
            if let Some(i) = remove {
                parts.remove(i);
                self.input = parts.join(" ");
                self.parse(q);
            }
            if q.date != 0
                && let Ok(label) = dates::preview(q)
            {
                ui.weak(label);
            }
        } else {
            ui.colored_label(ui.visuals().error_fg_color, &self.problem);
        }
        if self.advanced {
            let before = q.clone();
            filters(ui, q);
            if *q != before {
                self.input = expression::parts(q).join(" ");
                self.problem.clear();
                self.dismissed = true;
            }
        }
        if inline && *hints {
            ui.group(search_tips);
        }
    }
}

fn filters(ui: &mut egui::Ui, q: &mut Query) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Filename");
        choose(ui, "match", &mut q.mode, &["Contains", "Starts with", "Exact"]);
        ui.add(egui::TextEdit::singleline(&mut q.text[0]).desired_width(190.));
    });
    ui.collapsing("Path, detector and sample", |ui| {
        egui::Grid::new("text filters").show(ui, |ui| {
            for (field, (label, _)) in q.text.iter_mut().zip(TEXT).skip(1) {
                ui.label(label);
                ui.text_edit_singleline(field);
                ui.end_row();
            }
        });
        choose(ui, "format", &mut q.format, &["All formats", "HDF5", "CBF"]);
        ui.checkbox(&mut q.manual, "Opened files only")
            .on_hover_text("Include files opened by the viewer on this or another console.");
    });
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut q.modified, false, "Acquired");
        ui.selectable_value(&mut q.modified, true, "Modified");
        choose(
            ui,
            "date",
            &mut q.date,
            &[
                "Any time",
                "On or after",
                "Before",
                "Between",
                "Last hours",
                "Last days",
                "On / during",
                "Until (exclusive)",
            ],
        );
        if matches!(q.date, 1 | 3 | 6 | 7) {
            dates::picker(ui, "from", &mut q.start, &q.end);
        }
        if matches!(q.date, 2 | 3 | 7) {
            dates::picker(ui, "to", &mut q.end, &q.start);
        }
        if matches!(q.date, 4 | 5) {
            q.last = q.last.max(1);
            ui.add(entry(&mut q.last, 1..=1000000));
        }
    });
    ui.horizontal_wrapped(|ui| {
        for item in ["Today", "Yesterday", "Last 7 days", "Last 30 days", "Last 3 months", "This year"] {
            if ui.small_button(item).clicked() {
                q.date = 6;
                q.start = item.into();
                q.end.clear();
            }
        }
    });
    let mut remove = None;
    for (i, r) in q.ranges.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                let field = r.field;
                choose(ui, "measure", &mut r.field, &FIELDS.map(|f| f.0));
                if field != r.field {
                    r.b = FIELDS[r.field].2;
                }
                choose(ui, "comparison", &mut r.op, &["Between", "At least", "At most", "Within", "Above", "Below"]);
                ui.add(entry(&mut r.a, -1e12..=1e12));
                if r.op == 0 {
                    ui.label("and");
                    ui.add(entry(&mut r.b, -1e12..=1e12));
                }
                if r.op == 3 {
                    ui.label("±");
                    ui.add(entry(&mut r.b, 0.0..=1e12));
                }
                if ui.small_button("×").on_hover_text("Remove condition").clicked() {
                    remove = Some(i);
                }
            })
        });
    }
    if let Some(i) = remove {
        q.ranges.remove(i);
    }
    ui.menu_button("+ Add condition", |ui| {
        for (field, (label, _, b)) in FIELDS.iter().enumerate() {
            if ui.button(*label).clicked() {
                q.ranges.push(Range { field, op: 3, a: 0., b: *b });
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Combine numeric conditions. Angles use the first frame. Energy can be derived from wavelength.");
}

impl Catalogue {
    pub fn shortcuts(&mut self, ui: &mut egui::Ui) {
        let mut load = None;
        if self.journal.book.current("").any(|r| !r.value.is_empty()) {
            ui.collapsing("Saved searches", |ui| {
                for r in self.journal.book.current("").filter(|r| !r.value.is_empty()) {
                    if ui.button(&r.field).on_hover_text(&r.value).clicked() {
                        load = Some(r.value.clone());
                    }
                }
            });
        }
        if !self.journal.counts.is_empty() {
            ui.collapsing("Labels", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    for (i, (label, n)) in self.journal.counts.iter().enumerate() {
                        let comma = if i + 1 == self.journal.counts.len() { "" } else { "," };
                        let text = egui::RichText::new(format!("{label}{comma}")).color(editor::LABEL_ORANGE);
                        let response = ui
                            .add(egui::Label::new(text).selectable(false).sense(egui::Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Search {n} labelled datasets"));
                        if response.clicked() {
                            load = Some(format!("tag:{}", expression::quote(label)));
                        }
                    }
                });
            });
        }
        if let Some(input) = load {
            self.bar.input = input;
            self.bar.parse(&mut self.query);
            self.bar.dismissed = true;
            self.open_search();
        }
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        bookmarks: Option<&mut Bookmarks>,
        selected: Option<&Path>,
    ) -> Option<PathBuf> {
        let mut pick = None;
        let marks = bookmarks.unwrap_or(&mut self.bookmarks);
        for event in self.events.try_iter() {
            match event {
                Event::Changes(book) => {
                    self.journal.update(book);
                    ctx.request_repaint();
                }
                Event::Sync(status) => self.journal.status = status,
                Event::WriteError(e) => self.journal.failure = Some(e),
                Event::Detectors(names) => self.bar.detectors = names,
                Event::Reader(handle) => self.interrupt = Some(handle),
                Event::Error(e) => {
                    eprintln!("{e}");
                    self.status = e;
                }
                Event::Status(s) => self.status = s,
                Event::Rows(q, result) if self.query == *q => match result {
                    Ok(rows) => {
                        self.pending = false;
                        self.rows = rows;
                        self.error.clear();
                    }
                    Err(e) => {
                        self.pending = false;
                        self.error = e.to_string();
                        self.rows.clear();
                    }
                },
                _ => {}
            }
        }
        self.journal.show(ctx, &self.tx);
        if !self.open {
            return None;
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        let q = &mut self.query;
        let bounds = ctx.content_rect().shrink(12.);
        let inline = bounds.width() < 890.;
        let origin = bounds.min + egui::vec2(((bounds.width() - 890.) / 2.).max(0.), 24.);
        let window = egui::Window::new("Search datasets").default_pos(origin).default_size([560., 530.]);
        let search = window.open(&mut self.open).show(ctx, |ui| {
            let before = q.clone();
            egui::ScrollArea::vertical()
                .id_salt("conditions")
                .max_height(ui.available_height() * 0.52)
                .show(ui, |ui| self.bar.controls(ui, q, &mut self.hints, inline, &mut self.journal, &self.tx));
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                choose(ui, "sort", &mut q.sort, &["Newest", "Oldest", "Filename"]);
                ui.weak(&self.status);
                let hint =
                    "Rescan configured folders and reread metadata in the background. Large archives can take time.";
                if ui.small_button("Refresh").on_hover_text(hint).clicked() {
                    let _ = self.tx.send(Command::Refresh);
                }
            });
            if before != *q {
                q.page = 0;
            }
            if !self.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.error);
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(q.page > 0, egui::Button::new("Previous")).clicked() {
                    q.page -= 1;
                }
                ui.label(format!("Page {}", q.page + 1));
                if ui.add_enabled(self.rows.len() > PAGE, egui::Button::new("Next")).clicked() {
                    q.page += 1;
                }
                if self.pending {
                    ui.spinner();
                } else if self.rows.is_empty() && self.error.is_empty() {
                    ui.weak("No indexed matches");
                }
            });
            if !self.bar.problem.is_empty() {
                self.rows.clear();
                self.previous = None;
                self.pending = false;
                return;
            }
            if q.terms.iter().any(|t| t.key == "is") {
                q.stars = marks.paths().to_vec();
            }
            let changed = self.previous.as_ref() != Some(q);
            if changed || self.last.elapsed() >= Duration::from_secs(1) {
                if changed {
                    if let Some(handle) = &self.interrupt {
                        handle.interrupt();
                    }
                    self.pending = true;
                    self.rows.clear();
                }
                if self.queries.send((q.clone(), ctx.clone(), changed)).is_err() {
                    self.pending = false;
                }
                self.previous = Some(q.clone());
                self.last = Instant::now();
            }
            let height = ui.text_style_height(&egui::TextStyle::Body)
                + 2. * ui.text_style_height(&egui::TextStyle::Small)
                + 2. * ui.spacing().item_spacing.y
                + 4.;
            egui::ScrollArea::vertical().id_salt(("matches", q.page)).auto_shrink([false, false]).show_rows(
                ui,
                height,
                self.rows.len().min(PAGE),
                |ui, range| {
                    for i in range {
                        let hit = &self.rows[i];
                        let path = hit.path.to_string_lossy();
                        let summary = self.journal.summary(&hit.path);
                        let response =
                            data_browser::scan_row(ui, &path, marks, true, selected == Some(&hit.path), |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&hit.name).monospace()).truncate());
                                ui.add(egui::Label::new(egui::RichText::new(&hit.details).small().weak()).truncate());
                                let line = if summary.is_empty() { path.as_ref() } else { &summary };
                                ui.add(egui::Label::new(egui::RichText::new(line).small()).truncate());
                            });
                        if !response.secondary_clicked()
                            && response.on_hover_text(format!("{path}\n{}\n{}", hit.details, hit.info)).clicked()
                        {
                            pick = Some(hit.path.clone());
                        }
                    }
                },
            );
        });
        if pick.is_some() || (!ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            self.open = false;
        }
        if self.open
            && self.hints
            && !inline
            && let Some(search) = search.filter(|s| s.inner.is_some())
        {
            let rect = search.response.rect;
            let x = if bounds.right() - rect.right() >= 296. { rect.right() + 10. } else { rect.left() - 296. };
            egui::Window::new("Search tips")
                .open(&mut self.hints)
                .default_pos(egui::pos2(x, rect.top()))
                .default_width(268.)
                .resizable(false)
                .collapsible(false)
                .vscroll(true)
                .max_height(bounds.height().min(320.))
                .show(ctx, search_tips);
        }
        pick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_operator_and_value_from_keyboard() {
        let ctx = egui::Context::default();
        let mut bar = Bar { focus: true, detectors: vec![("PSI JUNGFRAU 9M".into(), 7)], ..Default::default() };
        let mut journal = editor::Journal::default();
        let (tx, _) = mpsc::channel();
        let mut q = Query::default();
        let mut pass = |events| {
            let input = egui::RawInput { events, ..Default::default() };
            let _ =
                crate::run_test_ui(&ctx, input, |ui| bar.controls(ui, &mut q, &mut false, false, &mut journal, &tx));
            bar.input.clone()
        };
        let key = |key| {
            [true, false]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect()
        };
        pass(vec![]);
        pass(vec![egui::Event::Text("det".into())]);
        assert_eq!(pass(key(egui::Key::Tab)), "detector:");
        assert_eq!(pass(key(egui::Key::Enter)), "detector:\"PSI JUNGFRAU 9M\" ");
        assert_eq!(q.text[2], "PSI JUNGFRAU 9M");
    }
}
