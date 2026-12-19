//! Merge news airs by itself (G3, contracts/README.md "Live station"):
//! the one automatic airing in manual mode, approved by the user.
//!
//! A voiced segment whose segment or script says `"air_asap": true`, that
//! has no `aired/` record, goes on the timeline when the player first sees
//! it: at that moment + `asap_delay_seconds` (Player settings, default 5),
//! as a normal timed schedule row said "news from the update" (the user
//! can move or remove it like any row). Several at once air one after the
//! other, best priority first, [`GAP_SECONDS`] apart. Each segment is
//! scheduled once: the ids are kept in `state/player-asap.json`
//! (player-private), so a removed row does not come back.
//!
//! While the station has asked the writer for merge news (`state/station.json`
//! has `news_since` and a `last_start` near this player's start), the
//! timeline shows a placeholder: "merge news: writing…" until an air_asap
//! script appears, then "merge news: voicing… <title>" until it is voiced.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::jingles::{self, Dirs, Origin};
use crate::schedule::{Entry, Schedule, When};
use crate::segments::SEGMENT_SUFFIX;

/// What the schedule row says, and how an air_asap entry is known.
pub const LABEL: &str = "news from the update";
/// Seconds between two merge news that came at once.
pub const GAP_SECONDS: f64 = 3.;
/// "writing…" shows at most this long after the station asked.
pub const WRITING_FOR: TimeDelta = TimeDelta::minutes(3);
/// The station's request counts when it started this long before the player.
pub const REQUEST_SLACK: TimeDelta = TimeDelta::minutes(2);

/// `$RADIO_HOME/state/player-asap.json`.
pub fn default_path() -> PathBuf {
    crate::home::radio_home()
        .join("state")
        .join("player-asap.json")
}

/// A schedule entry made for merge news.
pub fn is_asap_entry(e: &Entry) -> bool {
    e.said == LABEL
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn script_path(scripts: &Path, script_id: &str) -> PathBuf {
    scripts.join(format!("{script_id}{}", jingles::SCRIPT_SUFFIX))
}

/// The segment says `"air_asap": true`, or its script does (the voice may
/// not copy the field through).
pub fn wants_asap(segment_json: &Path, scripts: &Path) -> bool {
    let Some(seg) = read_json(segment_json) else {
        return false;
    };
    if seg["air_asap"].as_bool() == Some(true) {
        return true;
    }
    let Some(script_id) = seg["script_id"].as_str().filter(|s| !s.contains('/')) else {
        return false;
    };
    read_json(&script_path(scripts, script_id)).is_some_and(|s| s["air_asap"] == json!(true))
}

/// What a scan did, for the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Scheduled {
    pub n: u64,
    pub id: String,
    pub title: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub struct Asap {
    /// None: in memory only (tests).
    path: Option<PathBuf>,
    /// Segment ids already put on the timeline.
    pub handled: BTreeSet<String>,
    /// When this player started (placeholders only for requests near it).
    pub started: Option<DateTime<Utc>>,
    /// The placeholder rows now ("merge news: writing…").
    pub placeholders: Vec<String>,
    /// When the station asked for the merge news the rows wait for.
    pub asked: Option<DateTime<Utc>>,
}

impl Asap {
    /// Reads the handled ids from `path` (missing or broken: none).
    pub fn load(path: PathBuf, started: DateTime<Utc>) -> Self {
        let handled = read_json(&path)
            .and_then(|v| serde_json::from_value::<BTreeSet<String>>(v["handled"].clone()).ok())
            .unwrap_or_default();
        Self {
            path: Some(path),
            handled,
            started: Some(started),
            placeholders: vec![],
            asked: None,
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        // Keep the file small: the newest few hundred ids are plenty.
        let ids: Vec<&String> = self.handled.iter().rev().take(500).collect();
        if let Ok(bytes) = serde_json::to_vec(&json!({"v": 1, "handled": ids})) {
            let _ = crate::home::write_atomically(path, &bytes);
        }
    }

    /// Puts every new voiced air_asap segment on the schedule. `aired`:
    /// ids with an aired/ record (or aired this run).
    pub fn plan(
        &mut self,
        dirs: &Dirs,
        aired: &HashSet<String>,
        schedule: &mut Schedule,
        delay_seconds: f64,
        now: DateTime<Utc>,
    ) -> Vec<Scheduled> {
        let list = jingles::list(dirs);
        let mut found: Vec<&jingles::Jingle> = list
            .iter()
            .filter(|j| j.origin != Origin::Library)
            .filter(|j| {
                j.ready.as_ref().is_some_and(|r| {
                    !self.handled.contains(&r.segment.id)
                        && !aired.contains(&r.segment.id)
                        && r.expires > now
                })
            })
            .filter(|j| {
                j.segment_json
                    .as_deref()
                    .is_some_and(|p| wants_asap(p, &dirs.scripts))
            })
            .collect();
        if found.is_empty() {
            return vec![];
        }
        // History order: the writer writes the oldest merge first.
        found.sort_by_key(|j| (history_key(j), j.key.clone()));
        let length = |key: &str| {
            list.iter()
                .find(|j| j.key == key)
                .and_then(|j| j.duration())
                .unwrap_or(0.)
        };
        let ms = |s: f64| TimeDelta::milliseconds((s.max(0.) * 1000.) as i64);
        let mut done = vec![];
        for j in found {
            let r = j.ready.as_ref().expect("voiced");
            // After the merge news already planned, with a gap.
            let chain = schedule
                .entries
                .iter()
                .filter(|e| is_asap_entry(e))
                .filter_map(|e| match e.when {
                    When::At { at } => Some(at + ms(length(&e.jingle) + GAP_SECONDS)),
                    When::AfterTrack | When::BeforeEpisode { .. } => None,
                })
                .max();
            let at = (now + ms(delay_seconds)).max(chain.unwrap_or(now));
            let e = schedule.add(&j.key, &j.title, &j.kind, When::At { at }, LABEL, now);
            self.handled.insert(r.segment.id.clone());
            done.push(Scheduled {
                n: e.n,
                id: r.segment.id.clone(),
                title: j.title.clone(),
                at,
            });
        }
        resequence(schedule, &list, now);
        self.save();
        done
    }

    /// Recomputes the placeholder rows; true if they changed.
    pub fn refresh_placeholders(&mut self, dirs: &Dirs, now: DateTime<Utc>) -> bool {
        let rows = match self.started {
            Some(started) => placeholders(dirs, started, now),
            None => vec![],
        };
        let changed = rows != self.placeholders;
        self.asked = if rows.is_empty() {
            None
        } else {
            read_json(&dirs.state.join("station.json"))
                .and_then(|v| v["last_start"].as_str().map(str::to_string))
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|t| t.with_timezone(&Utc))
        };
        self.placeholders = rows;
        changed
    }
}

/// When the writer wrote the script: its file time (ns), else its created_at.
fn history_key(j: &jingles::Jingle) -> Option<std::time::SystemTime> {
    j.script
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
        .or_else(|| j.created.map(std::time::SystemTime::from))
}

/// Merge news that is not on air yet keeps the history order of its merges:
/// a story voiced late moves before newer ones; the first planned time stays.
fn resequence(schedule: &mut Schedule, list: &[jingles::Jingle], now: DateTime<Utc>) {
    let length = |key: &str| {
        list.iter()
            .find(|j| j.key == key)
            .and_then(|j| j.duration())
            .unwrap_or(0.)
    };
    let mut pending: Vec<(usize, DateTime<Utc>)> = schedule
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| is_asap_entry(e))
        .filter_map(|(i, e)| match e.when {
            When::At { at } if at > now => Some((i, at)),
            _ => None,
        })
        .collect();
    if pending.len() < 2 {
        return;
    }
    let start = pending.iter().map(|(_, at)| *at).min().expect("two");
    pending.sort_by_key(|(i, at)| {
        let key = &schedule.entries[*i].jingle;
        (
            list.iter().find(|j| &j.key == key).and_then(history_key),
            *at,
        )
    });
    let mut at = start;
    for (i, _) in pending {
        schedule.entries[i].when = When::At { at };
        let secs = length(&schedule.entries[i].jingle) + GAP_SECONDS;
        at += TimeDelta::milliseconds((secs.max(0.) * 1000.) as i64);
    }
}

fn mtime(path: &Path) -> Option<DateTime<Utc>> {
    Some(std::fs::metadata(path).ok()?.modified().ok()?.into())
}

/// The placeholder rows: what the station asked for that is not voiced yet.
pub fn placeholders(dirs: &Dirs, started: DateTime<Utc>, now: DateTime<Utc>) -> Vec<String> {
    let Some(station) = read_json(&dirs.state.join("station.json")) else {
        return vec![];
    };
    if station["news_since"].as_str().is_none_or(str::is_empty) {
        return vec![];
    }
    let Some(asked) = station["last_start"]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
    else {
        return vec![];
    };
    if asked < started - REQUEST_SLACK {
        return vec![];
    }
    // Script ids that have a segment.
    let voiced: HashSet<String> = std::fs::read_dir(&dirs.segments)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(SEGMENT_SUFFIX))
        })
        .filter_map(|p| read_json(&p)?["script_id"].as_str().map(str::to_string))
        .collect();
    let mut scripts: Vec<PathBuf> = std::fs::read_dir(&dirs.scripts)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(jingles::SCRIPT_SUFFIX))
        })
        .collect();
    scripts.sort();
    let mut any = false;
    let mut rows = vec![];
    for p in scripts {
        if mtime(&p).is_none_or(|m| m < asked - TimeDelta::seconds(5)) {
            continue;
        }
        let Some(s) = read_json(&p) else { continue };
        if s["air_asap"] != json!(true) {
            continue;
        }
        any = true;
        let id = s["id"].as_str().unwrap_or_default();
        if voiced.contains(id) {
            continue;
        }
        let title = s["title"]
            .as_str()
            .or_else(|| s["sources"][0]["title"].as_str())
            .unwrap_or(id);
        let worker = dirs
            .scripts
            .parent()
            .and_then(|h| crate::status::VoiceWorker::read(h, now));
        match worker {
            Some(w) if w.current.as_deref() == Some(id) => rows.push(format!(
                "merge news: 🎙 voicing now {} s · {title}",
                w.seconds
            )),
            Some(_) => rows.push(format!("merge news: in voice queue · {title}")),
            None => rows.push(format!("merge news: voicing… {title}")),
        }
    }
    if !any && now - asked < WRITING_FOR {
        rows.push("merge news: writing…".into());
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jingles::tests::seed;
    use crate::segments::tests::fixtures;

    /// fx-002 as a voiced air_asap segment named `id` with this priority
    /// (`flag_in`: "segment", "script" or "none").
    fn voiced(dirs: &Dirs, id: &str, priority: u32, flag_in: &str) {
        let mut seg: Value = serde_json::from_slice(
            &std::fs::read(fixtures().join("fx-002-roundup.segment.json")).unwrap(),
        )
        .unwrap();
        seg["id"] = json!(id);
        seg["script_id"] = json!(id);
        seg["priority"] = json!(priority);
        seg["audio"] = json!(format!("{id}.m4a"));
        if flag_in == "segment" {
            seg["air_asap"] = json!(true);
        }
        std::fs::write(
            dirs.segments.join(format!("{id}.segment.json")),
            serde_json::to_vec(&seg).unwrap(),
        )
        .unwrap();
        std::fs::copy(
            fixtures().join("fx-002-roundup.m4a"),
            dirs.segments.join(format!("{id}.m4a")),
        )
        .unwrap();
        script(dirs, id, flag_in != "none");
    }

    fn script(dirs: &Dirs, id: &str, asap: bool) {
        let mut s: Value = serde_json::from_slice(
            &std::fs::read(
                fixtures()
                    .parent()
                    .unwrap()
                    .join("scripts")
                    .join("fx-010-redeploy-news.script.json"),
            )
            .unwrap(),
        )
        .unwrap();
        s["id"] = json!(id);
        s["air_asap"] = json!(asap);
        std::fs::write(
            script_path(&dirs.scripts, id),
            serde_json::to_vec(&s).unwrap(),
        )
        .unwrap();
    }

    fn now() -> DateTime<Utc> {
        Utc::now()
    }

    #[test]
    fn a_voiced_merge_news_goes_on_the_timeline_3_s_after_it_appears() {
        let (home, dirs) = seed("asap-plan");
        let mut a = Asap::default();
        let mut s = Schedule::default();
        let t = now();
        assert!(a.plan(&dirs, &HashSet::new(), &mut s, 3., t).is_empty());
        voiced(&dirs, "news-a", 95, "script");
        voiced(&dirs, "plain", 95, "none");
        let done = a.plan(&dirs, &HashSet::new(), &mut s, 3., t);
        assert_eq!(done.len(), 1, "{done:?}");
        assert_eq!(done[0].id, "news-a");
        assert_eq!(done[0].at, t + TimeDelta::seconds(3));
        let e = s.entries[0].clone();
        assert_eq!(
            (e.jingle.as_str(), e.said.as_str()),
            ("script:news-a", LABEL)
        );
        assert!(is_asap_entry(&e));
        assert_eq!(
            e.when,
            When::At {
                at: t + TimeDelta::seconds(3)
            }
        );
        // Seen once: the next scans do nothing, even after the row is removed.
        assert!(a.plan(&dirs, &HashSet::new(), &mut s, 3., t).is_empty());
        s.remove(e.n);
        assert!(a.plan(&dirs, &HashSet::new(), &mut s, 3., t).is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn several_air_one_after_the_other_in_history_order() {
        // Written in merge order (oldest first): that order airs, not priority.
        let (home, dirs) = seed("asap-several");
        voiced(&dirs, "news-high", 95, "script");
        std::thread::sleep(std::time::Duration::from_millis(20));
        voiced(&dirs, "news-mid", 80, "segment");
        std::thread::sleep(std::time::Duration::from_millis(20));
        voiced(&dirs, "news-low", 60, "segment");
        let mut a = Asap::default();
        let mut s = Schedule::default();
        let t = now();
        let done = a.plan(&dirs, &HashSet::new(), &mut s, 3., t);
        let ids: Vec<&str> = done.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["news-high", "news-mid", "news-low"]);
        let len = jingles::list(&dirs)
            .iter()
            .find(|j| j.id == "news-high")
            .and_then(|j| j.duration())
            .unwrap();
        let step = TimeDelta::milliseconds(((len + GAP_SECONDS) * 1000.) as i64);
        assert_eq!(done[0].at, t + TimeDelta::seconds(3));
        assert_eq!(done[1].at, done[0].at + step, "after the first, with a gap");
        assert_eq!(done[2].at, done[1].at + step);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn aired_expired_and_handled_ones_are_skipped_and_handled_ids_persist() {
        let (home, dirs) = seed("asap-skip");
        voiced(&dirs, "news-aired", 95, "segment");
        voiced(&dirs, "news-new", 95, "segment");
        let path = home.join("state").join("player-asap.json");
        let t = now();
        let mut a = Asap::load(path.clone(), t);
        let mut s = Schedule::default();
        let aired: HashSet<String> = ["news-aired".to_string()].into();
        let done = a.plan(&dirs, &aired, &mut s, 3., t);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, "news-new");
        // A restart: the handled ids come back from the file.
        let mut b = Asap::load(path, t);
        assert!(b.handled.contains("news-new"));
        assert!(b.plan(&dirs, &aired, &mut s, 3., t).is_empty());
        // Expired: never.
        let far = t + TimeDelta::days(365 * 10);
        voiced(&dirs, "news-later", 95, "segment");
        assert!(b.plan(&dirs, &aired, &mut s, 3., far).is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn placeholders_follow_writing_then_voicing_then_nothing() {
        let (home, dirs) = seed("asap-placeholders");
        std::fs::create_dir_all(&dirs.state).unwrap();
        let t = now();
        let started = t;
        assert!(
            placeholders(&dirs, started, t).is_empty(),
            "no station file"
        );
        let station = |since: &str, at: DateTime<Utc>| {
            std::fs::write(
                dirs.state.join("station.json"),
                json!({"last_commit": "b", "last_start": crate::segments::timestamp(at), "news_since": since})
                    .to_string(),
            )
            .unwrap();
        };
        station("", t);
        assert!(placeholders(&dirs, started, t).is_empty(), "no news asked");
        station("a", t - TimeDelta::minutes(10));
        assert!(placeholders(&dirs, started, t).is_empty(), "an old request");
        station("a", t - TimeDelta::seconds(1));
        assert_eq!(placeholders(&dirs, started, t), ["merge news: writing…"]);
        assert!(
            placeholders(&dirs, started, t + TimeDelta::minutes(4)).is_empty(),
            "the writer wrote nothing: the placeholder goes"
        );
        script(&dirs, "news-x", true);
        script(&dirs, "plain", false);
        assert_eq!(
            placeholders(&dirs, started, t),
            ["merge news: voicing… Merge track/player into master"]
        );
        voiced(&dirs, "news-x", 95, "script");
        assert!(
            placeholders(&dirs, started, t).is_empty(),
            "voiced: a real row now"
        );
        let mut a = Asap::load(home.join("state").join("player-asap.json"), started);
        station("a", t);
        std::fs::remove_file(dirs.segments.join("news-x.segment.json")).unwrap();
        assert!(a.refresh_placeholders(&dirs, t));
        assert_eq!(a.placeholders.len(), 1);
        assert!(!a.refresh_placeholders(&dirs, t), "unchanged");
        std::fs::remove_dir_all(home).unwrap();
    }
}
