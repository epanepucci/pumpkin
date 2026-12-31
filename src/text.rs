pub fn display_name(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    Some(
        std::path::Path::new(value)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(value),
    )
}

pub fn collection_date(raw: &str) -> String {
    collection_date_at(raw, chrono::Local::now())
}

fn collection_date_at<T: chrono::TimeZone>(raw: &str, now: chrono::DateTime<T>) -> String {
    use chrono::{DateTime, NaiveDateTime};

    let value = raw.trim();
    let collected = if let Ok(stamp) = DateTime::parse_from_rfc3339(value) {
        stamp.with_timezone(&now.timezone()).naive_local()
    } else if let Some(stamp) = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|fmt| NaiveDateTime::parse_from_str(value, fmt).ok())
    {
        stamp
    } else {
        return raw.to_owned();
    };
    let format = match now.date_naive().signed_duration_since(collected.date()).num_days() {
        0 => "Today at %H:%M",
        1 => "yesterday at %H:%M",
        _ => "%Y-%m-%d %H:%M",
    };
    collected.format(format).to_string()
}

pub fn elide_middle(value: &str, max_chars: usize) -> String {
    let len = value.chars().count();
    if len <= max_chars {
        return value.to_owned();
    }

    let keep = max_chars.saturating_sub(3);
    let front = keep / 2;
    let back = keep - front;
    let prefix: String = value.chars().take(front).collect();
    let suffix: String = value.chars().skip(len - back).collect();
    format!("{prefix}...{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_dates_use_local_calendar_days() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-01-01T14:00:00-03:00").unwrap();
        for (raw, expected) in [
            ("2026-01-01T13:23:59.456", "Today at 13:23"),
            ("2025-12-31 22:45:09", "yesterday at 22:45"),
            ("2026-01-01T01:45:00Z", "yesterday at 22:45"),
            ("2025-12-31T00:01:00-03:00", "yesterday at 00:01"),
            ("2024-02-29T06:07:08", "2024-02-29 06:07"),
            ("2026-01-02 12:34", "2026-01-02 12:34"),
            ("2025-02-29T10:00:00", "2025-02-29T10:00:00"),
            ("unknown", "unknown"),
        ] {
            assert_eq!(collection_date_at(raw, now), expected, "{raw}");
        }
    }

    #[test]
    fn display_name_takes_last_path_component() {
        assert_eq!(display_name("  /data/run1/set_master.h5 "), Some("set_master.h5"));
        assert_eq!(display_name("   "), None);
    }

    #[test]
    fn elide_middle_keeps_ends_and_length() {
        assert_eq!(elide_middle("short", 10), "short");
        let out = elide_middle("abcdefghijklmnopqrstuvwxyz", 11);
        assert_eq!(out.chars().count(), 11);
        assert!(out.starts_with("abcd") && out.ends_with("wxyz") && out.contains("..."));
    }
}

#[cfg(test)]
mod glyph_tests {
    /// Every non-ASCII character in the app's string literals (outside comments and
    /// test modules) must be in egui's built-in fonts, which pumpkin uses as they are:
    /// egui has no fallback to system fonts, so a missing glyph just doesn't render.
    #[test]
    fn ui_text_glyphs_are_in_the_default_fonts() {
        let ctx = egui::Context::default();
        let _ = crate::run_test_ui(&ctx, Default::default(), |_| {});
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut missing = Vec::new();
        let mut checked = 0;
        let mut stack = vec![src];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]").next().unwrap();
                for (n, line) in code.lines().enumerate() {
                    let line = line.split("//").next().unwrap();
                    for c in line.chars().filter(|c| !c.is_ascii()) {
                        checked += 1;
                        let s = c.to_string();
                        for font in [egui::FontId::proportional(12.0), egui::FontId::monospace(12.0)] {
                            if !ctx.fonts_mut(|f| f.has_glyphs(&font, &s)) {
                                missing.push(format!("{c:?} (U+{:04X}, {:?}) at {}:{}", c as u32, font.family, path.display(), n + 1));
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 0, "found no non-ASCII text to check");
        assert!(missing.is_empty(), "glyphs missing from egui's default fonts:\n{}", missing.join("\n"));
    }
}
