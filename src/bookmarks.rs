use std::path::PathBuf;

use anyhow::{Context, Result};

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Stored {
    paths: Vec<String>,
}

/// Scans (master files) the user bookmarked, newest bookmark first, persisted in the
/// app's config folder.
pub struct Bookmarks {
    paths: Vec<String>,
    file: Option<PathBuf>,
    /// Why the last load or save failed, if it did.
    error: Option<String>,
}

impl Bookmarks {
    /// Load from `~/.config/pumpkin/bookmarks.json`.
    pub fn load() -> Self {
        Self::load_from(crate::config::config_dir().map(|d| d.join("bookmarks.json")))
    }

    pub(crate) fn load_from(file: Option<PathBuf>) -> Self {
        let mut list = Self { paths: Vec::new(), file, error: None };
        let result = list.reload();
        list.set_error(result);
        list
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    pub fn contains(&self, path: &str) -> bool {
        self.paths.iter().any(|p| p == path)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Add `path`, or remove it if it is already bookmarked.
    pub fn toggle(&mut self, path: &str) {
        let result = self.try_toggle(path);
        self.set_error(result);
    }

    fn try_toggle(&mut self, path: &str) -> Result<()> {
        let add = !self.contains(path);
        // Pick up changes made by other running instances. If the file can't be
        // understood this fails, so it is never overwritten.
        self.reload()?;
        let mut paths = self.paths.clone();
        paths.retain(|p| p != path);
        if add {
            paths.insert(0, path.to_string());
        }
        self.save(&paths)?;
        self.paths = paths;
        Ok(())
    }

    fn set_error(&mut self, result: Result<()>) {
        self.error = result.err().map(|e| format!("Bookmarks: {e:#}"));
        if let Some(e) = &self.error {
            eprintln!("{e}");
        }
    }

    fn reload(&mut self) -> Result<()> {
        let file = self.file.as_ref().context("no config folder")?;
        self.paths = match std::fs::read_to_string(file) {
            Ok(text) => serde_json::from_str::<Stored>(&text)
                .with_context(|| format!("cannot parse {}", file.display()))?
                .paths,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
        };
        Ok(())
    }

    fn save(&self, paths: &[String]) -> Result<()> {
        let file = self.file.as_ref().context("no config folder")?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        }
        // Write-then-rename so a crash can't leave a truncated list behind.
        let tmp = file.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(&Stored { paths: paths.to_vec() })?;
        std::fs::write(&tmp, json)
            .and_then(|()| std::fs::rename(&tmp, file))
            .with_context(|| format!("cannot save {}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pumpkin-bookmarks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("bookmarks.json")
    }

    fn cleanup(file: &std::path::Path) {
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn toggles_persist_newest_first() {
        let file = temp_file("toggle");
        let mut b = Bookmarks::load_from(Some(file.clone()));
        assert!(b.error().is_none() && b.paths().is_empty());
        b.toggle("/d/a_master.h5");
        b.toggle("/d/b_master.h5");
        let reloaded = Bookmarks::load_from(Some(file.clone()));
        assert_eq!(reloaded.paths(), ["/d/b_master.h5", "/d/a_master.h5"]);
        b.toggle("/d/b_master.h5");
        assert_eq!(Bookmarks::load_from(Some(file.clone())).paths(), ["/d/a_master.h5"]);
        cleanup(&file);
    }

    #[test]
    fn instances_do_not_overwrite_each_other() {
        let file = temp_file("instances");
        let mut a = Bookmarks::load_from(Some(file.clone()));
        let mut b = Bookmarks::load_from(Some(file.clone()));
        a.toggle("/d/a");
        b.toggle("/d/b");
        assert_eq!(b.paths(), ["/d/b", "/d/a"]);
        // `a` still shows /d/b as not bookmarked, so clicking its star must not remove it.
        a.toggle("/d/b");
        assert_eq!(a.paths(), ["/d/b", "/d/a"]);
        cleanup(&file);
    }

    #[test]
    fn unreadable_file_is_never_overwritten() {
        let file = temp_file("corrupt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "not json").unwrap();
        let mut b = Bookmarks::load_from(Some(file.clone()));
        assert!(b.error().is_some());
        b.toggle("/d/a");
        assert!(b.error().is_some() && !b.contains("/d/a"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json");
        cleanup(&file);
    }
}
