//! The `[browser]` config section: the whole data browser layout as one path template.
//!
//! ```toml
//! [browser]
//! pattern = "/data/{staff,visitors,proprietary}/{biomax,micromax}/{group:*-proposal}/{date}/raw/{acronym}/"
//! files   = ["*_master.h5", "*.cbf"]   # default
//! depth   = 2                           # alias of search_depth (default 2)
//! ```
//!
//! Each `/`-separated part of the pattern is one of:
//! - fixed text (`data`, `raw`): a folder that is entered without showing it in the tree;
//! - `{a,b,c}`: any of these folders. Only allowed before the first `{name}` part. The
//!   last such part groups the tree: one top-level node per alternative (e.g. per
//!   beamline). Earlier ones are merged: each node searches all of them, and folders
//!   with the same name in several of them (a date, a project) are one row;
//! - `{group:GLOB}` (optional, and then the first `{...}` part): the proposal folder,
//!   listed under "My proposals". The user's OS groups (`id -nG`) are matched
//!   against GLOB, which holds exactly one `*`; the part matched by `*` is the folder
//!   name. `{group:*-proposal}` turns group `20240001-proposal` into folder `20240001`;
//! - `{name}` or `{name:GLOB}`: a level of the tree, listing the folders found there
//!   (only those matching GLOB, if given). `{date}` keeps only `YYYYMMDD` folders and
//!   lists the newest first.
//!
//! Scans are searched for below the last part, `depth` folders deep. Without a
//! `{group}` there are no proposals: "My proposals" lists the pattern's first level
//! directly, so `pattern = "/home/raw/{folders}"` shows each folder of `/home/raw`
//! with its scans, and `pattern = "/home/raw/"` the scans under `/home/raw`.

use std::path::PathBuf;

use crate::config::{DataBrowserConfig, DatasetConfig, LevelConfig, ProposalSource};

#[derive(serde::Deserialize, Clone)]
#[serde(default)]
pub struct BrowserConfig {
    pub pattern: String,
    /// File name globs that identify scans.
    pub files: Vec<String>,
    /// How many folders below the last pattern part to search for scans.
    #[serde(alias = "depth")]
    pub search_depth: usize,
    /// How many files the "Recent scans" list keeps. Default 20; 0 keeps none.
    pub recent_monitored_max: usize,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            pattern: String::new(),
            files: vec!["*_master.h5".into(), "*.cbf".into()],
            search_depth: 2,
            recent_monitored_max: crate::recent_files::DEFAULT_MAX_ENTRIES,
        }
    }
}

impl BrowserConfig {
    /// The browser settings this section describes. A pattern that can't be parsed
    /// gives a configuration with `error` set, so the browser can show the problem.
    pub fn to_data_browser_config(&self) -> DataBrowserConfig {
        let mut cfg = DataBrowserConfig { recent_monitored_max: self.recent_monitored_max, ..Default::default() };
        if let Err(e) = self.apply(&mut cfg) {
            cfg.error = Some(format!("[browser] pattern: {e}"));
            cfg.levels.clear();
        }
        cfg
    }

    fn apply(&self, cfg: &mut DataBrowserConfig) -> Result<(), String> {
        let pattern = self.pattern.trim();
        if pattern.is_empty() {
            return Err("missing".into());
        }
        if !pattern.starts_with('/') {
            return Err(format!("{pattern:?} must be an absolute path"));
        }
        if self.files.is_empty() {
            return Err("files must name at least one file pattern".into());
        }
        let parts = pattern.split('/').filter(|p| !p.is_empty()).map(parse_part).collect::<Result<Vec<_>, _>>()?;
        if parts.iter().filter(|p| p.is_group()).count() > 1 {
            return Err("has more than one {group:...} part".into());
        }
        // Everything before the first {...} variable is fixed folders and choices.
        let first_var = parts.iter().position(|p| matches!(p, Part::Var { .. })).unwrap_or(parts.len());
        let has_group = parts.get(first_var).is_some_and(Part::is_group);
        if !has_group && parts.iter().any(Part::is_group) {
            return Err("{group:...} must come before the other {name} parts".into());
        }

        // The fixed part, expanded into every root.
        let mut roots = vec![(Vec::<String>::new(), PathBuf::from("/"))];
        for part in &parts[..first_var] {
            roots = match part {
                Part::Literal(s) => roots.into_iter().map(|(l, p)| (l, p.join(s))).collect(),
                Part::Choice(alts) => roots
                    .into_iter()
                    // The last choice names the root's group (its beamline);
                    // earlier choices are merged, so they don't label it.
                    .flat_map(|(_, p)| alts.iter().map(move |a| (vec![a.clone()], p.join(a))))
                    .collect(),
                Part::Var { .. } => unreachable!(),
            };
        }

        let group_glob = if has_group {
            let Part::Var { glob, .. } = &parts[first_var] else { unreachable!() };
            let glob = glob.as_deref().ok_or("{group} needs a pattern, e.g. {group:*-proposal}")?;
            match glob.split_once('*') {
                Some((pre, suf)) if !suf.contains('*') && !glob.contains('?') => Some((pre.to_string(), suf.to_string())),
                _ => return Err(format!("{{group:{glob}}} must contain exactly one * and no ?")),
            }
        } else {
            None
        };

        // After that: each {name} is a tree level; fixed folders in between are
        // entered on the way down.
        let mut levels = Vec::new();
        let mut pending: Vec<&str> = Vec::new();
        let rest = if has_group { first_var + 1 } else { first_var };
        for part in &parts[rest..] {
            match part {
                Part::Literal(s) => pending.push(s),
                Part::Choice(_) => return Err("{a,b,...} choices must come before any {name} part".into()),
                Part::Var { name, glob } => {
                    let date = name == "date";
                    levels.push(LevelConfig {
                        label: plural(name),
                        subdir: pending.join("/"),
                        date_only: date,
                        date_dir_len: 8,
                        sort_desc: date,
                        name_glob: glob.clone(),
                    });
                    pending.clear();
                }
            }
        }

        cfg.proposal_source = ProposalSource {
            roots: roots.into_iter().map(|(l, p)| (l.join("/"), p)).collect(),
            group_glob,
            pattern: Some(pattern.to_string()),
            ..Default::default()
        };
        cfg.folders_only = !has_group;
        cfg.levels = levels;
        cfg.datasets = DatasetConfig {
            subdir: pending.join("/"),
            file_globs: self.files.clone(),
            search_depth: self.search_depth,
            ..Default::default()
        };
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Part {
    Literal(String),
    Choice(Vec<String>),
    Var { name: String, glob: Option<String> },
}

impl Part {
    fn is_group(&self) -> bool {
        matches!(self, Part::Var { name, .. } if name == "group")
    }
}

fn parse_part(s: &str) -> Result<Part, String> {
    if let Some(inner) = s.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
        if inner.contains(['{', '}', '/']) {
            return Err(format!("{s:?} is not a valid part"));
        }
        if let Some((name, glob)) = inner.split_once(':') {
            check_name(name, s)?;
            if glob.is_empty() {
                return Err(format!("{s:?} has an empty pattern"));
            }
            return Ok(Part::Var { name: name.to_string(), glob: Some(glob.to_string()) });
        }
        if inner.contains(',') {
            let alts: Vec<String> = inner.split(',').map(|a| a.trim().to_string()).collect();
            if alts.iter().any(|a| a.is_empty() || a.contains(['*', '?'])) {
                return Err(format!("{s:?} must list folder names, e.g. {{a,b}}"));
            }
            return Ok(Part::Choice(alts));
        }
        check_name(inner, s)?;
        return Ok(Part::Var { name: inner.to_string(), glob: None });
    }
    if s.contains(['{', '}']) {
        return Err(format!("{s:?}: a {{...}} must be a whole folder name"));
    }
    if s.contains(['*', '?']) {
        return Err(format!("{s:?}: wildcards are only allowed inside {{name:...}}"));
    }
    Ok(Part::Literal(s.to_string()))
}

fn check_name(name: &str, part: &str) -> Result<(), String> {
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
        return Err(format!("{part:?} needs a name made of letters, digits, _ or -"));
    }
    Ok(())
}

fn plural(name: &str) -> String {
    if name.ends_with('s') { name.to_string() } else { format!("{name}s") }
}

/// Shell-style match of a whole file or folder name: `*` matches any run of
/// characters, `?` any one character.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            backtrack = Some((pi, ni));
            pi += 1;
        } else if let Some((bp, bn)) = backtrack {
            pi = bp + 1;
            ni = bn + 1;
            backtrack = Some((bp, bn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATTERN: &str = "/data/{staff,visitors,proprietary}/{biomax,micromax}/{group:*-proposal}/{date}/raw/{acronym}/";

    fn cfg(pattern: &str) -> DataBrowserConfig {
        BrowserConfig { pattern: pattern.into(), ..Default::default() }.to_data_browser_config()
    }

    #[test]
    fn parses_the_example_pattern() {
        let c = cfg(PATTERN);
        assert_eq!(c.error, None);
        let roots: Vec<_> = c.proposal_source.roots.iter().map(|(l, p)| (l.as_str(), p.to_str().unwrap())).collect();
        assert_eq!(roots, vec![
            ("biomax", "/data/staff/biomax"),
            ("micromax", "/data/staff/micromax"),
            ("biomax", "/data/visitors/biomax"),
            ("micromax", "/data/visitors/micromax"),
            ("biomax", "/data/proprietary/biomax"),
            ("micromax", "/data/proprietary/micromax"),
        ]);
        let src = &c.proposal_source;
        assert_eq!(src.proposal_from_group("20240001-proposal").as_deref(), Some("20240001"));
        assert_eq!(src.proposal_from_group("20240001-group"), None);
        assert_eq!(src.proposal_from_group("-proposal"), None);

        assert_eq!(c.levels.len(), 2);
        let (date, acronym) = (&c.levels[0], &c.levels[1]);
        assert_eq!((date.label.as_str(), date.subdir.as_str(), date.date_only, date.sort_desc), ("dates", "", true, true));
        assert_eq!((acronym.label.as_str(), acronym.subdir.as_str(), acronym.date_only), ("acronyms", "raw", false));
        assert_eq!(c.datasets.subdir, "");
        assert_eq!(c.datasets.globs(), vec!["*_master.h5", "*.cbf"]);
    }

    #[test]
    fn depth_is_an_alias_of_search_depth() {
        let b: BrowserConfig = toml::from_str("pattern = \"/x/{group:*-p}\"\ndepth = 5").unwrap();
        assert_eq!(b.search_depth, 5);
        assert_eq!(b.to_data_browser_config().datasets.search_depth, 5);
    }

    #[test]
    fn single_root_trailing_folders_and_level_globs() {
        let c = cfg("/beamline/{group:p*}/{sample:lyso*}/processed");
        assert_eq!(c.error, None);
        assert_eq!(c.proposal_source.roots, vec![(String::new(), PathBuf::from("/beamline"))]);
        assert_eq!(c.proposal_source.proposal_from_group("p123").as_deref(), Some("123"));
        assert_eq!(c.levels[0].name_glob.as_deref(), Some("lyso*"));
        assert_eq!(c.datasets.subdir, "processed");
    }

    #[test]
    fn patterns_without_a_group_browse_folders() {
        let c = cfg("/home/raw/");
        assert_eq!(c.error, None);
        assert!(c.folders_only);
        assert_eq!(c.proposal_source.group_glob, None);
        assert_eq!(c.proposal_source.roots, vec![(String::new(), PathBuf::from("/home/raw"))]);
        assert!(c.levels.is_empty());

        let c = cfg("/data/{biomax,micromax}/{date}/raw/{acronym}");
        assert_eq!(c.error, None);
        assert!(c.folders_only);
        assert_eq!(c.proposal_source.roots.len(), 2);
        assert_eq!(c.levels.len(), 2);
        assert_eq!(c.levels[1].subdir, "raw");
        assert!(!cfg(PATTERN).folders_only);
    }

    #[test]
    fn reports_bad_patterns() {
        for (pattern, needle) in [
            ("", "missing"),
            ("data/{group:*-p}", "absolute"),
            ("/data/{group:*}/{group:*}", "more than one"),
            ("/data/{date}/{group:*-p}", "must come before"),
            ("/data/{group}", "needs a pattern"),
            ("/data/{group:*-*}", "exactly one *"),
            ("/data/{group:*-p}/{a,b}", "must come before any"),
            ("/data/{date}/{a,b}", "must come before any"),
            ("/data/x{y}/{group:*}", "whole folder name"),
            ("/data/*/{group:*}", "wildcards"),
            ("/data/{a,}/{group:*}", "folder names"),
        ] {
            let e = cfg(pattern).error.unwrap_or_else(|| panic!("{pattern:?} was accepted"));
            assert!(e.contains(needle), "{pattern:?}: {e}");
        }
    }

    #[test]
    fn globs() {
        assert!(glob_match("*_master.h5", "lyso_1_master.h5"));
        assert!(!glob_match("*_master.h5", "lyso_1_data_000001.h5"));
        assert!(glob_match("*.cbf", "a.cbf"));
        assert!(glob_match("a?c*", "abcdef"));
        assert!(!glob_match("a?c", "ac"));
        assert!(glob_match("*a*b", "xxaxxab"));
        assert!(glob_match("*", ""));
    }
}
