use super::*;
use search::{FIELDS, Range};
pub const NUM: [&str; 14] = [
    "exposure",
    "images",
    "triggers",
    "pertrigger",
    "energy",
    "photon",
    "distance",
    "beamx",
    "beamy",
    "kappa",
    "phi",
    "omega",
    "step",
    "written",
];
pub const TEXT: [&str; 6] = ["filename", "path", "detector", "sample", "proposal", "beamline"];
pub const MORE: [&str; 15] = [
    "tag:",
    "note:",
    "has:notes",
    "has:labels",
    "is:starred",
    "is:opened",
    "format:hdf5",
    "format:cbf",
    "since:",
    "before:",
    "after:",
    "on:",
    "today",
    "yesterday",
    "last week",
];
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Term {
    pub key: String,
    pub value: String,
    pub exclude: bool,
}

fn number(field: usize, v: &str, default: &str) -> Result<(f64, String)> {
    let at = v.trim_end_matches(|c: char| c.is_alphabetic() || c == '°').len();
    let (num, unit) = v.split_at(at);
    let unit = if unit.is_empty() { default } else { unit };
    let scale = match (field, unit) {
        (_, "") | (0, "ms") | (4 | 5, "kev") | (6, "mm") | (7 | 8, "px") | (9..=12, "deg" | "°") => 1.,
        (0, "s") | (6, "m") => 1000.,
        (0, "us" | "µs" | "μs") | (4 | 5, "ev") => 0.001,
        (6, "cm") => 10.,
        _ => anyhow::bail!("Unexpected unit for {}", FIELDS[field].0),
    };
    let n = num.trim().parse::<f64>().context("Enter a number after the operator")? * scale;
    anyhow::ensure!(n.is_finite(), "Enter a finite value");
    Ok((n, unit.to_owned()))
}
pub fn range(field: usize, value: &str) -> Result<Range> {
    let s = db::fold(value);
    for (separator, op) in [("..", 0), ("±", 3)] {
        if let Some((left, right)) = s.split_once(separator) {
            let (b, unit) = number(field, right, "")?;
            let (a, _) = number(field, left, &unit)?;
            anyhow::ensure!(if op == 0 { a <= b } else { b >= 0. }, "Invalid range or tolerance");
            return Ok(Range { field, op, a, b });
        }
    }
    for (prefix, op) in [(">=", 1), ("<=", 2), (">", 4), ("<", 5), ("=", 3), ("", 3)] {
        if let Some(n) = s.strip_prefix(prefix) {
            return Ok(Range {
                field,
                op,
                a: number(field, n, "")?.0,
                b: if prefix.is_empty() { FIELDS[field].2 } else { 0. },
            });
        }
    }
    unreachable!()
}
fn tokens(s: &str) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut part = String::new();
    let mut quoted = false;
    for c in s.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if !part.is_empty() {
                out.push(std::mem::take(&mut part));
            }
        } else {
            part.push(c);
        }
    }
    anyhow::ensure!(!quoted, "Close the quoted phrase");
    if !part.is_empty() {
        out.push(part)
    }
    Ok(out)
}
fn date_part(q: &mut Query, key: &str, value: String) {
    if key == "before" || key == "through" {
        q.end = value;
        q.date = if q.start.is_empty() {
            2
        } else if key == "before" {
            7
        } else {
            3
        };
    } else {
        q.start = value;
        q.date = if !q.end.is_empty() {
            if q.date == 3 { 3 } else { 7 }
        } else if key == "on" {
            6
        } else {
            1
        };
    }
}
pub fn parse(s: &str) -> Result<Query> {
    let mut q = Query::default();
    let words = tokens(s)?;
    let mut pos = 0;
    while pos < words.len() {
        let raw = &words[pos];
        let exclude = raw.starts_with('-');
        let token = raw.strip_prefix('-').unwrap_or(raw);
        let (k, v) = if token.starts_with('"') { ("", token) } else { token.split_once(':').unwrap_or(("", token)) };
        let mut key = db::fold(k);
        let mut value = v.trim_matches('"').to_owned();
        let is_date = matches!(key.as_str(), "since" | "after" | "before" | "through" | "on");
        if !exclude && !v.starts_with('"') && (is_date || key.is_empty()) {
            let mut phrase = value.clone();
            let mut matched = None;
            for (i, word) in words.iter().enumerate().skip(pos).take(4) {
                if i > pos {
                    phrase.push(' ');
                    phrase.push_str(word);
                }
                let lower = db::fold(&phrase);
                if !is_date && (lower.parse::<u32>().is_ok() || lower == "last" || lower == "since") {
                    continue;
                }
                let (op, candidate) = if !is_date
                    && lower.starts_with("since ")
                    && dates::parse(&lower, chrono::Local::now()).is_none()
                {
                    ("since", &lower[6..])
                } else if !is_date && lower.starts_with("before ") {
                    ("before", &lower[7..])
                } else if !is_date && lower.starts_with("after ") {
                    ("after", &lower[6..])
                } else if is_date {
                    (key.as_str(), lower.as_str())
                } else {
                    ("on", lower.as_str())
                };
                if dates::parse(candidate, chrono::Local::now()).is_some() {
                    matched = Some((i, op.to_string(), candidate.to_string()));
                }
            }
            if let Some((i, op, candidate)) = matched {
                pos = i;
                key = op;
                value = candidate;
            }
        }
        pos += 1;
        anyhow::ensure!(!value.is_empty(), "Complete the search term");
        if key == "label" {
            key = "tag".into();
        }
        if key == "tags" {
            key = "tag".into();
        }
        if let Some(i) = NUM.iter().position(|&name| name == key) {
            let r = range(i, &value)?;
            if !exclude {
                q.ranges.push(r);
                continue;
            }
        } else if let Some(i) = TEXT.iter().position(|&name| name == key) {
            if !exclude && q.text[i].is_empty() {
                if i == 0 && value.starts_with(['^', '=']) {
                    q.mode = if value.starts_with('^') { 1 } else { 2 };
                    value.remove(0);
                }
                q.text[i] = value;
                continue;
            }
        } else {
            match key.as_str() {
                "on" | "since" | "after" | "before" | "through" if !exclude => {
                    date_part(&mut q, &key, value);
                    continue;
                }
                "time" if !exclude && value.eq_ignore_ascii_case("modified") => {
                    q.modified = true;
                    continue;
                }
                "format" if !exclude => {
                    q.format = match db::fold(&value).as_str() {
                        "hdf5" | "h5" => 1,
                        "cbf" => 2,
                        _ => anyhow::bail!("Choose HDF5 or CBF"),
                    };
                    continue;
                }
                "is" if value.eq_ignore_ascii_case("opened") && !exclude => {
                    q.manual = true;
                    continue;
                }
                "is" if value.eq_ignore_ascii_case("starred") => {}
                "has" if matches!(db::fold(&value).as_str(), "notes" | "labels") => {}
                "" | "tag" | "note" => {}
                _ => anyhow::bail!("Unknown filter {key}. See Tips or quote a literal phrase."),
            }
        }
        q.terms.push(Term { key, value, exclude });
    }
    dates::bounds(&q)?;
    Ok(q)
}
pub fn quote(s: &str) -> String {
    if s.contains(char::is_whitespace) || s.contains(':') || s.starts_with('-') { format!("\"{s}\"") } else { s.into() }
}
pub fn parts(q: &Query) -> Vec<String> {
    let mut out = vec![];
    for t in &q.terms {
        let prefix = if t.exclude { "-" } else { "" };
        let word =
            if t.key.is_empty() && (dates::parse(&t.value, chrono::Local::now()).is_some() || t.value.contains(':')) {
                format!("\"{}\"", t.value)
            } else {
                quote(&t.value)
            };
        out.push(if t.key.is_empty() { format!("{prefix}{word}") } else { format!("{prefix}{}:{word}", t.key) });
    }
    for (i, s) in q.text.iter().enumerate() {
        if s.is_empty() {
            continue;
        }
        let op = if i == 0 { ["", "^", "="][q.mode] } else { "" };
        out.push(format!("{}:{}", TEXT[i], quote(&format!("{op}{s}"))));
    }
    for r in &q.ranges {
        let a = r.a;
        let b = r.b;
        let value = match r.op {
            0 => format!("{a}..{b}"),
            1 => format!(">={a}"),
            2 => format!("<={a}"),
            4 => format!(">{a}"),
            5 => format!("<{a}"),
            _ if b == FIELDS[r.field].2 => a.to_string(),
            _ => format!("{a}±{b}"),
        };
        out.push(format!("{}:{value}", NUM[r.field]));
    }
    if q.format > 0 {
        out.push(format!("format:{}", ["", "hdf5", "cbf"][q.format]))
    }
    if q.manual {
        out.push("is:opened".into())
    }
    if q.modified {
        out.push("time:modified".into())
    }
    if matches!(q.date, 1 | 3 | 7) {
        out.push(format!("since:{}", quote(&q.start)))
    }
    if matches!(q.date, 2 | 7) {
        out.push(format!("before:{}", quote(&q.end)))
    }
    if q.date == 3 {
        out.push(format!("through:{}", quote(&q.end)))
    }
    if q.date == 6 {
        out.push(format!("on:{}", quote(&q.start)))
    }
    if matches!(q.date, 4 | 5) {
        out.push(format!("last {} {}", q.last, if q.date == 4 { "hours" } else { "days" }));
    }
    out
}
