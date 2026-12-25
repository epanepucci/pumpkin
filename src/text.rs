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
