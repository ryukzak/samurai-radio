//! Script v1 (writer -> voice) in, segment v1 (voice -> player) out, and the render queue.

use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What a jingle is (contracts/README.md "Jingle kinds"). The last three are the older v1 values:
/// roundup and aside mean news, station_id means routine with routine=station_id. Any other value
/// (a future kind) parses as `Unknown`: it renders like news and goes out as `news`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Routine,
    News,
    Breaking,
    Retro,
    Roundup,
    Aside,
    StationId,
    #[serde(other)]
    Unknown,
}

/// The four kinds the station schedules and stings by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Routine,
    News,
    Breaking,
    Retro,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Routine => "routine",
            Kind::News => "news",
            Kind::Breaking => "breaking",
            Kind::Retro => "retro",
            Kind::Roundup => "roundup",
            Kind::Aside => "aside",
            Kind::StationId => "station_id",
            Kind::Unknown => "unknown",
        }
    }

    /// The kind written into a segment: the script's own, or `news` for an unknown one (the
    /// segment schema only takes the seven contract values).
    pub fn for_segment(self) -> Kind {
        match self {
            Kind::Unknown => Kind::News,
            k => k,
        }
    }

    pub fn family(self) -> Family {
        match self {
            Kind::Routine | Kind::StationId => Family::Routine,
            Kind::News | Kind::Roundup | Kind::Aside | Kind::Unknown => Family::News,
            Kind::Breaking => Family::Breaking,
            Kind::Retro => Family::Retro,
        }
    }
}

impl Serialize for Kind {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> std::result::Result<S::Ok, S::Error> {
        ser.serialize_str(self.for_segment().as_str())
    }
}

/// For kind=routine: which piece of station furniture. A future value parses as `Unknown` and is
/// not copied into the segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Routine {
    Intro,
    Closing,
    StationId,
    Weather,
    TimeCheck,
    #[serde(other)]
    Unknown,
}

/// For kind=retro: the period the jingle looks back on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Covers {
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Script {
    pub v: u32,
    pub id: String,
    pub kind: Kind,
    pub priority: u8,
    pub created_at: String,
    pub expires_at: String,
    #[allow(dead_code)]
    pub target_seconds: f64,
    pub text: String,
    #[serde(default)]
    pub routine: Option<Routine>,
    #[serde(default)]
    pub covers: Option<Covers>,
    /// Writer-desk fields (contract v1, optional). The voice never interprets them: it copies
    /// them unchanged into the segment.
    #[serde(flatten)]
    pub desk: Desk,
}

/// Optional writer-desk fields that pass through script -> segment untouched.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Desk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub air_hint: Option<serde_json::Value>,
}

/// Ids become file names, so they must match the contract pattern `^[A-Za-z0-9._-]{1,120}$`
/// (and not be `.`/`..`).
pub fn valid_id(id: &str) -> bool {
    (1..=120).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && id != "."
        && id != ".."
}

fn parse_time(s: &str, field: &str) -> Result<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(s)
        .with_context(|| format!("{field} is not an RFC 3339 date-time: {s:?}"))
}

impl Script {
    pub fn parse(json: &str) -> Result<Script> {
        let s: Script = serde_json::from_str(json).context("not a script v1")?;
        if s.v != 1 {
            bail!("unsupported script version v={}", s.v);
        }
        if !valid_id(&s.id) {
            bail!("invalid id {:?}", s.id);
        }
        if s.priority > 100 {
            bail!("priority {} out of range 0..100", s.priority);
        }
        if s.text.trim().is_empty() {
            bail!("text is empty");
        }
        parse_time(&s.created_at, "created_at")?;
        parse_time(&s.expires_at, "expires_at")?;
        let mut s = s;
        if s.routine == Some(Routine::Unknown) {
            s.routine = None;
        }
        // A period that is not two date-times would make the segment invalid: drop it, keep the jingle.
        if let Some(c) = &s.covers
            && (parse_time(&c.from, "covers.from").is_err()
                || parse_time(&c.to, "covers.to").is_err())
        {
            s.covers = None;
        }
        Ok(s)
    }

    pub fn load(path: &Path) -> Result<Script> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Script::parse(&text).with_context(|| format!("{}", path.display()))
    }

    pub fn expires(&self) -> DateTime<Utc> {
        parse_time(&self.expires_at, "expires_at")
            .expect("checked in parse")
            .with_timezone(&Utc)
    }

    pub fn created(&self) -> DateTime<Utc> {
        parse_time(&self.created_at, "created_at")
            .expect("checked in parse")
            .with_timezone(&Utc)
    }

    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires() <= now
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    pub v: u32,
    pub id: String,
    pub script_id: String,
    pub kind: Kind,
    pub priority: u8,
    pub expires_at: String,
    /// When the jingle text was generated: the script's created_at, copied as is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// When the voice finished rendering the audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voiced_at: Option<String>,
    pub audio: String,
    pub duration_seconds: f64,
    pub loudness_lufs: f64,
    pub transcript: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine: Option<Routine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covers: Option<Covers>,
    #[serde(flatten)]
    pub desk: Desk,
}

pub fn segment_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.segment.json"))
}

pub fn audio_name(id: &str) -> String {
    format!("{id}.wav")
}

/// Write JSON via `<path>.tmp` + rename.
pub fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = crate::audio::tmp_path(path);
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("renaming {}", tmp.display()))?;
    Ok(())
}

/// What the worker should do with the scripts folder right now.
#[derive(Debug, Default)]
pub struct Plan {
    /// To render, highest priority first.
    pub queue: Vec<(PathBuf, Script)>,
    /// Expired and not rendered: never rendered.
    pub expired: Vec<String>,
    /// Already has a segment or an aired file.
    pub done: Vec<String>,
    /// Unreadable or invalid script files.
    pub invalid: Vec<(PathBuf, String)>,
}

/// Render order: priority (highest first), then the oldest script, then the file written first
/// (one batch of merge news shares created_at; the writer writes the oldest merge first, AIR-6),
/// then id.
pub fn sort_queue(q: &mut [(PathBuf, Script)]) {
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    q.sort_by_cached_key(|(p, s)| {
        (
            std::cmp::Reverse(s.priority),
            s.created(),
            mtime(p),
            s.id.clone(),
        )
    });
}

/// Scan `home/scripts/*.script.json` and decide what to render.
pub fn plan(home: &Path, now: DateTime<Utc>) -> Plan {
    let mut p = Plan::default();
    let Ok(rd) = std::fs::read_dir(home.join("scripts")) else {
        return p;
    };
    let segments = home.join("segments");
    let aired = home.join("aired");
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".script.json"))
        })
        .collect();
    paths.sort();
    for path in paths {
        let s = match Script::load(&path) {
            Ok(s) => s,
            Err(e) => {
                p.invalid.push((path, format!("{e:#}")));
                continue;
            }
        };
        if segment_path(&segments, &s.id).exists()
            || aired.join(format!("{}.aired.json", s.id)).exists()
        {
            p.done.push(s.id);
        } else if s.is_expired(now) {
            p.expired.push(s.id);
        } else {
            p.queue.push((path, s));
        }
    }
    sort_queue(&mut p.queue);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures")
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-18T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn temp_home(name: &str) -> PathBuf {
        let h = std::env::temp_dir().join(format!("rv-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        std::fs::create_dir_all(h.join("scripts")).unwrap();
        h
    }

    fn copy_script(home: &Path, name: &str) {
        std::fs::copy(
            fixtures().join("scripts").join(name),
            home.join("scripts").join(name),
        )
        .unwrap();
    }

    #[test]
    fn every_fixture_script_parses() {
        for e in std::fs::read_dir(fixtures().join("scripts")).unwrap() {
            let p = e.unwrap().path();
            Script::load(&p).unwrap();
        }
    }

    #[test]
    fn rejects_bad_ids_and_empty_text() {
        let ok = std::fs::read_to_string(fixtures().join("scripts/fx-003-station-id.script.json"))
            .unwrap();
        assert!(Script::parse(&ok).is_ok());
        for bad_id in ["../etc", "a/b", "", "..", "sp ace"] {
            let j = ok.replace("\"fx-003-station-id\"", &format!("{bad_id:?}"));
            assert!(Script::parse(&j).is_err(), "{bad_id}");
        }
        assert!(
            Script::parse(&ok.replace("You're listening to Samurai Radio! ... Stay tuned!", "  "))
                .is_err()
        );
        assert!(Script::parse(&ok.replace("\"v\": 1", "\"v\": 2")).is_err());
        assert!(Script::parse(&ok.replace("2030-01-01T00:00:00Z", "tomorrow")).is_err());
        assert!(Script::parse("{}").is_err());
    }

    #[test]
    fn expiry() {
        let fx4 = Script::load(&fixtures().join("scripts/fx-004-expired.script.json")).unwrap();
        let fx3 = Script::load(&fixtures().join("scripts/fx-003-station-id.script.json")).unwrap();
        assert!(fx4.is_expired(now()));
        assert!(!fx3.is_expired(now()));
        // exactly at expires_at counts as expired
        let at = DateTime::parse_from_rfc3339("2030-01-01T00:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);
        assert!(fx3.is_expired(at));
    }

    #[test]
    fn plan_orders_by_priority_and_skips_expired_done_and_invalid() {
        let h = temp_home("plan");
        for f in [
            "fx-001-breaking.script.json",
            "fx-002-roundup.script.json",
            "fx-003-station-id.script.json",
            "fx-004-expired.script.json",
            "fx-005-git-merge.script.json",
        ] {
            copy_script(&h, f);
        }
        std::fs::write(h.join("scripts/broken.script.json"), "{ not json").unwrap();
        std::fs::write(h.join("scripts/ignored.txt"), "x").unwrap();
        let p = plan(&h, now());
        let ids: Vec<&str> = p.queue.iter().map(|(_, s)| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "fx-001-breaking",
                "fx-005-git-merge",
                "fx-002-roundup",
                "fx-003-station-id"
            ]
        );
        assert_eq!(p.expired, ["fx-004-expired"]);
        assert_eq!(p.invalid.len(), 1);
        assert!(p.done.is_empty());

        // A segment or an aired file means: never render again.
        std::fs::create_dir_all(h.join("segments")).unwrap();
        std::fs::create_dir_all(h.join("aired")).unwrap();
        std::fs::write(segment_path(&h.join("segments"), "fx-001-breaking"), "{}").unwrap();
        std::fs::copy(
            fixtures().join("aired/fx-003-station-id.aired.json"),
            h.join("aired/fx-003-station-id.aired.json"),
        )
        .unwrap();
        let p = plan(&h, now());
        let ids: Vec<&str> = p.queue.iter().map(|(_, s)| s.id.as_str()).collect();
        assert_eq!(ids, ["fx-005-git-merge", "fx-002-roundup"]);
        let mut done = p.done.clone();
        done.sort();
        assert_eq!(done, ["fx-001-breaking", "fx-003-station-id"]);
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn ties_break_by_age_then_id() {
        let base =
            std::fs::read_to_string(fixtures().join("scripts/fx-003-station-id.script.json"))
                .unwrap();
        let mk = |id: &str, created: &str| {
            let j = base
                .replace("fx-003-station-id", id)
                .replace("2026-12-18T10:00:00Z", created);
            (PathBuf::from(id), Script::parse(&j).unwrap())
        };
        let mut q = vec![
            mk("b", "2026-12-18T10:00:00Z"),
            mk("c", "2026-12-18T09:00:00Z"),
            mk("a", "2026-12-18T10:00:00Z"),
        ];
        sort_queue(&mut q);
        let ids: Vec<&str> = q.iter().map(|(_, s)| s.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
    }

    /// AIR-6: a batch with one created_at renders in the order the files were written.
    #[test]
    fn same_age_renders_in_file_order() {
        let h = temp_home("file-order");
        let base =
            std::fs::read_to_string(fixtures().join("scripts/fx-003-station-id.script.json"))
                .unwrap();
        let t0 = std::time::SystemTime::now();
        let mk = |id: &str, secs: u64| {
            let path = h.join(format!("{id}.script.json"));
            std::fs::write(&path, base.replace("fx-003-station-id", id)).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(t0 + std::time::Duration::from_secs(secs))
                .unwrap();
            let j = std::fs::read_to_string(&path).unwrap();
            (path, Script::parse(&j).unwrap())
        };
        let mut q = vec![mk("a-newest", 3), mk("z-oldest", 1), mk("m-middle", 2)];
        sort_queue(&mut q);
        let ids: Vec<&str> = q.iter().map(|(_, s)| s.id.as_str()).collect();
        assert_eq!(ids, ["z-oldest", "m-middle", "a-newest"]);
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn segment_serializes_effect_only_when_set() {
        let mut s = Segment {
            v: 1,
            id: "x".into(),
            script_id: "x".into(),
            kind: Kind::StationId,
            priority: 10,
            expires_at: "2030-01-01T00:00:00Z".into(),
            created_at: None,
            voiced_at: None,
            audio: "x.wav".into(),
            duration_seconds: 1.5,
            loudness_lufs: -16.0,
            transcript: "hi".into(),
            effect: Some("am_1930s".into()),
            routine: None,
            covers: None,
            desk: Desk::default(),
        };
        let j = serde_json::to_value(&s).unwrap();
        for k in [
            "created_at",
            "voiced_at",
            "title",
            "draft",
            "origin",
            "replaces",
            "air_hint",
        ] {
            assert!(j.get(k).is_none(), "{k} must be absent when unset");
        }
        assert_eq!(j["effect"], "am_1930s");
        assert_eq!(j["kind"], "station_id");
        s.effect = None;
        assert!(serde_json::to_value(&s).unwrap().get("effect").is_none());
    }

    #[test]
    fn jingle_kinds_routine_and_covers_parse() {
        let load = |n: &str| Script::load(&fixtures().join("scripts").join(n)).unwrap();
        let intro = load("fx-006-routine-intro.script.json");
        assert_eq!(
            (intro.kind, intro.routine),
            (Kind::Routine, Some(Routine::Intro))
        );
        assert_eq!(load("fx-007-news.script.json").kind, Kind::News);
        let retro = load("fx-008-retro-day.script.json");
        assert_eq!(retro.kind, Kind::Retro);
        let c = retro.covers.unwrap();
        assert_eq!(
            (c.from.as_str(), c.label.as_deref()),
            ("2026-12-18T08:00:00Z", Some("today"))
        );
        let fams = [
            (Kind::Roundup, Family::News),
            (Kind::Aside, Family::News),
            (Kind::StationId, Family::Routine),
            (Kind::Unknown, Family::News),
            (Kind::Breaking, Family::Breaking),
        ];
        for (k, f) in fams {
            assert_eq!(k.family(), f);
        }
    }

    #[test]
    fn unknown_kind_and_routine_do_not_crash() {
        let news =
            std::fs::read_to_string(fixtures().join("scripts/fx-007-news.script.json")).unwrap();
        let s = Script::parse(&news.replace("\"news\"", "\"weather_alert\"")).unwrap();
        assert_eq!(s.kind, Kind::Unknown);
        assert_eq!(s.kind.for_segment(), Kind::News);
        assert_eq!(serde_json::to_value(s.kind).unwrap(), "news");
        assert_eq!(serde_json::to_value(Kind::StationId).unwrap(), "station_id");
        let intro =
            std::fs::read_to_string(fixtures().join("scripts/fx-006-routine-intro.script.json"))
                .unwrap();
        let s = Script::parse(&intro.replace("\"intro\"", "\"sunrise\"")).unwrap();
        assert_eq!((s.kind, s.routine), (Kind::Routine, None));
        let retro =
            std::fs::read_to_string(fixtures().join("scripts/fx-008-retro-day.script.json"))
                .unwrap();
        let s = Script::parse(&retro.replace("2026-12-18T08:00:00Z", "this morning")).unwrap();
        assert!(s.covers.is_none());
    }
}
