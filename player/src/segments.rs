//! The spool between the voice and the player: `segments/` (read) and
//! `aired/` (written).
//!
//! A segment is ready when its `<id>.segment.json` parses and its audio
//! file is there (the voice renames both into place). It airs once: a
//! segment whose id has an `aired/<id>.aired.json` is done. An expired one
//! never airs. Among the ready ones the highest `priority` goes first,
//! then the one that expires soonest.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::json;

/// `segments/<id>.segment.json` (segment v1).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Segment {
    pub v: u32,
    pub id: String,
    pub script_id: String,
    pub kind: String,
    pub priority: u32,
    pub expires_at: String,
    pub audio: String,
    pub duration_seconds: f64,
    pub loudness_lufs: f64,
    pub transcript: String,
    #[serde(default)]
    pub effect: Option<String>,
    /// A short title from the writer (never read on air): the NOW line's
    /// rolling headline.
    #[serde(default)]
    pub title: Option<String>,
    /// For kind=routine: which piece of station furniture.
    #[serde(default)]
    pub routine: Option<String>,
    /// For kind=retro: the period it looks back on.
    #[serde(default)]
    pub covers: Option<serde_json::Value>,
    /// For routine=reminder: the calendar event.
    #[serde(default)]
    pub event: Option<serde_json::Value>,
    /// When the writer wrote its script (optional, RFC 3339).
    #[serde(default)]
    pub created_at: Option<String>,
    /// When the voice rendered it (optional, RFC 3339).
    #[serde(default)]
    pub voiced_at: Option<String>,
    /// Who reads it (cast): a speaker id, the lead of a duet.
    #[serde(default)]
    pub speaker: Option<String>,
    /// The voice reference it was rendered with.
    #[serde(default)]
    pub voice: Option<String>,
    /// A duet: 2 to 4 lines, with where each is in the audio.
    #[serde(default)]
    pub lines: Vec<SpeakerLine>,
}

/// One line of a two-voice jingle (segment v1 `$defs/line`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SpeakerLine {
    pub speaker: String,
    pub text: String,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub start_seconds: Option<f64>,
    #[serde(default)]
    pub end_seconds: Option<f64>,
}

impl Segment {
    /// Its kind, with routine / covers / event.
    pub fn info(&self) -> crate::kind::KindInfo {
        let mut v = json!({"kind": self.kind});
        if let Some(r) = &self.routine {
            v["routine"] = json!(r);
        }
        if let Some(c) = &self.covers {
            v["covers"] = c.clone();
        }
        if let Some(e) = &self.event {
            v["event"] = e.clone();
        }
        crate::kind::KindInfo::from_json(&v)
    }

    /// Who is speaking `position` seconds in: the line whose times hold
    /// it (between two lines: the one before), else the lead.
    pub fn speaker_at(&self, position: f64) -> Option<&str> {
        let mut now = None;
        for l in &self.lines {
            match l.start_seconds {
                Some(s) if s <= position => now = Some(l.speaker.as_str()),
                Some(_) => break,
                None => {}
            }
        }
        now.or(self.lines.first().map(|l| l.speaker.as_str()))
            .or(self.speaker.as_deref())
    }

    /// Everyone who speaks in it, lead first.
    pub fn speakers(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.speaker.as_deref().into_iter().collect();
        for l in &self.lines {
            if !v.contains(&l.speaker.as_str()) {
                v.push(&l.speaker);
            }
        }
        v
    }

    /// True for `"effect": "am_1930s"`: dry speech the player treats live.
    pub fn wants_radio_effect(&self) -> bool {
        self.effect.as_deref() == Some("am_1930s")
    }
}

/// A segment ready to air.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub segment: Segment,
    pub audio_path: PathBuf,
    pub expires: DateTime<Utc>,
}

/// What a look at `segments/` found.
#[derive(Debug, Default)]
pub struct Scan {
    /// Ready and not aired yet, best first.
    pub ready: Vec<Ready>,
    /// Ids past their `expires_at` (never aired).
    pub expired: Vec<String>,
    /// Files that are not valid segments, and why.
    pub broken: Vec<(PathBuf, String)>,
}

pub const SEGMENT_SUFFIX: &str = ".segment.json";
pub const AIRED_SUFFIX: &str = ".aired.json";

/// Reads `dir`; `done` holds the ids that aired already.
pub fn scan(dir: &Path, now: DateTime<Utc>, done: &HashSet<String>) -> Scan {
    let mut out = Scan::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(SEGMENT_SUFFIX))
        })
        .collect();
    paths.sort();
    for path in paths {
        match read_segment(&path) {
            Err(e) => out.broken.push((path, format!("{e:#}"))),
            Ok(None) => {} // its audio is not there yet
            Ok(Some(ready)) => {
                if done.contains(&ready.segment.id) {
                    continue;
                }
                if ready.expires <= now {
                    out.expired.push(ready.segment.id);
                } else {
                    out.ready.push(ready);
                }
            }
        }
    }
    out.ready.sort_by(|a, b| {
        b.segment
            .priority
            .cmp(&a.segment.priority)
            .then(a.expires.cmp(&b.expires))
            .then(a.segment.id.cmp(&b.segment.id))
    });
    out
}

/// A segment file; None while its audio is missing.
pub fn read_segment(path: &Path) -> Result<Option<Ready>> {
    let bytes = std::fs::read(path)?;
    let segment: Segment = serde_json::from_slice(&bytes).context("not a segment v1")?;
    anyhow::ensure!(segment.v == 1, "v is {}, not 1", segment.v);
    anyhow::ensure!(
        !segment.audio.contains('/') && !segment.audio.starts_with('.'),
        "audio must be a file name"
    );
    let expires = DateTime::parse_from_rfc3339(&segment.expires_at)
        .context("expires_at is not a date-time")?
        .with_timezone(&Utc);
    let audio_path = path.parent().unwrap_or(Path::new(".")).join(&segment.audio);
    if !audio_path.is_file() {
        return Ok(None);
    }
    Ok(Some(Ready {
        segment,
        audio_path,
        expires,
    }))
}

/// The audio of the newest segment in `dir` that asks for the radio
/// effect (aired or not, expired or not): what the player's settings
/// preview replays.
pub fn latest_effect_audio(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(SEGMENT_SUFFIX))
        })
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            let ready = read_segment(&p).ok()??;
            ready
                .segment
                .wants_radio_effect()
                .then_some((modified, ready.audio_path))
        })
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, audio)| audio)
}

/// What `aired/` says: which ids aired, and when each airing ended.
#[derive(Debug, Default, Clone)]
pub struct AiredLog {
    pub ids: HashSet<String>,
    /// (aired_at, ended_at) of each airing.
    pub airings: Vec<(DateTime<Utc>, DateTime<Utc>)>,
}

#[derive(Deserialize)]
struct AiredFile {
    id: String,
    aired_at: String,
    #[serde(default)]
    played_seconds: f64,
}

/// Reads `aired/` (any file that does not parse is skipped); read again
/// only when the folder changed ([`crate::spool_cache`]).
pub fn read_aired(dir: &Path) -> AiredLog {
    static LOGS: crate::spool_cache::DirCache<AiredLog> = crate::spool_cache::DirCache::new();
    LOGS.get(&[dir], || read_aired_fresh(dir))
}

fn read_aired_fresh(dir: &Path) -> AiredLog {
    let mut log = AiredLog::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return log;
    };
    for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
        let is_aired = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(AIRED_SUFFIX));
        if !is_aired {
            continue;
        }
        let Some(file) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<AiredFile>(&b).ok())
        else {
            continue;
        };
        if let Ok(at) = DateTime::parse_from_rfc3339(&file.aired_at) {
            let at = at.with_timezone(&Utc);
            let ended = at + TimeDelta::milliseconds((file.played_seconds.max(0.) * 1000.) as i64);
            log.airings.push((at, ended));
        }
        log.ids.insert(file.id);
    }
    log
}

/// One airing read from `aired/<...>.aired.json`, for the timeline and
/// the studio's aired marks.
#[derive(Clone, Debug, PartialEq)]
pub struct AiredRec {
    pub id: String,
    pub script_id: String,
    pub kind: String,
    pub aired_at: DateTime<Utc>,
    pub played: f64,
    pub completed: bool,
    pub transcript: String,
}

#[derive(Deserialize)]
struct AiredFull {
    id: String,
    #[serde(default)]
    script_id: String,
    #[serde(default)]
    kind: String,
    aired_at: String,
    #[serde(default)]
    played_seconds: f64,
    #[serde(default = "yes")]
    completed: bool,
    #[serde(default)]
    transcript: String,
}

fn yes() -> bool {
    true
}

/// Every airing in `aired/` since `since`, oldest first (files that do
/// not parse are skipped), at most the newest `keep`.
pub fn aired_records(dir: &Path, since: DateTime<Utc>, keep: usize) -> Vec<AiredRec> {
    static ALL: crate::spool_cache::DirCache<std::sync::Arc<Vec<AiredRec>>> =
        crate::spool_cache::DirCache::new();
    let all = ALL.get(&[dir], || std::sync::Arc::new(aired_all(dir)));
    let mut out: Vec<AiredRec> = all
        .iter()
        .filter(|r| r.aired_at >= since)
        .cloned()
        .collect();
    if out.len() > keep {
        out.drain(..out.len() - keep);
    }
    out
}

/// Every airing in `aired/`, oldest first. An airing file is written once:
/// each is parsed once per run (again only if its mtime moves), later
/// reads only list the folder (incremental).
fn aired_all(dir: &Path) -> Vec<AiredRec> {
    type Parsed = std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, AiredRec)>;
    static PARSED: std::sync::Mutex<Option<Parsed>> = std::sync::Mutex::new(None);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(AIRED_SUFFIX))
        })
        .collect();
    let mut guard = PARSED.lock().unwrap_or_else(|e| e.into_inner());
    let parsed = guard.get_or_insert_with(Default::default);
    // Gone files are forgotten (only this folder's: others stay).
    parsed.retain(|p, _| p.parent() != Some(dir) || paths.contains(p));
    let mut out: Vec<AiredRec> = paths
        .into_iter()
        .filter_map(|p| {
            let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            if let Some((m, r)) = parsed.get(&p)
                && *m == mtime
            {
                return Some(r.clone());
            }
            let r = parse_aired(&p)?;
            parsed.insert(p, (mtime, r.clone()));
            Some(r)
        })
        .collect();
    out.sort_by(|a, b| a.aired_at.cmp(&b.aired_at).then(a.id.cmp(&b.id)));
    out
}

fn parse_aired(p: &Path) -> Option<AiredRec> {
    let f: AiredFull = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    let at = DateTime::parse_from_rfc3339(&f.aired_at)
        .ok()?
        .with_timezone(&Utc);
    Some(AiredRec {
        script_id: if f.script_id.is_empty() {
            f.id.clone()
        } else {
            f.script_id
        },
        id: f.id,
        kind: f.kind,
        aired_at: at,
        played: f.played_seconds.max(0.),
        completed: f.completed,
        transcript: f.transcript,
    })
}

/// The air policy from the player's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    pub min_gap_minutes: f64,
    pub max_per_hour: u32,
    /// Breaking segments ignore the min gap (they still count per hour).
    pub breaking_skips_gap: bool,
}

/// Why nothing may air now.
#[derive(Clone, Debug, PartialEq)]
pub enum Hold {
    /// The last jingle ended too recently; free again at this time.
    Gap(DateTime<Utc>),
    /// `max_per_hour` aired in the last 60 minutes.
    HourFull,
}

impl Policy {
    /// May a segment air now? `breaking`: the segment is breaking news.
    pub fn check(&self, log: &AiredLog, now: DateTime<Utc>, breaking: bool) -> Result<(), Hold> {
        let hour_ago = now - TimeDelta::hours(1);
        let in_hour = log.airings.iter().filter(|(at, _)| *at > hour_ago).count();
        if in_hour >= self.max_per_hour as usize {
            return Err(Hold::HourFull);
        }
        if breaking && self.breaking_skips_gap {
            return Ok(());
        }
        if let Some(last_end) = log.airings.iter().map(|(_, end)| *end).max() {
            let free = last_end + TimeDelta::milliseconds((self.min_gap_minutes * 60_000.) as i64);
            if free > now {
                return Err(Hold::Gap(free));
            }
        }
        Ok(())
    }
}

/// A UTC time as aired v1 wants it: `2026-12-18T10:05:00.123Z`.
pub fn timestamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Writes `aired/<id>.aired.json` (aired v1) atomically. A segment that
/// aired before (a library jingle aired twice) keeps its first file; the
/// repeat goes to `aired/<id>.<aired_at stamp>.aired.json`, so every airing
/// is recorded (readers take the id from the content).
pub fn write_aired(
    dir: &Path,
    segment: &Segment,
    aired_at: DateTime<Utc>,
    played_seconds: f64,
    completed: bool,
) -> Result<PathBuf> {
    let record = json!({
        "v": 1,
        "id": segment.id,
        "script_id": segment.script_id,
        // aired v1 lists the four older kinds: routine is written as
        // station_id, news and retro as roundup.
        "kind": segment.info().aired_kind(),
        "aired_at": timestamp(aired_at),
        "played_seconds": (played_seconds.max(0.) * 1000.).round() / 1000.,
        "completed": completed,
        "transcript": segment.transcript,
    });
    let mut path = dir.join(format!("{}{AIRED_SUFFIX}", segment.id));
    let stamp = aired_at.format("%Y%m%dT%H%M%S%3fZ");
    let mut n = 1;
    while path.exists() {
        let extra = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        path = dir.join(format!("{}.{stamp}{extra}{AIRED_SUFFIX}", segment.id));
        n += 1;
    }
    let mut bytes = serde_json::to_vec_pretty(&record)?;
    bytes.push(b'\n');
    crate::home::write_atomically(&path, &bytes)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/segments")
            .canonicalize()
            .unwrap()
    }

    pub(crate) fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn fixtures_in_priority_order_and_the_expired_one_left_out() {
        let s = scan(&fixtures(), at("2026-12-18T12:00:00Z"), &HashSet::new());
        let ids: Vec<&str> = s.ready.iter().map(|r| r.segment.id.as_str()).collect();
        assert_eq!(
            ids,
            ["fx-001-breaking", "fx-002-roundup", "fx-003-station-id"]
        );
        assert_eq!(s.expired, ["fx-004-expired"]);
        assert!(s.broken.is_empty());
        assert!(s.ready[0].audio_path.ends_with("fx-001-breaking.m4a"));
        assert!(!s.ready[0].segment.wants_radio_effect());
        let done: HashSet<String> = ["fx-001-breaking".to_string()].into();
        let s = scan(&fixtures(), at("2026-12-18T12:00:00Z"), &done);
        assert_eq!(s.ready[0].segment.id, "fx-002-roundup");
        // After 2030 everything has expired.
        let s = scan(&fixtures(), at("2031-01-01T00:00:00Z"), &HashSet::new());
        assert!(s.ready.is_empty());
        assert_eq!(s.expired.len(), 4);
    }

    #[test]
    fn missing_audio_waits_and_junk_is_reported() {
        let dir = crate::settings::tests::temp_dir("segments-wait");
        let json = std::fs::read_to_string(fixtures().join("fx-003-station-id.segment.json"))
            .unwrap()
            .replace("\"transcript\"", "\"effect\": \"am_1930s\", \"transcript\"");
        std::fs::write(dir.join("fx-003-station-id.segment.json"), json).unwrap();
        std::fs::write(dir.join("junk.segment.json"), "{").unwrap();
        std::fs::write(dir.join("half.segment.json.tmp"), "{").unwrap();
        let now = at("2026-12-18T12:00:00Z");
        let s = scan(&dir, now, &HashSet::new());
        assert!(s.ready.is_empty(), "no audio yet");
        assert_eq!(s.broken.len(), 1);
        std::fs::copy(
            fixtures().join("fx-003-station-id.m4a"),
            dir.join("fx-003-station-id.m4a"),
        )
        .unwrap();
        let s = scan(&dir, now, &HashSet::new());
        assert_eq!(s.ready.len(), 1);
        assert!(s.ready[0].segment.wants_radio_effect());
        assert_eq!(
            latest_effect_audio(&dir),
            Some(dir.join("fx-003-station-id.m4a"))
        );
        assert_eq!(
            latest_effect_audio(&fixtures()),
            None,
            "no fixture asks for it"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn aired_files_round_trip_and_feed_the_policy() {
        let dir = crate::settings::tests::temp_dir("aired");
        let seg = scan(&fixtures(), at("2026-12-18T12:00:00Z"), &HashSet::new()).ready[2]
            .segment
            .clone();
        let path = write_aired(&dir, &seg, at("2026-12-18T12:00:00.5Z"), 2.9504, true).unwrap();
        assert!(path.ends_with("fx-003-station-id.aired.json"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(r#""aired_at": "2026-12-18T12:00:00.500Z""#),
            "{text}"
        );
        assert!(text.contains(r#""played_seconds": 2.95"#), "{text}");
        // Airing it again keeps the first record.
        let again = write_aired(&dir, &seg, at("2026-12-18T12:30:00Z"), 2.9, true).unwrap();
        assert!(
            again.ends_with("fx-003-station-id.20261218T123000000Z.aired.json"),
            "{again:?}"
        );
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("12:00:00.500Z")
        );
        assert_eq!(read_aired(&dir).airings.len(), 2);
        std::fs::remove_file(&again).unwrap();
        let log = read_aired(&dir);
        assert!(log.ids.contains("fx-003-station-id"));
        let policy = Policy {
            min_gap_minutes: 5.,
            max_per_hour: 2,
            breaking_skips_gap: true,
        };
        assert_eq!(
            policy.check(&log, at("2026-12-18T12:01:00Z"), false),
            Err(Hold::Gap(at("2026-12-18T12:05:03.450Z")))
        );
        // Breaking news skips the gap, unless the setting is off.
        assert_eq!(policy.check(&log, at("2026-12-18T12:01:00Z"), true), Ok(()));
        let strict = Policy {
            breaking_skips_gap: false,
            ..policy
        };
        assert_eq!(
            strict.check(&log, at("2026-12-18T12:01:00Z"), true),
            Err(Hold::Gap(at("2026-12-18T12:05:03.450Z")))
        );
        assert_eq!(
            policy.check(&log, at("2026-12-18T12:05:04Z"), false),
            Ok(())
        );
        let mut busy = log.clone();
        busy.airings
            .push((at("2026-12-18T11:30:00Z"), at("2026-12-18T11:30:10Z")));
        assert_eq!(
            policy.check(&busy, at("2026-12-18T12:20:00Z"), false),
            Err(Hold::HourFull)
        );
        // The hourly cap holds breaking news too.
        assert_eq!(
            policy.check(&busy, at("2026-12-18T12:20:00Z"), true),
            Err(Hold::HourFull)
        );
        assert_eq!(
            policy.check(&busy, at("2026-12-18T12:31:00Z"), false),
            Ok(())
        );
        assert_eq!(
            policy.check(&AiredLog::default(), at("2026-12-18T12:00:00Z"), false),
            Ok(())
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
