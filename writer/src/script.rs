//! R4: one script.v1 builder and one way to write a script file, for every generator: the
//! news, merges, routine, retro and weather [`Script`]s, the reminder's own struct and the
//! desk's JSON (`git-news --from`, `regenerate`). Ids never collide with a script, segment or
//! aired file ([`fresh_id`], [`present`]); writes are atomic.

use crate::llm::Origin;
use crate::util::write_atomic;
use anyhow::Result;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    /// The inbox item this source is (inbox.v1 id), so the news slots do not repeat it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub v: u32,
    pub id: String,
    pub kind: String,
    pub priority: u32,
    pub created_at: String,
    pub expires_at: String,
    pub target_seconds: f64,
    pub text: String,
    pub sources: Vec<Source>,
    /// For kind `routine`: intro, closing, station_id, weather, time_check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    /// For kind `retro`: the period it looks back on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covers: Option<Covers>,
    /// T3c: air as soon as it is voiced, even in manual mode (the merge news after a restart).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub air_asap: bool,
    /// W1: who wrote the words, script v1's optional `origin` (`claude` | `template`), set by
    /// [`label`] when the script is written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// L3: the model that wrote the words (script v1 `model`), set by [`label`] for local words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// T3e: the headline the player rolls along the position line while the jingle airs
    /// (at most [`crate::headline::MAX_CHARS`] characters; never read on air).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Covers {
    pub from: String,
    pub to: String,
    pub label: String,
}

impl Script {
    /// A script v1 written `now`, aired until `now + ttl`; no routine, covers, air_asap,
    /// origin or title yet (see the setters).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        kind: &str,
        priority: u32,
        now: DateTime<Utc>,
        ttl: Duration,
        target_seconds: f64,
        text: String,
        sources: Vec<Source>,
    ) -> Script {
        Script {
            v: 1,
            id: id.into(),
            kind: kind.into(),
            priority,
            created_at: ts(now),
            expires_at: ts(now + ttl),
            target_seconds,
            text,
            sources,
            routine: None,
            covers: None,
            air_asap: false,
            origin: None,
            model: None,
            title: None,
        }
    }

    pub fn routine(mut self, r: &str) -> Script {
        self.routine = Some(r.into());
        self
    }

    pub fn covers(mut self, from: DateTime<Utc>, to: DateTime<Utc>, label: String) -> Script {
        self.covers = Some(Covers {
            from: ts(from),
            to: ts(to),
            label,
        });
        self
    }

    pub fn air_asap(mut self, air_asap: bool) -> Script {
        self.air_asap = air_asap;
        self
    }

    pub fn title(mut self, title: Option<String>) -> Script {
        self.title = title;
        self
    }
}

impl Source {
    pub fn new(kind: &str, title: impl Into<String>) -> Source {
        Source {
            kind: kind.into(),
            title: title.into(),
            id: None,
        }
    }

    /// With the inbox item id it stands for.
    pub fn with_id(mut self, id: impl Into<String>) -> Source {
        self.id = Some(id.into());
        self
    }
}

/// `<dir>/<id>.script.json`.
pub fn path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.script.json"))
}

/// Write any script JSON (pretty, one trailing newline) as `<dir>/<id>.script.json`,
/// atomically.
pub fn write_json<T: Serialize + ?Sized>(dir: &Path, id: &str, s: &T) -> Result<PathBuf> {
    let p = path(dir, id);
    // Cast: with `[writer] cast_emit`, a script of the spool without a speaker gets the one the
    // rundown gives its time (docs/cast-design.md); otherwise written exactly as before.
    let mut json = match crate::slots::speakers::stamp(dir, s) {
        Some(v) => serde_json::to_string_pretty(&v)?,
        None => serde_json::to_string_pretty(s)?,
    };
    json.push('\n');
    write_atomic(&p, json.as_bytes())?;
    Ok(p)
}

/// The script is already in the spool at `home`: written, voiced or aired.
pub fn present(home: &Path, id: &str) -> bool {
    id_taken(id, &home.join("scripts"), home)
}

pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn write_script(dir: &Path, s: &Script) -> Result<PathBuf> {
    write_json(dir, &s.id, s)
}

/// W1: the `sources[]` note that tells any reader where the words came from and, for a
/// template, why (script v1 `origin` says only claude / template; the reason has no field): `{"type":"station","title":"words: claude"}` or
/// `{"type":"station","title":"words: template (claude timed out after 90 s)"}`. It goes last,
/// so the player's title (the first source) is unchanged.
pub const WORDS_NOTE: &str = "words: ";

pub fn words_note(origin: Origin, fallback_reason: Option<&str>) -> String {
    match (origin, fallback_reason) {
        (Origin::Template, Some(r)) => format!("{WORDS_NOTE}template ({r})"),
        (o, _) => format!("{WORDS_NOTE}{}", o.as_str()),
    }
}

/// A `sources[]` entry that is a words note.
pub fn is_words_note(kind: &str, title: &str) -> bool {
    kind == "station" && title.starts_with(WORDS_NOTE)
}

/// Set `origin` (and `model`, L3) and add (or replace) the words note of [`words_note`].
pub fn label(s: &mut Script, origin: Origin, fallback_reason: Option<&str>) {
    s.origin = Some(origin.as_str().into());
    s.model = origin.model();
    s.sources.retain(|x| !is_words_note(&x.kind, &x.title));
    s.sources.push(Source {
        kind: "station".into(),
        title: words_note(origin, fallback_reason),
        id: None,
    });
}

/// Whether a script id is taken: a script in `out_dir`, or a segment / aired file in the spool
/// (`home`, and the `segments/` and `aired/` next to `out_dir`). The voice skips a script whose
/// segment exists, so reusing an id would leave the old audio on air.
pub fn id_taken(id: &str, out_dir: &Path, home: &Path) -> bool {
    let mut places = vec![path(out_dir, id)];
    let mut roots = vec![home.to_path_buf()];
    if let Some(parent) = out_dir.parent() {
        roots.push(parent.to_path_buf());
    }
    for r in roots {
        places.push(r.join("segments").join(format!("{id}.segment.json")));
        places.push(r.join("aired").join(format!("{id}.aired.json")));
    }
    places.iter().any(|p| p.exists())
}

/// W1: a fresh script id: `base` when it is free, else `base-<4 hex>` (from the clock and the
/// process id; tried until free). Pressing "g" twice gives two files, never an overwrite.
pub fn fresh_id(base: &str, out_dir: &Path, home: &Path) -> String {
    if !id_taken(base, out_dir, home) {
        return base.to_string();
    }
    use sha2::{Digest, Sha256};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for i in 0u32.. {
        let mut h = Sha256::new();
        h.update(format!("{base}\0{nanos}\0{}\0{i}", std::process::id()).as_bytes());
        let hex: String = h
            .finalize()
            .iter()
            .take(2)
            .map(|b| format!("{b:02x}"))
            .collect();
        let id = format!("{base}-{hex}");
        if !id_taken(&id, out_dir, home) {
            return id;
        }
    }
    unreachable!()
}

/// One written script, for the human summary and the `done` JSON line.
#[derive(Debug, Clone, Serialize)]
pub struct Made {
    pub path: PathBuf,
    pub id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routine: Option<String>,
    pub origin: &'static str,
    pub fallback_reason: Option<String>,
    pub words: usize,
    pub seconds: f64,
    pub target_seconds: f64,
    /// T3e: the headline (script `title`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// What a fresh write needs to know about the script it wrote.
pub struct Wrote<'a> {
    pub path: PathBuf,
    pub id: String,
    pub kind: &'a str,
    pub routine: Option<&'a str>,
    pub text: &'a str,
    pub target_seconds: f64,
    pub title: Option<String>,
}

impl Made {
    /// The summary of a script just written; the fallback reason only for template words.
    pub fn new(w: Wrote, origin: Origin, fallback_reason: Option<String>) -> Made {
        let words = w.text.split_whitespace().count();
        Made {
            path: w.path,
            id: w.id,
            kind: w.kind.to_string(),
            routine: w.routine.map(String::from),
            origin: origin.as_str(),
            fallback_reason: if origin == Origin::Template {
                fallback_reason
            } else {
                None
            },
            words,
            seconds: crate::length::seconds_for(words),
            target_seconds: w.target_seconds,
            title: w.title,
        }
    }
}

/// The start of every fresh write: exit 2 when a cancel came in, report the stage, make
/// `out_dir`, and pick a free id for `base` ([`fresh_id`]).
pub fn fresh_slot(out_dir: &Path, home: &Path, base: &str) -> Result<String> {
    crate::progress::check_cancel();
    crate::progress::stage("write", base);
    std::fs::create_dir_all(out_dir)?;
    Ok(fresh_id(base, out_dir, home))
}

/// W1: write `s` under a fresh id ([`fresh_id`]) with its words note ([`label`]); never
/// overwrites. Exits 2 instead when a cancel came in.
pub fn write_fresh(
    out_dir: &Path,
    home: &Path,
    mut s: Script,
    origin: Origin,
    fallback_reason: Option<String>,
) -> Result<Made> {
    s.id = fresh_slot(out_dir, home, &s.id)?;
    label(&mut s, origin, fallback_reason.as_deref());
    let path = write_script(out_dir, &s)?;
    Ok(Made::new(
        Wrote {
            path,
            id: s.id.clone(),
            kind: &s.kind,
            routine: s.routine.as_deref(),
            text: &s.text,
            target_seconds: s.target_seconds,
            title: s.title.clone(),
        },
        origin,
        fallback_reason,
    ))
}
