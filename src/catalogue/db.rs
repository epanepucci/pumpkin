use super::*;
use crate::{
    cbf_loader::{is_cbf_path, numbered_stem},
    data_browser::DatasetMeta,
};
use rusqlite::{OptionalExtension, params};
use unicode_casefold::UnicodeCaseFold;

pub fn fold(s: &str) -> String {
    s.case_fold().collect()
}

pub fn connect(file: &Path) -> Result<Connection> {
    let db = Connection::open(file)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA recursive_triggers=ON; PRAGMA synchronous=NORMAL;")?;
    Ok(db)
}

pub fn init(db: &Connection) -> Result<()> {
    let version: i64 = db.query_row("pragma user_version", [], |r| r.get(0))?;
    anyhow::ensure!(version <= 1, "Catalogue created by a newer Pumpkin");
    db.execute_batch("PRAGMA journal_mode=WAL; BEGIN IMMEDIATE;")?;
    let rebuild = !db.prepare("SELECT 1 FROM sqlite_master WHERE name='words'")?.exists([])?;
    db.execute_batch(include_str!("schema.sql"))?;
    if rebuild {
        db.execute("INSERT INTO words(words) VALUES('rebuild')", [])?;
    }
    db.execute_batch("COMMIT;")?;
    Ok(())
}

pub fn identity(p: &Path) -> String {
    if let Some((prefix, _)) = numbered_stem(p) {
        format!("series:{}/{}", p.parent().unwrap().display(), prefix)
    } else {
        format!("file:{}", p.display())
    }
}

pub fn cached(db: &Connection, path: &Path, count: Option<u64>) -> Option<DatasetMeta> {
    let path = std::path::absolute(path).ok()?;
    let mut stmt = db
        .prepare_cached(
            "SELECT triggers,images,total,exposure FROM scans
         WHERE identity=? AND path=? AND pending=0 AND (?3 IS NULL OR total=?3)",
        )
        .ok()?;
    stmt.query_row(params![identity(&path), path.to_str()?, count], |r| {
        Ok(DatasetMeta { ntrigger: r.get(0)?, nimages: r.get(1)?, total: r.get(2)?, exp_ms: r.get(3)? })
    })
    .ok()
}

pub fn extract(path: &Path, count: Option<u64>) -> Option<Summary> {
    if is_cbf_path(path) {
        let mut s = crate::cbf_loader::summary(path)?;
        s.frame.nimages = count.or(Some(1));
        Some(s)
    } else {
        Some(Summary::hdf(&hdf5_metno::File::open(path).ok()?))
    }
}

pub fn put(
    db: &Connection,
    path: &Path,
    s: &Summary,
    manual: bool,
    proposal: &str,
    beamline: &str,
    modified: Option<i64>,
) -> Result<()> {
    let path = std::path::absolute(path)?;
    let name = path.file_name().and_then(|n| n.to_str()).context("Invalid filename")?;
    let text = path.to_str().context("Non-UTF8 path")?;
    let f = &s.frame;
    let key = identity(&path);
    let old: Option<(bool, String, String)> = db
        .prepare_cached("SELECT manual,proposal,beamline FROM scans WHERE identity=?")?
        .query_row([&key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let (opened, group, line) = old.unwrap_or_default();
    let proposal = if proposal.is_empty() { &group } else { proposal };
    let line = if beamline.is_empty() { line } else { fold(beamline) };
    let source = if f.reported_energy_ev().is_some() {
        if s.detector_fallback { "detector" } else { "incident" }
    } else if f.energy_ev().is_some() {
        "wavelength"
    } else {
        ""
    };
    // REPLACE runs the delete trigger (recursive_triggers), keeping external-content FTS consistent.
    let mut stmt = db.prepare_cached(
        "INSERT OR REPLACE INTO scans(
            identity,path,name,folded,location,model,detector,sample,
            acquired,modified,exposure,images,triggers,total,energy,photon,distance,
            x,y,kappa,phi,omega,step,wavelength,pitch_x,pitch_y,frame_time,collected,written,
            manual,indexed,pending,proposal,beamline,proposal_folded,energy_source)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,unixepoch(),?,?,?,?,?)",
    )?;
    stmt.execute(params![
        key,
        text,
        name,
        fold(name),
        fold(text),
        f.detector_model,
        fold(f.detector_model.as_deref().unwrap_or("")),
        fold(s.sample.as_deref().unwrap_or("")),
        s.acquired(),
        modified,
        f.exposure_time.map(|v| v * 1e3),
        f.nimages,
        f.ntrigger,
        s.total(),
        f.energy_ev().map(|v| v / 1e3),
        s.photon.map(|v| v / 1e3),
        f.detector_distance.map(|v| v * 1e3),
        f.beam_center_x,
        f.beam_center_y,
        s.kappa,
        s.phi,
        s.omega,
        s.step,
        f.wavelength,
        f.pixel_size_x,
        f.pixel_size_y,
        s.frame_time,
        s.collected,
        s.written,
        manual || opened,
        s.pending(),
        proposal,
        line,
        fold(proposal),
        source
    ])?;
    Ok(())
}

pub fn modified(path: &Path) -> Option<i64> {
    Some(std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

// Browser reads the last good listing immediately. The elected scanner refreshes it.
// Hot folders are revisited each pass, older ones back off after unchanged listings.
pub fn listing(
    db: Option<&Connection>,
    key: &str,
    scan: bool,
    load: impl FnOnce() -> std::result::Result<Vec<PathBuf>, String>,
) -> std::result::Result<Vec<PathBuf>, String> {
    let Some(db) = db else { return load() };
    let now = chrono::Utc::now().timestamp();
    // A completed pass may skip entire leaves, including deserializing their filenames.
    if scan
        && key.starts_with("files:")
        && db
            .prepare_cached("SELECT 1 FROM listings WHERE key=? AND updated>? AND checked=1")
            .and_then(|mut stmt| stmt.exists(params![key, now]))
            .unwrap_or(false)
    {
        return Ok(Vec::new());
    }
    let previous = db
        .query_row("SELECT updated,contents FROM listings WHERE key=?", [key], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .ok();
    let cached = || previous.as_ref().and_then(|(_, json)| serde_json::from_str(json).ok());
    if previous.as_ref().is_some_and(|(next, _)| !scan || *next > now)
        && let Some(paths) = cached()
    {
        return Ok(paths);
    }
    match load() {
        Ok(mut files) => {
            files.sort_unstable();
            if let Ok(json) = serde_json::to_string(&files) {
                let unchanged = previous.is_some_and(|(_, old)| old == json);
                let delay = if unchanged && key.starts_with("files:") { 900 } else { 30 };
                let _ = db.execute(
                    "INSERT OR REPLACE INTO listings(key,updated,contents) VALUES(?,?,?)",
                    params![key, now + delay, json],
                );
            }
            Ok(files)
        }
        Err(e) => cached().ok_or(e),
    }
}
