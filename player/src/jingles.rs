//! The jingle studio's files: what can air, and the user's edits.
//!
//! A jingle is one of:
//! - a **library** item, `segments/library/<id>.segment.json` (+ audio):
//!   predefined, never deleted, never aired on its own;
//! - a **script** in `scripts/` (written by `radio-writer` or by hand in
//!   the studio): "text only" until a segment in `segments/` has its
//!   `script_id`, then "voiced";
//! - a **segment** in `segments/` whose script is not in `scripts/`.
//!
//! The studio writes scripts itself (script v1, tmp + rename), rewrites a
//! script's text, and deletes scripts with their segments. A voiced
//! script whose text changes is text only again: its old segment is moved
//! aside to `state/replaced/`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::kind::{Kind, KindInfo};
use crate::segments::{self, Ready, SEGMENT_SUFFIX};

pub const SCRIPT_SUFFIX: &str = ".script.json";
/// The kinds a hand-written script may have (the write dialog's order).
pub const KINDS: [&str; 4] = crate::kind::WRITE_KINDS;
/// Older kinds still accepted from callers (script v1 keeps them valid).
const LEGACY_KINDS: [&str; 3] = ["roundup", "aside", "station_id"];
/// A hand-written script expires this long after it is written.
pub const HAND_WRITTEN_DAYS: i64 = 7;
/// script v1 allows this much text.
pub const MAX_TEXT: usize = 4000;

/// The folders the studio reads and writes.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub scripts: PathBuf,
    pub segments: PathBuf,
    pub library: PathBuf,
    pub state: PathBuf,
    pub aired: PathBuf,
}

impl Dirs {
    pub fn under(home: &Path) -> Self {
        Self {
            scripts: home.join("scripts"),
            segments: home.join("segments"),
            library: home.join("segments").join("library"),
            state: home.join("state"),
            aired: home.join("aired"),
        }
    }

    pub fn default_dirs() -> Self {
        Self::under(&crate::home::radio_home())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Library,
    Script,
    /// A segment with no script in scripts/.
    Segment,
}

/// One item in the studio's list.
#[derive(Clone, Debug, PartialEq)]
pub struct Jingle {
    /// "lib:<segment id>", "script:<script id>" or "seg:<segment id>":
    /// what the schedule remembers.
    pub key: String,
    pub origin: Origin,
    /// The script id (scripts) or the segment id.
    pub id: String,
    /// The `kind` value in its file.
    pub kind: String,
    /// The kind with routine / covers / event (legacy values mapped).
    pub info: KindInfo,
    /// Written by hand in the studio (the writer cannot regenerate it).
    pub hand: bool,
    /// The script's sources (empty for segments).
    pub sources: Vec<Value>,
    pub title: String,
    pub text: String,
    /// When it was written: the script's `created_at`, else the
    /// segment's, else its file's mtime (a guess, `created_guessed`).
    pub created: Option<DateTime<Utc>>,
    /// The script's priority (higher is voiced and aired first); 0 for
    /// segments and the library.
    pub priority: u64,
    /// When the script expires (the voice skips it after that).
    pub expires: Option<DateTime<Utc>>,
    pub created_guessed: bool,
    /// When it was voiced: the segment's `voiced_at`, else its file's
    /// mtime (a guess, `voiced_guessed`). None until voiced.
    pub voiced_at: Option<DateTime<Utc>>,
    pub voiced_guessed: bool,
    pub script: Option<PathBuf>,
    pub segment_json: Option<PathBuf>,
    /// Ready to air (its audio is there).
    pub ready: Option<Ready>,
    /// Who reads it (cast), lead first; empty: the file names nobody.
    pub speakers: Vec<String>,
    /// A duet's lines: (speaker id, text).
    pub lines: Vec<(String, String)>,
}

impl Jingle {
    pub fn voiced(&self) -> bool {
        self.ready.is_some()
    }

    pub fn duration(&self) -> Option<f64> {
        self.ready.as_ref().map(|r| r.segment.duration_seconds)
    }

    pub fn deletable(&self) -> bool {
        self.origin != Origin::Library
    }

    pub fn editable(&self) -> bool {
        self.script.is_some()
    }

    /// The first line of its text (for the timeline).
    pub fn first_line(&self) -> &str {
        self.text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
    }
}

#[derive(Deserialize)]
struct ScriptFile {
    id: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    priority: u64,
    #[serde(default)]
    expires_at: Option<String>,
    text: String,
    #[serde(default)]
    sources: Vec<Value>,
    #[serde(default)]
    speaker: Option<String>,
    #[serde(default)]
    lines: Vec<LineFile>,
}

#[derive(Deserialize)]
struct LineFile {
    speaker: String,
    text: String,
}

/// Lead first, then each other line speaker once.
fn speakers_of(lead: Option<&str>, lines: &[(String, String)]) -> Vec<String> {
    let mut v: Vec<String> = lead.into_iter().map(str::to_string).collect();
    for (who, _) in lines {
        if !v.contains(who) {
            v.push(who.clone());
        }
    }
    v
}

fn segment_lines(r: Option<&Ready>) -> Vec<(String, String)> {
    r.map(|r| {
        r.segment
            .lines
            .iter()
            .map(|l| (l.speaker.clone(), l.text.clone()))
            .collect()
    })
    .unwrap_or_default()
}

/// Written by hand: a `station` source titled "written by hand".
fn is_hand(id: &str, sources: &[Value]) -> bool {
    id.starts_with("hand-")
        || sources
            .iter()
            .any(|s| s["type"] == "station" && s["title"] == "written by hand")
}

fn files(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(suffix))
        })
        .collect();
    paths.sort();
    paths
}

/// A file's modification time.
fn file_time(path: &Path) -> Option<DateTime<Utc>> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(DateTime::<Utc>::from(t))
}

/// When a ready segment was voiced, and whether that is a guess: its
/// `voiced_at`, else the mtime of its JSON file.
fn voiced_time(json: Option<&Path>, ready: Option<&Ready>) -> (Option<DateTime<Utc>>, bool) {
    let Some(ready) = ready else {
        return (None, false);
    };
    match parse_time(ready.segment.voiced_at.as_deref()) {
        Some(t) => (Some(t), false),
        None => (json.and_then(file_time), true),
    }
}

fn parse_time(s: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// A short title: the script's first source title, else its id.
fn title_of(id: &str, sources: &[Value]) -> String {
    sources
        .iter()
        .find_map(|s| s["title"].as_str())
        .filter(|t| !t.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| id.to_string())
}

/// The station's default voice: the voice track's `voices::DEFAULT`.
/// Library ids end in their voice (`lib-intro-C`); of several takes of one
/// jingle the studio offers this voice's, else another one's (an older
/// library still works).
pub const STATION_VOICE: &str = "C";

/// A library id's jingle name and voice: "lib-weather-B" → ("weather",
/// Some("B")). A voice is 1-2 chars, an upper-case letter first
/// ("lib-station-id" has none).
fn library_parts(id: &str) -> (&str, Option<&str>) {
    let t = id.strip_prefix("lib-").unwrap_or(id);
    match t.rsplit_once('-') {
        Some((name, v))
            if !name.is_empty()
                && (1..=2).contains(&v.len())
                && v.starts_with(|c: char| c.is_ascii_uppercase())
                && v.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (name, Some(v))
        }
        _ => (t, None),
    }
}

/// A library id without its `lib-` prefix and voice suffix:
/// "lib-weather-B" → "weather".
fn library_title(id: &str) -> String {
    library_parts(id).0.to_string()
}

/// Of the library takes (sorted by file), one per jingle name: the
/// station voice's, else the first other voice's. Keeps their order.
fn one_take_each(takes: Vec<(String, PathBuf, Ready)>) -> Vec<(String, PathBuf, Ready)> {
    let rank = |id: &str| library_parts(id).1 != Some(STATION_VOICE);
    let mut best: HashMap<String, (bool, usize)> = HashMap::new();
    for (i, (id, _, _)) in takes.iter().enumerate() {
        let name = library_title(id);
        let r = rank(id);
        match best.get(&name) {
            Some(&(br, _)) if br <= r => {}
            _ => {
                best.insert(name, (r, i));
            }
        }
    }
    takes
        .into_iter()
        .enumerate()
        .filter(|(i, (id, _, _))| best.get(&library_title(id)).is_some_and(|b| b.1 == *i))
        .map(|(_, t)| t)
        .collect()
}

/// The audio of library jingle `name` in `dir` (`lib-<name>-<voice>.wav`):
/// the station voice's, else another voice's.
pub fn library_audio(dir: &Path, name: &str) -> Option<PathBuf> {
    let station = dir.join(format!("lib-{name}-{STATION_VOICE}.wav"));
    if station.is_file() {
        return Some(station);
    }
    files(dir, ".wav").into_iter().find(|p| {
        p.file_stem().and_then(|s| s.to_str()).is_some_and(|id| {
            let (n, v) = library_parts(id);
            id.starts_with("lib-") && n == name && v.is_some()
        })
    })
}

/// The jingle with `key` in `list`; a library key (`lib:lib-intro-B`)
/// whose take is gone finds the jingle's take in another voice.
pub fn find_in<'a>(list: &'a [Jingle], key: &str) -> Option<&'a Jingle> {
    list.iter().find(|j| j.key == key).or_else(|| {
        let id = key.strip_prefix("lib:")?;
        let name = library_title(id);
        list.iter()
            .find(|j| j.origin == Origin::Library && library_title(&j.id) == name)
    })
}

/// Everything the studio lists: scripts (newest first), segments without
/// a script, then the library.
///
/// Read again only when one of the folders changed
/// ([`crate::spool_cache`]).
pub fn list(dirs: &Dirs) -> Vec<Jingle> {
    static LISTS: crate::spool_cache::DirCache<Vec<Jingle>> = crate::spool_cache::DirCache::new();
    LISTS.get(&[&dirs.scripts, &dirs.segments, &dirs.library], || {
        list_fresh(dirs)
    })
}

/// [`list`], read from the folders now.
pub fn list_fresh(dirs: &Dirs) -> Vec<Jingle> {
    // Segments in segments/ by script id (a newer file wins).
    let mut by_script: HashMap<String, (PathBuf, Option<Ready>)> = HashMap::new();
    let mut loose = vec![];
    for path in files(&dirs.segments, SEGMENT_SUFFIX) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let script_id = v["script_id"].as_str().unwrap_or_default().to_string();
        let ready = segments::read_segment(&path).ok().flatten();
        by_script.insert(script_id, (path.clone(), ready));
        loose.push((path, v));
    }
    let mut out = vec![];
    let mut scripted = std::collections::HashSet::new();
    for path in files(&dirs.scripts, SCRIPT_SUFFIX) {
        let Some(v) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            continue;
        };
        let Ok(s) = serde_json::from_value::<ScriptFile>(v.clone()) else {
            continue;
        };
        let info = KindInfo::from_json(&v);
        scripted.insert(s.id.clone());
        let (segment_json, ready) = match by_script.get(&s.id) {
            Some((p, r)) => (Some(p.clone()), r.clone()),
            None => (None, None),
        };
        let (voiced_at, voiced_guessed) = voiced_time(segment_json.as_deref(), ready.as_ref());
        let lines: Vec<(String, String)> = s
            .lines
            .iter()
            .map(|l| (l.speaker.clone(), l.text.clone()))
            .collect();
        let speakers = speakers_of(s.speaker.as_deref(), &lines);
        out.push(Jingle {
            speakers,
            lines,
            key: format!("script:{}", s.id),
            origin: Origin::Script,
            title: title_of(&s.id, &s.sources),
            hand: is_hand(&s.id, &s.sources),
            kind: info.raw.clone(),
            info,
            sources: s.sources,
            id: s.id,
            text: s.text,
            created: parse_time(s.created_at.as_deref()),
            priority: s.priority,
            expires: parse_time(s.expires_at.as_deref()),
            created_guessed: false,
            voiced_at,
            voiced_guessed,
            script: Some(path),
            segment_json,
            ready,
        });
    }
    out.sort_by(|a, b| b.created.cmp(&a.created).then(a.id.cmp(&b.id)));
    for (path, v) in loose {
        let script_id = v["script_id"].as_str().unwrap_or_default();
        if scripted.contains(script_id) {
            continue;
        }
        let id = v["id"].as_str().unwrap_or_default().to_string();
        let ready = segments::read_segment(&path).ok().flatten();
        let (voiced_at, voiced_guessed) = voiced_time(Some(&path), ready.as_ref());
        // Its created_at, else (older segments) when its file was written.
        let created = parse_time(v["created_at"].as_str());
        let lines = segment_lines(ready.as_ref());
        let speakers = speakers_of(v["speaker"].as_str(), &lines);
        out.push(Jingle {
            speakers,
            lines,
            key: format!("seg:{id}"),
            origin: Origin::Segment,
            title: id.clone(),
            kind: v["kind"].as_str().unwrap_or("news").to_string(),
            info: KindInfo::from_json(&v),
            hand: false,
            sources: vec![],
            text: v["transcript"].as_str().unwrap_or_default().to_string(),
            priority: 0,
            expires: None,
            created_guessed: created.is_none(),
            created: created.or_else(|| file_time(&path)),
            voiced_at,
            voiced_guessed,
            script: None,
            ready,
            segment_json: Some(path),
            id,
        });
    }
    let takes = files(&dirs.library, SEGMENT_SUFFIX)
        .into_iter()
        .filter_map(|path| {
            let ready = segments::read_segment(&path).ok().flatten()?;
            Some((ready.segment.id.clone(), path, ready))
        })
        .collect();
    for (id, path, ready) in one_take_each(takes) {
        let lines = segment_lines(Some(&ready));
        let speakers = speakers_of(ready.segment.speaker.as_deref(), &lines);
        out.push(Jingle {
            speakers,
            lines,
            key: format!("lib:{id}"),
            origin: Origin::Library,
            title: library_title(&id),
            kind: ready.segment.kind.clone(),
            info: ready.segment.info(),
            hand: false,
            sources: vec![],
            text: ready.segment.transcript.clone(),
            created: None,
            priority: 0,
            expires: None,
            created_guessed: false,
            voiced_at: None,
            voiced_guessed: false,
            script: None,
            segment_json: Some(path),
            ready: Some(ready),
            id,
        });
    }
    out
}

/// The jingle with this key, looked up afresh.
/// A library key whose take is gone finds the jingle in another voice.
pub fn find(dirs: &Dirs, key: &str) -> Option<Jingle> {
    find_in(&list(dirs), key).cloned()
}

/// About how long a text takes to read on air (2.5 words a second),
/// within script v1's 3–180 s.
pub fn target_seconds(text: &str) -> f64 {
    let words = text.split_whitespace().count() as f64;
    (words / 2.5).round().clamp(3., 180.)
}

/// The contract's typical priority for a kind.
fn priority_of(kind: &str) -> u32 {
    match Kind::parse(kind) {
        Kind::Breaking => 90,
        Kind::News => 50,
        Kind::Retro => 30,
        Kind::Routine => 20,
        Kind::Other => 10,
    }
}

fn check_text(text: &str) -> Result<String> {
    let text = text.trim().to_string();
    ensure!(!text.is_empty(), "the text is empty");
    ensure!(
        text.chars().count() <= MAX_TEXT,
        "the text is longer than {MAX_TEXT} characters"
    );
    Ok(text)
}

/// Writes a hand-written script v1 to `scripts/` (tmp + rename). Returns
/// its id and path.
pub fn write_script(
    dirs: &Dirs,
    kind: &str,
    text: &str,
    now: DateTime<Utc>,
) -> Result<(String, PathBuf)> {
    ensure!(
        KINDS.contains(&kind) || LEGACY_KINDS.contains(&kind),
        "unknown kind `{kind}`"
    );
    let text = check_text(text)?;
    let mut id = format!("hand-{}", now.format("%Y%m%d-%H%M%S"));
    let mut n = 1;
    while dirs.scripts.join(format!("{id}{SCRIPT_SUFFIX}")).exists() {
        n += 1;
        id = format!("hand-{}-{n}", now.format("%Y%m%d-%H%M%S"));
    }
    let script = json!({
        "v": 1,
        "id": id,
        "kind": kind,
        "priority": priority_of(kind),
        "created_at": segments::timestamp(now),
        "expires_at": segments::timestamp(now + TimeDelta::days(HAND_WRITTEN_DAYS)),
        "target_seconds": target_seconds(&text),
        "text": text,
        "sources": [{"type": "station", "title": "written by hand"}],
    });
    let path = dirs.scripts.join(format!("{id}{SCRIPT_SUFFIX}"));
    write_json(&path, &script)?;
    Ok((id, path))
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    crate::home::write_atomically(path, &bytes)
        .with_context(|| format!("cannot write {}", path.display()))
}

/// What an edit did.
#[derive(Debug, PartialEq)]
pub struct Edited {
    /// Where the old segment went, if the script had been voiced.
    pub moved_aside: Option<PathBuf>,
}

/// Rewrites a script's text (and its target length). If it was voiced,
/// its segment (JSON and audio) moves to `state/replaced/`, so it is text
/// only again.
pub fn edit_script(dirs: &Dirs, jingle: &Jingle, text: &str) -> Result<Edited> {
    let Some(path) = &jingle.script else {
        bail!("{} has no script to edit", jingle.id);
    };
    let text = check_text(text)?;
    let mut script: Value = serde_json::from_slice(
        &std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .context("not a script")?;
    script["text"] = json!(text);
    script["target_seconds"] = json!(target_seconds(&text));
    write_json(path, &script)?;
    let moved_aside = match &jingle.segment_json {
        Some(seg) => Some(move_aside(dirs, seg)?),
        None => None,
    };
    Ok(Edited { moved_aside })
}

/// The audio file a segment JSON names, if it says.
fn audio_of(segment_json: &Path) -> Option<PathBuf> {
    let v: Value = serde_json::from_slice(&std::fs::read(segment_json).ok()?).ok()?;
    let audio = v["audio"].as_str()?;
    (!audio.contains('/') && !audio.starts_with('.'))
        .then(|| segment_json.parent().unwrap_or(Path::new(".")).join(audio))
}

/// A fresh `state/replaced/<stamp>/`, stamped in local time like the LOG.
fn replaced_dir(dirs: &Dirs) -> Result<PathBuf> {
    let to = dirs
        .state
        .join("replaced")
        .join(chrono::Local::now().format("%Y%m%d-%H%M%S%.3f").to_string());
    std::fs::create_dir_all(&to)?;
    Ok(to)
}

/// A regenerated script replaces this one's text (and its kind details:
/// kind, routine, covers, event, sources), keeping its id so the
/// schedule still points at it. The old script is copied to
/// `state/replaced/<stamp>/` and its voice (if any) moved there: it is
/// text only again.
pub fn replace_text(dirs: &Dirs, jingle: &Jingle, new_script: &Path) -> Result<Edited> {
    let Some(path) = &jingle.script else {
        bail!("{} has no script", jingle.id);
    };
    let new: Value = serde_json::from_slice(
        &std::fs::read(new_script)
            .with_context(|| format!("cannot read {}", new_script.display()))?,
    )
    .context("the writer's script is not JSON")?;
    let text = check_text(new["text"].as_str().unwrap_or_default())?;
    let mut script: Value = serde_json::from_slice(
        &std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .context("not a script")?;
    let aside = replaced_dir(dirs)?;
    std::fs::copy(path, aside.join(path.file_name().context("a file name")?))
        .context("cannot keep the old script")?;
    script["text"] = json!(text);
    script["target_seconds"] = json!(target_seconds(&text));
    for k in [
        "kind",
        "priority",
        "routine",
        "covers",
        "event",
        "sources",
        "created_at",
    ] {
        match new.get(k) {
            Some(v) => script[k] = v.clone(),
            None if ["routine", "covers", "event"].contains(&k) => {
                if let Some(o) = script.as_object_mut() {
                    o.remove(k);
                }
            }
            None => {}
        }
    }
    write_json(path, &script)?;
    if let Some(seg) = &jingle.segment_json {
        move_aside_into(&aside, seg)?;
    }
    Ok(Edited {
        moved_aside: Some(aside),
    })
}

/// Moves a segment and its audio to `state/replaced/<stamp>/`.
pub fn move_aside(dirs: &Dirs, segment_json: &Path) -> Result<PathBuf> {
    let to = replaced_dir(dirs)?;
    move_aside_into(&to, segment_json)?;
    Ok(to)
}

/// Moves a segment and its audio into `to`.
fn move_aside_into(to: &Path, segment_json: &Path) -> Result<()> {
    let audio = audio_of(segment_json);
    for file in std::iter::once(segment_json.to_path_buf()).chain(audio) {
        if file.exists() {
            let name = file.file_name().context("a file name")?;
            std::fs::rename(&file, to.join(name))
                .with_context(|| format!("cannot move {} aside", file.display()))?;
        }
    }
    Ok(())
}

/// Deletes a script and its segment (JSON and audio). Library items
/// cannot be deleted.
pub fn delete(jingle: &Jingle) -> Result<Vec<PathBuf>> {
    ensure!(
        jingle.deletable(),
        "{} is in the library and cannot be deleted",
        jingle.title
    );
    let mut removed = vec![];
    let audio = jingle.segment_json.as_deref().and_then(audio_of);
    for file in [jingle.segment_json.clone(), audio, jingle.script.clone()]
        .into_iter()
        .flatten()
    {
        match std::fs::remove_file(&file) {
            Ok(()) => removed.push(file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => bail!("cannot delete {}: {e}", file.display()),
        }
    }
    Ok(removed)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::segments::tests::fixtures;
    use crate::settings::tests::temp_dir;

    pub(crate) fn seed(name: &str) -> (PathBuf, Dirs) {
        let home = temp_dir(&format!("jingles-{name}"));
        let dirs = Dirs::under(&home);
        for d in [&dirs.scripts, &dirs.segments, &dirs.library] {
            std::fs::create_dir_all(d).unwrap();
        }
        // The library: the station id, as a library item.
        add_take(&dirs, "lib-station-id-B");
        (home, dirs)
    }

    /// A library take `id` (the station id fixture under that id).
    pub(crate) fn add_take(dirs: &Dirs, id: &str) {
        let seg = std::fs::read_to_string(fixtures().join("fx-003-station-id.segment.json"))
            .unwrap()
            .replace("fx-003-station-id\"", &format!("{id}\""))
            .replace("fx-003-station-id.m4a", &format!("{id}.m4a"));
        std::fs::write(dirs.library.join(format!("{id}.segment.json")), seg).unwrap();
        std::fs::copy(
            fixtures().join("fx-003-station-id.m4a"),
            dirs.library.join(format!("{id}.m4a")),
        )
        .unwrap();
    }

    fn library_keys(dirs: &Dirs) -> Vec<String> {
        list(dirs)
            .into_iter()
            .filter(|j| j.origin == Origin::Library)
            .map(|j| j.key)
            .collect()
    }

    #[test]
    fn library_ids_split_into_name_and_voice() {
        assert_eq!(library_parts("lib-weather-B"), ("weather", Some("B")));
        assert_eq!(library_parts("lib-intro-F1"), ("intro", Some("F1")));
        assert_eq!(library_parts("lib-station-id"), ("station-id", None));
        assert_eq!(
            library_parts("fx-003-station-id"),
            ("fx-003-station-id", None)
        );
        assert_eq!(library_title("lib-top-of-hour-C"), "top-of-hour");
    }

    #[test]
    fn the_library_lists_each_jingle_once_in_the_station_voice_else_another() {
        let (home, dirs) = seed("library-voices");
        // An old B library only: B is listed.
        add_take(&dirs, "lib-weather-B");
        assert_eq!(
            library_keys(&dirs),
            ["lib:lib-station-id-B", "lib:lib-weather-B"]
        );
        // A station-voice take next to B: C wins, B is not listed twice.
        add_take(&dirs, &format!("lib-station-id-{STATION_VOICE}"));
        // Another non-station voice sorts before B; still one take, the station's.
        add_take(&dirs, "lib-station-id-A");
        add_take(&dirs, "lib-weather-D");
        assert_eq!(
            library_keys(&dirs),
            ["lib:lib-station-id-C", "lib:lib-weather-B"],
            "C preferred; else the first other voice; one row per jingle"
        );
        let titles: Vec<String> = list(&dirs)
            .into_iter()
            .filter(|j| j.origin == Origin::Library)
            .map(|j| j.title)
            .collect();
        assert_eq!(titles, ["station-id", "weather"]);
        // A schedule or slot that remembers the B take finds the C one.
        assert_eq!(
            find(&dirs, "lib:lib-station-id-B").unwrap().key,
            "lib:lib-station-id-C"
        );
        // Once the B take is moved away it still resolves; a missing name does not.
        for ext in [".segment.json", ".m4a"] {
            std::fs::remove_file(dirs.library.join(format!("lib-weather-B{ext}"))).unwrap();
        }
        assert_eq!(
            find(&dirs, "lib:lib-weather-B").unwrap().key,
            "lib:lib-weather-D"
        );
        assert!(find(&dirs, "lib:lib-news-flash-B").is_none());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn library_audio_prefers_the_station_voice() {
        let home = temp_dir("library-audio");
        let wav = |id: &str| std::fs::write(home.join(format!("{id}.wav")), b"RIFF").unwrap();
        assert_eq!(library_audio(&home, "news-flash"), None);
        wav("lib-news-flash-B");
        wav("lib-news-flash-extra-C");
        assert_eq!(
            library_audio(&home, "news-flash"),
            Some(home.join("lib-news-flash-B.wav"))
        );
        wav(&format!("lib-news-flash-{STATION_VOICE}"));
        assert_eq!(
            library_audio(&home, "news-flash"),
            Some(home.join(format!("lib-news-flash-{STATION_VOICE}.wav")))
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn written_and_voiced_times_with_the_mtime_fallback() {
        let (home, dirs) = seed("times");
        let now = Utc::now();
        // A script: its created_at (exact); text only, so not voiced.
        let (id, _) =
            write_script(&dirs, "aside", "Hello there.", now - TimeDelta::minutes(25)).unwrap();
        let j = find(&dirs, &format!("script:{id}")).unwrap();
        let created = j.created.unwrap();
        assert!(!j.created_guessed);
        assert!((now - created - TimeDelta::minutes(25)).num_seconds().abs() <= 1);
        assert_eq!((j.voiced_at, j.voiced_guessed), (None, false));
        // Voiced by an older voice (no voiced_at): the segment file's
        // mtime, a guess.
        voice(&dirs, &id);
        let j = find(&dirs, &format!("script:{id}")).unwrap();
        assert!(j.voiced_guessed);
        assert!((Utc::now() - j.voiced_at.unwrap()).num_seconds() < 60);
        // A segment with no script and no created_at: its mtime, a guess.
        std::fs::copy(
            fixtures().join("fx-002-roundup.segment.json"),
            dirs.segments.join("fx-002-roundup.segment.json"),
        )
        .unwrap();
        std::fs::copy(
            fixtures().join("fx-002-roundup.m4a"),
            dirs.segments.join("fx-002-roundup.m4a"),
        )
        .unwrap();
        let j = find(&dirs, "seg:fx-002-roundup").unwrap();
        assert!(j.created_guessed && j.created.is_some());
        assert!(j.voiced_guessed && j.voiced_at.is_some());
        // The desk fixture: both fields, exact.
        let pending = fixtures().join("../pending/segments");
        for f in ["fx-011-desk-v2.segment.json", "fx-011-desk-v2.m4a"] {
            std::fs::copy(pending.join(f), dirs.segments.join(f)).unwrap();
        }
        let j = find(&dirs, "seg:fx-011-desk-v2").unwrap();
        let at = |s: &str| parse_time(Some(s));
        assert_eq!(
            (j.created, j.created_guessed),
            (at("2026-12-18T14:41:30Z"), false)
        );
        assert_eq!(
            (j.voiced_at, j.voiced_guessed),
            (at("2026-12-18T14:42:05Z"), false)
        );
        // The library has no times.
        let lib = find(&dirs, "lib:lib-station-id-B").unwrap();
        assert_eq!((lib.created, lib.voiced_at), (None, None));
        std::fs::remove_dir_all(home).unwrap();
    }

    pub(crate) fn voice(dirs: &Dirs, script_id: &str) {
        let seg = json!({
            "v": 1, "id": format!("{script_id}-seg"), "script_id": script_id,
            "kind": "aside", "priority": 30, "expires_at": "2099-01-01T00:00:00Z",
            "audio": format!("{script_id}.m4a"), "duration_seconds": 2.9,
            "loudness_lufs": -16, "transcript": "x", "effect": "am_1930s",
        });
        std::fs::copy(
            fixtures().join("fx-003-station-id.m4a"),
            dirs.segments.join(format!("{script_id}.m4a")),
        )
        .unwrap();
        std::fs::write(
            dirs.segments.join(format!("{script_id}-seg.segment.json")),
            seg.to_string(),
        )
        .unwrap();
    }

    fn t(s: &str) -> DateTime<Utc> {
        crate::segments::tests::at(s)
    }

    #[test]
    fn write_edit_voice_and_delete() {
        let (home, dirs) = seed("cycle");
        let list0 = list(&dirs);
        assert_eq!(list0.len(), 1);
        assert_eq!(list0[0].origin, Origin::Library);
        assert_eq!(list0[0].title, "station-id");
        assert!(list0[0].voiced());
        assert!(!list0[0].deletable());
        assert!(delete(&list0[0]).is_err(), "the library stays");

        let (id, path) = write_script(
            &dirs,
            "aside",
            "  ¡Hola, amigos! ¿Qué tal?\n\nДобрый вечер.  ",
            t("2026-12-18T12:00:00Z"),
        )
        .unwrap();
        assert_eq!(id, "hand-20261218-120000");
        let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["text"], "¡Hola, amigos! ¿Qué tal?\n\nДобрый вечер.");
        assert_eq!(v["expires_at"], "2026-12-25T12:00:00.000Z");
        assert_eq!(v["sources"][0]["type"], "station");
        assert_eq!(v["sources"][0]["title"], "written by hand");
        assert_eq!(v["target_seconds"], 3.0);
        assert!(!dirs.scripts.join(format!("{id}.script.json.tmp")).exists());
        // A second one in the same second gets its own id.
        let (id2, _) = write_script(&dirs, "breaking", "Two", t("2026-12-18T12:00:00Z")).unwrap();
        assert_eq!(id2, "hand-20261218-120000-2");
        assert!(write_script(&dirs, "weather", "x", Utc::now()).is_err());
        assert!(write_script(&dirs, "aside", "   ", Utc::now()).is_err());

        let j = find(&dirs, &format!("script:{id}")).unwrap();
        assert!(!j.voiced(), "text only");
        assert_eq!(j.title, "written by hand");
        assert_eq!(j.first_line(), "¡Hola, amigos! ¿Qué tal?");
        voice(&dirs, &id);
        let j = find(&dirs, &format!("script:{id}")).unwrap();
        assert_eq!(j.duration(), Some(2.9), "voiced");

        // Editing a voiced script: new text, the segment moved aside.
        let e = edit_script(&dirs, &j, "Nuevo texto").unwrap();
        let aside = e.moved_aside.unwrap();
        assert!(aside.join(format!("{id}-seg.segment.json")).exists());
        assert!(aside.join(format!("{id}.m4a")).exists());
        let j = find(&dirs, &format!("script:{id}")).unwrap();
        assert_eq!((j.voiced(), j.text.as_str()), (false, "Nuevo texto"));

        voice(&dirs, &id);
        let j = find(&dirs, &format!("script:{id}")).unwrap();
        let gone = delete(&j).unwrap();
        assert_eq!(gone.len(), 3, "{gone:?}");
        assert!(find(&dirs, &format!("script:{id}")).is_none());
        assert!(!dirs.segments.join(format!("{id}.m4a")).exists());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn scripts_newest_first_then_loose_segments_then_the_library() {
        let (home, dirs) = seed("order");
        write_script(&dirs, "aside", "old", t("2026-12-18T10:00:00Z")).unwrap();
        write_script(&dirs, "aside", "new", t("2026-12-18T11:00:00Z")).unwrap();
        std::fs::copy(
            fixtures().join("fx-001-breaking.segment.json"),
            dirs.segments.join("fx-001-breaking.segment.json"),
        )
        .unwrap();
        std::fs::copy(
            fixtures().join("fx-001-breaking.m4a"),
            dirs.segments.join("fx-001-breaking.m4a"),
        )
        .unwrap();
        let keys: Vec<String> = list(&dirs).into_iter().map(|j| j.key).collect();
        assert_eq!(
            keys,
            [
                "script:hand-20261218-110000",
                "script:hand-20261218-100000",
                "seg:fx-001-breaking",
                "lib:lib-station-id-B"
            ]
        );
        std::fs::remove_dir_all(home).unwrap();
    }
}
