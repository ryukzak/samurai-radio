//! T3b: `$RADIO_HOME/config.toml`, the one settings file of the station (contracts/README.md
//! "Settings (v1)"). The writer owns `[writer]` (flat settings, see [`crate::settings`]),
//! `[[writer.repos]]` (the repos the news comes from) and `[writer.sources.*]` (the GitHub / blog
//! collectors, formerly the top-level `writer.toml`).
//!
//! - Reading: absent key = default, unknown key = warning, bad file / type / range = an error and
//!   the caller keeps its last good values ([`ConfigWatch`] checks mtime + size once a second).
//! - Migration ([`ensure`]): when config.toml is missing it is created, self-documented, from the
//!   old `config/writer.toml` + `writer.toml` (and the other tracks' `config/<track>.toml` copied
//!   as they are); race-safe (hard link of a finished temp file: the first creator wins).
//! - Writing ([`save_sources`], the setup wizard): format-preserving (toml_edit), only the keys
//!   that changed, comments and the other tables kept, tmp + rename.

use crate::config::Config;
use crate::settings::{self, WatchSettings};
use anyhow::{Context, Result};
use serde_json::Value as Json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

pub const FILE: &str = "config.toml";

pub fn path(home: &Path) -> PathBuf {
    home.join(FILE)
}

pub const HEADER: &str = "# Samurai Radio settings: one table per program. Edit by hand or from the TUI (s).\n\
# Running programs pick up changes within a second. Missing keys use the defaults.\n";

pub const REPOS_COMMENT: &str = "# The repos the news comes from, one entry each.\n\
#   github = GitHub news: merged PRs, releases, first contributions; CI and pull requests for the weather.\n\
#   paths  = local clones (one folder or a list; ~ and * allowed) for local git news: worktrees, branches, commits, merges.\n\
# Either or both; a commit seen in several clones, or a local merge and its GitHub PR, is one story.\n";

// ---------------------------------------------------------------- repos

/// One `[[writer.repos]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoEntry {
    /// `owner/name` on GitHub.
    pub github: Option<String>,
    /// Local clones as written (`~` and globs allowed).
    pub paths: Vec<String>,
}

impl RepoEntry {
    pub fn github(g: &str) -> Self {
        RepoEntry {
            github: Some(g.to_string()),
            paths: vec![],
        }
    }

    /// The short name the announcer says: `sansara` for `HealthSamurai/sansara`, else the last
    /// folder of the first path.
    pub fn name(&self) -> String {
        if let Some(g) = &self.github {
            return g.rsplit('/').next().unwrap_or(g).to_string();
        }
        self.paths
            .first()
            .map(|p| {
                let p = p.trim_end_matches(['/', '*', '-']);
                p.rsplit('/').next().unwrap_or(p).to_string()
            })
            .unwrap_or_else(|| "the workshop".into())
    }

    /// The local folders: `~` expanded, globs matched (only git checkouts count for a glob),
    /// de-duplicated by real path.
    pub fn local_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for raw in &self.paths {
            let full = settings::expand_home(raw.trim());
            let s = full.to_string_lossy().to_string();
            let found: Vec<PathBuf> = if s.contains(['*', '?', '[']) {
                match glob::glob(&s) {
                    Ok(it) => it
                        .flatten()
                        .filter(|p| p.is_dir() && p.join(".git").exists())
                        .collect(),
                    Err(_) => vec![],
                }
            } else {
                vec![full]
            };
            for p in found {
                let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                if seen.insert(key) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// What news this entry gives, for listings: "GitHub news + local git news (3 clones)".
    pub fn gives(&self) -> String {
        let mut parts = vec![];
        if self.github.is_some() {
            parts.push("GitHub news, CI weather".to_string());
        }
        if !self.paths.is_empty() {
            let n = self.local_paths().len();
            parts.push(format!(
                "local git news ({n} clone{})",
                if n == 1 { "" } else { "s" }
            ));
        }
        parts.join(" + ")
    }
}

/// `owner/name` from a GitHub remote URL (https, ssh or scp form).
pub fn github_of_url(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = [
        "https://github.com/",
        "http://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
        "git://github.com/",
    ]
    .iter()
    .find_map(|p| u.strip_prefix(p))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut it = rest.split('/');
    let (o, n) = (it.next()?, it.next()?);
    (!o.is_empty() && !n.is_empty() && it.next().is_none()).then(|| format!("{o}/{n}"))
}

/// The GitHub repo the folder's `origin` remote points at.
pub fn origin_of(dir: &Path) -> Option<String> {
    let out = crate::subproc::output(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["config", "--get", "remote.origin.url"]),
        crate::subproc::GIT,
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    github_of_url(&String::from_utf8_lossy(&out.stdout))
}

/// Git checkouts under `root` (depth 1 and 2: `~/src/x` and `~/src/org/x`, worktree folders
/// too) whose origin is on GitHub, with that repo. At most 3000 folders are looked at.
pub fn scan_clones(root: &Path) -> Vec<(PathBuf, String)> {
    let mut out = vec![];
    let mut budget = 3000usize;
    let dirs = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_dir()
                            && !p
                                .file_name()
                                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    })
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    };
    for a in dirs(root) {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if a.join(".git").exists() {
            if let Some(g) = origin_of(&a) {
                out.push((a, g));
            }
            continue;
        }
        for b in dirs(&a) {
            if budget == 0 {
                break;
            }
            budget -= 1;
            if b.join(".git").exists()
                && let Some(g) = origin_of(&b)
            {
                out.push((b, g));
            }
        }
    }
    out
}

/// `/Users/x/src/sansara` -> `~/src/sansara` (shorter in the file, same meaning).
pub fn tilde(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&format!("{h}/")) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

// ---------------------------------------------------------------- the writer's part of the file

/// Everything the writer reads from config.toml.
#[derive(Debug, Clone, PartialEq)]
pub struct WriterConfig {
    pub settings: WatchSettings,
    pub repos: Vec<RepoEntry>,
    /// `[writer.sources]` as the old writer.toml struct (its `github.repos` stays as written:
    /// use [`WriterConfig::collectors`] for the collectors).
    pub sources: Config,
    /// CAL: `[writer.calendar]`.
    pub calendar: crate::calendar::CalendarCfg,
    /// `[writer.breaking]`: where breaking news may come from ([`crate::focus`]).
    pub breaking: crate::focus::BreakingCfg,
}

impl WriterConfig {
    pub fn defaults(base: &WatchSettings) -> Self {
        WriterConfig {
            settings: base.clone(),
            repos: vec![],
            sources: Config::default(),
            calendar: Default::default(),
            breaking: Default::default(),
        }
    }

    /// `owner/name` of every entry with `github` (plus any left in `[writer.sources.github] repos`).
    pub fn github_repos(&self) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for g in self
            .repos
            .iter()
            .filter_map(|r| r.github.clone())
            .chain(self.sources.github.repos.iter().cloned())
        {
            if !v.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
                v.push(g);
            }
        }
        v
    }

    /// The collectors' config: `[writer.sources]` with the repos list filled from `[[writer.repos]]`.
    pub fn collectors(&self) -> Config {
        let mut c = self.sources.clone();
        c.github.repos = self.github_repos();
        c
    }

    /// Every local clone to read git news from (entries' paths, then the old `[writer] repos`),
    /// de-duplicated by real path.
    pub fn local_paths(&self) -> Vec<PathBuf> {
        let mut seen = BTreeSet::new();
        self.repos
            .iter()
            .flat_map(|r| r.local_paths())
            .chain(self.settings.repos.iter().cloned())
            .filter(|p| seen.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())))
            .collect()
    }
}

fn repo_entries(v: &toml::Value, warnings: &mut Vec<String>) -> Result<Vec<RepoEntry>, String> {
    let Some(a) = v.as_array() else {
        return Err("writer.repos: want [[writer.repos]] entries".into());
    };
    let mut out = vec![];
    for (i, t) in a.iter().enumerate() {
        let n = i + 1;
        let Some(t) = t.as_table() else {
            return Err(format!("writer.repos #{n}: want a table"));
        };
        let mut e = RepoEntry::default();
        for (k, v) in t {
            match k.as_str() {
                "github" => {
                    let Some(g) = v.as_str().map(str::trim) else {
                        return Err(format!("writer.repos #{n}: github wants \"owner/name\""));
                    };
                    let g = github_of_url(g).unwrap_or_else(|| g.to_string());
                    let parts: Vec<&str> = g.split('/').collect();
                    if parts.len() != 2 || parts.iter().any(|p| p.is_empty()) {
                        return Err(format!(
                            "writer.repos #{n}: github = {g:?}, want \"owner/name\""
                        ));
                    }
                    e.github = Some(g);
                }
                "paths" | "path" => match v {
                    toml::Value::String(s) => e.paths.push(s.clone()),
                    toml::Value::Array(a) if a.iter().all(toml::Value::is_str) => e
                        .paths
                        .extend(a.iter().filter_map(|x| x.as_str().map(String::from))),
                    _ => {
                        return Err(format!(
                            "writer.repos #{n}: paths wants a folder or a list of folders"
                        ));
                    }
                },
                other => warnings.push(format!("writer.repos #{n}: unknown key {other}, ignored")),
            }
        }
        e.paths.retain(|p| !p.trim().is_empty());
        if e.github.is_none() && e.paths.is_empty() {
            warnings.push(format!(
                "writer.repos #{n}: neither github nor paths, skipped"
            ));
            continue;
        }
        out.push(e);
    }
    Ok(out)
}

/// Keys of `have` not in `known` (two levels deep), as warnings.
fn unknown_keys(prefix: &str, have: &toml::Table, known: &toml::Table, warnings: &mut Vec<String>) {
    for (k, v) in have {
        match known.get(k) {
            None => warnings.push(format!("{prefix}.{k}: unknown key, ignored")),
            Some(toml::Value::Table(kt)) => {
                if let Some(ht) = v.as_table() {
                    unknown_keys(&format!("{prefix}.{k}"), ht, kt, warnings);
                }
            }
            _ => {}
        }
    }
}

fn sources_of(v: &toml::Value, warnings: &mut Vec<String>) -> Result<Config, String> {
    let Some(t) = v.as_table() else {
        return Err("writer.sources: want a table".into());
    };
    let known = toml::Value::try_from(Config::default())
        .ok()
        .and_then(|v| v.as_table().cloned())
        .unwrap_or_default();
    unknown_keys("writer.sources", t, &known, warnings);
    let cfg: Config = v
        .clone()
        .try_into()
        .map_err(|e: toml::de::Error| format!("writer.sources: {}", e.message()))?;
    if !cfg.github.repos.is_empty() {
        warnings.push(
            "writer.sources.github.repos is the old form: list them as [[writer.repos]] github entries".into(),
        );
    }
    Ok(cfg)
}

/// The writer's part of a config.toml text. Absent tables and keys keep `base` / defaults.
pub fn parse(text: &str, base: &WatchSettings) -> Result<(WriterConfig, Vec<String>), String> {
    let doc: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("config.toml does not parse: {}", toml_error(&e)))?;
    let mut warnings = vec![];
    let mut cfg = WriterConfig::defaults(base);
    let Some(w) = doc.get("writer") else {
        return Ok((cfg, warnings));
    };
    let Some(w) = w.as_table() else {
        return Err("config.toml: [writer] must be a table".into());
    };
    let (s, mut ws) = settings::from_table(w, base)?;
    warnings.append(&mut ws);
    cfg.settings = s;
    if let Some(r) = w.get("repos").filter(|v| {
        !v.is_str()
            && !v
                .as_array()
                .is_some_and(|a| a.iter().all(toml::Value::is_str))
    }) {
        cfg.repos = repo_entries(r, &mut warnings)?;
    }
    if let Some(src) = w.get("sources") {
        cfg.sources = sources_of(src, &mut warnings)?;
    }
    if let Some(c) = w.get("calendar") {
        cfg.calendar = crate::calendar::config::from_value(c, &mut warnings)?;
    }
    if let Some(b) = w.get("breaking") {
        cfg.breaking = crate::focus::from_value(b, &mut warnings)?;
    }
    Ok((cfg, warnings))
}

/// "line 12, column 5: expected `.`, `=`" from a toml error.
fn toml_error(e: &toml::de::Error) -> String {
    let full = e.to_string();
    let at = full
        .lines()
        .next()
        .and_then(|l| l.split(" at ").nth(1))
        .map(|x| format!("{x}: "))
        .unwrap_or_default();
    format!("{at}{}", one_line(e.message()))
}

fn one_line(s: &str) -> String {
    crate::util::one_line(s)
}

/// One read of config.toml for the one-shot commands.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub cfg: WriterConfig,
    pub warnings: Vec<String>,
    /// Set when this call created or completed the file (migration).
    pub migrated: Option<String>,
}

/// Read the writer's settings once (creating config.toml first when it is missing). A missing
/// file (e.g. a read-only home) means defaults; a bad file is an error.
pub fn load(home: &Path) -> Result<Loaded, String> {
    let migrated = match ensure(home) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("config.toml migration failed: {e:#}");
            None
        }
    };
    let base = WatchSettings::default();
    let p = path(home);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Loaded {
                cfg: WriterConfig::defaults(&base),
                warnings: vec![],
                migrated,
            });
        }
        Err(e) => return Err(format!("read {}: {e}", p.display())),
    };
    let (cfg, warnings) = parse(&text, &base).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(Loaded {
        cfg,
        warnings,
        migrated,
    })
}

/// [`load`] for commands that cannot work without a good file: warnings go to stderr.
pub fn load_or_exit(home: &Path) -> Result<WriterConfig> {
    let l = load(home).map_err(anyhow::Error::msg)?;
    if let Some(m) = &l.migrated {
        eprintln!("{m}");
    }
    for w in &l.warnings {
        eprintln!("config.toml: {w}");
    }
    Ok(l.cfg)
}

// ---------------------------------------------------------------- live reload

/// Re-reads config.toml when its mtime or size changes, at most once a second.
pub struct ConfigWatch {
    path: PathBuf,
    base: WatchSettings,
    sig: Option<(SystemTime, u64)>,
    last_check: Option<Instant>,
    first: bool,
    good: Option<WriterConfig>,
    /// The current problem with the file (bad TOML, type, range), if any.
    pub error: Option<String>,
    /// Warnings of the last good read.
    pub warnings: Vec<String>,
    pub every: Duration,
}

impl ConfigWatch {
    /// `base` holds the defaults with any CLI flags applied; the file overrides them.
    pub fn new(home: &Path, base: WatchSettings) -> Self {
        ConfigWatch {
            path: path(home),
            base,
            sig: None,
            last_check: None,
            first: true,
            good: None,
            error: None,
            warnings: vec![],
            every: Duration::from_secs(1),
        }
    }

    fn signature(&self) -> Option<(SystemTime, u64)> {
        let m = std::fs::metadata(&self.path).ok()?;
        Some((m.modified().ok()?, m.len()))
    }

    /// `Some((config in force, note))` on the first call and whenever the file changed. A bad
    /// file yields the last good config (defaults if none) and sets [`ConfigWatch::error`].
    pub fn poll(&mut self) -> Option<(WriterConfig, String)> {
        if let Some(t) = self.last_check
            && t.elapsed() < self.every
        {
            return None;
        }
        self.last_check = Some(Instant::now());
        let sig = self.signature();
        if !self.first && sig == self.sig {
            return None;
        }
        self.first = false;
        self.sig = sig;
        let stamp = chrono::Local::now().format("%H:%M:%S");
        if sig.is_none() {
            self.error = None;
            let c = WriterConfig::defaults(&self.base);
            self.good = Some(c.clone());
            return Some((c, format!("no {}: defaults", self.path.display())));
        }
        let res = std::fs::read_to_string(&self.path)
            .map_err(|e| e.to_string())
            .and_then(|t| parse(&t, &self.base));
        match res {
            Ok((c, w)) => {
                self.error = None;
                self.good = Some(c.clone());
                let mut note = format!("config.toml: reloaded {stamp}");
                for x in &w {
                    note.push_str(&format!("\n  warning: {x}"));
                }
                self.warnings = w;
                Some((c, note))
            }
            Err(e) => {
                let e = one_line(&e);
                self.error = Some(e.clone());
                let c = self
                    .good
                    .clone()
                    .unwrap_or_else(|| WriterConfig::defaults(&self.base));
                Some((
                    c,
                    format!("config.toml: {e} (keeping the last good settings)"),
                ))
            }
        }
    }
}

// ---------------------------------------------------------------- self-documenting text

/// `# <label>: <help> (<range>, default <d>).` for one descriptor entry.
pub fn key_comment(d: &Json) -> String {
    let label = d["label"].as_str().unwrap_or("");
    let help = d["help"]
        .as_str()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.');
    let mut range = String::new();
    if let (Some(lo), Some(hi)) = (d.get("min"), d.get("max")) {
        range = format!("{} to {}", num_str(lo), num_str(hi));
        if let Some(u) = d["unit"].as_str() {
            range.push_str(&format!(" {u}"));
        }
        range.push_str(", ");
    } else if let Some(cs) = d["choices"].as_array() {
        let cs: Vec<&str> = cs.iter().filter_map(|c| c.as_str()).collect();
        range = format!("{}, ", cs.join(", "));
    }
    format!(
        "# {label}: {help} ({range}default {}).",
        toml_of(&d["default"])
    )
}

fn num_str(v: &Json) -> String {
    match v.as_f64() {
        Some(f) if f.fract() == 0.0 => format!("{}", f as i64),
        Some(f) => format!("{f}"),
        None => v.to_string(),
    }
}

/// A descriptor default as TOML text (whole numbers without ".0").
fn toml_of(v: &Json) -> String {
    match v {
        Json::Number(_) => num_str(v),
        Json::String(s) => toml::Value::String(s.clone()).to_string(),
        other => other.to_string(),
    }
}

/// The comment over a kept `use_claude` (L4).
pub const LEGACY_USE_CLAUDE: &str = "# The old words switch: true = the Claude CLI, false = the built-in templates. Absent =\n\
# the local model. [writer.llm] backend (\"Words by\"), when set, wins over it.\n";

/// The `[writer]` table with every setting: `live` values as live lines, the rest as
/// commented-out defaults, each under its comment; then the repos and the sources.
pub fn render_writer(live: &toml::Table, repos: &[RepoEntry], sources: Option<&Config>) -> String {
    let desc = settings::descriptor();
    let mut s = String::from("[writer]\n");
    for d in desc["settings"].as_array().into_iter().flatten() {
        let k = d["key"].as_str().unwrap_or("");
        if k.contains('.') {
            continue; // a sub-table's key (llm.*, calendar.*): rendered with its table below
        }
        s.push_str(&key_comment(d));
        s.push('\n');
        match live.get(k) {
            Some(v) => s.push_str(&format!("{k} = {v}\n")),
            None => s.push_str(&format!("# {k} = {}\n", toml_of(&d["default"]))),
        }
    }
    // L4: the old words switch is no longer a form setting, but a file that has it keeps it.
    if let Some(v) = live.get("use_claude") {
        s.push_str(LEGACY_USE_CLAUDE);
        s.push_str(&format!("use_claude = {v}\n"));
    }
    s.push('\n');
    s.push_str(REPOS_COMMENT);
    if repos.is_empty() {
        s.push_str("# [[writer.repos]]\n# github = \"owner/name\"\n# paths = [\"~/src/name\", \"~/src/name-*\"]\n");
    }
    for r in repos {
        s.push_str("[[writer.repos]]\n");
        if let Some(g) = &r.github {
            s.push_str(&format!("github = {}\n", toml::Value::String(g.clone())));
        }
        if !r.paths.is_empty() {
            let a = toml::Value::Array(r.paths.iter().cloned().map(toml::Value::String).collect());
            s.push_str(&format!("paths = {a}\n"));
        }
        s.push('\n');
    }
    match sources {
        Some(c) => {
            s.push_str("# GitHub / blog collectors (radio-writer setup): orgs watched for new repos, which events count,\n# never-announce filters, the blog feed. Moved here from the old writer.toml.\n");
            s.push_str(&sources_text(c));
        }
        None => s.push_str(
            "# [writer.sources.*]: GitHub orgs watched for new repos, event types, filters, blog feed;\n# written by `radio-writer setup`.\n",
        ),
    }
    s.push('\n');
    s.push_str(&crate::llm::config::section_text());
    s.push('\n');
    s.push_str(&crate::calendar::config::section_text());
    s.push('\n');
    s.push_str(&crate::focus::section_text());
    s
}

/// `[writer.sources.*]` tables of `c` (without `version` and `github.repos`).
fn sources_text(c: &Config) -> String {
    let mut t = match toml::Value::try_from(c) {
        Ok(toml::Value::Table(t)) => t,
        _ => return String::new(),
    };
    t.remove("version");
    if let Some(g) = t.get_mut("github").and_then(|g| g.as_table_mut()) {
        g.remove("repos");
    }
    let mut src = toml::Table::new();
    src.insert("sources".into(), toml::Value::Table(t));
    let mut w = toml::Table::new();
    w.insert("writer".into(), toml::Value::Table(src));
    toml::to_string(&w).unwrap_or_default()
}

// ---------------------------------------------------------------- migration

fn read_table(p: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(p).ok()?.parse().ok()
}

fn old_writer_flat(home: &Path) -> PathBuf {
    settings::old_config_path(home)
}

fn old_writer_sources(home: &Path) -> PathBuf {
    crate::paths::old_writer_toml(home)
}

/// The writer's section of a migrated file, from the old files (if any). Returns the text and
/// the old files it used.
fn migrated_writer_section(home: &Path) -> (String, Vec<PathBuf>) {
    let mut used = vec![];
    let desc = settings::descriptor();
    let defaults: toml::Table = desc["settings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let k = d["key"].as_str()?.to_string();
            let v = toml::Value::try_from(d["default"].clone()).ok()?;
            Some((k, v))
        })
        .collect();
    let mut live = toml::Table::new();
    let mut paths_old: Vec<String> = vec![];
    let flat = old_writer_flat(home);
    if let Some(t) = read_table(&flat) {
        used.push(flat);
        for (k, v) in &t {
            if k == "repos" {
                paths_old = match v {
                    toml::Value::String(s) => s.split(',').map(|x| x.trim().to_string()).collect(),
                    toml::Value::Array(a) => a
                        .iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect(),
                    _ => vec![],
                };
                paths_old.retain(|p| !p.is_empty());
                continue;
            }
            // L4: an old `use_claude = false` stays templates; `true` was the old default
            // (dropped: the words now come from the local model).
            if k == "use_claude" {
                if v.as_bool() == Some(false) {
                    live.insert(k.clone(), v.clone());
                }
                continue;
            }
            let Some(def) = defaults.get(k) else { continue };
            // Only valid values move over, and only when they differ from the default.
            let one: toml::Table = [(k.clone(), v.clone())].into_iter().collect();
            if settings::from_table(&one, &WatchSettings::default()).is_err() {
                continue;
            }
            let same = match (
                v.as_float().or(v.as_integer().map(|i| i as f64)),
                def.as_float().or(def.as_integer().map(|i| i as f64)),
            ) {
                (Some(a), Some(b)) => a == b,
                _ => v == def,
            };
            if !same {
                live.insert(k.clone(), v.clone());
            }
        }
    }
    let src_path = old_writer_sources(home);
    let sources = std::fs::read_to_string(&src_path)
        .ok()
        .and_then(|t| Config::from_toml(&t).ok());
    if sources.is_some() {
        used.push(src_path);
    }
    let mut repos: Vec<RepoEntry> = sources
        .as_ref()
        .map(|c| {
            c.github
                .repos
                .iter()
                .map(|g| RepoEntry::github(g))
                .collect()
        })
        .unwrap_or_default();
    // A local folder joins the GitHub entry its origin points at; otherwise it is its own entry.
    for p in paths_old {
        let full = settings::expand_home(&p);
        let origin = origin_of(&full);
        match origin.and_then(|o| {
            repos.iter_mut().find(|r| {
                r.github
                    .as_deref()
                    .is_some_and(|g| g.eq_ignore_ascii_case(&o))
            })
        }) {
            Some(r) => r.paths.push(p),
            None => repos.push(RepoEntry {
                github: None,
                paths: vec![p],
            }),
        }
    }
    (render_writer(&live, &repos, sources.as_ref()), used)
}

/// `[player]` / `[voice]` copied as they are from `config/<track>.toml` (that program owns them;
/// its file is left in place).
fn other_track(home: &Path, track: &str) -> String {
    let p = home.join("config").join(format!("{track}.toml"));
    match read_table(&p) {
        Some(t) if !t.is_empty() => {
            let mut w = toml::Table::new();
            w.insert(track.into(), toml::Value::Table(t));
            format!(
                "# Copied from config/{track}.toml (radio-{track} owns this table).\n{}",
                toml::to_string(&w).unwrap_or_default()
            )
        }
        _ => format!("[{track}]\n"),
    }
}

/// The text of a brand-new config.toml for this home.
pub fn migrated_text(home: &Path) -> (String, Vec<PathBuf>) {
    let (writer, used) = migrated_writer_section(home);
    let text = format!(
        "{HEADER}\n{}\n{writer}\n{}",
        other_track(home, "player"),
        other_track(home, "voice")
    );
    (text, used)
}

fn unique_tmp(p: &Path) -> PathBuf {
    let n = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // SystemTime has only microsecond resolution on macOS, so threads of one
    // process could get the same name; a per-process counter keeps them apart.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let k = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut s = p.as_os_str().to_owned();
    s.push(format!(".{}.{n}.{k}.tmp", std::process::id()));
    PathBuf::from(s)
}

fn retire(files: &[PathBuf]) -> Vec<String> {
    let mut done = vec![];
    for f in files {
        let mut to = f.as_os_str().to_owned();
        to.push(".migrated");
        if std::fs::rename(f, PathBuf::from(&to)).is_ok() {
            done.push(format!(
                "{} -> {}",
                f.display(),
                PathBuf::from(to).display()
            ));
        }
    }
    done
}

/// Make sure config.toml exists. When missing, create it (self-documented, from the old files),
/// race-safe: the finished file is hard-linked into place, so if another program created it
/// first this one just reads theirs. When it exists without a `[writer]` table (another program
/// created it) and the writer's old files are still there, the writer's section is appended.
/// An existing `[writer]` is never touched. Returns a note when something was written.
pub fn ensure(home: &Path) -> Result<Option<String>> {
    let p = path(home);
    if p.exists() {
        return complete(home);
    }
    std::fs::create_dir_all(home).with_context(|| format!("create {}", home.display()))?;
    let (text, used) = migrated_text(home);
    toml::from_str::<toml::Table>(&text).context("migrated config.toml does not parse (bug)")?;
    let tmp = unique_tmp(&p);
    std::fs::write(&tmp, &text).with_context(|| format!("write {}", tmp.display()))?;
    let linked = std::fs::hard_link(&tmp, &p);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            let moved = retire(&used);
            let mut note = format!("created {}", p.display());
            if !moved.is_empty() {
                note.push_str(&format!(" from the old settings ({})", moved.join(", ")));
            }
            Ok(Some(note))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e).with_context(|| format!("create {}", p.display())),
    }
}

fn complete(home: &Path) -> Result<Option<String>> {
    let p = path(home);
    let text = std::fs::read_to_string(&p).with_context(|| format!("read {}", p.display()))?;
    let Ok(t) = text.parse::<toml::Table>() else {
        return Ok(None); // a bad file is reported by the reader, never rewritten here
    };
    if t.contains_key("writer") {
        return Ok(None);
    }
    let (section, used) = migrated_writer_section(home);
    if used.is_empty() {
        return Ok(None);
    }
    let mut out = text.clone();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&section);
    toml::from_str::<toml::Table>(&out).context("completed config.toml does not parse (bug)")?;
    write_if_unchanged(&p, &text, &out)?;
    let moved = retire(&used);
    Ok(Some(format!(
        "added [writer] to {} ({})",
        p.display(),
        moved.join(", ")
    )))
}

/// tmp + rename, but only if the file still holds `before` (someone may have saved meanwhile).
fn write_if_unchanged(p: &Path, before: &str, after: &str) -> Result<()> {
    let tmp = unique_tmp(p);
    std::fs::write(&tmp, after).with_context(|| format!("write {}", tmp.display()))?;
    let now = std::fs::read_to_string(p).unwrap_or_default();
    if now != before {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!(
            "{} changed while saving; nothing written, try again",
            p.display()
        );
    }
    std::fs::rename(&tmp, p).with_context(|| format!("rename to {}", p.display()))?;
    Ok(())
}

// ---------------------------------------------------------------- format-preserving save

fn edit_value(v: &toml::Value) -> Result<toml_edit::Value> {
    let d: toml_edit::DocumentMut = format!("x = {v}\n").parse()?;
    d["x"].as_value().cloned().context("value does not convert")
}

fn same(a: &toml_edit::Item, b: &toml::Value) -> bool {
    let Some(v) = a.as_value() else { return false };
    let text = format!("x = {v}\n");
    text.parse::<toml::Table>()
        .ok()
        .and_then(|t| t.get("x").cloned())
        .is_some_and(|x| &x == b)
}

fn entry_of(t: &toml_edit::Table) -> RepoEntry {
    let mut e = RepoEntry {
        github: t.get("github").and_then(|v| v.as_str()).map(String::from),
        paths: vec![],
    };
    match t.get("paths").or(t.get("path")) {
        Some(i) if i.is_str() => e.paths.push(i.as_str().unwrap_or("").to_string()),
        Some(i) => {
            if let Some(a) = i.as_array() {
                e.paths = a
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
            }
        }
        None => {}
    }
    e
}

/// Write `[writer.sources.*]` and `[[writer.repos]]` into config.toml (the setup wizard): only
/// changed keys, comments, key order and the other tables kept; tmp + rename. Returns the
/// number of changed keys / entries.
pub fn save_sources(home: &Path, sources: &Config, repos: &[RepoEntry]) -> Result<usize> {
    let _ = ensure(home)?;
    let p = path(home);
    let before = std::fs::read_to_string(&p).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = before
        .parse()
        .with_context(|| format!("{} does not parse; fix it first", p.display()))?;
    let mut changed = 0usize;
    if !doc.contains_key("writer") {
        doc["writer"] = toml_edit::table();
    }
    let writer = doc["writer"]
        .as_table_mut()
        .context("[writer] is not a table")?;

    // Sources: section by section, key by key.
    let new = match toml::Value::try_from(sources)? {
        toml::Value::Table(t) => t,
        _ => anyhow::bail!("sources do not serialize"),
    };
    if !writer.contains_key("sources") {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        writer.insert("sources", toml_edit::Item::Table(t));
    }
    let src = writer["sources"]
        .as_table_mut()
        .context("[writer.sources] is not a table")?;
    for (sec, vals) in &new {
        let Some(vals) = vals.as_table() else {
            continue;
        };
        if !src.contains_key(sec) {
            src.insert(sec, toml_edit::table());
        }
        let tbl = src[sec.as_str()]
            .as_table_mut()
            .with_context(|| format!("[writer.sources.{sec}] is not a table"))?;
        for (k, v) in vals {
            if sec == "github" && k == "repos" {
                // Lives in [[writer.repos]] now; drop a leftover list.
                if tbl.remove("repos").is_some() {
                    changed += 1;
                }
                continue;
            }
            if let Some(old) = tbl.get(k) {
                if same(old, v) {
                    continue;
                }
                let mut nv = edit_value(v)?;
                if let Some(ov) = old.as_value() {
                    *nv.decor_mut() = ov.decor().clone();
                }
                tbl[k.as_str()] = toml_edit::Item::Value(nv);
            } else {
                tbl[k.as_str()] = toml_edit::Item::Value(edit_value(v)?);
            }
            changed += 1;
        }
    }

    // Repos: keep each existing entry's table (and its comments) when it is still listed.
    let old_tables: Vec<toml_edit::Table> = writer
        .get("repos")
        .and_then(|i| i.as_array_of_tables())
        .map(|a| a.iter().cloned().collect())
        .unwrap_or_default();
    let old: Vec<RepoEntry> = old_tables.iter().map(entry_of).collect();
    if old != repos {
        let max_pos = old_tables.iter().filter_map(|t| t.position()).max();
        let mut aot = toml_edit::ArrayOfTables::new();
        for (i, r) in repos.iter().enumerate() {
            let found = old.iter().position(|o| {
                (o.github.is_some()
                    && o.github.as_deref().map(str::to_lowercase)
                        == r.github.as_deref().map(str::to_lowercase))
                    || (o.github.is_none() && r.github.is_none() && o.paths == r.paths)
            });
            let mut t = match found {
                Some(j) => old_tables[j].clone(),
                None => {
                    let mut t = toml_edit::Table::new();
                    if let Some(p) = max_pos {
                        t.set_position(p);
                    }
                    t
                }
            };
            if i == 0 && found != Some(0) {
                if let Some(first) = old_tables.first() {
                    *t.decor_mut() = first.decor().clone();
                } else if found.is_none() {
                    t.decor_mut().set_prefix(format!("\n{REPOS_COMMENT}"));
                }
            }
            match &r.github {
                Some(g) if t.get("github").and_then(|v| v.as_str()) != Some(g.as_str()) => {
                    t["github"] = toml_edit::value(g.as_str());
                }
                None => {
                    t.remove("github");
                }
                _ => {}
            }
            if entry_of(&t).paths != r.paths {
                t.remove("path");
                if r.paths.is_empty() {
                    t.remove("paths");
                } else {
                    let mut a = toml_edit::Array::new();
                    for p in &r.paths {
                        a.push(p.as_str());
                    }
                    t["paths"] = toml_edit::value(a);
                }
            }
            aot.push(t);
        }
        changed += 1;
        if repos.is_empty() {
            writer.remove("repos");
        } else {
            writer.insert("repos", toml_edit::Item::ArrayOfTables(aot));
        }
    }
    if changed > 0 {
        let out = doc.to_string();
        toml::from_str::<toml::Table>(&out).context("edited config.toml does not parse (bug)")?;
        write_if_unchanged(&p, &before, &out)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_urls() {
        for u in [
            "https://github.com/HealthSamurai/sansara.git",
            "https://github.com/HealthSamurai/sansara",
            "git@github.com:HealthSamurai/sansara.git",
            "ssh://git@github.com/HealthSamurai/sansara.git\n",
        ] {
            assert_eq!(
                github_of_url(u).as_deref(),
                Some("HealthSamurai/sansara"),
                "{u}"
            );
        }
        assert_eq!(github_of_url("https://gitlab.com/a/b"), None);
        assert_eq!(github_of_url("https://github.com/a"), None);
    }

    #[test]
    fn entry_names() {
        assert_eq!(RepoEntry::github("atomic-ehr/codegen").name(), "codegen");
        let e = RepoEntry {
            github: None,
            paths: vec!["~/src/wtf".into()],
        };
        assert_eq!(e.name(), "wtf");
    }

    #[test]
    fn key_comments_follow_the_descriptor() {
        let d = settings::descriptor();
        let s = d["settings"].as_array().unwrap();
        let by = |k: &str| s.iter().find(|x| x["key"] == k).unwrap();
        assert_eq!(
            key_comment(by("since_days")),
            "# Look back: Events older than this are never news (1 to 30 days, default 2)."
        );
        assert!(key_comment(by("languages")).ends_with("(default \"ru,es\")."));
        assert!(
            key_comment(by("retro_weekly_day"))
                .contains("(mon, tue, wed, thu, fri, sat, sun, default \"fri\")")
        );
        assert!(key_comment(by("llm.backend")).contains("default \"local\""));
        assert!(!s.iter().any(|x| x["key"] == "use_claude"));
    }

    #[test]
    fn the_contract_fixture_parses() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/config/config.toml"),
        )
        .unwrap();
        let (c, w) = parse(&text, &WatchSettings::default()).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.repos.len(), 3);
        assert_eq!(c.repos[0].github.as_deref(), Some("HealthSamurai/sansara"));
        assert_eq!(c.repos[0].paths, ["~/src/sansara", "~/src/sansara-*"]);
        assert_eq!(c.repos[1].paths, Vec::<String>::new());
        assert_eq!(c.sources.github.orgs, ["HealthSamurai"]);
        assert_eq!(
            c.sources.blog.feed_url,
            "https://www.health-samurai.io/rss.xml"
        );
        assert_eq!(
            c.collectors().github.repos,
            [
                "HealthSamurai/sansara",
                "atomic-ehr/codegen",
                "ryukzak/samurai-radio"
            ]
        );
        assert_eq!(
            c.settings.languages,
            [crate::lang::Lang::Ru, crate::lang::Lang::Es]
        );
    }

    #[test]
    fn bad_values_are_errors_unknown_keys_warnings() {
        let b = WatchSettings::default();
        let (_, w) = parse(
            "[writer]\nfoo = 1\n[[writer.repos]]\ngithub = \"a/b\"\nbranch = \"x\"\n[writer.sources.blog]\nenabled = true\ncolour = 3\n[player]\nhiss = 2\n",
            &b,
        )
        .unwrap();
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(
            parse("[writer]\nsince_days = \"x\"", &b)
                .unwrap_err()
                .contains("since_days")
        );
        assert!(parse("[writer]\n[[writer.repos]]\ngithub = \"nope\"", &b).is_err());
        assert!(
            parse("[writer.sources.blog]\nenabled = 3", &b)
                .unwrap_err()
                .contains("writer.sources")
        );
        assert!(
            parse("[writer\n", &b)
                .unwrap_err()
                .contains("does not parse")
        );
    }
}
