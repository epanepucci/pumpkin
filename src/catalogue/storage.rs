//! Only closed, single-file SQLite snapshots cross the network.
use super::*;
use rusqlite::OptionalExtension;
use std::fs::{self, File};

pub struct Storage {
    pub local: PathBuf,
    pub home: Option<PathBuf>,
    pub host: String,
}

pub fn local_dir() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("PUMPKIN_CACHE_DIR") {
        return Ok(PathBuf::from(path));
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: geteuid takes no arguments and cannot fail.
        Ok(PathBuf::from(format!("/var/tmp/pumpkin-{}", unsafe { libc::geteuid() })))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(std::env::temp_dir()
            .join(format!("pumpkin-{}", std::env::var("USER").or_else(|_| std::env::var("USERNAME"))?)))
    }
}
pub fn private(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    let meta = dir.symlink_metadata()?;
    anyhow::ensure!(meta.is_dir(), "Invalid catalogue directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no arguments and cannot fail.
        anyhow::ensure!(
            meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
            "Catalogue directory must be private (0700)"
        );
    }
    Ok(())
}

fn validate(file: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    anyhow::ensure!(v == 1, "Incompatible snapshot");
    let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    anyhow::ensure!(check == "ok", "Damaged snapshot");
    db.prepare("SELECT identity, pending, proposal FROM scans")?;
    Ok(db)
}
fn generation(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT value FROM state WHERE key='generation'", [], |r| r.get(0)).optional()?.unwrap_or(0))
}

impl Storage {
    pub fn system() -> Result<Self> {
        let host = std::env::var("COMPUTERNAME")
            .ok()
            .or_else(|| {
                std::process::Command::new("hostname")
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            })
            .unwrap_or_default();
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|v| PathBuf::from(v).join(".local/share/pumpkin/catalogues"));
        Ok(Self { local: local_dir()?, home, host })
    }
    pub fn file(&self) -> PathBuf {
        self.local.join("catalogue.sqlite3")
    }
    pub fn lock(&self, key: &str) -> Result<File> {
        Ok(File::options().create(true).truncate(false).read(true).write(true).open(self.local.join(key))?)
    }
    fn snapshots(&self) -> Vec<PathBuf> {
        let mut files = vec![];
        if let Some(home) = &self.home
            && let Ok(list) = fs::read_dir(home)
        {
            for item in list.flatten() {
                if item.path().extension().is_some_and(|s| s == "sqlite3")
                    && let Ok(m) = item.metadata()
                    && m.is_file()
                {
                    files.push((m.modified().ok(), item.path()))
                }
            }
        }
        files.sort_unstable_by(|a, b| b.cmp(a));
        files.into_iter().map(|(_, p)| p).collect()
    }
    fn restore(&self) -> Result<()> {
        let tmp = self.local.join("restore.tmp");
        for src in self.snapshots() {
            if fs::copy(&src, &tmp).is_ok() && validate(&tmp).is_ok() {
                fs::rename(&tmp, self.file())?;
                break;
            }
        }
        Ok(())
    }

    pub fn start(&self) -> Result<(Connection, File)> {
        private(&self.local)?;
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            let name = std::ffi::CString::new(self.local.as_os_str().as_bytes())?;
            // SAFETY: valid C path and writable statfs buffer, read only after success.
            let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
            anyhow::ensure!(
                unsafe { libc::statfs(name.as_ptr(), info.as_mut_ptr()) } == 0,
                "Cannot identify cache filesystem"
            );
            let kind = unsafe { info.assume_init() }.f_type as u32;
            anyhow::ensure!(
                !matches!(kind, 0x6969 | 0xff534d42 | 0xfe534d42),
                "Use a local cache directory, not NFS or SMB"
            );
        }
        let gate = self.lock("startup.lock")?;
        gate.lock()?;
        let instances = self.lock("instances.lock")?;
        let first = instances.try_lock().is_ok();
        let path = self.file();
        if first && path.exists() {
            let result = db::connect(&path).and_then(|db| {
                db.query_row("PRAGMA schema_version", [], |r| r.get::<_, i64>(0))?;
                Ok(())
            });
            if let Err(e) = result
                && matches!(
                    e.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error_code()),
                    Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
                )
            {
                let bad = self.local.join(format!("damaged-{}", chrono::Utc::now().timestamp_micros()));
                fs::create_dir(&bad)?;
                for name in ["catalogue.sqlite3", "catalogue.sqlite3-wal", "catalogue.sqlite3-shm"] {
                    if self.local.join(name).exists() {
                        fs::rename(self.local.join(name), bad.join(name))?;
                    }
                }
            }
        }
        if first && !path.exists() {
            // Orphaned sidecars must never be replayed against a restored snapshot.
            for suffix in ["-wal", "-shm", "-journal"] {
                let sidecar = self.local.join(format!("catalogue.sqlite3{suffix}"));
                if sidecar.exists() {
                    fs::rename(&sidecar, sidecar.with_extension(format!("orphan{suffix}")))?;
                }
            }
            self.restore()?;
        }
        let db = db::connect(&path)?;
        if first {
            db::init(&db)?;
            instances.unlock()?;
        }
        instances.lock_shared()?;
        Ok((db, instances))
    }
    pub fn finish(&self, db: &Connection, instances: File) -> Result<()> {
        let gate = self.lock("startup.lock")?;
        gate.lock()?;
        drop(instances);
        let last = self.lock("instances.lock")?;
        if last.try_lock().is_ok() {
            self.backup(db)?;
        }
        Ok(())
    }
    pub fn backup(&self, db: &Connection) -> Result<()> {
        let Some(home) = &self.home else { return Ok(()) };
        anyhow::ensure!(!self.host.is_empty() && !self.host.contains(['/', '\\']), "Unknown host");
        let dest = home.join(format!("{}.sqlite3", self.host));
        // If a different console supplied the restore, preserve our older unique rows
        // even on an immediate quit before the first background merge.
        if dest.exists()
            && !db.query_row("SELECT EXISTS(SELECT 1 FROM state WHERE key='saved')", [], |r| r.get::<_, bool>(0))?
        {
            self.import(db, &dest)?;
        }
        let current = generation(db)?;
        if current == 0
            || (db.query_row("SELECT value FROM state WHERE key='saved'", [], |r| r.get::<_, i64>(0)).optional()?
                == Some(current)
                && dest.exists())
        {
            return Ok(());
        }
        private(home)?;
        let local = self.local.join("publish.tmp");
        db.backup("main", &local, None)?;
        {
            let copy = db::connect(&local)?;
            copy.execute_batch(
                "PRAGMA journal_mode=DELETE; DELETE FROM listings; DELETE FROM state WHERE key!='generation';",
            )?;
        }
        validate(&local)?;
        let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
        fs::copy(&local, &tmp)?;
        File::open(&tmp)?.sync_all()?;
        // Validate the transfer without opening a shared SQLite connection.
        anyhow::ensure!(same_bytes(&local, &tmp)?, "Snapshot transfer failed");
        fs::rename(&tmp, dest)?;
        db.execute("INSERT OR REPLACE INTO state VALUES('saved',?)", [current])?;
        Ok(())
    }
    pub fn merge(&self, db: &Connection) -> Result<()> {
        for src in self.snapshots() {
            if src.file_stem() == Some(self.host.as_ref()) {
                continue;
            }
            if let Err(e) = self.import(db, &src) {
                eprintln!("Skipping snapshot {}: {e:#}", src.display());
            }
        }
        Ok(())
    }
    fn import(&self, db: &Connection, src: &Path) -> Result<()> {
        let tmp = self.local.join("incoming.tmp");
        let key = format!("merged:{}", src.display());
        let version = src.metadata()?.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_nanos() as i64;
        if db.query_row("SELECT value FROM state WHERE key=?", [&key], |r| r.get::<_, i64>(0)).optional()?
            == Some(version)
        {
            return Ok(());
        }
        fs::copy(src, &tmp)?;
        validate(&tmp)?;
        db.execute("ATTACH ? AS incoming", [tmp.to_str().context("Snapshot path")?])?;
        let result = (|| -> Result<()> {
            let tx = db.unchecked_transaction()?;
            let cols =
                tx.query_row("SELECT group_concat(name) FROM pragma_table_info('scans') WHERE name!='id'", [], |r| {
                    r.get::<_, String>(0)
                })?;
            // Prefer a complete record to an unfinished scan and keep local values on ties.
            tx.execute(
                "DELETE FROM main.scans WHERE pending=1 AND manual=0 AND identity IN
                    (SELECT identity FROM incoming.scans WHERE pending=0)",
                [],
            )?;
            tx.execute(&format!("INSERT OR IGNORE INTO main.scans({cols}) SELECT {cols} FROM incoming.scans"), [])?;
            let changed = tx.execute(
                "UPDATE main.scans SET manual=1 WHERE manual=0 AND identity IN
                    (SELECT identity FROM incoming.scans WHERE manual=1)",
                [],
            )?;
            if changed > 0 {
                tx.execute("UPDATE main.state SET value=value+1 WHERE key='generation'", [])?;
            }
            tx.execute("INSERT OR REPLACE INTO main.state VALUES(?,?)", params![key, version])?;
            tx.commit()?;
            Ok(())
        })();
        db.execute_batch("DETACH incoming")?;
        result?;
        Ok(())
    }
}
fn same_bytes(a: &Path, b: &Path) -> Result<bool> {
    use std::io::Read;
    let mut a = File::open(a)?;
    let mut b = File::open(b)?;
    let mut left = [0; 32768];
    let mut right = [0; 32768];
    loop {
        let n = a.read(&mut left)?;
        if n == 0 {
            return Ok(b.read(&mut right)? == 0);
        }
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}
