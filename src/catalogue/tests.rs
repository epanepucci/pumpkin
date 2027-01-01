use super::*;
use search::Range;
use std::fs;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "pumpkin-catalogue-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn host(&self, name: &str) -> Storage {
        Storage { local: self.0.join(name), home: Some(self.0.join("home")), host: name.into() }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn sample() -> Summary {
    let mut s = Summary::default();
    s.frame.nimages = Some(360);
    s.frame.ntrigger = Some(2);
    s.frame.exposure_time = Some(0.0099999);
    s.frame.detector_model = Some("JUNGFRAU".into());
    s.frame.data_collection_date = Some("2026-09-19T09:21:59.893+02:00".into());
    s.frame.wavelength = Some(0.978505);
    s
}
fn create(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TEMP TABLE allowed(name TEXT PRIMARY KEY)")?;
    Ok(())
}
#[test]
fn search_round_trip() -> Result<()> {
    let tmp = Temp::new();
    let store = tmp.host("one");
    let (db, _guard) = store.start()?;
    create(&db)?;
    let p = tmp.0.join("Straße_Lyso_1_master.h5");
    for _ in 0..2 {
        db::put(&db, &p, &sample(), true, "", "BeamA", None)?;
    }
    let mut q = Query::default();
    q.text[0] = "STRASSE".into();
    q.text[2] = "jung".into();
    q.text[5] = "beama".into();
    q.ranges.push(Range { field: 0, op: 3, a: 10., b: 0.01 });
    q.date = 3;
    q.start = "2026-09-18".into();
    q.end = "2026-09-21".into();
    let hits = q.run(&db)?;
    assert_eq!(hits.len(), 1);
    assert!(hits[0].details.contains("720 images"));
    assert!(hits[0].info.contains("12.67"));
    q.ranges.push(Range { field: 9, op: 3, a: 0., b: 0.01 });
    assert!(q.run(&db)?.is_empty());
    q.ranges.pop();
    q.text[0] = "LYSO_1".into();
    assert_eq!(q.run(&db)?.len(), 1);
    db::put(&db, &p, &sample(), false, "secret", "", None)?;
    assert!(q.run(&db)?.is_empty());
    db.execute("INSERT INTO allowed VALUES('secret')", [])?;
    assert_eq!(q.run(&db)?.len(), 1);
    Ok(())
}

#[test]
fn last_instance_backup_restore_merge_and_corruption() -> Result<()> {
    let tmp = Temp::new();
    let a = tmp.host("a");
    let b = tmp.host("b");
    let (db, first) = a.start()?;
    let (other, second) = a.start()?;
    let (new, guard) = b.start()?;
    let leader = a.lock("indexer.lock")?;
    leader.try_lock()?;
    let next = a.lock("indexer.lock")?;
    assert!(next.try_lock().is_err());
    drop(leader);
    next.try_lock()?;
    let p = tmp.0.join("a.h5");
    db::put(&db, &p, &sample(), true, "", "", None)?;
    assert!(db::cached(&other, &p, None).is_some());
    a.finish(&db, first)?;
    let home = a.home.as_ref().unwrap();
    assert!(!home.join("a.sqlite3").exists());
    a.finish(&other, second)?;
    db::put(&new, &tmp.0.join("b.h5"), &sample(), true, "", "", None)?;
    b.finish(&new, guard)?;
    fs::write(home.join("partial.tmp"), "broken")?;
    fs::write(home.join("broken.sqlite3"), "broken")?;
    let c = tmp.host("c");
    let (restored, _lock) = c.start()?;
    create(&restored)?;
    assert_eq!(Query::default().run(&restored)?.len(), 1);
    c.merge(&restored)?;
    c.merge(&restored)?;
    assert_eq!(Query::default().run(&restored)?.len(), 2);
    Ok(())
}

#[test]
fn cbf_grouping_and_growth() -> Result<()> {
    let tmp = Temp::new();
    let (db, _guard) = tmp.host("one").start()?;
    create(&db)?;
    for (name, n) in [("scan_003.cbf", 2), ("scan_001.CBF", 3)] {
        let p = tmp.0.join(name);
        fs::write(&p, b"# Exposure_time 0.001 s\n# Start_angle -12 deg.\n\x0c\x1a\x04\xd5")?;
        let s = db::extract(&p, Some(n)).unwrap();
        assert_eq!(s.omega, Some(-12.));
        db::put(&db, &p, &s, true, "", "", None)?;
        assert!(db::cached(&db, &p, Some(n + 1)).is_none());
    }
    let rows = Query::default().run(&db)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].details.contains("3 images"));
    Ok(())
}

#[test]
#[ignore = "pass three reference masters in PUMPKIN_TEST_MASTERS"]
fn detector_masters() -> Result<()> {
    for (i, p) in std::env::split_paths(&std::env::var_os("PUMPKIN_TEST_MASTERS").unwrap()).enumerate() {
        let s = db::extract(&p, None).unwrap();
        eprintln!("{s:?}");
        assert!(s.acquired().is_some());
        assert_eq!(s.total(), Some([2, 3600, 360][i]));
        assert_eq!(s.phi.is_some(), i == 0);
        assert_eq!(s.kappa.is_some(), i == 0);
        assert_eq!(s.omega, Some(if i == 2 { 170. } else { 0. }));
        if i == 2 {
            assert!(s.photon.is_none());
            assert_eq!(s.written, Some(360));
            assert!((s.frame.energy_ev().unwrap() - 12670.78).abs() < 0.1);
        }
    }
    Ok(())
}

#[test]
#[ignore = "large synthetic SQLite benchmark"]
fn benchmark() -> Result<()> {
    let tmp = Temp::new();
    let (db, _guard) = tmp.host("one").start()?;
    create(&db)?;
    let store = tmp.host("one");
    let _notes = annotations::open(&store)?;
    attach(&db, &store)?;
    for n in [10000, 100000, 1000000] {
        db.execute(
            "WITH RECURSIVE ids(i) AS (SELECT IFNULL(max(id),0)+1 FROM scans UNION ALL SELECT i+1 FROM ids WHERE i<?)
        INSERT INTO scans(id,identity,path,name,folded,location,detector,acquired,total,exposure,proposal,pending)
        SELECT i,'key'||i,'/archive/lysozyme_'||i,'lysozyme_'||i,'lysozyme_'||i,'/archive/lysozyme_'||i,'jungfrau',1700000000+i,360,10,'',0 FROM ids",
            [n],
        )?;
        for term in ["", "lyso", "9876", "absent", "lyso jungfrau", "tag:missing"] {
            let mut q = expression::parse(term)?;
            q.ranges.push(Range { field: 0, op: 3, a: 10., b: 0.01 });
            let mut times = Vec::new();
            for _ in 0..20 {
                let t = Instant::now();
                let hits = q.run(&db)?;
                assert_eq!(hits.is_empty(), matches!(term, "absent" | "tag:missing"));
                times.push(t.elapsed());
            }
            times.sort();
            eprintln!("{n} {term:?} p95 {:?}", times[18]);
        }
    }
    Ok(())
}

// Run as a separate process so locks and WAL visibility exercise real process lifetimes.
#[test]
fn console_process() {
    let Some(dir) = std::env::var_os("PUMPKIN_TEST_CONSOLE") else { return };
    let root = PathBuf::from(dir);
    let store = Storage { local: root.join("console"), home: Some(root.join("shared")), host: "console".into() };
    let (db, guard) = store.start().unwrap();
    let pid = std::process::id();
    let tx = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate).unwrap();
    db::put(&tx, &root.join(format!("{pid}.h5")), &sample(), true, "", "", None).unwrap();
    tx.commit().unwrap();
    fs::write(root.join(format!("ready-{pid}")), "").unwrap();
    let lock = store.lock("indexer.lock").unwrap();
    let start = Instant::now();
    loop {
        if lock.try_lock().is_ok() {
            fs::write(root.join("leader"), pid.to_string()).unwrap();
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(20));
    }
    while !root.join("quit").exists() {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(20));
    }
    drop(lock);
    store.finish(&db, guard).unwrap();
}

#[test]
fn simultaneous_start_and_leader_loss() -> Result<()> {
    let tmp = Temp::new();
    let launch = || {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "catalogue::tests::console_process"])
            .env("PUMPKIN_TEST_CONSOLE", &tmp.0)
            .spawn()
    };
    let mut a = launch()?;
    let mut b = launch()?;
    let leader = || fs::read_to_string(tmp.0.join("leader")).ok().and_then(|s| s.parse::<u32>().ok());
    let wait = |condition: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !condition() {
            assert!(t.elapsed() < Duration::from_secs(8));
            thread::sleep(Duration::from_millis(20));
        }
    };
    wait(&|| leader().is_some() && [a.id(), b.id()].iter().all(|pid| tmp.0.join(format!("ready-{pid}")).exists()));
    if leader() == Some(b.id()) {
        std::mem::swap(&mut a, &mut b);
    }
    a.kill()?;
    a.wait()?;
    wait(&|| leader() == Some(b.id()));
    fs::write(tmp.0.join("quit"), "")?;
    assert!(b.wait()?.success());
    let db = Connection::open(tmp.0.join("shared/console.sqlite3"))?;
    create(&db)?;
    assert_eq!(Query::default().run(&db)?.len(), 2);
    Ok(())
}

#[test]
fn discovery_reuses_completed_records_and_finds_new_subdirectories() -> Result<()> {
    let tmp = Temp::new();
    let root = tmp.0.join("raw");
    let pattern = format!("{}/{{sample}}/", root.display());
    let config = crate::browse_pattern::BrowserConfig { pattern, ..Default::default() }.to_data_browser_config();
    assert_eq!(config.error, None);
    let store = tmp.host("one");
    let (db, _lock) = store.start()?;
    create(&db)?;
    let file = root.join("a/run_001.cbf");
    fs::create_dir_all(file.parent().unwrap())?;
    let header = b"# Exposure_time 0.002 s\n\x0c\x1a\x04\xd5";
    fs::write(&file, header)?;
    let run = || {
        let (tx, rx) = mpsc::channel();
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| scan(&store, Some(&config), &stop, &tx).unwrap());
            while let Ok(event) = rx.recv_timeout(Duration::from_secs(5)) {
                if matches!(event,Event::Status(ref s) if s=="Discovery idle") {
                    break;
                }
            }
            stop.store(true, Ordering::Relaxed);
        });
    };
    run();
    assert_eq!(Query::default().run(&db)?.len(), 1);
    let before: i64 = db.query_row("SELECT value FROM state WHERE key='generation'", [], |r| r.get(0))?;
    fs::create_dir_all(root.join("b"))?;
    fs::write(root.join("b/test.cbf"), header)?;
    db.execute("UPDATE listings SET updated=0", [])?;
    run();
    assert_eq!(Query::default().run(&db)?.len(), 2);
    let after: i64 = db.query_row("SELECT value FROM state WHERE key='generation'", [], |r| r.get(0))?;
    assert_eq!(after, before + 1);
    Ok(())
}

#[test]
fn damaged_local_and_interrupted_publication_preserve_last_good_copy() -> Result<()> {
    let tmp = Temp::new();
    let store = tmp.host("console");
    let home = store.home.as_ref().unwrap();
    let saved = home.join("console.sqlite3");
    let (db, guard) = store.start()?;
    db::put(&db, &tmp.0.join("original.h5"), &sample(), true, "", "", None)?;
    store.backup(&db)?;
    let original = fs::read(&saved)?;
    db::put(&db, &tmp.0.join("later.h5"), &sample(), true, "", "", None)?;
    // Obstruct only the temporary publication target, leaving the good file in place.
    let obstruction = saved.with_extension(format!("tmp-{}", std::process::id()));
    fs::create_dir(&obstruction)?;
    assert!(store.backup(&db).is_err());
    assert_eq!(fs::read(&saved)?, original);
    drop(db);
    drop(guard);
    fs::write(store.file(), b"unreadable catalogue header")?;
    let (db, _guard) = store.start()?;
    create(&db)?;
    let rows = Query::default().run(&db)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "original.h5");
    assert_eq!(fs::read(&saved)?, original);
    Ok(())
}

#[test]
fn relative_time_excludes_unknown_and_future_and_pages_are_stable() -> Result<()> {
    let tmp = Temp::new();
    let (db, _guard) = tmp.host("test").start()?;
    create(&db)?;
    for i in 0..60 {
        let mut s = sample();
        let age = match i {
            0 => -500,
            1 => 7200,
            _ => 300,
        };
        s.frame.data_collection_date =
            (i != 2).then(|| (chrono::Utc::now() - chrono::Duration::seconds(age)).to_rfc3339());
        db::put(&db, &tmp.0.join(format!("run_{i:02}.h5")), &s, true, "", "", None)?;
    }
    let mut q = Query { date: 4, last: 1, sort: 2, ..Default::default() };
    let first = q.run(&db)?;
    assert_eq!(first.len(), 51);
    q.page = 1;
    let next = q.run(&db)?;
    assert_eq!(next.len(), 7);
    assert_eq!(first[50].path, next[0].path);
    Ok(())
}

#[test]
fn dates_are_calendar_aware() {
    use chrono::{Local, TimeZone};
    let now = Local.with_ymd_and_hms(2024, 12, 31, 13, 5, 0).unwrap();
    let day = |s| Local.timestamp_opt(dates::parse(s, now).unwrap().start, 0).unwrap().date_naive().to_string();
    assert_eq!(day("10 months ago"), "2024-02-29");
    assert_eq!(day("yesterday"), "2024-12-30");
    assert_eq!(day("last week"), "2024-12-23");
    assert_eq!(day("last month"), "2024-11-01");
    assert_eq!(day("19 Sep 2026"), "2026-09-19");
    assert_eq!(day("September 2026"), "2026-09-01");
    assert_eq!(dates::parse("since 10 weeks", now).unwrap().start, now.timestamp() - 70 * 86400);
    assert!(dates::parse("2025-02-29", now).is_none());
}
#[test]
fn search_grammar() -> Result<()> {
    for s in [
        "lysozyme since 10 weeks",
        "10 months ago",
        "jungfrau last 3 months",
        "after:10monthsago before:2monthsago",
        "on:2026",
        "yesterday exposure:<10ms",
        "since:3months",
    ] {
        let q = expression::parse(s)?;
        assert_ne!(q.date, 0, "{s}");
        assert_eq!(q.terms.len(), usize::from(s.starts_with("lyso") || s.starts_with("jung")), "{s}");
        let rendered = expression::parts(&q).join(" ");
        assert!(expression::parse(&rendered).is_ok(), "{rendered}");
    }
    let q = expression::parse("2026 exposure:0.01s distance:0.15m energy:12670eV images:360..1800 phi:>-20")?;
    assert_eq!(q.date, 0);
    assert_eq!(q.ranges.iter().map(|r| r.a).collect::<Vec<_>>(), vec![10., 150., 12.67, 360., -20.]);
    assert!(expression::parse("images:1keV").is_err());
    assert!(expression::parse("exposure:NaN").is_err());
    assert!(expression::parse("unknown:x").is_err());
    Ok(())
}

fn attach(db: &Connection, store: &Storage) -> Result<()> {
    db.execute("ATTACH ? AS notes", [store.local.join("annotations.sqlite3").to_str().unwrap()])?;
    Ok(())
}

#[test]
fn generic_and_annotation_search_survive_reindex() -> Result<()> {
    let tmp = Temp::new();
    let store = tmp.host("a");
    let (db, _guard) = store.start()?;
    let notes = annotations::open(&store)?;
    create(&db)?;
    attach(&db, &store)?;
    let path = tmp.0.join("Lyso_01_master.h5");
    let key = editor::identity(&path);
    db::put(&db, &path, &sample(), true, "", "", None)?;
    let tag = annotations::Revision::new(&key, "tag:good diffraction", "Good diffraction".into(), vec![])?;
    let count = |term: &str| -> Result<usize> { Ok(expression::parse(term)?.run(&db)?.len()) };
    assert_eq!(count("-has:labels -has:notes")?, 1);
    annotations::append(&notes, &tag, false)?;
    assert_eq!(count("HAS:LABELS -has:notes")?, 1);
    let note = annotations::Revision::new(&key, "note", "Ice Ring near 3.9 Å".into(), vec![])?;
    annotations::append(&notes, &note, false)?;
    db::put(&db, &path, &sample(), false, "", "", None)?;
    for term in [
        "lyso jungfrau",
        "tag:\"good diffraction\" -tag:discard",
        "note:\"ice ring\"",
        "has:notes",
        "has:notes has:labels",
        "\"ice ring\"",
        "good diffraction",
        "detector:jungfrau energy:12.67keV",
        "images:>719 triggers:2",
        "format:hdf5 is:opened",
        "since:2026-01-01 before:2026-10-01",
    ] {
        assert_eq!(expression::parse(term)?.run(&db)?.len(), 1, "{term}");
    }
    for term in
        ["tag:good", "-tag:\"good diffraction\"", "images:>720", "exposure:<9ms", "-has:notes", "format:cbf", "kappa:0"]
    {
        assert!(expression::parse(term)?.run(&db)?.is_empty(), "{term}");
    }
    let removed = annotations::Revision::new(&key, &tag.field, String::new(), vec![tag.id])?;
    annotations::append(&notes, &removed, false)?;
    assert_eq!(count("has:notes -has:labels")?, 1);
    assert_eq!(count("has:labels")?, 0);
    let mut q = expression::parse("is:starred")?;
    q.stars.push(path.display().to_string());
    assert_eq!(q.run(&db)?.len(), 1);
    Ok(())
}

#[test]
fn concurrent_edits_merge_without_replacing_notes() -> Result<()> {
    let tmp = Temp::new();
    let a = tmp.host("a");
    let b = tmp.host("b");
    let guards = (a.start()?, b.start()?);
    let da = annotations::open(&a)?;
    let db = annotations::open(&b)?;
    let edit =
        |field: &str, text: &str, parents| annotations::Revision::new("file:master.h5", field, text.into(), parents);
    let original = edit("note", "first", vec![])?;
    annotations::append(&da, &original, false)?;
    annotations::sync(&a, &da)?;
    annotations::sync(&b, &db)?;
    for (db, tag) in [(&da, "red"), (&db, "blue")] {
        annotations::append(db, &edit("note", tag, vec![original.id.clone()])?, false)?;
        annotations::append(db, &edit(&format!("tag:{tag}"), tag, vec![])?, false)?;
    }
    annotations::sync(&b, &db)?;
    annotations::sync(&a, &da)?;
    annotations::sync(&b, &db)?;
    let book = annotations::read_book(&da)?;
    let heads = book.heads("file:master.h5", "note");
    assert_eq!(heads.len(), 2);
    assert_eq!(book.tags("file:master.h5").len(), 2);
    annotations::append(&da, &edit("note", "merged", heads)?, false)?;
    annotations::sync(&a, &da)?;
    annotations::sync(&b, &db)?;
    let book = annotations::read_book(&db)?;
    assert_eq!(book.heads("file:master.h5", "note").len(), 1);
    assert_eq!(book.history["file:master.h5"].len(), 6);
    drop(guards);
    Ok(())
}

#[test]
fn offline_annotation_retry_and_saved_search_recovery() -> Result<()> {
    let tmp = Temp::new();
    let mut a = tmp.host("a");
    let b = tmp.host("b");
    let _one = a.start()?;
    let _two = b.start()?;
    let db = annotations::open(&a)?;
    let remote = annotations::open(&b)?;
    let saved = annotations::Revision::new("", "Recent", "lyso since 10 weeks".into(), vec![])?;
    let note = annotations::Revision::new("file:master", "note", "hello".into(), vec![])?;
    let cleared = annotations::Revision::new("file:master", "note", "".into(), vec![note.id.clone()])?;
    annotations::append(&db, &saved, false)?;
    annotations::append(&db, &cleared, false)?;
    annotations::append(&db, &note, false)?;
    let home = a.home.take();
    assert!(annotations::sync(&a, &db).is_err());
    assert_eq!(db.query_row("SELECT count(*) FROM revisions WHERE published=0", [], |r| r.get::<_, usize>(0))?, 3);
    a.home = home;
    annotations::sync(&a, &db)?;
    annotations::sync(&b, &remote)?;
    assert_eq!(remote.query_row("SELECT count(*) FROM active", [], |r| r.get::<_, usize>(0))?, 0);
    let book = annotations::read_book(&remote)?;
    assert_eq!(book.current("").next().unwrap().value, "lyso since 10 weeks");
    assert_eq!(book.heads("file:master", "note"), vec![cleared.id]);
    Ok(())
}

#[test]
fn worker_indexes_and_publishes_a_manual_annotation() -> Result<()> {
    let tmp = Temp::new();
    let path = tmp.0.join("run_master.h5");
    let store = tmp.host("one");
    let (tx, rx) = mpsc::channel();
    let (query, requests) = mpsc::channel();
    let (send, events) = mpsc::channel();
    let worker = thread::spawn(move || serve(store, None, rx, requests, &send));
    tx.send(Command::Open(path.clone(), Some(Box::new(sample())), 0)).unwrap();
    let key = editor::identity(&path);
    let note = annotations::Revision::new(&key, "note", "test note".into(), vec![])?;
    tx.send(Command::Edit(note)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Event::Changes(book) = events.recv_timeout(Duration::from_secs(4))?
            && !book.heads(&key, "note").is_empty()
        {
            break;
        }
    }
    query.send((expression::parse("note:test detector:jung")?, egui::Context::default(), true)).unwrap();
    let mut found = false;
    while Instant::now() < deadline {
        if let Event::Rows(_, rows) = events.recv_timeout(Duration::from_secs(4))? {
            found = rows?.iter().any(|r| r.path == path);
            break;
        }
    }
    tx.send(Command::Stop).unwrap();
    worker.join().unwrap()?;
    assert!(found);
    let other = tmp.host("two");
    let (_db, _guard) = other.start()?;
    let journal = annotations::open(&other)?;
    annotations::sync(&other, &journal)?;
    assert_eq!(annotations::read_book(&journal)?.heads(&key, "note").len(), 1);
    Ok(())
}
