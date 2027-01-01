//! Calendar expressions stay symbolic in saved searches. Resolve them in the
//! workstation time zone each time the result set is refreshed.
use super::*;
use chrono::{Datelike, Days, Local, Months, NaiveDate, TimeZone};

pub struct Period {
    pub start: i64,
    pub end: i64,
}
fn midnight(day: NaiveDate) -> Option<i64> {
    Some(Local.from_local_datetime(&day.and_hms_opt(0, 0, 0)?).earliest()?.timestamp())
}
fn span(day: NaiveDate, end: NaiveDate) -> Option<Period> {
    Some(Period { start: midnight(day)?, end: midnight(end)? })
}
fn single(day: NaiveDate) -> Option<Period> {
    span(day, day.succ_opt()?)
}

pub fn parse(raw: &str, now: chrono::DateTime<Local>) -> Option<Period> {
    let today = now.date_naive();
    let s = raw.trim().to_ascii_lowercase();
    let first = today.with_day(1)?;
    match s.as_str() {
        "today" => return single(today),
        "yesterday" => return single(today.pred_opt()?),
        "last week" => {
            let monday = today.checked_sub_days(Days::new(today.weekday().num_days_from_monday().into()))?;
            return span(monday.checked_sub_days(Days::new(7))?, monday);
        }
        "this month" => return span(first, first.checked_add_months(Months::new(1))?),
        "last month" => return span(first.checked_sub_months(Months::new(1))?, first),
        "this year" => {
            let jan = first.with_month(1)?;
            return span(jan, jan.checked_add_months(Months::new(12))?);
        }
        _ => {}
    }
    for fmt in ["%Y-%m-%d", "%d %b %Y", "%d %B %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(&s, fmt) {
            return single(d);
        }
    }
    if s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()) {
        let d = NaiveDate::from_ymd_opt(s.parse().ok()?, 1, 1)?;
        return span(d, d.checked_add_months(Months::new(12))?);
    }
    for fmt in ["%d %B %Y", "%d %b %Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(&format!("1 {s}"), fmt) {
            return span(d, d.checked_add_months(Months::new(1))?);
        }
    }
    let rolling = ["last ", "past ", "since "].iter().find_map(|prefix| s.strip_prefix(prefix));
    let compact = rolling.unwrap_or(&s).replace(' ', "");
    let value = compact.strip_suffix("ago").unwrap_or(&compact);
    let (n, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit())?);
    let n: u32 = n.parse().ok()?;
    let unit = unit.trim_end_matches('s');
    let end = now.timestamp() + 1;
    let ago = compact.ends_with("ago") && rolling.is_none();
    if matches!(unit, "h" | "hour" | "d" | "day" | "w" | "week") && (!ago || matches!(unit, "h" | "hour")) {
        let scale = match unit {
            "hour" | "h" => 3600,
            "day" | "d" => 86400,
            _ => 604800,
        };
        if n > 1_000_000 {
            return None;
        }
        let start = now.timestamp() - i64::from(n) * scale;
        return Some(Period { start, end: if ago { start + 3600 } else { end } });
    }
    let d = match unit {
        "day" | "d" => today.checked_sub_days(Days::new(n.into()))?,
        "week" | "w" => today.checked_sub_days(Days::new(u64::from(n) * 7))?,
        "month" | "mo" => today.checked_sub_months(Months::new(n))?,
        "year" | "y" => today.checked_sub_months(Months::new(n.checked_mul(12)?))?,
        _ => return None,
    };
    if ago { single(d) } else { Some(Period { start: midnight(d)?, end }) }
}

pub fn bounds(q: &Query) -> Result<(Option<i64>, Option<i64>)> {
    let now = Local::now();
    let period = |s: &str| parse(s, now).context("Use a date like 2026-09-19, yesterday or 10 months ago");
    let (lo, hi) = match q.date {
        1 => (Some(period(&q.start)?.start), None),
        2 => (None, Some(period(&q.end)?.start)),
        3 => (Some(period(&q.start)?.start), Some(period(&q.end)?.end)),
        4 | 5 => (
            Some(now.timestamp() - i64::from(q.last) * if q.date == 4 { 3600 } else { 86400 }),
            Some(now.timestamp() + 1),
        ),
        6 => {
            let p = period(&q.start)?;
            (Some(p.start), Some(p.end))
        }
        7 => (Some(period(&q.start)?.start), Some(period(&q.end)?.start)),
        _ => (None, None),
    };
    if let (Some(a), Some(b)) = (lo, hi) {
        anyhow::ensure!(a < b, "End date must follow the start")
    }
    Ok((lo, hi))
}
pub fn preview(q: &Query) -> Result<String> {
    let (lo, hi) = bounds(q)?;
    let stamp =
        |t: i64| Local.timestamp_opt(t, 0).single().map(|d| d.format("%d %b %Y %H:%M").to_string()).unwrap_or_default();
    Ok(match (lo, hi) {
        (Some(a), Some(b)) => format!("{} – {}", stamp(a), stamp(b - 1)),
        (Some(a), _) => format!("Since {}", stamp(a)),
        (_, Some(b)) => format!("Before {}", stamp(b)),
        _ => String::new(),
    })
}

pub fn picker(ui: &mut egui::Ui, id: &str, value: &mut String, other: &str) {
    ui.push_id(id, |ui| {
        ui.add(egui::TextEdit::singleline(value).desired_width(115.).hint_text("Date or phrase"))
            .on_hover_text("Try 2026-09-19, 10 months ago or since 10 weeks.");
        egui::Popup::menu(&ui.button("Calendar")).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(
            |ui| {
                let now = Local::now();
                let day = |s: &str| Local.timestamp_opt(parse(s, now)?.start, 0).single().map(|d| d.date_naive());
                let selected = day(value);
                let today = now.date_naive();
                let key = ui.scope_id().with("month");
                let mut month = ui
                    .data(|d| d.get_temp::<NaiveDate>(key))
                    .unwrap_or_else(|| selected.unwrap_or(today).with_day(1).unwrap());
                ui.horizontal(|ui| {
                    if ui.small_button("<").clicked() {
                        month = month.checked_sub_months(Months::new(1)).unwrap_or(month)
                    }
                    ui.label(month.format("%B").to_string());
                    let mut year = month.year();
                    ui.add(crate::numeric::entry(&mut year, 1..=9999));
                    month = month.with_year(year).unwrap_or(month);
                    if ui.small_button(">").clicked() {
                        month = month.checked_add_months(Months::new(1)).unwrap_or(month)
                    }
                });
                ui.data_mut(|d| d.insert_temp(key, month));
                let offset = month.weekday().num_days_from_monday();
                let second = day(other);
                egui::Grid::new(key).spacing([2., 2.]).min_col_width(26.).show(ui, |ui| {
                    for label in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                        ui.weak(label);
                    }
                    ui.end_row();
                    for i in 0..42u32 {
                        if let Some(d) = i.checked_sub(offset).and_then(|n| month.with_day(n + 1)) {
                            let mut text = egui::RichText::new(d.day().to_string());
                            if d == today {
                                text = text.underline().strong();
                            }
                            let in_range =
                                selected.zip(second).is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&d));
                            if ui
                                .add_sized(
                                    [26., 21.],
                                    egui::Button::new(text).selected(selected == Some(d) || in_range),
                                )
                                .clicked()
                            {
                                *value = d.to_string();
                                ui.close();
                            }
                        } else {
                            ui.label("");
                        }
                        if i % 7 == 6 {
                            ui.end_row();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    for label in ["Today", "Yesterday", "Clear"] {
                        if ui.button(label).clicked() {
                            *value = if label == "Clear" { String::new() } else { label.into() };
                            ui.close();
                        }
                    }
                });
            },
        );
    });
}
