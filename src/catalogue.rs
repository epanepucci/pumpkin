//! Per-user, local dataset catalogue. UI messages contain paths and summaries, never pixels.
mod annotations;
mod dates;
pub(crate) mod db;
pub mod editor;
mod expression;
mod metadata;
mod search;
mod storage;
mod ui;
use crate::{config::DataBrowserConfig, data_browser};
use anyhow::{Context, Result};
pub use metadata::Summary;
use rusqlite::{Connection, params};
use search::{Hit, Query};
use std::{
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use storage::Storage;

static FILE: OnceLock<PathBuf> = OnceLock::new();
pub fn browser_connection() -> Option<Connection> {
    db::connect(FILE.get()?).ok()
}

enum Command {
    Edit(annotations::Revision),
    Open(PathBuf, Option<Box<Summary>>, u64),
    Refresh,
    Stop,
}
enum Event {
    Changes(annotations::Book),
    Sync(String),
    WriteError(String),
    Detectors(Vec<(String, usize)>),
    Status(String),
    Error(String),
    Reader(rusqlite::InterruptHandle),
    Rows(Box<Query>, Result<Vec<Hit>>),
}
pub struct Catalogue {
    tx: mpsc::Sender<Command>,
    queries: mpsc::Sender<(Query, egui::Context, bool)>,
    interrupt: Option<rusqlite::InterruptHandle>,
    pending: bool,
    events: mpsc::Receiver<Event>,
    handle: Option<thread::JoinHandle<()>>,
    pub open: bool,
    bar: ui::Bar,
    pub journal: editor::Journal,
    pub current: Option<PathBuf>,
    pub hints: bool,
    query: Query,
    previous: Option<Query>,
    rows: Vec<Hit>,
    status: String,
    error: String,
    last: Instant,
    bookmarks: crate::bookmarks::Bookmarks,
}
impl Catalogue {
    pub fn new(cfg: Option<DataBrowserConfig>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (queries, requests) = mpsc::channel();
        let (send, events) = mpsc::channel();
        let handle = (!cfg!(test)).then(|| {
            thread::spawn(move || {
                if let Err(e) = run(cfg, rx, requests, &send) {
                    eprintln!("Catalogue: {e:#}");
                    let _ = send.send(Event::Error(format!("Catalogue unavailable: {e:#}")));
                }
            })
        });
        Self {
            tx,
            queries,
            interrupt: None,
            pending: false,
            events,
            handle,
            open: false,
            bar: Default::default(),
            journal: Default::default(),
            current: None,
            hints: false,
            query: Query::default(),
            previous: None,
            rows: vec![],
            status: "Opening catalogue…".into(),
            error: String::new(),
            last: Instant::now(),
            bookmarks: crate::bookmarks::Bookmarks::load(),
        }
    }
    pub fn open_search(&mut self) {
        self.bar.focus = true;
        if !self.open {
            self.hints = true;
            self.open = true;
        }
    }
    pub fn record(&self, path: &Path, summary: Option<Summary>, count: u64) {
        let _ = self.tx.send(Command::Open(path.to_owned(), summary.map(Box::new), count));
    }
}
impl Drop for Catalogue {
    fn drop(&mut self) {
        if let Some(handle) = &self.interrupt {
            handle.interrupt();
        }
        self.journal.flush(&self.tx);
        let _ = self.tx.send(Command::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(
    cfg: Option<DataBrowserConfig>,
    rx: mpsc::Receiver<Command>,
    queries: mpsc::Receiver<(Query, egui::Context, bool)>,
    send: &mpsc::Sender<Event>,
) -> Result<()> {
    serve(Storage::system()?, cfg, rx, queries, send)
}

fn serve(
    store: Storage,
    cfg: Option<DataBrowserConfig>,
    rx: mpsc::Receiver<Command>,
    queries: mpsc::Receiver<(Query, egui::Context, bool)>,
    send: &mpsc::Sender<Event>,
) -> Result<()> {
    let (db, instances) = store.start()?;
    let notes = annotations::open(&store)?;
    #[cfg(not(test))]
    let _ = FILE.set(store.file());
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            if let Err(e) = annotations::replicate(&store, &stop, send) {
                let _ = send.send(Event::Sync(format!("Sync unavailable: {e}")));
            }
        });
        scope.spawn(|| {
            if let Err(e) = scan(&store, cfg.as_ref(), &stop, send) {
                let _ = send.send(Event::Error(format!("Discovery stopped: {e:#}")));
            }
        });
        let stopping = &stop;
        let settings = &cfg;
        let file = store.file();
        scope.spawn(move || {
            if let Err(e) = reader(&file, settings.as_ref(), queries, send, stopping) {
                let _ = send.send(Event::Error(format!("Search unavailable: {e:#}")));
            }
        });
        let mut revision = None;
        loop {
            let v = notes.query_row("SELECT coalesce(max(rowid),0) FROM revisions", [], |r| r.get::<_, i64>(0)).ok();
            if revision != v
                && let Ok(book) = annotations::read_book(&notes)
            {
                let _ = send.send(Event::Changes(book));
                revision = v;
            }
            let cmd = match rx.recv_timeout(Duration::from_millis(400)) {
                Ok(cmd) => cmd,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            };
            let result = (|| -> Result<()> {
                match cmd {
                    Command::Open(ref path, ref summary, n) => {
                        let s = summary
                            .as_deref()
                            .cloned()
                            .or_else(|| db::extract(path, Some(n)))
                            .context("Could not read header")?;
                        let modified = db::modified(path);
                        let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
                        db::put(&tx, path, &s, true, "", "", modified)?;
                        tx.commit()?;
                    }
                    Command::Edit(ref change) => {
                        annotations::append(&notes, change, false)?;
                        revision = None;
                    }
                    Command::Refresh => {
                        db.execute("INSERT OR REPLACE INTO state VALUES('refresh',1)", [])?;
                    }
                    Command::Stop => stop.store(true, Ordering::Relaxed),
                }
                Ok(())
            })();
            if let Err(e) = result {
                if matches!(cmd, Command::Edit(_)) {
                    let _ = send.send(Event::WriteError(format!("Not saved locally: {e:#}")));
                } else {
                    let _ = send.send(Event::Error(format!("Index update: {e:#}")));
                }
            }
            if stop.load(Ordering::Relaxed) {
                break;
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    store.finish(&db, instances)
}

fn reader(
    file: &Path,
    cfg: Option<&DataBrowserConfig>,
    rx: mpsc::Receiver<(Query, egui::Context, bool)>,
    send: &mpsc::Sender<Event>,
    stop: &AtomicBool,
) -> Result<()> {
    let db = db::connect(file)?;
    db.execute(
        "ATTACH ? AS notes",
        [file.with_file_name("annotations.sqlite3").to_str().context("Invalid local directory")?],
    )?;
    db.execute_batch("CREATE TEMP TABLE allowed(name TEXT PRIMARY KEY)")?;
    if let Some(cfg) = cfg
        && !cfg.folders_only
    {
        for name in data_browser::fetch_proposals_from_os(&cfg.proposal_source) {
            db.execute("INSERT OR IGNORE INTO allowed VALUES(?)", [name])?;
        }
    }
    let _ = send.send(Event::Reader(db.get_interrupt_handle()));
    let mut last = None;
    let mut dictionary = None;
    while !stop.load(Ordering::Relaxed) {
        if let Ok((mut q, ctx, mut changed)) = rx.recv_timeout(Duration::from_millis(100)) {
            for (new, _, dirty) in rx.try_iter() {
                changed |= dirty;
                q = new;
            }
            let Ok(version) = db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0)) else {
                last = None;
                continue;
            };
            let nv = db.query_row("PRAGMA notes.data_version", [], |r| r.get::<_, i64>(0)).unwrap_or_default();
            let key = (q.clone(), version, nv, if q.date != 0 { chrono::Utc::now().timestamp() / 60 } else { 0 });
            if !changed && last.as_ref() == Some(&key) {
                continue;
            }
            let result = q.run(&db);
            last = result.is_ok().then_some(key);
            let _ = send.send(Event::Rows(Box::new(q), result));
            ctx.request_repaint();
            if dictionary.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(60)) {
                let names = db
                    .prepare(
                        "SELECT model,count(*) FROM scans WHERE model IS NOT NULL
                    AND (proposal='' OR proposal IN (SELECT name FROM allowed)) GROUP BY model LIMIT 64",
                    )
                    .and_then(|mut stmt| {
                        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()
                    });
                if let Ok(names) = names {
                    let _ = send.send(Event::Detectors(names));
                    dictionary = Some(Instant::now());
                }
            }
        }
    }
    Ok(())
}

fn scan(store: &Storage, cfg: Option<&DataBrowserConfig>, stop: &AtomicBool, send: &mpsc::Sender<Event>) -> Result<()> {
    let db = db::connect(&store.file())?;
    db.execute_batch("CREATE TEMP TABLE visited(key TEXT PRIMARY KEY)")?;
    let leader = store.lock("indexer.lock")?;
    let done = || stop.load(Ordering::Relaxed);
    let status = |s: &str| {
        let _ = send.send(Event::Status(s.to_owned()));
    };
    status("Sharing local catalogue");
    while leader.try_lock().is_err() {
        if done() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(250));
    }
    let mut next = Instant::now();
    let mut save = next;
    while !done() {
        let force =
            db.query_row("SELECT EXISTS(SELECT 1 FROM state WHERE key='refresh')", [], |r| r.get::<_, bool>(0))?;
        if force || Instant::now() >= next {
            if force {
                db.execute("DELETE FROM state WHERE key='refresh'", [])?;
                db.execute("UPDATE listings SET updated=0", [])?;
            }
            if Instant::now() >= save || force {
                status("Checking snapshots…");
                if let Err(e) = store.merge(&db) {
                    let _ = send.send(Event::Error(format!("Snapshot merge: {e:#}")));
                }
            }
            if let Some(cfg) = cfg {
                status("Discovering datasets…");
                let mut batch = Vec::new();
                let flush = |batch: &mut Vec<(PathBuf, Summary, String, String, Option<i64>)>| -> Result<()> {
                    if batch.is_empty() {
                        return Ok(());
                    }
                    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)?;
                    for (path, s, group, line, mtime) in batch.drain(..) {
                        db::put(&tx, &path, &s, false, &group, &line, mtime)?;
                    }
                    tx.commit()?;
                    Ok(())
                };
                data_browser::discover(
                    cfg,
                    &db,
                    |p, n, group, line| {
                        if done() {
                            return None;
                        }
                        let master = crate::hdf5_loader::master_for_data(p);
                        let path = master.as_deref().unwrap_or(p);
                        if !force && db::cached(&db, path, n).is_some() {
                            return Some(true);
                        }
                        let Some(s) = db::extract(path, n) else { return Some(false) };
                        let ready = !s.pending();
                        batch.push((path.to_owned(), s, group.to_owned(), line.to_owned(), db::modified(path)));
                        if batch.len() >= 32
                            && let Err(e) = flush(&mut batch)
                        {
                            let _ = send.send(Event::Error(e.to_string()));
                            return None;
                        }
                        Some(ready)
                    },
                    done,
                );
                flush(&mut batch)?;
                db.execute_batch(
                    "UPDATE listings SET checked=1 WHERE key IN (SELECT key FROM visited);
                    DELETE FROM visited;",
                )?;
            }
            next = Instant::now() + Duration::from_secs(60);
            if !done() && Instant::now() >= save {
                if let Err(e) = store.backup(&db) {
                    let _ = send.send(Event::Error(format!("Snapshot: {e:#}")));
                }
                save = Instant::now() + Duration::from_secs(1800);
            }
            status(if cfg.is_some() { "Discovery idle" } else { "Manual files only" });
        }
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
