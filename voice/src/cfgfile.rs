//! `$RADIO_HOME/config.toml` (contracts/README.md "Settings (v1)"): one file, one table per
//! track; the voice reads `[voice]`. Long-running commands re-check it every second
//! (`Watched::refresh`, `spawn_refresher`); one-shot commands read it once.
//!
//! Migration: when `config.toml` is missing and old files exist (`config/voice.toml`,
//! `config/player.toml`, `config/writer.toml`, top-level `writer.toml`), the first program to
//! start builds `config.toml` from them and renames them to `*.migrated`. Publishing is
//! no-clobber (hard link of a private tmp file), so when the player or the writer migrates at
//! the same moment, exactly one file wins and everyone reads it.

use crate::config::{Config, Report};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Spool root: `$RADIO_HOME`, default `~/.samurai-radio`.
pub fn radio_home() -> PathBuf {
    if let Some(h) = std::env::var_os("RADIO_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(h);
    }
    home_dir().join(".samurai-radio")
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join("config.toml")
}

/// How often running programs look at `config.toml` (the contract says every second).
pub const RELOAD_EVERY: Duration = Duration::from_secs(1);

const HEADER: &str = "\
# Samurai Radio settings: one table per program. Edit by hand or from the TUI (s).
# Running programs pick up changes within a second. Missing keys use the defaults.
";

// ---------------------------------------------------------------------------------------------
// Self-documenting comments, made from the descriptor (`radio-voice settings --schema`).

fn fmt_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{x:.0}")
    } else {
        format!("{x}")
    }
}

fn fmt_default(v: &Value) -> String {
    match v {
        Value::Number(n) => fmt_num(n.as_f64().unwrap_or_default()),
        Value::String(s) => format!("{s:?}"),
        other => other.to_string(),
    }
}

/// `# <label>: <help> (<range/choices>, default <default>).` for one descriptor entry.
pub fn comment_for(s: &Value) -> String {
    let label = s["label"].as_str().unwrap_or_default();
    let help = s["help"].as_str().unwrap_or_default().trim_end_matches('.');
    let range = match s["type"].as_str() {
        Some("number") => {
            let unit = s["unit"].as_str().filter(|u| !u.is_empty());
            Some(format!(
                "{} to {}{}",
                fmt_num(s["min"].as_f64().unwrap_or_default()),
                fmt_num(s["max"].as_f64().unwrap_or_default()),
                unit.map(|u| format!(" {u}")).unwrap_or_default()
            ))
        }
        Some("choice") => s["choices"].as_array().map(|c| {
            c.iter()
                .map(|x| x.as_str().unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" / ")
        }),
        _ => None,
    };
    let d = fmt_default(&s["default"]);
    match range {
        Some(r) => format!("# {label}: {help} ({r}, default {d})."),
        None => format!("# {label}: {help} (default {d})."),
    }
}

/// The default as a TOML value, for the commented-out `# key = <default>` lines.
fn toml_default(v: &Value) -> String {
    match v {
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => toml_edit::Value::from(n.as_f64().unwrap_or_default())
                .to_string()
                .trim()
                .to_string(),
        },
        Value::String(s) => toml_edit::Value::from(s.as_str())
            .to_string()
            .trim()
            .to_string(),
        other => other.to_string(),
    }
}

/// The `[voice]` table listing every setting with its comment: the ones in `set` (key ->
/// value as written, e.g. from the old `voice.toml`) live, the others commented-out defaults.
/// Keys of `set` that are not voice settings follow at the end, unchanged.
pub fn voice_table(set: &[(String, String)]) -> String {
    let d = Config::descriptor();
    let mut out = String::from("[voice]\n");
    let settings = d["settings"].as_array().cloned().unwrap_or_default();
    for s in &settings {
        let key = s["key"].as_str().unwrap_or_default();
        out.push_str(&comment_for(s));
        out.push('\n');
        match set.iter().find(|(k, _)| k == key) {
            Some((_, v)) => out.push_str(&format!("{key} = {v}\n")),
            None => out.push_str(&format!("# {key} = {}\n", toml_default(&s["default"]))),
        }
    }
    for (k, v) in set {
        if !settings.iter().any(|s| s["key"] == k.as_str()) {
            out.push_str(&format!(
                "# (not a voice setting, kept from config/voice.toml)\n{k} = {v}\n"
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Migration.

/// The old files, in the order they are merged.
fn old_files(home: &Path) -> [PathBuf; 4] {
    [
        home.join("config").join("player.toml"),
        home.join("config").join("writer.toml"),
        home.join("writer.toml"),
        home.join("config").join("voice.toml"),
    ]
}

#[derive(Debug, PartialEq)]
pub enum Ensured {
    /// `config.toml` was already there.
    Present,
    /// Nothing to migrate and no `config.toml`: every setting is its default.
    Absent,
    /// This process created it from these old files (now `*.migrated`).
    Migrated(Vec<PathBuf>),
    /// Another program (player, writer, another voice) created it first; it is read as is.
    LostRace,
}

/// Make sure `config.toml` exists when there is something to migrate. Never touches an
/// existing `config.toml`.
pub fn ensure(home: &Path) -> anyhow::Result<Ensured> {
    let path = config_path(home);
    if path.exists() {
        return Ok(Ensured::Present);
    }
    let olds: Vec<PathBuf> = old_files(home)
        .into_iter()
        .filter(|p| p.is_file())
        .collect();
    if olds.is_empty() {
        return Ok(Ensured::Absent);
    }
    let text = migrated_text(home)?;
    if !publish_new(&path, &text)? {
        return Ok(Ensured::LostRace);
    }
    let mut moved = Vec::new();
    for p in olds {
        let mut to = p.clone().into_os_string();
        to.push(".migrated");
        // Another migrating program may have renamed it already.
        if std::fs::rename(&p, &to).is_ok() {
            moved.push(p);
        }
    }
    Ok(Ensured::Migrated(moved))
}

/// Write `text` to `path` only if `path` does not exist yet: a private tmp file (O_EXCL) hard
/// linked to the final name, which fails when someone else got there first. Returns whether
/// this call created it.
pub fn publish_new(path: &Path, text: &str) -> std::io::Result<bool> {
    let tmp = crate::fsutil::tmp_path(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let res = f
        .write_all(text.as_bytes())
        .and_then(|_| f.sync_all())
        .and_then(|_| std::fs::hard_link(&tmp, path));
    let _ = std::fs::remove_file(&tmp);
    match res {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

fn read_doc(p: &Path) -> anyhow::Result<Option<toml_edit::DocumentMut>> {
    match std::fs::read_to_string(p) {
        Ok(t) => Ok(Some(t.parse().map_err(|e| {
            anyhow::anyhow!("{} does not parse: {e}", p.display())
        })?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", p.display())),
    }
}

/// `owner/name` of a GitHub remote URL (https, ssh or scp-like), if it is one.
pub fn github_of(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = url
        .split_once("github.com/")
        .or_else(|| url.split_once("github.com:"))?
        .1;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut it = rest.split('/');
    let (owner, name) = (it.next()?, it.next()?);
    (it.next().is_none() && !owner.is_empty() && !name.is_empty())
        .then(|| format!("{owner}/{name}"))
}

fn origin_of(dir: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["config", "--get", "remote.origin.url"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home_dir().join(rest),
        None => PathBuf::from(p),
    }
}

/// One `[[writer.repos]]` entry.
#[derive(Debug, Default, PartialEq)]
struct Repo {
    github: Option<String>,
    paths: Vec<String>,
}

/// GitHub repos of the old `writer.toml` plus the old `[writer] repos` folders; a folder whose
/// `origin` is one of those GitHub repos joins its entry.
fn repos(github: &[String], paths: &[String]) -> Vec<Repo> {
    let mut out: Vec<Repo> = github
        .iter()
        .map(|g| Repo {
            github: Some(g.clone()),
            paths: vec![],
        })
        .collect();
    for p in paths {
        let origin = origin_of(&expand_home(p)).and_then(|u| github_of(&u));
        let entry = origin.and_then(|o| {
            out.iter_mut().position(|r| {
                r.github
                    .as_deref()
                    .is_some_and(|g| g.eq_ignore_ascii_case(&o))
            })
        });
        match entry {
            Some(i) => out[i].paths.push(p.clone()),
            None => out.push(Repo {
                github: None,
                paths: vec![p.clone()],
            }),
        }
    }
    out
}

/// The text of a new `config.toml` made from the old files.
pub fn migrated_text(home: &Path) -> anyhow::Result<String> {
    let [player_p, writer_p, sources_p, voice_p] = old_files(home);
    let mut doc = toml_edit::DocumentMut::new();
    let mut from = Vec::new();

    if let Some(old) = read_doc(&player_p)? {
        from.push("config/player.toml");
        let mut t = old.as_table().clone();
        t.decor_mut().clear();
        doc.insert("player", toml_edit::Item::Table(t));
    }

    let mut writer = toml_edit::Table::new();
    let mut paths = Vec::new();
    if let Some(old) = read_doc(&writer_p)? {
        from.push("config/writer.toml");
        writer = old.as_table().clone();
        writer.decor_mut().clear();
        if let Some(item) = writer.remove("repos") {
            let list: Vec<String> = match &item {
                toml_edit::Item::Value(toml_edit::Value::String(s)) => {
                    s.value().split(',').map(|x| x.trim().to_string()).collect()
                }
                toml_edit::Item::Value(toml_edit::Value::Array(a)) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                    .collect(),
                _ => vec![],
            };
            paths = list.into_iter().filter(|x| !x.is_empty()).collect();
        }
    }
    let mut github = Vec::new();
    let mut sources = None;
    if let Some(old) = read_doc(&sources_p)? {
        from.push("writer.toml");
        let mut t = old.as_table().clone();
        t.decor_mut().clear();
        t.remove("version");
        if let Some(gh) = t.get_mut("github").and_then(|g| g.as_table_like_mut())
            && let Some(item) = gh.remove("repos")
            && let Some(a) = item.as_array()
        {
            github = a
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect();
        }
        sources = Some(t);
    }
    let repos = repos(&github, &paths);
    if !repos.is_empty() {
        let mut aot = toml_edit::ArrayOfTables::new();
        for r in &repos {
            let mut t = toml_edit::Table::new();
            if let Some(g) = &r.github {
                t.insert("github", toml_edit::value(g.as_str()));
            }
            if !r.paths.is_empty() {
                let a: toml_edit::Array = r.paths.iter().map(String::as_str).collect();
                t.insert("paths", toml_edit::value(a));
            }
            aot.push(t);
        }
        writer.insert("repos", toml_edit::Item::ArrayOfTables(aot));
    }
    if let Some(mut s) = sources {
        s.set_implicit(true);
        writer.insert("sources", toml_edit::Item::Table(s));
    }
    if !writer.is_empty() {
        doc.insert("writer", toml_edit::Item::Table(writer));
    }

    let mut voice_set = Vec::new();
    if let Some(old) = read_doc(&voice_p)? {
        from.push("config/voice.toml");
        for (k, item) in old.as_table().iter() {
            if let Some(v) = item.as_value() {
                let mut v = v.clone();
                v.decor_mut().clear();
                voice_set.push((k.to_string(), v.to_string()));
            }
        }
    }

    let mut text = String::from(HEADER);
    text.push_str(&format!(
        "# Created by radio-voice on {} from {}; the old files were renamed to *.migrated.\n\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        from.join(", ")
    ));
    let rest = spaced(&doc.to_string());
    if !rest.trim().is_empty() {
        text.push_str(rest.trim_end());
        text.push_str("\n\n");
    }
    if !text.ends_with("\n\n") {
        text.push('\n');
    }
    text.push_str(&voice_table(&voice_set));
    // Whatever was copied must still be one valid file.
    text.parse::<toml_edit::DocumentMut>()
        .map_err(|e| anyhow::anyhow!("migrated config.toml does not parse: {e}"))?;
    Ok(text)
}

const REPOS_COMMENT: &str = "\
# The repos the news comes from, one entry each. github = GitHub news (merged PRs, releases, first
# contributions); paths = local clones (list, globs ok) for local git news (worktrees, branches,
# commits, merges). Either or both. Migrated from writer.toml [github] repos and [writer] repos.";
const SOURCES_COMMENT: &str = "\
# GitHub / blog collectors: the tables of the old top-level writer.toml, moved under [writer.sources].";

/// A blank line before every table header (and before the comments right above it), plus the
/// explanations above the first `[[writer.repos]]` and the first `[writer.sources...]`.
fn spaced(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let (mut repos, mut sources) = (false, false);
    for line in text.lines() {
        if line.starts_with('[') {
            let mut at = out.len();
            while at > 0 && out[at - 1].starts_with('#') {
                at -= 1;
            }
            let mut add: Vec<String> = Vec::new();
            if at > 0 && !out[at - 1].is_empty() {
                add.push(String::new());
            }
            if line.starts_with("[[writer.repos]]") && !repos {
                repos = true;
                add.extend(REPOS_COMMENT.lines().map(String::from));
            }
            if line.starts_with("[writer.sources") && !sources {
                sources = true;
                add.extend(SOURCES_COMMENT.lines().map(String::from));
            }
            out.splice(at..at, add);
        }
        out.push(line.to_string());
    }
    out.join("\n") + "\n"
}

// ---------------------------------------------------------------------------------------------
// Reading and live reload.

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// `config.toml`'s `[voice]` values, re-read when the file's mtime or size changes. A bad file
/// or value is reported (`note`, log) and the last good values stay.
pub struct Watched {
    path: PathBuf,
    stamp: Stamp,
    seen: bool,
    pub config: Config,
    /// One line for the worker status: when it was last reloaded, or what is wrong with it.
    pub note: Option<String>,
}

impl Watched {
    /// Migrate if needed, then read `$home/config.toml` once.
    pub fn open(home: &Path) -> Watched {
        match ensure(home) {
            Ok(Ensured::Migrated(from)) => crate::log(&format!(
                "created {} from {}",
                config_path(home).display(),
                from.iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            Ok(Ensured::LostRace) => {
                crate::log("config.toml was created by another program meanwhile; reading it")
            }
            Ok(_) => {}
            Err(e) => crate::log(&format!("config.toml migration failed: {e:#}")),
        }
        Watched::new(config_path(home))
    }

    pub fn new(path: PathBuf) -> Watched {
        let mut w = Watched {
            path,
            stamp: None,
            seen: false,
            config: Config::default(),
            note: None,
        };
        w.load();
        w
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read the file now. Returns false when it changed while being read (an editor still
    /// writing it): the stamp is not taken, so the next check reads it again.
    fn load(&mut self) -> bool {
        let before = stamp(&self.path);
        let text = std::fs::read_to_string(&self.path);
        if stamp(&self.path) != before {
            return false;
        }
        self.stamp = before;
        let name = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let text = match text {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.seen {
                    self.note = Some(format!("{name}: missing; keeping the last values"));
                    crate::log(&format!(
                        "config: {name} is missing; keeping the last values"
                    ));
                }
                return true;
            }
            Err(e) => {
                self.report_error(&name, &e.to_string());
                return true;
            }
        };
        self.seen = true;
        match Config::from_config_toml(&text, &self.config) {
            Ok((c, Report { warnings, errors })) => {
                for w in &warnings {
                    crate::log(&format!("config: {w}"));
                }
                self.config = c;
                if errors.is_empty() {
                    self.note = Some(format!(
                        "{name}: reloaded {}",
                        chrono::Local::now().format("%H:%M:%S")
                    ));
                } else {
                    self.report_error(&name, &errors.join("; "));
                }
            }
            Err(e) => self.report_error(&name, &format!("{e}; keeping the last good values")),
        }
        true
    }

    fn report_error(&mut self, name: &str, msg: &str) {
        crate::log(&format!("config: {name}: {msg}"));
        self.note = Some(format!("{name}: {msg}"));
    }

    /// Re-read the file if its mtime or size changed. Returns true when it was re-read.
    pub fn refresh(&mut self) -> bool {
        if stamp(&self.path) == self.stamp {
            return false;
        }
        let old = self.config.clone();
        if !self.load() {
            return false;
        }
        if self.config != old {
            crate::log(&format!("config reloaded: {}", diff(&old, &self.config)));
        }
        true
    }
}

/// `speed 1.05 -> 1.2, stings true -> false` (from the Debug forms, field by field).
fn diff(a: &Config, b: &Config) -> String {
    let fa = format!("{a:#?}");
    let fb = format!("{b:#?}");
    let changed: Vec<String> = fa
        .lines()
        .zip(fb.lines())
        .filter(|(x, y)| x != y)
        .filter_map(|(x, y)| {
            let (k, va) = x.trim().trim_end_matches(',').split_once(": ")?;
            let (_, vb) = y.trim().trim_end_matches(',').split_once(": ")?;
            Some(format!("{k} {va} -> {vb}"))
        })
        .collect();
    changed.join(", ")
}

/// Check the file every `every` on a background thread; `on_change` runs after each re-read.
pub fn spawn_refresher(
    w: Arc<Mutex<Watched>>,
    every: Duration,
    on_change: impl Fn(&Watched) + Send + 'static,
) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(every);
            let mut g = w.lock().unwrap_or_else(|e| e.into_inner());
            if g.refresh() {
                on_change(&g);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn temp_home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "rv-cfgfile-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/config/config.toml")
    }

    /// Wait up to `limit` for `cond`; returns the time it took.
    fn within(limit: Duration, mut cond: impl FnMut() -> bool) -> Option<Duration> {
        let t = Instant::now();
        while t.elapsed() < limit {
            if cond() {
                return Some(t.elapsed());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[test]
    fn reads_the_contract_fixture() {
        let w = Watched::new(fixture());
        // The fixture's [voice] has only commented-out defaults.
        assert_eq!(w.config, Config::default());
        assert!(
            w.note
                .as_deref()
                .unwrap()
                .starts_with("config.toml: reloaded"),
            "{:?}",
            w.note
        );
    }

    #[test]
    fn github_urls() {
        for u in [
            "https://github.com/HealthSamurai/sansara.git",
            "git@github.com:HealthSamurai/sansara.git",
            "ssh://git@github.com/HealthSamurai/sansara",
            "https://github.com/HealthSamurai/sansara/",
        ] {
            assert_eq!(
                github_of(u).as_deref(),
                Some("HealthSamurai/sansara"),
                "{u}"
            );
        }
        assert_eq!(github_of("https://gitlab.com/a/b.git"), None);
        assert_eq!(github_of("https://github.com/a"), None);
    }

    #[test]
    fn comment_format() {
        let d = Config::descriptor();
        let s = &d["settings"];
        let by = |k: &str| {
            s.as_array()
                .unwrap()
                .iter()
                .find(|x| x["key"] == k)
                .unwrap()
                .clone()
        };
        assert_eq!(
            comment_for(&by("speed")),
            "# Talking speed: Tempo change with pitch kept, applied to the whole jingle (0.8 to 1.3 x, default 1.05)."
        );
        assert_eq!(
            comment_for(&by("loudness_lufs")),
            "# Loudness: Integrated loudness every jingle is normalised to (-30 to -10 LUFS, default -16)."
        );
        assert_eq!(
            comment_for(&by("voice")),
            "# Station voice: Which station reference to clone: C (station voice, Hanzō), G (second station voice, female, Gogo), B (former station voice), D (alternative), or any other station-<NAME> pair in voice/ref/ (C / B / D / G, default \"C\")."
        );
        assert!(comment_for(&by("stings")).ends_with("(default true)."));
    }

    /// Created/migrated file: every voice setting, each with its comment; the old ones live.
    #[test]
    fn voice_table_lists_every_setting_with_a_comment() {
        let t = voice_table(&[("speed".into(), "1.2".into()), ("oops".into(), "1".into())]);
        let d = Config::descriptor();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], "[voice]");
        for s in d["settings"].as_array().unwrap() {
            let key = s["key"].as_str().unwrap();
            let i = lines
                .iter()
                .position(|l| {
                    l.starts_with(&format!("{key} = ")) || l.starts_with(&format!("# {key} = "))
                })
                .unwrap_or_else(|| panic!("{key} missing"));
            assert_eq!(lines[i - 1], comment_for(s));
        }
        assert!(lines.contains(&"speed = 1.2"));
        assert!(lines.contains(&"# stings = true"));
        assert!(lines.contains(&"# loudness_lufs = -16.0"));
        assert!(lines.contains(&"# voice = \"C\""));
        assert!(lines.contains(&"oops = 1"));
        // Uncommenting any default line gives the default config back.
        let all = t
            .replace("\n# ", "\n#")
            .lines()
            .map(|l| {
                if l.contains(" = ") && l.starts_with('#') && !l.starts_with("# ") {
                    &l[1..]
                } else {
                    l
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let (c, r) = Config::from_config_toml(&all, &Config::default()).unwrap();
        assert_eq!(c.speed, 1.2);
        // The memory defaults are this machine's auto values: written, they act the same.
        let ram = crate::memory::ram_gb_or_default();
        assert_eq!(c.memory_policy(ram), Config::default().memory_policy(ram));
        assert_eq!(
            Config {
                speed: 1.05,
                idle_unload_secs: None,
                max_memory_gb: None,
                ..c
            },
            Config::default()
        );
        assert!(r.errors.is_empty());
    }

    fn git_repo(dir: &Path, origin: &str) {
        std::fs::create_dir_all(dir).unwrap();
        let run = |args: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        run(&["init", "-q"]);
        run(&["remote", "add", "origin", origin]);
    }

    /// Old files of every track (tests/data/migrate/) -> one config.toml like the contract fixture.
    #[test]
    fn migration_from_old_files() {
        let home = temp_home("migrate");
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/migrate");
        std::fs::create_dir_all(home.join("config")).unwrap();
        for f in ["player.toml", "voice.toml"] {
            std::fs::copy(data.join("config").join(f), home.join("config").join(f)).unwrap();
        }
        std::fs::copy(data.join("writer.toml"), home.join("writer.toml")).unwrap();
        // Old [writer] repos: two local clones of sansara (origin on GitHub) and a non-GitHub one.
        let a = home.join("src/sansara");
        let b = home.join("src/sansara-2");
        let c = home.join("src/local-only");
        git_repo(&a, "git@github.com:HealthSamurai/sansara.git");
        git_repo(&b, "https://github.com/healthsamurai/sansara");
        git_repo(&c, "https://example.org/x/local-only.git");
        let old_writer = std::fs::read_to_string(data.join("config/writer.toml"))
            .unwrap()
            .replace("@A@", &a.display().to_string())
            .replace("@B@", &b.display().to_string())
            .replace("@C@", &c.display().to_string());
        std::fs::write(home.join("config/writer.toml"), old_writer).unwrap();

        let got = ensure(&home).unwrap();
        let Ensured::Migrated(from) = got else {
            panic!("{got:?}")
        };
        assert_eq!(from.len(), 4);
        for f in [
            "config/player.toml",
            "config/writer.toml",
            "writer.toml",
            "config/voice.toml",
        ] {
            assert!(!home.join(f).exists(), "{f}");
            assert!(home.join(format!("{f}.migrated")).exists(), "{f}.migrated");
        }
        let text = std::fs::read_to_string(config_path(&home)).unwrap();
        println!("{text}");
        assert!(text.starts_with(HEADER));
        let t: toml::Table = toml::from_str(&text).unwrap();
        let fx: toml::Table = toml::from_str(&std::fs::read_to_string(fixture()).unwrap()).unwrap();
        // Same tables as the contract fixture.
        let keys = |t: &toml::Table| t.keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&t), keys(&fx));
        assert_eq!(t["player"]["hiss"], fx["player"]["hiss"]);
        assert_eq!(t["writer"]["languages"], fx["writer"]["languages"]);
        assert!(t["writer"].get("repos").unwrap().is_array());
        let repos = t["writer"]["repos"].as_array().unwrap();
        assert_eq!(repos[0]["github"].as_str(), Some("HealthSamurai/sansara"));
        assert_eq!(
            repos[0]["paths"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap())
                .collect::<Vec<_>>(),
            [a.to_str().unwrap(), b.to_str().unwrap()]
        );
        assert_eq!(repos[1]["github"].as_str(), Some("atomic-ehr/codegen"));
        assert!(repos[1].get("paths").is_none());
        assert!(repos[2].get("github").is_none());
        assert_eq!(repos[2]["paths"][0].as_str(), Some(c.to_str().unwrap()));
        let src = t["writer"]["sources"].as_table().unwrap();
        assert_eq!(
            src["github"]["orgs"],
            fx["writer"]["sources"]["github"]["orgs"]
        );
        assert!(src["github"].get("repos").is_none());
        assert_eq!(src["blog"], fx["writer"]["sources"]["blog"]);
        assert!(src.get("version").is_none());
        // The old voice values are live, the rest commented-out defaults, all with comments.
        assert!(text.contains("\nspeed = 1.2\n"));
        assert!(text.contains("\n# bake_effect = true\n"));
        let w = Watched::new(config_path(&home));
        assert_eq!((w.config.speed, w.config.voice.as_str()), (1.2, "D"));
        // A second start finds the file and changes nothing.
        let before = std::fs::read_to_string(config_path(&home)).unwrap();
        assert_eq!(ensure(&home).unwrap(), Ensured::Present);
        assert_eq!(std::fs::read_to_string(config_path(&home)).unwrap(), before);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn nothing_to_migrate_creates_nothing() {
        let home = temp_home("none");
        assert_eq!(ensure(&home).unwrap(), Ensured::Absent);
        assert!(!config_path(&home).exists());
        let w = Watched::open(&home);
        assert_eq!((w.config, w.note), (Config::default(), None));
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// Many programs migrating at once: exactly one wins, nobody overwrites, all read the same.
    #[test]
    fn migration_is_race_safe() {
        for round in 0..5 {
            let home = temp_home(&format!("race{round}"));
            std::fs::create_dir_all(home.join("config")).unwrap();
            std::fs::write(home.join("config/voice.toml"), "speed = 1.1\n").unwrap();
            let barrier = Arc::new(std::sync::Barrier::new(8));
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let (h, b) = (home.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        b.wait();
                        let e = ensure(&h).unwrap();
                        (e, Watched::new(config_path(&h)).config.speed)
                    })
                })
                .collect();
            let res: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            let won = res
                .iter()
                .filter(|(e, _)| matches!(e, Ensured::Migrated(_)))
                .count();
            assert_eq!(won, 1, "{res:?}");
            assert!(res.iter().all(|(_, s)| *s == 1.1), "{res:?}");
            let leftovers: Vec<_> = std::fs::read_dir(&home)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.ends_with(".tmp"))
                .collect();
            assert!(leftovers.is_empty(), "{leftovers:?}");
            std::fs::remove_dir_all(&home).unwrap();
        }
    }

    #[test]
    fn existing_config_toml_is_never_touched() {
        let home = temp_home("keep");
        std::fs::create_dir_all(home.join("config")).unwrap();
        std::fs::write(home.join("config/voice.toml"), "speed = 1.1\n").unwrap();
        std::fs::write(config_path(&home), "# mine\n[voice]\nspeed = 0.9\n").unwrap();
        assert_eq!(ensure(&home).unwrap(), Ensured::Present);
        assert_eq!(
            std::fs::read_to_string(config_path(&home)).unwrap(),
            "# mine\n[voice]\nspeed = 0.9\n"
        );
        assert!(home.join("config/voice.toml").exists());
        assert_eq!(Watched::open(&home).config.speed, 0.9);
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// The watch loop's 1 s refresher picks up an editor that writes in place and one that
    /// writes a new file and renames it over; a bad edit keeps the old values and is reported.
    #[test]
    fn live_reload_within_a_second() {
        let home = temp_home("live");
        let path = config_path(&home);
        std::fs::write(&path, "[player]\nhiss = 0.5\n\n[voice]\nspeed = 1.1\n").unwrap();
        let w = Arc::new(Mutex::new(Watched::new(path.clone())));
        assert_eq!(w.lock().unwrap().config.speed, 1.1);
        let changes = Arc::new(Mutex::new(0));
        let c2 = changes.clone();
        spawn_refresher(w.clone(), RELOAD_EVERY, move |_| *c2.lock().unwrap() += 1);
        let speed = || w.lock().unwrap().config.speed;

        // 1. In place (vim with backupcopy=yes, nano): same inode, new content.
        std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .unwrap()
            .write_all(b"[player]\nhiss = 0.5\n\n[voice]\nspeed = 1.2\n")
            .unwrap();
        let t = within(Duration::from_millis(1600), || speed() == 1.2).expect("in-place edit");
        println!("in-place edit applied after {t:?}");

        // 2. Write a new file and rename it over (VS Code, the TUI).
        let tmp = home.join("config.toml.tmp");
        std::fs::write(
            &tmp,
            "[player]\nhiss = 0.5\n\n[voice]\nspeed = 0.95\nstings = false\n",
        )
        .unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        let t = within(Duration::from_millis(1600), || speed() == 0.95).expect("rename edit");
        println!("rename edit applied after {t:?}");
        assert!(!w.lock().unwrap().config.stings);

        // 3. A broken file: last good values stay, the error is reported.
        std::fs::write(&path, "[voice]\nspeed = = 1.3\n").unwrap();
        let note = || w.lock().unwrap().note.clone().unwrap_or_default();
        within(Duration::from_millis(1600), || note().contains("line 2")).expect("error noted");
        println!("{}", note());
        assert_eq!(speed(), 0.95);
        assert!(!w.lock().unwrap().config.stings);

        // 4. A bad value: that key keeps its last good value, the others apply.
        std::fs::write(&path, "[voice]\nspeed = 7\nvoice = \"D\"\nstings = false\n").unwrap();
        within(Duration::from_millis(1600), || {
            w.lock().unwrap().config.voice == "D"
        })
        .expect("partial");
        assert_eq!(speed(), 0.95);
        assert!(note().contains("speed = 7 is out of range"), "{}", note());

        // 5. Fixed: applied, the note says when.
        std::fs::write(&path, "[voice]\nspeed = 1.25\n").unwrap();
        within(Duration::from_millis(1600), || speed() == 1.25).expect("fixed");
        assert!(note().starts_with("config.toml: reloaded "), "{}", note());
        assert!(*changes.lock().unwrap() >= 5);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
