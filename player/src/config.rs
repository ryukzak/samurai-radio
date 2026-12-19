//! `$RADIO_HOME/config.toml`: one file, one table per program
//! (contracts/README.md "Settings (v1)"). The player reads `[player]`,
//! and its settings screen writes `[player]`, `[writer]` and `[voice]`.
//!
//! - Writing is a format-preserving edit: only the keys that changed are
//!   touched, in place; comments, key order and the other tables stay as
//!   they are (toml_edit for a value in place, line edits for the rest).
//!   A key set for the first time takes the place of its commented-out
//!   default (`# hiss = 0.35` → `hiss = 0.5`), else it is added with a
//!   comment from the descriptor. A key back to its default becomes a
//!   commented-out default again. Saved tmp + rename.
//! - Self-documenting: every key gets `# <label>: <help> (<range>, default
//!   <d>)` above it. A created (or migrated) file lists every setting of
//!   each table it knows: changed ones live, the rest as commented-out
//!   defaults.
//! - Migration: when `config.toml` is missing, it is made from the old
//!   `config/<track>.toml` files and the top-level `writer.toml` (repos
//!   into `[[writer.repos]]`, the other tables under `[writer.sources]`),
//!   which are then renamed `*.migrated`. Race-safe: the new file is
//!   linked into place (fails if it exists), so of two programs starting
//!   at once one creates it and the other reads it.
//! - [`Watch`]: a running program looks at the file's mtime and size once
//!   a second and reloads what changed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result, bail};

use crate::settings::{Descriptor, Kind, Setting, SettingValue};

/// The file's name under `$RADIO_HOME`.
pub const FILE: &str = "config.toml";

/// The header of a created file.
pub const HEADER: &str = "# Samurai Radio settings: one table per program. Edit by hand or from the TUI (s).\n\
# Running programs pick up changes within a second. Missing keys use the defaults.\n";

/// `$RADIO_HOME/config.toml`.
pub fn path() -> PathBuf {
    crate::home::radio_home().join(FILE)
}

/// A track's table from the file's text (empty when absent). Dotted
/// settings (`a.b`) live in sub-tables, as in TOML.
pub fn track_table(text: &str, track: &str) -> Result<toml::Table> {
    let all: toml::Table = text.parse().context("not valid TOML")?;
    match all.get(track) {
        None => Ok(toml::Table::new()),
        Some(toml::Value::Table(t)) => Ok(t.clone()),
        Some(_) => bail!("config.toml: [{track}] is not a table"),
    }
}

/// Reads a track's table from the file (a missing file: empty).
pub fn read_track(path: &Path, track: &str) -> Result<toml::Table> {
    match std::fs::read_to_string(path) {
        Ok(text) => track_table(&text, track),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// `$RADIO_HOME/config.toml` (one file for every track; each reads its
/// own table).
pub fn config_path(_track: &str) -> PathBuf {
    path()
}

/// A track's table of `config.toml` (unknown keys included).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub path: PathBuf,
    pub track: String,
    pub table: toml::Table,
}

impl Config {
    /// Reads the track's table; a missing file or table is empty (all
    /// defaults). A broken file is an error (it is not overwritten
    /// blindly).
    pub fn load(path: &Path, track: &str) -> Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            track: track.to_string(),
            table: read_track(path, track)?,
        })
    }

    fn raw(&self, key: &str) -> Option<&toml::Value> {
        match key.split_once('.') {
            Some((table, key)) => self.table.get(table)?.as_table()?.get(key),
            None => self.table.get(key),
        }
    }

    /// The setting's value: the file's if it fits, else the default.
    pub fn value(&self, setting: &Setting) -> SettingValue {
        self.raw(&setting.key)
            .and_then(|v| setting.read_toml(v))
            .unwrap_or_else(|| setting.default_value())
    }

    /// True if the file sets this key (to a fitting value).
    pub fn is_set(&self, setting: &Setting) -> bool {
        self.raw(&setting.key)
            .and_then(|v| setting.read_toml(v))
            .is_some()
    }

    pub fn set(&mut self, setting: &Setting, value: &SettingValue) {
        let value = setting.to_toml(value);
        match setting.key.split_once('.') {
            Some((table, key)) => {
                let entry = self
                    .table
                    .entry(table.to_string())
                    .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                if !entry.is_table() {
                    *entry = toml::Value::Table(toml::Table::new());
                }
                if let toml::Value::Table(t) = entry {
                    t.insert(key.to_string(), value);
                }
            }
            None => {
                self.table.insert(setting.key.clone(), value);
            }
        }
    }

    /// Forgets the key: the default applies again.
    pub fn reset(&mut self, setting: &Setting) {
        match setting.key.split_once('.') {
            Some((table, key)) => {
                if let Some(toml::Value::Table(t)) = self.table.get_mut(table) {
                    t.remove(key);
                    if t.is_empty() {
                        self.table.remove(table);
                    }
                }
            }
            None => {
                self.table.remove(&setting.key);
            }
        }
    }

    /// Writes the track's changed keys into the file (format-preserving,
    /// tmp + rename).
    pub fn save(&self) -> Result<()> {
        save_track(&self.path, &self.track, None, &self.table)
    }

    /// Like [`Config::save`], with comments from the descriptor for keys
    /// set for the first time.
    pub fn save_with(&self, d: &Descriptor) -> Result<()> {
        save_track(&self.path, &self.track, Some(d), &self.table)
    }
}

/// `# Hiss: pink hiss under the voice (0 to 1, default 0.35).`
pub fn comment(s: &Setting) -> String {
    let unit = s
        .unit
        .as_deref()
        .map(|u| format!(" {u}"))
        .unwrap_or_default();
    let range = match s.kind {
        Kind::Number => match (s.min, s.max) {
            (Some(a), Some(b)) => Some(format!("{} to {}{unit}", num(a), num(b))),
            (Some(a), None) => Some(format!("from {}{unit}", num(a))),
            (None, Some(b)) => Some(format!("up to {}{unit}", num(b))),
            (None, None) => None,
        },
        Kind::Choice => s.choices.as_ref().map(|c| c.join(" | ")),
        Kind::Bool | Kind::Text => None,
    };
    let default = default_text(s);
    let help = s.help.trim().trim_end_matches('.');
    let paren = match range {
        Some(r) => format!("{r}, default {default}"),
        None => format!("default {default}"),
    };
    format!("# {}: {help} ({paren}).", s.label)
}

fn num(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The default as TOML text: `0.35`, `true`, `"ru,es"`.
pub fn default_text(s: &Setting) -> String {
    json_to_toml(&s.default)
        .map(|v| v.to_string())
        .unwrap_or_else(|| s.default.to_string())
}

fn json_to_toml(j: &serde_json::Value) -> Option<toml::Value> {
    Some(match j {
        serde_json::Value::Bool(b) => toml::Value::Boolean(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => toml::Value::Integer(i),
            None => toml::Value::Float(n.as_f64()?),
        },
        serde_json::Value::String(s) => toml::Value::String(s.clone()),
        _ => return None,
    })
}

/// `[player]` or `[player.sub]`: the header line for a table path.
fn header(path: &[&str]) -> String {
    format!("[{}]", path.join("."))
}

/// The line range of table `path`'s own lines (after its header, up to
/// the next header), if the table has a header.
fn section(lines: &[String], path: &[&str]) -> Option<(usize, usize)> {
    let want = header(path);
    let start = lines
        .iter()
        .position(|l| l.split('#').next().unwrap_or("").trim() == want)?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);
    Some((start + 1, end))
}

/// True for `key = ...` (the live line of `key`).
fn is_live(line: &str, key: &str) -> bool {
    let t = line.trim_start();
    t.strip_prefix(key)
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// True for `# key = ...` (a commented-out value of `key`).
fn is_commented(line: &str, key: &str) -> bool {
    let t = line.trim_start();
    t.strip_prefix('#').is_some_and(|rest| is_live(rest, key))
}

/// `key = value`, keeping the line's indent and trailing comment.
fn replace_value(line: &str, key: &str, value: &toml::Value) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = line
        .trim_start()
        .parse()
        .with_context(|| format!("cannot edit `{}`", line.trim()))?;
    let new: toml_edit::Value = value.to_string().parse().context("a value as TOML")?;
    let item = doc.get_mut(key).context("the key")?;
    let old = item.as_value_mut().context("a value")?;
    let decor = old.decor().clone();
    *old = new;
    *old.decor_mut() = decor;
    let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    Ok(format!("{indent}{}", doc.to_string().trim_end()))
}

/// Sets, adds or resets one key of table `path` in the lines.
fn edit_key(
    lines: &mut Vec<String>,
    path: &[&str],
    key: &str,
    value: Option<&toml::Value>,
    setting: Option<&Setting>,
) -> Result<()> {
    let (start, end) = match section(lines, path) {
        Some(r) => r,
        None => {
            if value.is_none() {
                return Ok(());
            }
            // A new table at the end (after a blank line).
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(header(path));
            (lines.len(), lines.len())
        }
    };
    let live = (start..end).find(|&i| is_live(&lines[i], key));
    match (value, live) {
        (Some(v), Some(i)) => lines[i] = replace_value(&lines[i], key, v)?,
        (Some(v), None) => {
            let line = format!("{key} = {v}");
            match (start..end).find(|&i| is_commented(&lines[i], key)) {
                // Its commented-out default becomes live (the comment above stays).
                Some(i) => lines[i] = line,
                None => {
                    // At the end of the table (before blank lines), with its comment.
                    let mut at = end;
                    while at > start && lines[at - 1].trim().is_empty() {
                        at -= 1;
                    }
                    let mut add = vec![];
                    if let Some(s) = setting {
                        add.push(comment(s));
                    }
                    add.push(line);
                    for (k, l) in add.into_iter().enumerate() {
                        lines.insert(at + k, l);
                    }
                }
            }
        }
        (None, Some(i)) => match setting {
            // Back to the default: a commented-out default again.
            Some(s) => lines[i] = format!("# {key} = {}", default_text(s)),
            None => {
                lines.remove(i);
            }
        },
        (None, None) => {}
    }
    Ok(())
}

/// The file's text with `track`'s table changed from `old` to `new`:
/// only the keys that differ are touched. Every other table must come
/// out the same (checked).
pub fn edit_track(
    text: &str,
    track: &str,
    descriptor: Option<&Descriptor>,
    old: &toml::Table,
    new: &toml::Table,
) -> Result<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let setting = |key: &str| descriptor.and_then(|d| d.get(key));
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    for key in keys {
        let (o, n) = (old.get(key.as_str()), new.get(key.as_str()));
        if o == n {
            continue;
        }
        match (o, n) {
            // A sub-table (dotted settings): its keys one by one.
            (_, Some(toml::Value::Table(nt))) | (Some(toml::Value::Table(nt)), None)
                if n.is_none_or(|v| v.is_table()) =>
            {
                let empty = toml::Table::new();
                let ot = o.and_then(|v| v.as_table()).unwrap_or(&empty);
                let nt = if n.is_some() { nt } else { &empty };
                let sub: BTreeSet<&String> = ot.keys().chain(nt.keys()).collect();
                for k in sub {
                    if ot.get(k.as_str()) != nt.get(k.as_str()) {
                        let full = format!("{key}.{k}");
                        edit_key(
                            &mut lines,
                            &[track, key],
                            k,
                            nt.get(k.as_str()),
                            setting(&full),
                        )?;
                    }
                }
            }
            _ => edit_key(&mut lines, &[track], key, n, setting(key))?,
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    // The result must parse, give `new` for the track and leave the rest.
    let before: toml::Table = if text.trim().is_empty() {
        toml::Table::new()
    } else {
        text.parse().context("config.toml is not valid TOML")?
    };
    let after: toml::Table = out.parse().context("the edit broke config.toml")?;
    for (k, v) in &before {
        if k != track && after.get(k) != Some(v) {
            bail!("the edit would change [{k}]");
        }
    }
    let got = after
        .get(track)
        .and_then(|v| v.as_table())
        .cloned()
        .unwrap_or_default();
    if got != *new {
        bail!("the edit did not give the new [{track}] values");
    }
    Ok(out)
}

/// Writes `bytes` to `path` through a tmp file of this process (another
/// program may be writing the same file).
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("toml.{}-{n}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("cannot write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
}

/// Saves `track`'s new table into the file (format-preserving).
pub fn save_track(
    path: &Path,
    track: &str,
    descriptor: Option<&Descriptor>,
    new: &toml::Table,
) -> Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let old = if text.trim().is_empty() {
        toml::Table::new()
    } else {
        track_table(&text, track)?
    };
    let out = edit_track(&text, track, descriptor, &old, new)?;
    write_file(path, out.as_bytes())
}

/// One table's lines for a created file: every setting of the
/// descriptor, set ones live, the rest commented-out defaults, each with
/// its comment; then keys the descriptor does not know.
fn table_lines(track: &str, d: Option<&Descriptor>, values: &toml::Table) -> Vec<String> {
    let mut out = vec![format!("[{track}]")];
    let mut known = BTreeSet::new();
    let mut subs: Vec<(String, Vec<String>)> = vec![];
    if let Some(d) = d {
        for s in &d.settings {
            known.insert(s.key.clone());
            let (path, key) = match s.key.split_once('.') {
                Some((t, k)) => (Some(t.to_string()), k.to_string()),
                None => (None, s.key.clone()),
            };
            let value = match &path {
                Some(t) => values
                    .get(t)
                    .and_then(|v| v.as_table())
                    .and_then(|t| t.get(&key)),
                None => values.get(&key),
            };
            let default = json_to_toml(&s.default);
            let lines = vec![
                comment(s),
                match value {
                    Some(v) if Some(v) != default.as_ref() => format!("{key} = {v}"),
                    _ => format!("# {key} = {}", default_text(s)),
                },
            ];
            match path {
                None => out.extend(lines),
                Some(t) => match subs.iter_mut().find(|(n, _)| *n == t) {
                    Some((_, l)) => l.extend(lines),
                    None => subs.push((t, lines)),
                },
            }
        }
    }
    // Values the descriptor does not know (or no descriptor): as they are.
    let mut extra = toml::Table::new();
    for (k, v) in values {
        if v.is_table()
            || v.as_array()
                .is_some_and(|a| a.iter().all(|x| x.is_table()) && !a.is_empty())
        {
            continue;
        }
        if !known.contains(k) {
            extra.insert(k.clone(), v.clone());
        }
    }
    if !extra.is_empty() {
        if d.is_some() {
            out.push("# (not in this program's settings list)".into());
        }
        out.extend(
            toml::to_string(&extra)
                .unwrap_or_default()
                .lines()
                .map(str::to_string),
        );
    }
    for (t, lines) in subs {
        out.push(String::new());
        out.push(format!("[{track}.{t}]"));
        out.extend(lines);
    }
    // Sub-tables and arrays of tables the descriptor does not describe.
    let mut rest = toml::Table::new();
    for (k, v) in values {
        let described = d.is_some_and(|d| {
            d.settings
                .iter()
                .any(|s| s.key.starts_with(&format!("{k}.")))
        });
        let nested = v.is_table()
            || v.as_array()
                .is_some_and(|a| !a.is_empty() && a.iter().all(|x| x.is_table()));
        if nested && !described {
            rest.insert(k.clone(), v.clone());
        }
    }
    if !rest.is_empty() {
        let mut wrap = toml::Table::new();
        wrap.insert(track.to_string(), toml::Value::Table(rest));
        let text = toml::to_string(&wrap).unwrap_or_default();
        // toml writes `[track]` first when it has plain keys; it has none.
        for l in text.lines() {
            if l.trim() == format!("[{track}]") {
                continue;
            }
            if l.starts_with('[') {
                out.push(String::new());
            }
            out.push(l.to_string());
        }
    }
    out
}

/// A whole new file: the header, then one table per track (every
/// setting listed when the track's descriptor is known).
pub fn render(tracks: &[(&str, Option<&Descriptor>, toml::Table)]) -> String {
    let mut out = String::from(HEADER);
    for (track, d, values) in tracks {
        out.push('\n');
        for l in table_lines(track, *d, values) {
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}

/// What the old files held, per track (writer: with `repos` and
/// `sources` already in the new shape), and the files read.
pub fn migrate_sources(home: &Path) -> (Vec<(String, toml::Table)>, Vec<PathBuf>) {
    let mut used = vec![];
    let mut read = |p: PathBuf| -> toml::Table {
        match std::fs::read_to_string(&p)
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
        {
            Some(t) => {
                used.push(p);
                t
            }
            None => toml::Table::new(),
        }
    };
    let player = read(home.join("config/player.toml"));
    let voice = read(home.join("config/voice.toml"));
    let mut writer = read(home.join("config/writer.toml"));
    let sources = read(home.join("writer.toml"));
    // [[writer.repos]]: GitHub repos from writer.toml's github.repos, local
    // paths from the old [writer] repos, joined when a folder's origin is
    // that GitHub repo.
    let mut repos: Vec<toml::Table> = vec![];
    let mut sources = sources;
    if let Some(toml::Value::Table(gh)) = sources.get_mut("github")
        && let Some(toml::Value::Array(list)) = gh.remove("repos")
    {
        for r in list {
            if let Some(name) = r.as_str() {
                let mut t = toml::Table::new();
                t.insert("github".into(), toml::Value::String(name.to_string()));
                repos.push(t);
            }
        }
    }
    let local: Vec<String> = match writer.remove("repos") {
        Some(toml::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(toml::Value::String(s)) => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        _ => vec![],
    };
    for p in local {
        let gh = github_of(&expand(&p));
        let joined = gh.as_ref().and_then(|g| {
            repos.iter_mut().find(|t| {
                t.get("github")
                    .and_then(|v| v.as_str())
                    .is_some_and(|x| x.eq_ignore_ascii_case(g))
            })
        });
        let entry = match joined {
            Some(t) => t,
            None => {
                let mut t = toml::Table::new();
                if let Some(g) = &gh {
                    t.insert("github".into(), toml::Value::String(g.clone()));
                }
                repos.push(t);
                repos.last_mut().expect("just pushed")
            }
        };
        let paths = entry
            .entry("paths")
            .or_insert_with(|| toml::Value::Array(vec![]));
        if let toml::Value::Array(a) = paths {
            a.push(toml::Value::String(p));
        }
    }
    if !repos.is_empty() {
        writer.insert(
            "repos".into(),
            toml::Value::Array(repos.into_iter().map(toml::Value::Table).collect()),
        );
    }
    if !sources.is_empty() {
        writer.insert("sources".into(), toml::Value::Table(sources));
    }
    (
        vec![
            ("player".into(), player),
            ("writer".into(), writer),
            ("voice".into(), voice),
        ],
        used,
    )
}

#[cfg(test)]
thread_local! {
    /// Tests point `~` at a temp folder (per thread: tests run in parallel).
    pub static TEST_HOME: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The home folder `~` stands for.
fn home() -> PathBuf {
    #[cfg(test)]
    if let Some(h) = TEST_HOME.with(|h| h.borrow().clone()) {
        return h;
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// `~/x` → `$HOME/x`.
pub fn expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(p),
    }
}

/// "owner/name" when the folder's `origin` remote is on GitHub.
pub fn github_of(dir: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["remote", "get-url", "origin"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let rest = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.strip_prefix("https://github.com/"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))?;
    let name = rest.trim_end_matches('/').trim_end_matches(".git");
    (name.split('/').count() == 2).then(|| name.to_string())
}

/// What [`ensure`] did.
#[derive(Debug, PartialEq)]
pub enum Ensured {
    /// The file was there.
    Exists,
    /// This program created it (from these old files).
    Created(Vec<PathBuf>),
    /// Another program created it first.
    Raced,
}

/// Makes sure `config.toml` exists: when it does not, it is created from
/// the old files (see [`migrate_sources`]) with every known setting
/// listed, linked into place only if still missing, and the old files
/// renamed `*.migrated`.
pub fn ensure(home: &Path, descriptors: &[&Descriptor]) -> Result<Ensured> {
    let path = home.join(FILE);
    if path.exists() {
        return Ok(Ensured::Exists);
    }
    let (tables, used) = migrate_sources(home);
    let tracks: Vec<(&str, Option<&Descriptor>, toml::Table)> = tables
        .iter()
        .map(|(t, v)| {
            let d = descriptors.iter().find(|d| d.track == *t).copied();
            (t.as_str(), d, v.clone())
        })
        .collect();
    let mut text = render(&tracks);
    if !used.is_empty() {
        let names: Vec<String> = used
            .iter()
            .map(|p| p.strip_prefix(home).unwrap_or(p).display().to_string())
            .collect();
        text = text.replacen(
            HEADER,
            &format!(
                "{HEADER}# Made from {} (renamed *.migrated).\n",
                names.join(", ")
            ),
            1,
        );
    }
    // The values must read back as they were.
    let back: toml::Table = text.parse().context("the new config.toml does not parse")?;
    for (t, v) in &tables {
        let got = back
            .get(t)
            .and_then(|x| x.as_table())
            .cloned()
            .unwrap_or_default();
        if got != *v {
            bail!("migration lost values of [{t}]");
        }
    }
    std::fs::create_dir_all(home)?;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = home.join(format!("{FILE}.{}-{n}.new", std::process::id()));
    std::fs::write(&tmp, &text).with_context(|| format!("cannot write {}", tmp.display()))?;
    // link(2) fails when the target exists: only one program creates it.
    let linked = std::fs::hard_link(&tmp, &path);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            for p in &used {
                let mut to = p.as_os_str().to_owned();
                to.push(".migrated");
                let _ = std::fs::rename(p, PathBuf::from(to));
            }
            Ok(Ensured::Created(used))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(Ensured::Raced),
        Err(e) => Err(e).with_context(|| format!("cannot create {}", path.display())),
    }
}

/// Notices when the file changes: its mtime and size, looked at by
/// [`Watch::poll`] (the TUI calls it once a second).
#[derive(Debug)]
pub struct Watch {
    pub path: PathBuf,
    seen: Option<(SystemTime, u64)>,
}

impl Watch {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            seen: stamp(path),
        }
    }

    /// True once each time the file differs from the last look.
    pub fn poll(&mut self) -> bool {
        let now = stamp(&self.path);
        let changed = now != self.seen;
        self.seen = now;
        changed
    }

    /// Forget a change we made ourselves.
    pub fn ours(&mut self) {
        self.seen = stamp(&self.path);
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Checks a track's table against its descriptor: the keys it does not
/// know (warnings) and the values that do not fit (type or range),
/// as "key: why".
pub fn problems(d: &Descriptor, table: &toml::Table) -> (Vec<String>, Vec<String>) {
    let mut unknown = vec![];
    let mut bad = vec![];
    for (k, v) in table {
        // Tables the writer reads itself (`[[writer.repos]]`,
        // `[writer.sources.*]`, ...): not settings, never "unknown".
        if OWNED_TABLES.contains(&k.as_str())
            && matches!(v, toml::Value::Table(_) | toml::Value::Array(_))
        {
            continue;
        }
        match v {
            toml::Value::Table(t)
                if d.settings
                    .iter()
                    .any(|s| s.key.starts_with(&format!("{k}."))) =>
            {
                for (k2, v2) in t {
                    let full = format!("{k}.{k2}");
                    match d.get(&full) {
                        None => unknown.push(full),
                        Some(s) => {
                            if let Some(why) = misfit(s, v2) {
                                bad.push(format!("{full}: {why}"));
                            }
                        }
                    }
                }
            }
            _ => match d.get(k) {
                None => unknown.push(k.clone()),
                Some(s) => {
                    if let Some(why) = misfit(s, v) {
                        bad.push(format!("{k}: {why}"));
                    }
                }
            },
        }
    }
    (unknown, bad)
}

/// Tables and arrays of tables inside a track's section that its own
/// program reads (the writer's repos list, sources, calendar, desk,
/// people), not described as settings.
pub const OWNED_TABLES: &[&str] = &["repos", "sources", "calendar", "desk", "people"];

/// Why a value does not fit its setting, if it does not.
pub fn misfit(s: &Setting, v: &toml::Value) -> Option<String> {
    let n = match (s.kind, v) {
        (Kind::Number, toml::Value::Float(f)) => Some(*f),
        (Kind::Number, toml::Value::Integer(i)) => Some(*i as f64),
        (Kind::Number, _) => return Some(format!("{v} is not a number")),
        (Kind::Bool, toml::Value::Boolean(_)) => None,
        (Kind::Bool, _) => return Some(format!("{v} is not true or false")),
        (Kind::Text, toml::Value::String(_)) => None,
        (Kind::Text, _) => return Some(format!("{v} is not a text")),
        (Kind::Choice, toml::Value::String(c)) => {
            let choices = s.choices.clone().unwrap_or_default();
            if choices.iter().any(|x| x == c) {
                None
            } else {
                return Some(format!("{v} is not one of {}", choices.join(", ")));
            }
        }
        (Kind::Choice, _) => return Some(format!("{v} is not a text")),
    };
    let n = n?;
    if !n.is_finite() {
        return Some("not a finite number".into());
    }
    if s.min.is_some_and(|m| n < m) || s.max.is_some_and(|m| n > m) {
        return Some(format!(
            "{} is out of range ({} to {})",
            num(n),
            s.min.map(num).unwrap_or_else(|| "-".into()),
            s.max.map(num).unwrap_or_else(|| "-".into())
        ));
    }
    None
}

/// The folders a repos path names: `~/` is the home folder, and `*` / `?`
/// in the last part match names in its parent (sorted).
pub fn expand_path(p: &str) -> Vec<PathBuf> {
    let p = match p.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None if p == "~" => home(),
        None => PathBuf::from(p),
    };
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !name.contains(['*', '?']) {
        return if p.is_dir() { vec![p] } else { vec![] };
    }
    let Some(parent) = p.parent() else {
        return vec![];
    };
    let mut out: Vec<PathBuf> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| wildcard(&name, &e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

/// `*` (any run) and `?` (one character) matching.
fn wildcard(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// One entry of `[[writer.repos]]`: a GitHub repo, its local clones, or
/// both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repo {
    pub github: Option<String>,
    pub paths: Vec<String>,
}

impl Repo {
    /// The entries of the writer's table (`repos`).
    pub fn list(writer: &toml::Table) -> Vec<Repo> {
        let Some(toml::Value::Array(a)) = writer.get("repos") else {
            return vec![];
        };
        a.iter()
            .filter_map(|v| v.as_table())
            .map(|t| Repo {
                github: t.get("github").and_then(|v| v.as_str()).map(str::to_string),
                paths: match t.get("paths") {
                    Some(toml::Value::Array(p)) => p
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect(),
                    Some(toml::Value::String(p)) => vec![p.clone()],
                    _ => vec![],
                },
            })
            .collect()
    }

    /// `owner/name: ~/src/a, ~/src/b-*` (the text the editor shows).
    pub fn text(&self) -> String {
        match (&self.github, self.paths.is_empty()) {
            (Some(g), true) => g.clone(),
            (Some(g), false) => format!("{g}: {}", self.paths.join(", ")),
            (None, _) => format!(": {}", self.paths.join(", ")),
        }
    }

    /// Checks the local paths (`~` and `*`/`?` in the last part expanded):
    /// Ok("2 git clones") when every path finds at least one git repo,
    /// Err("not a git repo: ~/src/x") for the first that does not. Ok("")
    /// for a GitHub-only entry.
    pub fn check(&self) -> std::result::Result<String, String> {
        let mut found = 0;
        for p in &self.paths {
            let hits = expand_path(p);
            if hits.is_empty() {
                return Err(format!("nothing at {p}"));
            }
            let git: Vec<&PathBuf> = hits.iter().filter(|h| h.join(".git").exists()).collect();
            if git.is_empty() {
                return Err(format!("not a git repo: {p}"));
            }
            found += git.len();
        }
        Ok(match found {
            0 => String::new(),
            1 => "git repo ✓".into(),
            n => format!("{n} git clones ✓"),
        })
    }

    /// Reads [`Repo::text`] back: `owner/name`, `owner/name: paths`,
    /// `: paths`, or just paths (they start with `/`, `~` or `.`). None
    /// when empty or when the GitHub name is not `owner/name`.
    pub fn parse(text: &str) -> Result<Option<Repo>> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let is_path = |t: &str| t.starts_with(['/', '~', '.']);
        let (github, paths) = match text.split_once(':') {
            Some((g, p)) if !is_path(g.trim()) => (g.trim(), p),
            _ if is_path(text) => ("", text),
            _ => (text, ""),
        };
        let github = github.trim();
        let paths: Vec<String> = paths
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if !github.is_empty() {
            let parts: Vec<&str> = github.split('/').collect();
            if parts.len() != 2
                || parts
                    .iter()
                    .any(|p| p.is_empty() || p.contains(char::is_whitespace))
            {
                bail!("\"{github}\" is not owner/name");
            }
        }
        if github.is_empty() && paths.is_empty() {
            return Ok(None);
        }
        Ok(Some(Repo {
            github: (!github.is_empty()).then(|| github.to_string()),
            paths,
        }))
    }
}

/// Changes `[[writer.repos]]` entry `index` (index = the count: a new
/// entry at the end; None: removed), format-preserving: the other entries,
/// comments and tables stay as they are.
pub fn edit_repo(text: &str, index: usize, repo: Option<&Repo>) -> Result<String> {
    use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};
    let mut doc: DocumentMut = text.parse().context("config.toml is not valid TOML")?;
    if doc.get("writer").is_none() {
        let mut t = Table::new();
        t.set_implicit(true);
        doc.insert("writer", Item::Table(t));
    }
    let writer = doc["writer"]
        .as_table_mut()
        .context("[writer] is not a table")?;
    if writer.get("repos").is_none() {
        writer.insert("repos", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let aot = writer["repos"]
        .as_array_of_tables_mut()
        .context("writer.repos is not a list of [[writer.repos]]")?;
    let count = aot.len();
    match repo {
        None if index < count => {
            aot.remove(index);
        }
        None => bail!("no repo {index}"),
        Some(r) => {
            if index > count {
                bail!("no repo {index}");
            }
            if index == count {
                aot.push(Table::new());
            }
            let t = aot.get_mut(index).context("the entry")?;
            let set = |t: &mut Table, key: &str, v: Option<toml_edit::Value>| match v {
                None => {
                    t.remove(key);
                }
                Some(mut v) => match t.get_mut(key).and_then(|i| i.as_value_mut()) {
                    Some(old) => {
                        let same = old.to_string().trim() == v.to_string().trim();
                        if !same {
                            *v.decor_mut() = old.decor().clone();
                            *old = v;
                        }
                    }
                    None => {
                        t.insert(key, value(v));
                    }
                },
            };
            set(t, "github", r.github.as_deref().map(|g| g.into()));
            let paths = (!r.paths.is_empty()).then(|| {
                let mut a = Array::new();
                for p in &r.paths {
                    a.push(p.as_str());
                }
                toml_edit::Value::Array(a)
            });
            set(t, "paths", paths);
        }
    }
    let out = doc.to_string();
    // Nothing but writer.repos may change.
    let strip = |t: &str| -> Result<toml::Table> {
        let mut all: toml::Table = if t.trim().is_empty() {
            toml::Table::new()
        } else {
            t.parse()?
        };
        if let Some(toml::Value::Table(w)) = all.get_mut("writer") {
            w.remove("repos");
            if w.is_empty() {
                all.remove("writer");
            }
        }
        Ok(all)
    };
    if strip(text)? != strip(&out).context("the edit broke config.toml")? {
        bail!("the edit would change more than writer.repos");
    }
    Ok(out)
}

/// [`edit_repo`] on the file (tmp + rename).
pub fn save_repo(path: &Path, index: usize, repo: Option<&Repo>) -> Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let out = edit_repo(&text, index, repo)?;
    write_file(path, out.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::{temp_dir, voice_fixture};
    use std::time::{Duration, Instant};

    fn player() -> Descriptor {
        crate::player_settings::descriptor()
    }

    fn voice() -> Descriptor {
        Descriptor::parse(&voice_fixture()).unwrap()
    }

    #[test]
    fn a_created_file_lists_every_setting_with_its_comment() {
        let mut values = toml::Table::new();
        values.insert("hiss".into(), toml::Value::Float(0.55));
        values.insert("duck_level".into(), toml::Value::Integer(15)); // = default
        let p = player();
        let v = voice();
        let text = render(&[
            ("player", Some(&p), values),
            ("voice", Some(&v), toml::Table::new()),
        ]);
        println!("{}", text.lines().take(12).collect::<Vec<_>>().join("\n"));
        assert!(text.starts_with(HEADER));
        let hiss = p.get("hiss").unwrap();
        assert!(
            text.contains(&format!("{}\nhiss = 0.55\n", comment(hiss))),
            "{text}"
        );
        assert!(
            comment(hiss).ends_with("(0 to 1, default 0.35)."),
            "{}",
            comment(hiss)
        );
        assert!(
            text.contains("# duck_level = 15\n"),
            "the default stays commented out"
        );
        for s in &p.settings {
            assert!(text.contains(&comment(s)), "{} has its comment", s.key);
        }
        for s in &v.settings {
            assert!(text.contains(&format!("# {} = ", s.key)), "{}", s.key);
        }
        // It reads back as the values it was made from.
        assert_eq!(track_table(&text, "player").unwrap().len(), 1);
        assert!(track_table(&text, "voice").unwrap().is_empty());
    }

    #[test]
    fn the_writers_own_tables_are_not_unknown_keys() {
        let fixture = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/config/config.toml"),
        )
        .unwrap();
        let mut writer = track_table(&fixture, "writer").unwrap();
        for t in ["calendar", "desk", "people"] {
            writer.insert(t.into(), toml::Value::Table(toml::Table::new()));
        }
        writer.insert("tyop".into(), toml::Value::Integer(1));
        let d = Descriptor::parse(
            r#"{"v":1,"track":"writer","title":"Writer","settings":[
                {"key":"languages","label":"Team languages","type":"text","default":"ru,es","help":"h"}]}"#,
        )
        .unwrap();
        let (unknown, bad) = problems(&d, &writer);
        println!(
            "writer table keys {:?} -> unknown {unknown:?}",
            writer.keys().collect::<Vec<_>>()
        );
        assert_eq!(unknown, vec!["tyop".to_string()]);
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn the_tui_edits_in_place_and_keeps_hand_written_comments() {
        let fixture = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/config/config.toml"),
        )
        .unwrap();
        let p = player();
        let old = track_table(&fixture, "player").unwrap();
        // hiss changes (live), duck_level is set for the first time (its
        // commented-out default becomes live), fade_seconds is new (added
        // with its comment), and nothing else moves.
        let mut new = old.clone();
        new.insert("hiss".into(), toml::Value::Float(0.4));
        new.insert("duck_level".into(), toml::Value::Integer(20));
        new.insert("fade_seconds".into(), toml::Value::Float(2.5));
        let out = edit_track(&fixture, "player", Some(&p), &old, &new).unwrap();
        println!("{}", out.lines().take(12).collect::<Vec<_>>().join("\n"));
        assert!(out.contains("# Hiss: pink tube-radio hiss under the voice, 400 Hz to 5 kHz (0 to 1, default 0.35).\nhiss = 0.4\n"), "{out}");
        assert!(
            out.contains("(0 to 100, default 15).\nduck_level = 20\n"),
            "{out}"
        );
        assert!(!out.contains("# duck_level = 15"));
        assert!(
            out.contains(&format!(
                "{}\nfade_seconds = 2.5\n",
                comment(p.get("fade_seconds").unwrap())
            )),
            "{out}"
        );
        // The other tables, their comments and the header are untouched.
        let after_player = |t: &str| t[t.find("[writer]").unwrap()..].to_string();
        assert_eq!(after_player(&out), after_player(&fixture));
        assert!(out.starts_with("# Samurai Radio settings: one table per program."));
        // Back to the default: commented out again; the comment stays.
        let mut back = new.clone();
        back.remove("duck_level");
        let out2 = edit_track(&out, "player", Some(&p), &new, &back).unwrap();
        assert!(
            out2.contains("(0 to 100, default 15).\n# duck_level = 15\n"),
            "{out2}"
        );
        // A comment the user edited is never rewritten.
        let mine = out2.replace(
            "# Hiss: pink tube-radio hiss under the voice, 400 Hz to 5 kHz (0 to 1, default 0.35).",
            "# my hiss, keep it low",
        );
        let mut more = back.clone();
        more.insert("hiss".into(), toml::Value::Float(0.2));
        let out3 = edit_track(&mine, "player", Some(&p), &back, &more).unwrap();
        assert!(
            out3.contains("# my hiss, keep it low\nhiss = 0.2\n"),
            "{out3}"
        );
        assert_eq!(
            out3.matches("# Hiss:").count(),
            0,
            "no second comment added"
        );
    }

    #[test]
    fn a_track_without_a_table_gets_one() {
        let v = voice();
        let mut new = toml::Table::new();
        new.insert("speed".into(), toml::Value::Float(1.1));
        let out = edit_track(
            "[player]\nhiss = 0.5\n",
            "voice",
            Some(&v),
            &toml::Table::new(),
            &new,
        )
        .unwrap();
        assert!(
            out.starts_with("[player]\nhiss = 0.5\n\n[voice]\n# Talking speed:"),
            "{out}"
        );
        assert!(out.ends_with("speed = 1.1\n"), "{out}");
    }

    fn write_in_place(path: &Path, text: &str) {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(path)
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    /// Polls once a second (as the TUI does) until the watch fires.
    fn seen_within(w: &mut Watch, limit: Duration) -> Option<Duration> {
        let t = Instant::now();
        while t.elapsed() < limit {
            if w.poll() {
                return Some(t.elapsed());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    #[test]
    fn reloads_within_a_second_after_an_outside_edit() {
        let dir = temp_dir("config-watch");
        let path = dir.join(FILE);
        std::fs::write(&path, "[player]\nhiss = 0.5\n").unwrap();
        let mut w = Watch::new(&path);
        assert!(!w.poll());
        // An editor that writes in place (same inode, new size).
        std::thread::sleep(Duration::from_millis(20));
        write_in_place(&path, "[player]\nhiss = 0.25\n");
        let t = seen_within(&mut w, Duration::from_secs(2)).expect("in place");
        println!("  in-place write seen after {t:?}");
        assert_eq!(
            read_track(&path, "player").unwrap()["hiss"],
            toml::Value::Float(0.25)
        );
        // An editor that writes a new file and renames it over (vim, VS Code).
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(dir.join("x.swp"), "[player]\nhiss = 0.75\n").unwrap();
        std::fs::rename(dir.join("x.swp"), &path).unwrap();
        let t = seen_within(&mut w, Duration::from_secs(2)).expect("rename");
        println!("  rename-over seen after {t:?}");
        assert_eq!(
            read_track(&path, "player").unwrap()["hiss"],
            toml::Value::Float(0.75)
        );
        // Our own save is not reported as an outside change.
        save_track(&path, "player", Some(&player()), &{
            let mut t = toml::Table::new();
            t.insert("hiss".into(), toml::Value::Float(0.1));
            t
        })
        .unwrap();
        w.ours();
        assert!(!w.poll());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bad_edit_keeps_the_last_good_values_and_is_reported() {
        let dir = temp_dir("config-bad");
        let path = dir.join(FILE);
        std::fs::write(&path, "[player]\nhiss = 0.5\nduck_level = 30\n").unwrap();
        let mut form = crate::form::Form::new(vec![crate::form::Tab::ready(player(), &path, None)]);
        let hiss = |f: &crate::form::Form| {
            crate::player_settings::PlayerSettings::from_config(
                &player(),
                f.config("player").unwrap(),
            )
            .radio
            .hiss
        };
        assert_eq!(hiss(&form), 0.5);
        // Broken TOML: the last good values stay, the error is said.
        std::fs::write(&path, "[player]\nhiss = 0.9\nduck_level = [\n").unwrap();
        let (errors, _) = form.reload_all();
        println!("  broken: {errors:?}");
        assert!(
            errors[0].starts_with("not valid TOML: TOML parse error at line 3")
                && errors[0].ends_with("(kept the last good values)")
        );
        assert_eq!(hiss(&form), 0.5);
        assert!(!form.file_status.as_ref().unwrap().1);
        // A wrong type and an out-of-range value: those keys keep their
        // last good value; the rest applies; an unknown key is a warning.
        std::fs::write(
            &path,
            "[player]\nhiss = \"loud\"\nduck_level = 400\nfade_seconds = 2.5\nvolume_knob = 11\n",
        )
        .unwrap();
        let (errors, unknown) = form.reload_all();
        println!("  bad values: {errors:?}\n  unknown: {unknown:?}");
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(
            errors
                .iter()
                .any(|e| e.contains("hiss: \"loud\" is not a number"))
        );
        assert!(
            errors
                .iter()
                .any(|e| e.contains("duck_level: 400 is out of range (0 to 60)"))
        );
        assert_eq!(unknown, ["[player] volume_knob"]);
        let s = crate::player_settings::PlayerSettings::from_config(
            &player(),
            form.config("player").unwrap(),
        );
        assert_eq!(
            (s.radio.hiss, s.duck_level, s.fade_seconds),
            (0.5, 0.3, 2.5)
        );
        // Fixed: reloaded.
        std::fs::write(&path, "[player]\nhiss = 0.2\n").unwrap();
        let (errors, _) = form.reload_all();
        assert!(errors.is_empty());
        assert_eq!(hiss(&form), 0.2);
        assert!(
            form.file_status
                .as_ref()
                .unwrap()
                .0
                .starts_with("config.toml: reloaded ")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migration_from_the_old_files() {
        let home = temp_dir("config-migrate");
        std::fs::create_dir_all(home.join("config")).unwrap();
        std::fs::write(
            home.join("config/player.toml"),
            "hiss = 0.55\nmouse = false\n",
        )
        .unwrap();
        std::fs::write(home.join("config/voice.toml"), "speed = 1.1\n").unwrap();
        std::fs::write(
            home.join("config/writer.toml"),
            "languages = \"ru,es\"\nrepos = [\"/nonexistent/samurai-radio\"]\n",
        )
        .unwrap();
        std::fs::write(
            home.join("writer.toml"),
            "[github]\nrepos = [\"HealthSamurai/sansara\", \"atomic-ehr/codegen\"]\norgs = [\"HealthSamurai\"]\n\n[blog]\nenabled = true\nfeed_url = \"https://www.health-samurai.io/rss.xml\"\n",
        )
        .unwrap();
        let p = player();
        let v = voice();
        let got = ensure(&home, &[&p, &v]).unwrap();
        let Ensured::Created(from) = got else {
            panic!("{got:?}")
        };
        assert_eq!(from.len(), 4);
        let text = std::fs::read_to_string(home.join(FILE)).unwrap();
        println!("{text}");
        assert!(text.contains(
            "# Made from config/player.toml, config/voice.toml, config/writer.toml, writer.toml"
        ));
        assert!(text.contains("hiss = 0.55\n") && text.contains("mouse = false\n"));
        assert!(text.contains("speed = 1.1\n"));
        let w = track_table(&text, "writer").unwrap();
        assert_eq!(w["languages"].as_str(), Some("ru,es"));
        let repos = w["repos"].as_array().unwrap();
        assert_eq!(
            repos.len(),
            3,
            "two GitHub repos + one local folder: {repos:?}"
        );
        assert_eq!(repos[0]["github"].as_str(), Some("HealthSamurai/sansara"));
        assert_eq!(
            repos[2]["paths"][0].as_str(),
            Some("/nonexistent/samurai-radio")
        );
        assert_eq!(
            w["sources"]["github"]["orgs"][0].as_str(),
            Some("HealthSamurai")
        );
        assert!(w["sources"]["github"].get("repos").is_none());
        assert_eq!(w["sources"]["blog"]["enabled"].as_bool(), Some(true));
        for f in [
            "config/player.toml",
            "config/voice.toml",
            "config/writer.toml",
            "writer.toml",
        ] {
            assert!(!home.join(f).exists(), "{f} renamed");
            assert!(home.join(format!("{f}.migrated")).exists(), "{f}.migrated");
        }
        // The next start just reads it.
        assert_eq!(ensure(&home, &[&p]).unwrap(), Ensured::Exists);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn two_programs_starting_at_once_create_it_once() {
        let home = temp_dir("config-race");
        std::fs::create_dir_all(home.join("config")).unwrap();
        std::fs::write(home.join("config/player.toml"), "hiss = 0.55\n").unwrap();
        let p = player();
        let results: Vec<Ensured> = std::thread::scope(|s| {
            let a = s.spawn(|| ensure(&home, &[&p]).unwrap());
            let b = s.spawn(|| ensure(&home, &[&p]).unwrap());
            vec![a.join().unwrap(), b.join().unwrap()]
        });
        let created = results
            .iter()
            .filter(|r| matches!(r, Ensured::Created(_)))
            .count();
        println!("  {results:?}");
        assert_eq!(created, 1, "{results:?}");
        let text = std::fs::read_to_string(home.join(FILE)).unwrap();
        assert!(text.contains("hiss = 0.55"));
        let leftovers: Vec<_> = std::fs::read_dir(&home)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".new") || n.contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn repo_paths_are_checked_for_git() {
        println!("repos: is each path a git repo?");
        let dir = temp_dir("config-git-check");
        for d in ["sansara", "sansara-2", "sansara-3", "notes"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for d in ["sansara", "sansara-2", "sansara-3"] {
            std::fs::create_dir_all(dir.join(d).join(".git")).unwrap();
        }
        let at = |p: &str| format!("{}/{p}", dir.display());
        let cases = [
            (vec![at("sansara")], Ok("git repo ✓".to_string())),
            (
                vec![at("sansara"), at("sansara-*")],
                Ok("3 git clones ✓".to_string()),
            ),
            (vec![at("sansara-?")], Ok("2 git clones ✓".to_string())),
            (
                vec![at("notes")],
                Err(format!("not a git repo: {}", at("notes"))),
            ),
            (
                vec![at("gone-*")],
                Err(format!("nothing at {}", at("gone-*"))),
            ),
            (vec![], Ok(String::new())),
        ];
        for (paths, want) in cases {
            let r = Repo {
                github: Some("a/b".into()),
                paths: paths.clone(),
            };
            let got = r.check();
            println!(
                "  {:?} -> {got:?}",
                paths
                    .iter()
                    .map(|p| p.replace(&dir.display().to_string(), "<tmp>"))
                    .collect::<Vec<_>>()
            );
            assert_eq!(got, want);
        }
        assert!(wildcard("sansara-*", "sansara-12") && !wildcard("sansara-*", "sansara"));
        assert!(wildcard("*", "") && wildcard("a?c*", "abcde") && !wildcard("a?c", "ac"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_repos_list_edits_in_place() {
        let fixture = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures/config/config.toml"),
        )
        .unwrap();
        let writer = track_table(&fixture, "writer").unwrap();
        let repos = Repo::list(&writer);
        assert_eq!(
            repos[0].text(),
            "HealthSamurai/sansara: ~/src/sansara, ~/src/sansara-*"
        );
        assert_eq!(repos[1].text(), "atomic-ehr/codegen");
        // Add a local path to the 2nd, add a new one, remove the 3rd.
        let mut r = repos[1].clone();
        r.paths.push("~/src/codegen".into());
        let out = edit_repo(&fixture, 1, Some(&r)).unwrap();
        let new = Repo::parse("~/src/notes").unwrap().unwrap();
        let out = edit_repo(&out, repos.len(), Some(&new)).unwrap();
        let out = edit_repo(&out, 2, None).unwrap();
        println!("{out}");
        let got = Repo::list(&track_table(&out, "writer").unwrap());
        let texts: Vec<String> = got.iter().map(Repo::text).collect();
        assert_eq!(
            texts,
            [
                "HealthSamurai/sansara: ~/src/sansara, ~/src/sansara-*",
                "atomic-ehr/codegen: ~/src/codegen",
                ": ~/src/notes"
            ]
        );
        // The hand-written comments stay.
        assert!(out.contains(
            "paths = [\"~/src/sansara\", \"~/src/sansara-*\"]   # every local clone; globs allowed"
        ));
        assert!(out.contains("# The repos the news comes from, one entry each."));
        assert!(out.contains("[writer.sources.github]"));
        // Text in the editor.
        assert_eq!(
            Repo::parse("a/b").unwrap().unwrap().github.as_deref(),
            Some("a/b")
        );
        assert_eq!(
            Repo::parse(": ~/x, ~/y").unwrap().unwrap().paths,
            ["~/x", "~/y"]
        );
        assert!(Repo::parse("just-a-name").is_err());
        assert_eq!(Repo::parse("  ").unwrap(), None);
        // A file without repos gets the list.
        let out = edit_repo(
            "[player]\nhiss = 0.5\n",
            0,
            Some(&Repo::parse("a/b").unwrap().unwrap()),
        )
        .unwrap();
        assert!(out.contains("[[writer.repos]]\ngithub = \"a/b\""), "{out}");
        assert!(out.starts_with("[player]\nhiss = 0.5\n"), "{out}");
    }
}
