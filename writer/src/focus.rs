//! Breaking news follows the repo the user works in now: the FOCUS.
//!
//! - Regular news comes from every `[[writer.repos]]` entry (the program clock's news slots).
//! - Breaking news (kind `breaking`, `air_asap`: it breaks in at once) comes only from the focus
//!   repo. An event of any other repo that would be breaking (a fresh merge or tag, a "breaking"
//!   hint of an inbox item, a model's word) is downgraded to regular news, with the reason in the
//!   script's `sources`.
//!
//! The focus, `[writer.breaking] mode` in config.toml:
//! - `focus` (default): a pin (`radio-writer focus <path>`, `$RADIO_HOME/state/focus.json`,
//!   contracts/focus.v1) wins; else AUTO: among the local clones of `[[writer.repos]]` (globs
//!   expanded, linked worktrees grouped under their repo entry), the one with the newest local git
//!   activity (mtime of its git dir's `HEAD`, `index`, `logs/HEAD`, and for a main checkout
//!   `refs/heads` + `refs/tags`; a worktree counts by its own git dir) within
//!   `focus_window_minutes` (default 30). None active in the window: no focus, nothing breaks in.
//! - `station_root`: the station's own repo (the old behaviour): `$STATION_ROOT`, else the
//!   checkout the running binary was built in.
//! - `off`: nothing breaks in.
//!
//! Background fetches do not count as activity (`refs/remotes`, `FETCH_HEAD` are left out).

use crate::cfgfile::{RepoEntry, WriterConfig};
use crate::util::write_atomic;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local, SecondsFormat, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const DEFAULT_WINDOW_MINUTES: u32 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Focus,
    StationRoot,
    Off,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Focus => "focus",
            Mode::StationRoot => "station_root",
            Mode::Off => "off",
        }
    }
}

/// `[writer.breaking]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BreakingCfg {
    pub mode: Mode,
    /// Auto focus: a clone counts as "worked in now" this many minutes after its last activity.
    pub focus_window_minutes: u32,
    /// A pin made without `--for` expires after this many hours (0 = never).
    pub pin_hours: u32,
}

impl Default for BreakingCfg {
    fn default() -> Self {
        BreakingCfg {
            mode: Mode::Focus,
            focus_window_minutes: DEFAULT_WINDOW_MINUTES,
            pin_hours: 0,
        }
    }
}

/// `[writer.breaking]` from config.toml: absent keys = defaults, unknown keys = warnings, a
/// wrong value = an error (the last good settings stay).
pub fn from_value(v: &toml::Value, warnings: &mut Vec<String>) -> Result<BreakingCfg, String> {
    let t = v
        .as_table()
        .ok_or_else(|| "writer.breaking: want a table".to_string())?;
    let mut c = BreakingCfg::default();
    for (k, v) in t {
        match k.as_str() {
            "mode" => {
                c.mode = match v.as_str() {
                    Some("focus") => Mode::Focus,
                    Some("station_root") => Mode::StationRoot,
                    Some("off") => Mode::Off,
                    _ => {
                        return Err(format!(
                            "writer.breaking.mode = {v}: want \"focus\", \"station_root\" or \"off\""
                        ));
                    }
                }
            }
            "focus_window_minutes" => {
                c.focus_window_minutes = match v.as_integer() {
                    Some(n) if (1..=1440).contains(&n) => n as u32,
                    _ => {
                        return Err(format!(
                            "writer.breaking.focus_window_minutes = {v}: want 1..1440"
                        ));
                    }
                }
            }
            "pin_hours" => {
                c.pin_hours = match v.as_integer() {
                    Some(n) if (0..=720).contains(&n) => n as u32,
                    _ => return Err(format!("writer.breaking.pin_hours = {v}: want 0..720")),
                }
            }
            other => warnings.push(format!("writer.breaking.{other}: unknown key, ignored")),
        }
    }
    Ok(c)
}

/// The commented `[writer.breaking]` table for a new config.toml.
pub fn section_text() -> String {
    "# Breaking news (kind breaking, breaks in at once) comes only from the repo you work in now;\n\
     # every repo gives regular news (the news slots). mode: \"focus\" (the pinned repo, see\n\
     # `radio-writer focus`, else the clone with the newest local git activity within\n\
     # focus_window_minutes), \"station_root\" (the station's own repo) or \"off\" (nothing breaks in).\n\
     # pin_hours: a pin without --for expires after this many hours (0 = never).\n\
     # [writer.breaking]\n\
     # mode = \"focus\"\n\
     # focus_window_minutes = 30\n\
     # pin_hours = 0\n"
        .to_string()
}

// ---------------------------------------------------------------- git dirs, without git

/// (git dir, common git dir) of the checkout containing `dir`, both canonical. A linked
/// worktree has its own git dir (`<common>/worktrees/<name>`) and shares the common one.
pub fn git_dirs(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let start = std::fs::canonicalize(dir).ok()?;
    for a in start.ancestors() {
        let dotgit = a.join(".git");
        if dotgit.is_dir() {
            let g = std::fs::canonicalize(&dotgit).ok()?;
            return Some((g.clone(), g));
        }
        if dotgit.is_file() {
            let text = std::fs::read_to_string(&dotgit).ok()?;
            let rel = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
            let gd = std::fs::canonicalize(a.join(rel)).ok()?;
            let common = match std::fs::read_to_string(gd.join("commondir")) {
                Ok(c) => std::fs::canonicalize(gd.join(c.trim())).ok()?,
                Err(_) => gd.clone(),
            };
            return Some((gd, common));
        }
    }
    None
}

/// The common git dir of `dir`'s checkout.
pub fn common_dir(dir: &Path) -> Option<PathBuf> {
    git_dirs(dir).map(|(_, c)| c)
}

/// One checkout of a repo: the main one or a linked worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The working tree.
    pub path: PathBuf,
    /// Its own git dir.
    pub gitdir: PathBuf,
    pub main: bool,
}

/// Every checkout sharing `common`: the main one, then the linked worktrees (sorted).
pub fn checkouts(common: &Path) -> Vec<Checkout> {
    let mut v = vec![Checkout {
        path: if common.file_name().is_some_and(|n| n == ".git") {
            common.parent().unwrap_or(common).to_path_buf()
        } else {
            common.to_path_buf()
        },
        gitdir: common.to_path_buf(),
        main: true,
    }];
    let mut wts: Vec<Checkout> = std::fs::read_dir(common.join("worktrees"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.path().is_dir())
        .map(|d| {
            let gd = d.path();
            // `gitdir` holds the worktree's `.git` file path.
            let path = std::fs::read_to_string(gd.join("gitdir"))
                .ok()
                .map(|t| PathBuf::from(t.trim()))
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| gd.clone());
            Checkout {
                path,
                gitdir: gd,
                main: false,
            }
        })
        .collect();
    wts.sort_by(|a, b| a.path.cmp(&b.path));
    v.extend(wts);
    v
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Newest mtime of the files under `dir` (at most `budget` entries looked at).
fn newest_under(dir: &Path, budget: &mut usize) -> Option<SystemTime> {
    let mut best = mtime(dir);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let p = e.path();
        let t = if p.is_dir() {
            newest_under(&p, budget)
        } else {
            mtime(&p)
        };
        best = best.max(t);
    }
    best
}

/// The last local git activity of one checkout: its git dir's `HEAD`, `index`, `logs/HEAD`
/// (+ `refs/heads`, `refs/tags` for the main checkout, whose refs all worktrees share).
pub fn activity(c: &Checkout) -> Option<SystemTime> {
    let mut best = ["HEAD", "index", "logs/HEAD"]
        .iter()
        .filter_map(|f| mtime(&c.gitdir.join(f)))
        .max();
    if c.main {
        let mut budget = 2000;
        for r in ["refs/heads", "refs/tags"] {
            best = best.max(newest_under(&c.gitdir.join(r), &mut budget));
        }
    }
    best
}

// ---------------------------------------------------------------- the repos

/// One repo the news comes from, with the common git dirs of its local clones.
#[derive(Debug, Clone)]
pub struct RepoInfo {
    pub entry: RepoEntry,
    /// The `<repo>` of inbox item ids (`OWNER/NAME`, or the first path as written).
    pub label: String,
    /// What the announcer and the status say: `samurai-radio`.
    pub name: String,
    pub commons: BTreeSet<PathBuf>,
}

/// The repos of config.toml (plus the old `[writer] repos` paths); none = the git repo of
/// `cwd`, if any. Same list and labels as the inbox ([`crate::sources::targets`]).
pub fn repos(cfg: &WriterConfig, cwd: Option<&Path>) -> Vec<RepoInfo> {
    crate::sources::targets(cfg, cwd)
        .into_iter()
        .map(|t| RepoInfo {
            commons: t
                .entry
                .local_paths()
                .iter()
                .filter_map(|p| common_dir(p))
                .collect(),
            name: t.entry.name(),
            label: t.label,
            entry: t.entry,
        })
        .collect()
}

// ---------------------------------------------------------------- the pin

/// `$RADIO_HOME/state/focus.json` (contracts/focus.v1): the pinned breaking-news repo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pin {
    pub v: u32,
    /// The repo entry's label (`OWNER/NAME` or its first path as written).
    pub repo: String,
    /// The path given to `radio-writer focus <path>` (absolute).
    pub path: String,
    pub pinned_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl Pin {
    fn expiry(&self) -> Option<DateTime<Utc>> {
        self.expires_at
            .as_deref()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
    }
}

pub fn pin_path(home: &Path) -> PathBuf {
    home.join("state").join("focus.json")
}

pub fn load_pin(home: &Path) -> Option<Pin> {
    let t = std::fs::read_to_string(pin_path(home)).ok()?;
    serde_json::from_str(&t).ok()
}

pub fn ts(t: DateTime<Utc>) -> String {
    t.trunc_subsecs(0)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// No repo entry has the path given to `radio-writer focus`.
#[derive(Debug)]
pub struct NotARepo(pub String);

impl std::fmt::Display for NotARepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotARepo {}

/// The repo entry holding `path`: same common git dir as one of its clones, or inside one of
/// its clone folders.
pub fn entry_of<'a>(repos: &'a [RepoInfo], path: &Path) -> Option<&'a RepoInfo> {
    let common = common_dir(path);
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    repos.iter().find(|r| {
        common.as_ref().is_some_and(|c| r.commons.contains(c))
            || r.entry.local_paths().iter().any(|p| {
                let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
                real.starts_with(&p)
            })
    })
}

/// Pin the repo entry holding `path` (`expires` = when the pin ends, `None` = never).
pub fn pin(
    home: &Path,
    repos: &[RepoInfo],
    path: &Path,
    expires: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Result<Pin> {
    let abs = std::fs::canonicalize(path)
        .with_context(|| format!("{}: no such folder", path.display()))?;
    let Some(r) = entry_of(repos, &abs) else {
        let list: Vec<String> = repos
            .iter()
            .map(|r| {
                let clones: Vec<String> = r
                    .entry
                    .local_paths()
                    .iter()
                    .map(|p| crate::cfgfile::tilde(p))
                    .collect();
                format!(
                    "  {} ({})",
                    r.label,
                    if clones.is_empty() {
                        "no local clone".into()
                    } else {
                        clones.join(", ")
                    }
                )
            })
            .collect();
        return Err(NotARepo(format!(
            "no [[writer.repos]] entry has {}: add it to config.toml first. The repos:\n{}",
            abs.display(),
            if list.is_empty() {
                "  (none)".into()
            } else {
                list.join("\n")
            }
        ))
        .into());
    };
    let p = Pin {
        v: 1,
        repo: r.label.clone(),
        path: abs.display().to_string(),
        pinned_at: ts(now),
        expires_at: expires.map(ts),
    };
    let mut j = serde_json::to_string_pretty(&p)?;
    j.push('\n');
    write_atomic(&pin_path(home), j.as_bytes())?;
    Ok(p)
}

/// Back to auto: the pin file goes. True when there was one.
pub fn clear(home: &Path) -> Result<bool> {
    match std::fs::remove_file(pin_path(home)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("remove {}", pin_path(home).display())),
    }
}

// ---------------------------------------------------------------- the focus

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Auto,
    Pinned,
    StationRoot,
    /// Mode focus, no pin, no clone active in the window.
    None,
    Off,
}

impl How {
    pub fn as_str(self) -> &'static str {
        match self {
            How::Auto => "auto",
            How::Pinned => "pinned",
            How::StationRoot => "station_root",
            How::None => "none",
            How::Off => "off",
        }
    }
}

/// Who may break in now.
#[derive(Debug, Clone)]
pub struct Focus {
    pub mode: Mode,
    pub how: How,
    /// The focus repo's name, label and common git dirs (empty: no focus).
    pub name: Option<String>,
    pub label: Option<String>,
    pub commons: BTreeSet<PathBuf>,
    /// Auto: the clone (or worktree) with the newest activity, and when.
    pub clone: Option<PathBuf>,
    pub last_activity: Option<DateTime<Utc>>,
    pub pin: Option<Pin>,
    pub window_minutes: u32,
    /// Why a pin was not used (expired, its repo left config.toml), if so.
    pub note: Option<String>,
    /// Every repo (to name the repo of an event or item that is not the focus).
    pub repos: Vec<RepoInfo>,
}

impl Focus {
    /// Nothing breaks in (`off`, or no focus).
    pub fn none(mode: Mode, how: How, repos: Vec<RepoInfo>) -> Focus {
        Focus {
            mode,
            how,
            name: None,
            label: None,
            commons: BTreeSet::new(),
            clone: None,
            last_activity: None,
            pin: None,
            window_minutes: DEFAULT_WINDOW_MINUTES,
            note: None,
            repos,
        }
    }

    pub fn is_some(&self) -> bool {
        self.name.is_some()
    }

    /// "breaking news: samurai-radio (auto)", "breaking news: none", "breaking news: off".
    pub fn line(&self) -> String {
        match (&self.name, self.how) {
            (_, How::Off) => "breaking news: off".into(),
            (Some(n), How::StationRoot) => format!("breaking news: {n} (station root)"),
            (Some(n), h) => format!("breaking news: {n} ({})", h.as_str()),
            (None, _) => "breaking news: none".into(),
        }
    }

    /// Why: "pinned since 14:05 (until 16:05)", "auto: last activity 14:05 in ~/src/x".
    pub fn why(&self) -> String {
        let hm = |t: DateTime<Utc>| t.with_timezone(&Local).format("%H:%M").to_string();
        let mut s = match self.how {
            How::Off => "[writer.breaking] mode = \"off\": nothing breaks in".into(),
            How::StationRoot => format!(
                "[writer.breaking] mode = \"station_root\": the station's own repo{}",
                self.clone
                    .as_ref()
                    .map(|c| format!(" ({})", crate::cfgfile::tilde(c)))
                    .unwrap_or_default()
            ),
            How::Pinned => {
                let p = self.pin.as_ref();
                let at = p
                    .and_then(|p| DateTime::parse_from_rfc3339(&p.pinned_at).ok())
                    .map(|t| hm(t.with_timezone(&Utc)))
                    .unwrap_or_default();
                let until = p
                    .and_then(Pin::expiry)
                    .map(|t| format!(" until {}", hm(t)))
                    .unwrap_or_else(|| " (no expiry)".into());
                format!("pinned at {at}{until} (radio-writer focus --clear: back to auto)")
            }
            How::Auto => format!(
                "auto: last activity {} in {}",
                self.last_activity.map(hm).unwrap_or_default(),
                self.clone
                    .as_ref()
                    .map(|c| crate::cfgfile::tilde(c))
                    .unwrap_or_default()
            ),
            How::None if self.mode == Mode::StationRoot => {
                "[writer.breaking] mode = \"station_root\": the station's repo is not known \
                 (set STATION_ROOT): nothing breaks in"
                    .into()
            }
            How::None => format!(
                "auto: no repo of [[writer.repos]] had local git activity in the last {} min: \
                 nothing breaks in, all news is regular",
                self.window_minutes
            ),
        };
        if let Some(n) = &self.note {
            s.push_str(&format!("; {n}"));
        }
        s
    }

    /// Whether events of the repo with this common git dir may break in.
    pub fn allows_common(&self, common: &Path) -> bool {
        let c = std::fs::canonicalize(common).unwrap_or_else(|_| common.to_path_buf());
        self.commons.contains(&c)
    }

    /// Whether an inbox item of the repo with this label (`OWNER/NAME` or a path) may break in.
    pub fn allows_label(&self, label: &str) -> bool {
        let Some(l) = &self.label else { return false };
        if l.eq_ignore_ascii_case(label) {
            return true;
        }
        // The same repo under its other name (a GitHub entry with paths, an item labelled by
        // either).
        self.repos.iter().any(|r| {
            (r.label.eq_ignore_ascii_case(label)
                || r.entry
                    .github
                    .as_deref()
                    .is_some_and(|g| g.eq_ignore_ascii_case(label)))
                && (r.label.eq_ignore_ascii_case(l)
                    || r.commons.iter().any(|c| self.commons.contains(c)))
        })
    }

    /// The repo (label, name) of a common git dir.
    pub fn repo_of_common(&self, common: &Path) -> Option<&RepoInfo> {
        let c = std::fs::canonicalize(common).unwrap_or_else(|_| common.to_path_buf());
        self.repos.iter().find(|r| r.commons.contains(&c))
    }

    /// The `sources[]` note of a downgraded story.
    pub fn downgrade_note(&self, what: &str) -> String {
        let why = match (&self.name, self.how) {
            (_, How::Off) => "breaking news is off".to_string(),
            (Some(n), h) => format!(
                "breaking news comes only from {n} ({}) now",
                if h == How::StationRoot {
                    "station root"
                } else {
                    h.as_str()
                }
            ),
            (None, _) => "no repo is the breaking-news repo now".to_string(),
        };
        crate::util::truncate(
            &format!("regular news, not breaking: {what} is not the breaking-news repo; {why}"),
            300,
        )
    }

    /// The status file's optional `breaking_focus` (contracts/status.v1).
    pub fn status_json(&self) -> Value {
        let mut v = json!({
            "line": self.line(),
            "how": self.how.as_str(),
            "mode": self.mode.as_str(),
        });
        if let Some(n) = &self.name {
            v["repo"] = json!(n);
        }
        if let Some(c) = &self.clone {
            v["clone"] = json!(crate::cfgfile::tilde(c));
        }
        if let Some(t) = self.last_activity {
            v["last_activity"] = json!(ts(t));
        }
        if let Some(e) = self.pin.as_ref().and_then(|p| p.expires_at.clone())
            && self.how == How::Pinned
        {
            v["expires_at"] = json!(e);
        }
        v
    }

    /// `radio-writer focus --json`.
    pub fn json(&self) -> Value {
        let mut v = self.status_json();
        v["why"] = json!(self.why());
        v["window_minutes"] = json!(self.window_minutes);
        v["label"] = json!(self.label);
        v["pin"] = serde_json::to_value(&self.pin).unwrap_or(Value::Null);
        if let Some(n) = &self.note {
            v["note"] = json!(n);
        }
        v
    }
}

/// The station's own checkout: `$STATION_ROOT`, else the checkout the running binary sits in
/// (`<root>/writer/target/release/radio-writer`).
pub fn station_root() -> Option<PathBuf> {
    if let Some(r) = std::env::var_os("STATION_ROOT").filter(|r| !r.is_empty()) {
        return Some(PathBuf::from(r));
    }
    let exe = std::env::current_exe().ok()?;
    let (_, common) = git_dirs(exe.parent()?)?;
    checkouts(&common).into_iter().next().map(|c| c.path)
}

/// The newest activity among `repos`' checkouts: (repo index, checkout path, when).
pub fn newest(repos: &[RepoInfo]) -> Option<(usize, PathBuf, SystemTime)> {
    let mut best: Option<(usize, PathBuf, SystemTime)> = None;
    for (i, r) in repos.iter().enumerate() {
        for c in r.commons.iter().flat_map(|c| checkouts(c)) {
            if let Some(t) = activity(&c)
                && best.as_ref().is_none_or(|b| t > b.2)
            {
                best = Some((i, c.path, t));
            }
        }
    }
    best
}

/// The focus now: see the module doc.
pub fn resolve(
    home: &Path,
    repos: Vec<RepoInfo>,
    cfg: &BreakingCfg,
    station_root: Option<&Path>,
    now: DateTime<Utc>,
) -> Focus {
    let mut f = Focus::none(cfg.mode, How::None, repos);
    f.window_minutes = cfg.focus_window_minutes;
    match cfg.mode {
        Mode::Off => {
            f.how = How::Off;
            return f;
        }
        Mode::StationRoot => {
            let Some(root) = station_root else { return f };
            let Some(common) = common_dir(root) else {
                return f;
            };
            f.how = How::StationRoot;
            f.clone = Some(root.to_path_buf());
            match f.repos.iter().find(|r| r.commons.contains(&common)) {
                Some(r) => {
                    f.name = Some(r.name.clone());
                    f.label = Some(r.label.clone());
                    f.commons = r.commons.clone();
                }
                None => {
                    let name = checkouts(&common)
                        .first()
                        .and_then(|c| c.path.file_name().map(|n| n.to_string_lossy().to_string()))
                        .unwrap_or_else(|| "the station".into());
                    f.name = Some(name);
                    f.label = Some(root.display().to_string());
                    f.commons = [common].into();
                }
            }
            return f;
        }
        Mode::Focus => {}
    }
    if let Some(p) = load_pin(home) {
        match p.expiry() {
            Some(e) if e <= now => f.note = Some(format!("the pin on {} expired", p.repo)),
            _ => match f
                .repos
                .iter()
                .find(|r| r.label == p.repo)
                .cloned()
                .or_else(|| entry_of(&f.repos, Path::new(&p.path)).cloned())
            {
                Some(r) => {
                    f.how = How::Pinned;
                    f.name = Some(r.name.clone());
                    f.label = Some(r.label.clone());
                    f.commons = r.commons.clone();
                    f.clone = Some(PathBuf::from(&p.path));
                    f.pin = Some(p);
                    return f;
                }
                None => {
                    f.note = Some(format!(
                        "the pinned repo {} is no longer in [[writer.repos]]",
                        p.repo
                    ))
                }
            },
        }
    }
    if let Some((i, path, t)) = newest(&f.repos) {
        let at: DateTime<Utc> = t.into();
        let at = at.min(now);
        if now - at <= Duration::minutes(cfg.focus_window_minutes as i64) {
            let r = f.repos[i].clone();
            f.how = How::Auto;
            f.name = Some(r.name);
            f.label = Some(r.label);
            f.commons = r.commons;
            f.clone = Some(path);
            f.last_activity = Some(at);
        }
    }
    f
}

/// [`resolve`] with config.toml's repos and `[writer.breaking]`, the station root from
/// [`station_root`] (else `fallback_root`), `cwd` standing in for the repos when none are
/// configured.
pub fn resolve_cfg(
    home: &Path,
    cfg: &WriterConfig,
    cwd: Option<&Path>,
    fallback_root: Option<&Path>,
    now: DateTime<Utc>,
) -> Focus {
    let root = station_root().or_else(|| fallback_root.map(Path::to_path_buf));
    resolve(home, repos(cfg, cwd), &cfg.breaking, root.as_deref(), now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(t: &str) -> Result<(BreakingCfg, Vec<String>), String> {
        let v: toml::Value = toml::from_str::<toml::Table>(t).unwrap()["breaking"].clone();
        let mut w = vec![];
        from_value(&v, &mut w).map(|c| (c, w))
    }

    #[test]
    fn breaking_table_parses_with_defaults_warnings_and_errors() {
        let (c, w) = parse("[breaking]\n").unwrap();
        assert_eq!(c, BreakingCfg::default());
        assert!(w.is_empty());
        let (c, w) =
            parse("[breaking]\nmode = \"station_root\"\nfocus_window_minutes = 45\npin_hours = 4\ncolour = 1\n")
                .unwrap();
        assert_eq!(c.mode, Mode::StationRoot);
        assert_eq!((c.focus_window_minutes, c.pin_hours), (45, 4));
        assert_eq!(w, ["writer.breaking.colour: unknown key, ignored"]);
        assert!(parse("[breaking]\nmode = \"loud\"\n").is_err());
        assert!(parse("[breaking]\nfocus_window_minutes = 0\n").is_err());
    }

    #[test]
    fn config_toml_reads_writer_breaking() {
        let base = crate::settings::WatchSettings::default();
        let (c, w) =
            crate::cfgfile::parse("[writer]\n[writer.breaking]\nmode = \"off\"\n", &base).unwrap();
        assert_eq!(c.breaking.mode, Mode::Off);
        assert!(w.is_empty(), "{w:?}");
    }
}
