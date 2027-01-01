//! Append-only revisions. Each edit supersedes only the revisions its author saw.
//! This makes import independent of directory enumeration order and clock skew.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Revision {
    pub id: String,
    pub dataset: String,
    pub field: String,
    pub value: String,
    pub parents: Vec<String>,
    pub time: i64,
}
impl Revision {
    pub fn new(dataset: &str, field: &str, value: String, parents: Vec<String>) -> Result<Self> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(Self {
            id: format!("{:032x}", u128::from_ne_bytes(bytes)),
            dataset: dataset.into(),
            field: field.into(),
            value,
            parents,
            time: chrono::Utc::now().timestamp_millis(),
        })
    }
}
#[derive(Default)]
pub struct Book {
    pub history: BTreeMap<String, Vec<Revision>>,
    replaced: HashSet<String>,
}
impl Book {
    pub fn push(&mut self, r: Revision) {
        self.replaced.extend(r.parents.iter().cloned());
        self.history.entry(r.dataset.clone()).or_default().push(r);
    }
    pub fn current<'a>(&'a self, key: &str) -> impl Iterator<Item = &'a Revision> {
        self.history.get(key).into_iter().flatten().rev().filter(|r| !self.replaced.contains(&r.id))
    }
    pub fn heads(&self, key: &str, field: &str) -> Vec<String> {
        self.current(key).filter(|r| r.field == field).map(|r| r.id.clone()).collect()
    }
    pub fn tags(&self, key: &str) -> BTreeMap<String, String> {
        self.current(key)
            .filter(|r| r.field.starts_with("tag:") && !r.value.is_empty())
            .map(|r| (r.field.clone(), r.value.clone()))
            .collect()
    }
    pub fn counted_labels(&self) -> Vec<(String, usize)> {
        let mut counts = BTreeMap::new();
        for key in self.history.keys().filter(|k| !k.is_empty() && k.as_str() != "palette") {
            for (tag, name) in self.tags(key) {
                counts.entry(tag).or_insert((name, 0usize)).1 += 1;
            }
        }
        counts.into_values().collect()
    }
    pub fn labels(&self) -> BTreeMap<String, String> {
        self.history.keys().filter(|k| !k.is_empty() && k.as_str() != "palette").flat_map(|k| self.tags(k)).collect()
    }
}

pub fn open(store: &Storage) -> Result<Connection> {
    let db = Connection::open(store.local.join("annotations.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS revisions(id TEXT PRIMARY KEY, data TEXT NOT NULL, published INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS unsent ON revisions(published) WHERE published=0;
        CREATE TABLE IF NOT EXISTS superseded(id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS active(id TEXT PRIMARY KEY, dataset TEXT, field TEXT, value TEXT);
        CREATE INDEX IF NOT EXISTS by_dataset ON active(dataset);
        CREATE INDEX IF NOT EXISTS by_field ON active(field,dataset);
        CREATE VIRTUAL TABLE IF NOT EXISTS prose USING fts5(dataset UNINDEXED, value,tokenize='trigram',detail=none);",
    )?;
    Ok(db)
}
pub fn append(db: &Connection, r: &Revision, published: bool) -> Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    if tx
        .execute("INSERT OR IGNORE INTO revisions VALUES(?,?,?)", params![r.id, serde_json::to_string(r)?, published])?
        == 0
    {
        return Ok(());
    }
    for parent in &r.parents {
        tx.execute("INSERT OR IGNORE INTO superseded VALUES(?)", [parent])?;
        tx.execute("DELETE FROM prose WHERE rowid IN (SELECT rowid FROM active WHERE id=?)", [parent])?;
        tx.execute("DELETE FROM active WHERE id=?", [parent])?;
    }
    if !r.value.is_empty()
        && !r.dataset.is_empty()
        && r.dataset != "palette"
        && !tx.prepare("SELECT 1 FROM superseded WHERE id=?")?.exists([&r.id])?
    {
        let value = db::fold(&r.value);
        tx.execute("INSERT INTO active VALUES(?,?,?,?)", params![r.id, r.dataset, r.field, value])?;
        tx.execute(
            "INSERT INTO prose(rowid,dataset,value) VALUES(?,?,?)",
            params![tx.last_insert_rowid(), r.dataset, value],
        )?;
    }
    tx.commit()?;
    Ok(())
}
pub fn read_book(db: &Connection) -> Result<Book> {
    let mut book = Book::default();
    let mut stmt = db.prepare("SELECT data FROM revisions ORDER BY rowid")?;
    for value in stmt.query_map([], |r| r.get::<_, String>(0))? {
        book.push(serde_json::from_str(&value?)?);
    }
    Ok(book)
}

pub fn sync(store: &Storage, db: &Connection) -> Result<()> {
    let root = store.home.as_ref().context("No home directory")?.with_file_name("annotations");
    storage::private(&root)?;
    anyhow::ensure!(
        !store.host.is_empty() && !store.host.contains(['/', '\\']) && !matches!(store.host.as_str(), "." | ".."),
        "Unknown console"
    );
    let local = root.join(&store.host);
    storage::private(&local)?;
    let pending = db
        .prepare("SELECT id,data FROM revisions WHERE published=0")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, data) in pending {
        let path = local.join(format!("{id}.json"));
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(tmp, path)?;
        #[cfg(unix)]
        fs::File::open(&local)?.sync_all()?;
        db.execute("UPDATE revisions SET published=1 WHERE id=?", [id])?;
    }
    let mut known = db.prepare("SELECT 1 FROM revisions WHERE id=?")?;
    for folder in fs::read_dir(root)? {
        let folder = folder?;
        if !folder.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(folder.path())? {
            let path = file?.path();
            if path.extension().is_none_or(|s| s != "json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if known.exists([id])? {
                continue;
            }
            let data = fs::read(&path)?;
            if let Ok(r) = serde_json::from_slice::<Revision>(&data)
                && r.id == id
            {
                append(db, &r, true)?;
            } else {
                eprintln!("Invalid annotation revision {}", path.display());
            }
        }
    }
    Ok(())
}

pub fn replicate(store: &Storage, stop: &AtomicBool, send: &mpsc::Sender<Event>) -> Result<()> {
    let db = open(store)?;
    let leader = store.lock("annotations.lock")?;
    let mut next = Instant::now();
    let mut last = None;
    let mut failure = None;
    let mut retry = Instant::now();
    loop {
        let ending = stop.load(Ordering::Relaxed);
        let dirty = db.prepare_cached("SELECT 1 FROM revisions WHERE published=0 LIMIT 1")?.exists([])?;
        if (Instant::now() >= next || (dirty && Instant::now() >= retry) || ending) && leader.try_lock().is_ok() {
            let result = sync(store, &db);
            leader.unlock()?;
            retry = Instant::now() + Duration::from_secs(if result.is_err() { 10 } else { 0 });
            failure = result.err();
            next = Instant::now() + Duration::from_secs(15);
        }
        // Another instance may have published our edit while we were waiting.
        let pending = db.prepare_cached("SELECT 1 FROM revisions WHERE published=0 LIMIT 1")?.exists([])?;
        let msg = match (pending, &failure) {
            (true, Some(e)) => format!("Saved locally · Sync pending ({e})"),
            (true, None) => "Saved locally · Sync pending".to_string(),
            (false, Some(e)) => format!("Check for remote edits failed ({e})"),
            (false, None) => "Saved".to_string(),
        };
        if last.as_ref() != Some(&msg) || dirty {
            let _ = send.send(Event::Sync(msg.clone()));
            last = Some(msg);
        }
        if ending {
            break;
        }
        thread::sleep(Duration::from_millis(if dirty { 800 } else { 300 }));
    }
    Ok(())
}
