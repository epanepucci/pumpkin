use super::*;
use chrono::Local;
use rusqlite::types::Value;

pub const FIELDS: [(&str, &str, f64); 14] = [
    ("Exposure (ms)", "exposure", 0.01),
    ("Total images", "total", 0.),
    ("Triggers", "triggers", 0.),
    ("Images / trigger", "images", 0.),
    ("Energy (keV)", "energy", 0.01),
    ("Detector setting (keV)", "photon", 0.01),
    ("Distance (mm)", "distance", 0.1),
    ("Beam X (px)", "x", 0.1),
    ("Beam Y (px)", "y", 0.1),
    ("Kappa (°)", "kappa", 0.01),
    ("Phi (°)", "phi", 0.01),
    ("Omega (°)", "omega", 0.01),
    ("Omega step (°)", "step", 0.001),
    ("Written", "written", 0.),
];
pub const TEXT: [(&str, &str); 6] = [
    ("Filename", "folded"),
    ("Path", "location"),
    ("Detector", "detector"),
    ("Sample", "sample"),
    ("Proposal", "proposal_folded"),
    ("Beamline", "beamline"),
];
pub const PAGE: usize = 50;
#[derive(Clone, Default, PartialEq)]
pub struct Range {
    pub field: usize,
    pub op: usize,
    pub a: f64,
    pub b: f64,
}
#[derive(Clone, Default, PartialEq)]
pub struct Query {
    pub terms: Vec<expression::Term>,
    pub stars: Vec<String>,
    pub text: [String; 6],
    pub mode: usize,
    pub ranges: Vec<Range>,
    pub date: usize,
    pub start: String,
    pub end: String,
    pub last: u32,
    pub modified: bool,
    pub manual: bool,
    pub format: usize,
    pub sort: usize,
    pub page: usize,
}
#[derive(Debug)]
pub struct Hit {
    pub path: PathBuf,
    pub name: String,
    pub details: String,
    pub info: String,
}

fn numeric(r: &Range, args: &mut Vec<Value>) -> Result<String> {
    let col = FIELDS[r.field].1;
    let cond = if matches!(r.op, 0 | 3) {
        let (min, max) = if r.op == 0 { (r.a, r.b) } else { (r.a - r.b, r.a + r.b) };
        anyhow::ensure!(min <= max, "Minimum exceeds maximum");
        args.push(min.into());
        args.push(max.into());
        format!("{col} BETWEEN ? AND ?")
    } else {
        let op = ["", ">=", "<=", "", ">", "<"][r.op];
        args.push(r.a.into());
        format!("{col}{op}?")
    };
    Ok(if col == "images" { format!("substr(folded,-4)!='.cbf' AND {cond}") } else { cond })
}

fn term_sql(t: &expression::Term, args: &mut Vec<Value>, probe: bool, stars: &[String]) -> Result<String> {
    let word = db::fold(&t.value);
    let indexed = !probe && word.chars().count() >= 3 && !word.contains(['*', '?', '[']);
    let key = t.key.as_str();
    let condition = match key {
        "is" => {
            args.push(serde_json::to_string(stars)?.into());
            "path IN (SELECT value FROM json_each(?))".into()
        }
        "has" if word == "labels" => "identity IN (SELECT dataset FROM notes.active WHERE field GLOB 'tag:*')".into(),
        "has" => "identity IN (SELECT dataset FROM notes.active WHERE field='note')".into(),
        "tag" => {
            args.push(format!("tag:{word}").into());
            "identity IN (SELECT dataset FROM notes.active WHERE field=?)".into()
        }
        "note" => {
            args.push(word.into());
            "identity IN (SELECT dataset FROM notes.active WHERE field='note' AND instr(value,?)>0)".into()
        }
        "" => {
            let cols = ["location", "detector", "sample", "proposal_folded", "beamline"];
            if indexed {
                let pattern = format!("*{word}*");
                let checks = cols
                    .map(|col| {
                        args.push(pattern.clone().into());
                        format!("SELECT rowid FROM words WHERE {col} GLOB ?")
                    })
                    .join(" UNION ALL ");
                args.push(pattern.into());
                format!(
                    "id IN ({checks} UNION ALL SELECT id FROM scans WHERE identity IN (SELECT dataset FROM notes.prose WHERE value GLOB ?))"
                )
            } else {
                let checks = cols
                    .map(|col| {
                        args.push(word.clone().into());
                        format!("instr({col},?)>0")
                    })
                    .join(" OR ");
                args.push(word.into());
                format!("{checks} OR identity IN (SELECT dataset FROM notes.active WHERE instr(value,?)>0)")
            }
        }
        _ => {
            if let Some(i) = expression::TEXT.iter().position(|&k| k == key) {
                args.push(word.into());
                format!("instr({},?)>0", TEXT[i].1)
            } else {
                let i = expression::NUM.iter().position(|&k| k == key).context("Unknown filter")?;
                numeric(&expression::range(i, &word)?, args)?
            }
        }
    };
    Ok(if t.exclude { format!(" AND NOT coalesce(({condition}),0)") } else { format!(" AND ({condition})") })
}
fn display(r: &rusqlite::Row<'_>, i: usize, suffix: &str) -> rusqlite::Result<String> {
    Ok(r.get::<_, Option<f64>>(i)?
        .map(|n| format!("{}{}", format!("{n:.5}").trim_end_matches('0').trim_end_matches('.'), suffix))
        .unwrap_or_default())
}
impl Query {
    pub fn run(&self, db: &Connection) -> Result<Vec<Hit>> {
        // Probe a bounded, already ordered prefix before asking SQLite to sort a
        // potentially very large posting list. A short page always retries globally.
        if self.page < 8 && (!self.ranges.is_empty() || !self.text[0].is_empty() || !self.terms.is_empty()) {
            let hits = self.select(db, true)?;
            if hits.len() > PAGE {
                return Ok(hits);
            }
        }
        self.select(db, false)
    }
    fn select(&self, db: &Connection, probe: bool) -> Result<Vec<Hit>> {
        let mut sql = String::from(
            "SELECT path,name,model,acquired,exposure,total,triggers,energy,distance,x,y,kappa,phi,
                omega,photon,modified,pending,energy_source FROM scans WHERE
                (proposal='' OR proposal IN (SELECT name FROM allowed))",
        );
        let mut args = Vec::<Value>::new();
        for (i, term) in self.text.iter().enumerate() {
            if term.is_empty() {
                continue;
            }
            let col = TEXT[i].1;
            let word = db::fold(term);
            match if i == 0 { self.mode } else { 0 } {
                1 => {
                    sql += &format!(" AND substr({col},1,length(?))=?");
                    args.push(word.clone().into());
                }
                2 => sql += &format!(" AND {col}=?"),
                _ if !probe && i == 0 && word.chars().count() >= 3 && !word.contains(['*', '?', '[']) => {
                    sql += " AND id IN (SELECT rowid FROM names WHERE folded GLOB ?)";
                    args.push(format!("*{word}*").into());
                    continue;
                }
                _ => sql += &format!(" AND instr({col},?)>0"),
            }
            args.push(word.into())
        }
        match self.format {
            1 => sql += " AND substr(folded,-4)!='.cbf'",
            2 => sql += " AND substr(folded,-4)='.cbf'",
            _ => {}
        }
        if self.manual {
            sql += " AND manual=1"
        }
        for term in &self.terms {
            sql += &term_sql(term, &mut args, probe, &self.stars)?;
        }
        for r in &self.ranges {
            sql += " AND ";
            sql += &numeric(r, &mut args)?;
        }
        let date = if self.modified { "modified" } else { "acquired" };
        let (lo, hi) = dates::bounds(self)?;
        if let Some(t) = lo {
            sql += &format!(" AND {date}>=?");
            args.push(t.into());
        }
        if let Some(t) = hi {
            sql += &format!(" AND {date}<?");
            args.push(t.into());
        }
        let order = match self.sort {
            0 => format!("{date} DESC,id DESC"),
            1 => format!("{date} ASC NULLS LAST,id"),
            _ => "folded,id".into(),
        };
        if probe {
            sql = sql.replacen(
                "FROM scans WHERE",
                &format!("FROM (SELECT * FROM scans ORDER BY {order} LIMIT 512) WHERE"),
                1,
            );
        }
        sql += &format!(" ORDER BY {order} LIMIT {} OFFSET {}", PAGE + 1, PAGE * self.page);
        let mut stmt = db.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            let time = |i: usize| -> rusqlite::Result<String> {
                Ok(r.get::<_, Option<i64>>(i)?
                    .and_then(|v| chrono::DateTime::from_timestamp(v, 0))
                    .map(|d| d.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_else(|| "Unknown date".into()))
            };
            let details = [
                time(if self.modified { 15 } else { 3 })?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                display(r, 4, " ms")?,
                display(r, 5, " images")?,
                display(r, 6, " triggers")?,
                if r.get::<_, bool>(16)? { "Incomplete".into() } else { String::new() },
            ]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            let mut info = Vec::new();
            for (i, (label, unit)) in [
                ("Energy", " keV"),
                ("Distance", " mm"),
                ("Beam X", " px"),
                ("Beam Y", " px"),
                ("Kappa", "°"),
                ("Phi", "°"),
                ("Omega", "°"),
                ("Detector setting", " keV"),
            ]
            .into_iter()
            .enumerate()
            {
                let v = display(r, i + 7, unit)?;
                if !v.is_empty() {
                    info.push(format!("{label} {v}"))
                }
            }
            if let Some(source) = r.get::<_, Option<String>>(17)?
                && !source.is_empty()
            {
                info.push(format!("Energy from {source}"));
            }
            Ok(Hit { path: PathBuf::from(r.get::<_, String>(0)?), name: r.get(1)?, details, info: info.join(" · ") })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
