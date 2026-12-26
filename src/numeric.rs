//! Numeric text fields commit on Enter or focus loss. Only slider tracks respond to dragging.
use egui::{TextEdit, Ui, Widget, emath::Numeric};
use std::{fmt::Display, ops::RangeInclusive, str::FromStr};

pub fn entry<T: Numeric + Display + FromStr>(value: &mut T, range: RangeInclusive<T>) -> impl Widget + '_ {
    move |ui: &mut Ui| {
        let id = ui.next_auto_id().with("numeric_entry");
        let draft = ui.data_mut(|d| d.remove_temp::<String>(id));
        let editing = draft.is_some();
        let mut text = draft.unwrap_or_else(|| value.to_string());
        let mut output = TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(43.)
            .min_size(egui::vec2(43., 0.))
            .align(egui::Align2::RIGHT_CENTER)
            .show(ui);
        let response = output.response.response;
        if response.gained_focus() {
            output.state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&text)));
            output.state.store(ui.ctx(), id);
        }
        if editing || response.changed() {
            let parsed = text.trim().parse::<T>().ok().filter(|n| range.contains(n));
            if response.has_focus() {
                if parsed.is_none() {
                    ui.painter().rect_stroke(
                        response.rect,
                        3.,
                        (1., ui.visuals().error_fg_color),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.data_mut(|d| d.insert_temp(id, text));
            } else if response.lost_focus() && response.enabled() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                if let Some(n) = parsed {
                    *value = n;
                }
                ui.ctx().request_repaint();
            }
        }
        response
    }
}

/// egui's built-in slider value is draggable, so supply a separate text field.
pub fn slider<'a, T: Numeric + Display + FromStr>(
    value: &'a mut T,
    range: RangeInclusive<T>,
    label: &'static str,
    step: Option<f64>,
    logarithmic: bool,
) -> impl Widget + 'a {
    move |ui: &mut Ui| {
        ui.horizontal(|ui| {
            let mut track = egui::Slider::new(value, range.clone()).show_value(false);
            if logarithmic {
                track = track.logarithmic(true).smallest_positive(1.);
            }
            if let Some(step) = step {
                track = track.step_by(step);
            }
            let track = ui.add(track);
            let before = *value;
            let field = ui.add(entry(value, range.clone()));
            if *value != before
                && let Some(step) = step
            {
                let min = range.start().to_f64();
                let snapped = min + ((value.to_f64() - min) / step).round() * step;
                *value = T::from_f64(snapped.min(range.end().to_f64()));
            }
            if !label.is_empty() {
                let label = ui.label(label);
                track.labelled_by(label.id);
                field.labelled_by(label.id);
            }
        })
        .response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Key, Modifiers, Pos2, Rect};

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
    }

    fn pointer(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    #[test]
    fn drag_selects_text_without_changing_the_number() {
        let ctx = Context::default();
        let mut value = 25usize;
        let mut run = |events| {
            let mut rect = Rect::NOTHING;
            crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                rect = ui.add(entry(&mut value, 0..=200)).rect;
            });
            (value, rect)
        };
        let start = run(vec![]).1.center();
        let end = start + egui::vec2(100., 0.);
        run(vec![Event::PointerMoved(start), pointer(start, true)]);
        run(vec![Event::PointerMoved(end)]);
        assert_eq!(run(vec![pointer(end, false)]).0, 25);
        assert_eq!(run(vec![pointer(end, true), pointer(end, false)]).0, 25);
    }

    #[test]
    fn commit_only_valid_completed_edits() {
        for (text, action, expected) in [
            ("12.5", key(Key::Enter), 12.5),
            ("4", key(Key::Escape), 10.),
            ("61", key(Key::Enter), 10.),
            ("NaN", key(Key::Enter), 10.),
            ("0.5", pointer(egui::pos2(150., 90.), true), 0.5),
        ] {
            let ctx = Context::default();
            let mut fps = 10f32;
            let mut run = |events| {
                let mut rect = Rect::NOTHING;
                crate::run_test_ui(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                    rect = ui.add(entry(&mut fps, 0.5..=60.)).rect;
                });
                (fps, rect)
            };
            let point = run(vec![]).1.center();
            run(vec![Event::PointerMoved(point), pointer(point, true)]);
            run(vec![pointer(point, false)]);
            assert_eq!(run(vec![Event::Text(text.into())]).0, 10.);
            run(vec![action]);
            run(vec![pointer(egui::pos2(150., 90.), false)]);
            assert_eq!(run(vec![]).0, expected, "{text}");
        }
    }
}
