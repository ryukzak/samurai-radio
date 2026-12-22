//! What the user scheduled: jingles to air after the current track, in N
//! minutes or at a clock time. Kept in `$RADIO_HOME/state/player-schedule.json`
//! (player-private, tmp + rename), so it survives a restart. An entry is
//! removed when it goes on air, so it airs once.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Local, NaiveTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum When {
    /// Between this episode and the next.
    AfterTrack,
    /// At this moment, over the music (ducked). Only "in N min" and
    /// "at 14:30" (and rows inside a track) store a clock time.
    At { at: DateTime<Utc> },
    /// Between tracks, just before this episode starts (a slot at a track
    /// boundary further ahead). Tied to the episode, not to an estimated
    /// time, so a pause or a seek never moves it into another track.
    BeforeEpisode {
        /// The episode's mp3 (its identity in the feed).
        url: String,
        /// "#78 Artist 78", for the user.
        label: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unique within the file.
    pub n: u64,
    /// The jingle's key ([`crate::jingles::Jingle::key`]).
    pub jingle: String,
    /// What the list called it when it was scheduled.
    pub title: String,
    pub kind: String,
    pub when: When,
    /// How the user said it: "after this track", "in 5 min", "at 14:30".
    pub said: String,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    v: u32,
    entries: Vec<Entry>,
}

#[derive(Clone, Debug, Default)]
pub struct Schedule {
    /// None: in memory only (tests).
    pub path: Option<PathBuf>,
    pub entries: Vec<Entry>,
    /// Set when the file could not be read or written.
    pub error: Option<String>,
}

/// `$RADIO_HOME/state/player-schedule.json`.
pub fn default_path() -> PathBuf {
    crate::home::radio_home()
        .join("state")
        .join("player-schedule.json")
}

impl Schedule {
    /// Reads the file (empty when it is missing; a broken file is kept
    /// aside as `.broken` and the schedule starts empty).
    pub fn load(path: &Path) -> Self {
        let mut s = Self {
            path: Some(path.to_path_buf()),
            ..Self::default()
        };
        match std::fs::read(path) {
            Err(_) => {}
            Ok(bytes) => match serde_json::from_slice::<File>(&bytes) {
                Ok(f) => s.entries = f.entries,
                Err(e) => {
                    let mut aside = path.as_os_str().to_owned();
                    aside.push(".broken");
                    let _ = std::fs::rename(path, PathBuf::from(aside));
                    s.error = Some(format!(
                        "{} was broken ({e}); kept as .broken",
                        path.display()
                    ));
                }
            },
        }
        s
    }

    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let file = File {
            v: 1,
            entries: self.entries.clone(),
        };
        let result = serde_json::to_vec_pretty(&file)
            .context("schedule as JSON")
            .and_then(|b| {
                crate::home::write_atomically(path, &b)
                    .with_context(|| format!("cannot write {}", path.display()))
            });
        self.error = result.err().map(|e| format!("{e:#}"));
    }

    pub fn add(
        &mut self,
        jingle: &str,
        title: &str,
        kind: &str,
        when: When,
        said: &str,
        now: DateTime<Utc>,
    ) -> Entry {
        let n = self.entries.iter().map(|e| e.n).max().unwrap_or(0) + 1;
        let entry = Entry {
            n,
            jingle: jingle.into(),
            title: title.into(),
            kind: kind.into(),
            when,
            said: said.into(),
            added_at: now,
        };
        self.entries.push(entry.clone());
        self.save();
        entry
    }

    pub fn remove(&mut self, n: u64) -> Option<Entry> {
        let i = self.entries.iter().position(|e| e.n == n)?;
        let e = self.entries.remove(i);
        self.save();
        Some(e)
    }

    /// Moves entry `n` to a new time (the plan re-plans at once).
    pub fn set_when(&mut self, n: u64, when: When, said: &str) -> Option<Entry> {
        let e = self.entries.iter_mut().find(|e| e.n == n)?;
        e.when = when;
        e.said = said.into();
        let e = e.clone();
        self.save();
        Some(e)
    }

    /// Drops every entry for this jingle (it was deleted).
    pub fn forget(&mut self, jingle: &str) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.jingle != jingle);
        let gone = before - self.entries.len();
        if gone > 0 {
            self.save();
        }
        gone
    }

    /// The timed entry that airs now: of the due ones, breaking news first,
    /// then the earliest.
    pub fn due(&self, now: DateTime<Utc>) -> Option<&Entry> {
        let due = |e: &&Entry| matches!(e.when, When::At { at } if at <= now);
        let timed = self.timed();
        timed
            .iter()
            .find(|e| due(e) && e.kind == "breaking")
            .or_else(|| timed.iter().find(|e| due(e)))
            .copied()
    }

    /// Timed entries, soonest first.
    pub fn timed(&self) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| matches!(e.when, When::At { .. }))
            .collect();
        v.sort_by_key(|e| match e.when {
            When::At { at } => (at, e.n),
            _ => (DateTime::<Utc>::MAX_UTC, e.n),
        });
        v
    }

    /// "After this track" entries, breaking news first, else in the order
    /// they were added.
    pub fn after_track(&self) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.when == When::AfterTrack)
            .collect();
        v.sort_by_key(|e| e.kind != "breaking");
        v
    }

    /// A track ends and `starting` is next (`finished` just ended): the
    /// jingles placed before `starting` air now, between the tracks, as
    /// "after this track" entries do. One placed before `finished` (the
    /// listener skipped past its boundary) airs at this boundary too.
    /// Returns how many moved.
    pub fn reach_boundary(&mut self, finished: &str, starting: &str) -> usize {
        let mut moved = 0;
        for e in &mut self.entries {
            if let When::BeforeEpisode { url, .. } = &e.when
                && (url == starting || url == finished)
            {
                e.when = When::AfterTrack;
                moved += 1;
            }
        }
        if moved > 0 {
            self.save();
        }
        moved
    }

    /// What airs next: the first after-track entry, or the soonest timed one.
    pub fn next_up(&self) -> Option<&Entry> {
        self.after_track()
            .into_iter()
            .next()
            .or_else(|| self.timed().into_iter().next())
    }
}

/// "before #78 Artist 78": a slot at the start of this episode.
pub fn before_episode(e: &crate::feed::Episode) -> When {
    let label = if e.number > 0 {
        format!("#{} {}", e.number, e.title)
    } else {
        e.title.clone()
    };
    When::BeforeEpisode {
        url: e.url.clone(),
        label,
    }
}

/// "in 5 min" → now + 5 min.
pub fn in_minutes(minutes: u32, now: DateTime<Utc>) -> When {
    When::At {
        at: now + TimeDelta::minutes(i64::from(minutes)),
    }
}

/// "14:30" → today at 14:30 local time, or tomorrow if that has passed.
pub fn at_clock(text: &str, now: DateTime<Utc>) -> Result<When> {
    let t = text.trim();
    let Ok(time) = NaiveTime::parse_from_str(t, "%H:%M") else {
        bail!("`{t}` is not a time like 14:30");
    };
    let local_now = now.with_timezone(&Local);
    let mut day = local_now.date_naive();
    for _ in 0..2 {
        if let Some(at) = day.and_time(time).and_local_timezone(Local).earliest() {
            let at = at.with_timezone(&Utc);
            if at > now {
                return Ok(When::At { at });
            }
        }
        day = day.succ_opt().context("a date")?;
    }
    bail!("cannot place {t} in local time")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segments::tests::at;
    use crate::settings::tests::temp_dir;

    #[test]
    fn survives_a_restart_and_orders_entries() {
        let dir = temp_dir("schedule");
        let path = dir.join("state/player-schedule.json");
        let now = at("2026-12-18T12:00:00Z");
        let mut s = Schedule::load(&path);
        assert!(s.entries.is_empty());
        s.add(
            "lib:a",
            "weather",
            "station_id",
            When::AfterTrack,
            "after this track",
            now,
        );
        s.add(
            "script:b",
            "news",
            "breaking",
            in_minutes(10, now),
            "in 10 min",
            now,
        );
        s.add(
            "script:c",
            "aside",
            "aside",
            in_minutes(2, now),
            "in 2 min",
            now,
        );
        assert!(path.exists() && s.error.is_none());
        let again = Schedule::load(&path);
        assert_eq!(again.entries, s.entries, "read back");
        assert_eq!(again.next_up().unwrap().title, "weather");
        let timed: Vec<&str> = again.timed().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(timed, ["aside", "news"]);
        assert!(again.due(now).is_none());
        assert_eq!(
            again.due(now + TimeDelta::minutes(3)).unwrap().title,
            "aside"
        );
        let mut again = again;
        let n = again.due(now + TimeDelta::minutes(30)).unwrap().n;
        again.remove(n);
        assert_eq!(Schedule::load(&path).entries.len(), 2);
        assert_eq!(again.forget("lib:a"), 1);
        assert_eq!(Schedule::load(&path).entries.len(), 1);
        std::fs::write(&path, "{nope").unwrap();
        let broken = Schedule::load(&path);
        assert!(broken.entries.is_empty() && broken.error.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_files_load_and_a_boundary_slot_waits_for_its_track() {
        let dir = temp_dir("schedule-v1");
        let path = dir.join("state/player-schedule.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A file from before BeforeEpisode existed.
        std::fs::write(
            &path,
            r#"{"v":1,"entries":[
              {"n":1,"jingle":"lib:a","title":"a","kind":"news","when":{"type":"after_track"},"said":"after this track","added_at":"2026-12-18T12:00:00Z"},
              {"n":2,"jingle":"lib:b","title":"b","kind":"news","when":{"type":"at","at":"2026-12-18T13:00:00Z"},"said":"at 13:00","added_at":"2026-12-18T12:00:00Z"}]}"#,
        )
        .unwrap();
        let mut s = Schedule::load(&path);
        assert!(s.error.is_none(), "{:?}", s.error);
        assert_eq!(s.entries.len(), 2);
        let before78 = When::BeforeEpisode {
            url: "u78".into(),
            label: "#78 Artist 78".into(),
        };
        let now = at("2026-12-18T12:00:00Z");
        s.add("lib:c", "c", "news", before78.clone(), "before #78", now);
        assert_eq!(Schedule::load(&path).entries[2].when, before78, "saved");
        // Not timed, not between tracks yet, never due.
        assert_eq!(s.timed().len(), 1);
        assert_eq!(s.after_track().len(), 1);
        assert!(s.due(now + TimeDelta::days(9)).map(|e| e.n) == Some(2));
        // #76 ends, #77 starts: still waiting.
        assert_eq!(s.reach_boundary("u76", "u77"), 0);
        // #77 ends, #78 starts: it airs between them.
        assert_eq!(s.reach_boundary("u77", "u78"), 1);
        let titles: Vec<&str> = s.after_track().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["a", "c"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clock_times_are_today_or_tomorrow() {
        let now = Utc::now();
        let soon = (now + TimeDelta::minutes(2)).with_timezone(&Local);
        let When::At { at } = at_clock(&soon.format("%H:%M").to_string(), now).unwrap() else {
            panic!()
        };
        assert!(at > now && at - now <= TimeDelta::minutes(3), "{at}");
        let past = (now - TimeDelta::minutes(2)).with_timezone(&Local);
        let When::At { at } = at_clock(&past.format("%H:%M").to_string(), now).unwrap() else {
            panic!()
        };
        assert!(at - now > TimeDelta::hours(23), "tomorrow: {at}");
        assert!(at_clock("25:00", now).is_err());
        assert!(at_clock("soon", now).is_err());
    }

    #[test]
    fn breaking_news_airs_first_of_the_due_ones() {
        let dir = temp_dir("schedule-breaking");
        let now = at("2026-12-18T12:00:00Z");
        let mut s = Schedule::load(&dir.join("state/player-schedule.json"));
        let early = When::At {
            at: now - chrono::TimeDelta::minutes(5),
        };
        s.add("script:news", "news", "news", early.clone(), "", now);
        s.add(
            "script:brk",
            "breaking",
            "breaking",
            When::At { at: now },
            "",
            now,
        );
        s.add(
            "script:later",
            "breaking later",
            "breaking",
            in_minutes(10, now),
            "",
            now,
        );
        assert_eq!(s.due(now).unwrap().jingle, "script:brk");
        s.add("lib:a", "a", "news", When::AfterTrack, "", now);
        s.add("lib:b", "b", "breaking", When::AfterTrack, "", now);
        let after: Vec<&str> = s.after_track().iter().map(|e| e.jingle.as_str()).collect();
        assert_eq!(after, ["lib:b", "lib:a"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
