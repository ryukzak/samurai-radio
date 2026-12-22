//! The rest of today's program: the picker's `+` / `-` / `n` / `h` on the
//! program on air. Its end an hour later or earlier, its news grid (every
//! 15, 30, 60 min or none) and its host, from now to its end. Only today's
//! running program changes, never config.toml.
//!
//! The end is the day file's `ends_at` (the writer plans by it too). The
//! news grid and the host have no field in the day file's `program` (the
//! day_program schema is closed), so they are kept in the player's own
//! `$RADIO_HOME/state/program-rest.json`: a later re-plan (another `+`)
//! and a restart keep them. A re-plan expands the program again with
//! these settings (same start, so the same slot ids) and merges only the
//! part after now ([`DayFile::replan_program`]).

use std::path::Path;

use chrono::{DateTime, Local, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use super::program::{self, DayProgram, Expansion, Program, hm};
use super::{DayFile, Desk, Origin, Reason, Slot, SlotState, utc_secs};

/// The file, in `$RADIO_HOME/state`.
pub const FILE: &str = "program-rest.json";

/// What `n` cycles through (minutes; 0: no news).
pub const NEWS_STEPS: [u32; 4] = [15, 30, 60, 0];

/// No end earlier than this many minutes from now.
pub const MIN_AHEAD: i64 = 30;

/// The user's settings for the rest of one program run (`program` started
/// at `started_at`; another run ignores them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rest {
    pub program: String,
    #[serde(with = "utc_secs")]
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_every: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl Rest {
    /// Nothing changed yet, for `p`.
    pub fn of(p: &DayProgram) -> Rest {
        Rest {
            program: p.name.clone(),
            started_at: p.started_at,
            news_every: None,
            host: None,
        }
    }

    pub fn is_for(&self, p: &DayProgram) -> bool {
        self.program == p.name && self.started_at == p.started_at
    }
}

/// The kept settings (None: none, or the file does not parse).
pub fn load(dir: &Path) -> Option<Rest> {
    let bytes = std::fs::read(dir.join(FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save(dir: &Path, rest: &Rest) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(rest).map_err(std::io::Error::other)?;
    text.push('\n');
    crate::home::write_atomically(&dir.join(FILE), text.as_bytes())
}

/// `p` as it runs from `started` to `ends`, with news every `news_every`
/// minutes in every part (None: its own grid).
pub fn shaped(
    p: &Program,
    started: DateTime<Utc>,
    ends: DateTime<Utc>,
    news_every: Option<u32>,
) -> Program {
    let mut p = p.clone();
    let minutes = (ends - started).num_minutes().max(1);
    p.cfg.length = Some(format!("{}h{}m", minutes / 60, minutes % 60));
    p.cfg.end = None;
    if let Some(n) = news_every {
        p.cfg.part.news_every = Some(n);
        p.cfg.part.news_at = None;
        for d in p.cfg.daypart.iter_mut().flatten() {
            d.part.news_every = Some(n);
            d.part.news_at = None;
        }
    }
    p
}

/// ":15 :45" for news every `n` minutes.
pub fn news_text(n: u32) -> String {
    program::Part {
        news_every: Some(n),
        ..program::Part::default()
    }
    .news_text()
}

/// What `n` moves `now` to.
pub fn next_news(now: u32) -> u32 {
    let i = NEWS_STEPS.iter().position(|n| *n == now).unwrap_or(1);
    NEWS_STEPS[(i + 1) % NEWS_STEPS.len()]
}

/// Not written yet: the writer may still give it a reader.
fn unwritten(s: &Slot) -> bool {
    matches!(s.state, SlotState::Empty | SlotState::Planned)
}

impl DayFile {
    /// Re-plans the rest of the program on air from `exp` (the same
    /// program, started at the same time, with the new end / news grid):
    /// its end and dayparts follow `exp`; its open future clock slots that
    /// `exp` no longer makes go when not written yet and `base` (the
    /// program's own grid to the new end, what the writer plans) lacks
    /// them too, else they are superseded with note `why` (so the writer
    /// does not bring them back); `exp`'s future slots join (one a re-plan dropped comes back
    /// when it has no script); its new quiet blocks are added, the
    /// upcoming ones past the end cancelled. Aired, closed, locked and
    /// one-off (user, merge, reminder) slots stay. (added, dropped).
    pub fn replan_program(
        &mut self,
        exp: &Expansion,
        base: &Expansion,
        utc: DateTime<Utc>,
        why: &str,
    ) -> (usize, usize) {
        let Some(p) = self.program.as_mut().filter(|p| p.on_air(utc)) else {
            return (0, 0);
        };
        p.ends_at = exp.program.ends_at;
        p.dayparts = exp.program.dayparts.clone();
        let (name, ends) = (p.name.clone(), p.ends_at);
        let date = self.date.clone();
        let of_today = |s: &Slot| s.at.with_timezone(&Local).format("%Y-%m-%d").to_string() == date;
        let new: Vec<&Slot> = exp
            .slots
            .iter()
            .filter(|s| s.at > utc && of_today(s))
            .collect();
        let ids: Vec<&str> = new.iter().map(|s| s.id.as_str()).collect();
        let mut dropped = 0;
        self.slots.retain_mut(|s| {
            let mine = s.program.as_deref() == Some(name.as_str());
            // The program's own, and the [schedule] clock's inside a
            // longer span (as a start supersedes them).
            let ours = s.origin == Origin::Clock
                && s.at > utc
                && !s.locked
                && !s.state.closed()
                && !ids.contains(&s.id.as_str())
                && (mine || (s.program.is_none() && s.at < ends));
            if !ours {
                return true;
            }
            if mine {
                dropped += 1;
            }
            let planned = base.slots.iter().any(|b| b.id == s.id);
            if unwritten(s) && (!planned || !mine) {
                return false;
            }
            s.state = SlotState::Skipped;
            s.reason = Some(Reason::Superseded);
            s.note = Some(why.to_string());
            s.updated_at = Some(utc);
            true
        });
        let mut added = 0;
        for n in new {
            let counts = n.state != SlotState::Skipped;
            match self.slots.iter_mut().find(|s| s.id == n.id) {
                Some(s) if s.origin != Origin::Clock || s.locked => {}
                Some(s) if s.state.closed() => {
                    let back = s.state == SlotState::Skipped
                        && s.reason == Some(Reason::Superseded)
                        && s.script_id.is_none();
                    if back {
                        s.state = n.state;
                        s.reason = n.reason;
                        s.note = None;
                        s.block_id = n.block_id.clone();
                        s.program = n.program.clone();
                        s.daypart = n.daypart.clone();
                        s.updated_at = Some(utc);
                        added += usize::from(counts);
                    }
                }
                Some(s) => {
                    s.program = n.program.clone();
                    s.daypart = n.daypart.clone();
                    s.window_minutes = n.window_minutes;
                    s.policy = n.policy;
                    s.label = n.label.clone();
                    s.updated_at = Some(utc);
                }
                None => {
                    let mut s = n.clone();
                    s.updated_at = Some(utc);
                    self.slots.push(s);
                    added += usize::from(counts);
                }
            }
        }
        for b in &exp.blocks {
            if b.starts_at > utc && self.block(&b.id).is_none() {
                self.blocks.push(b.clone());
            }
        }
        for b in self.blocks.iter_mut() {
            if b.kind == program::BlockKind::Quiet
                && b.state == program::BlockState::Upcoming
                && b.starts_at >= ends
            {
                b.state = program::BlockState::Cancelled;
                b.updated_at = Some(utc);
            }
        }
        self.sort_blocks();
        self.sort();
        (added, dropped)
    }

    /// `host` reads the rest of program `name` (after `utc`): its future
    /// slots not written yet get them, pinned so the writer keeps it (a
    /// slot the user pinned to someone else than `old` keeps theirs).
    /// (set, kept): the written ones (writing, voicing, ready) keep
    /// their reader.
    pub fn set_reader(
        &mut self,
        name: &str,
        host: &str,
        old: Option<&str>,
        utc: DateTime<Utc>,
    ) -> (usize, usize) {
        let (mut set, mut kept) = (0, 0);
        for s in self.slots.iter_mut() {
            if s.program.as_deref() != Some(name) || s.at <= utc || s.state.closed() {
                continue;
            }
            if !unwritten(s) {
                if s.speaker.as_deref().is_some_and(|x| x != host) {
                    kept += 1;
                }
                continue;
            }
            let users = s.speaker_pinned == Some(true) && s.speaker.as_deref() != old;
            if users || (s.speaker.as_deref() == Some(host) && s.speaker_pinned == Some(true)) {
                continue;
            }
            if s.cohost.as_deref() == Some(host) {
                s.cohost = s.speaker.clone().filter(|x| x != host);
            }
            s.speaker = Some(host.to_string());
            s.speaker_pinned = Some(true);
            s.updated_at = Some(utc);
            set += 1;
        }
        if let Some(p) = self.program.as_mut().filter(|p| p.name == name) {
            p.hosts = Some("one".into());
            p.host = Some(host.to_string());
        }
        (set, kept)
    }
}

/// The picker's "THE REST OF TODAY'S PROGRAM": what runs from now.
#[derive(Clone, Debug, PartialEq)]
pub struct RestView {
    pub name: String,
    pub ends_at: DateTime<Utc>,
    /// Minutes (0: none); None: the program's own `news_at` minutes.
    pub news_every: Option<u32>,
    /// ":15 :45", "–".
    pub news_text: String,
    /// one | alternate | by_daypart.
    pub hosts: String,
    pub host: Option<String>,
}

impl Desk {
    /// The kept settings of the program on air (empty for another run).
    fn rest_of(&self, p: &DayProgram) -> Rest {
        self.rest
            .clone()
            .filter(|r| r.is_for(p))
            .unwrap_or_else(|| Rest::of(p))
    }

    /// The user's news grid for the program on air, if they changed it.
    pub fn news_override(&self, utc: DateTime<Utc>) -> Option<u32> {
        let p = self.program_on_air(utc)?;
        self.rest_of(p).news_every
    }

    /// Who announces at `utc`: the user's host for the program on air,
    /// else the day file's (see [`DayProgram::hosts_at`]).
    pub fn hosts_at(&self, utc: DateTime<Utc>) -> Option<(String, Option<String>)> {
        let p = self.program_on_air(utc)?;
        if let Some(h) = self.rest_of(p).host {
            return Some(("one".into(), Some(h)));
        }
        p.hosts_at(utc)
            .map(|(m, h)| (m.to_string(), h.map(str::to_string)))
    }

    /// The rest of the program on air, as it is now.
    pub fn rest_view(&self, utc: DateTime<Utc>) -> Option<RestView> {
        let p = self.program_on_air(utc)?;
        let rest = self.rest_of(p);
        let part = self
            .running(utc)
            .map(|r| r.part(p.daypart_at(utc).map(|d| d.name.as_str())))
            .unwrap_or_default()
            .filled();
        let (news_every, news_text) = match rest.news_every {
            Some(n) => (Some(n), news_text(n)),
            None if part.news_at.is_some() => (None, part.news_text()),
            None => (part.news_every, part.news_text()),
        };
        let (hosts, host) = self.hosts_at(utc).unwrap_or_else(|| ("one".into(), None));
        Some(RestView {
            name: p.name.clone(),
            ends_at: p.ends_at,
            news_every,
            news_text,
            hosts,
            host,
        })
    }

    /// Re-plans the program on air to end at `ends` with `rest`'s news
    /// grid (and reader), then keeps `rest`. (added, dropped).
    fn replan(
        &mut self,
        utc: DateTime<Utc>,
        ends: DateTime<Utc>,
        rest: Rest,
        why: &str,
    ) -> Result<(usize, usize), String> {
        let p = self
            .program_on_air(utc)
            .cloned()
            .ok_or("no program on air")?;
        let prog = self
            .running(utc)
            .cloned()
            .ok_or_else(|| format!("{} is not in config.toml any more", p.name))?;
        let exp =
            shaped(&prog, p.started_at, ends, rest.news_every).expand(p.started_at, p.started_by);
        let base = shaped(&prog, p.started_at, ends, None).expand(p.started_at, p.started_by);
        let host = rest.host.clone();
        let mut out = (0, 0);
        let ok = self.edit(|d| {
            out = d.replan_program(&exp, &base, utc, why);
            if let Some(h) = &host {
                d.set_reader(&p.name, h, Some(h), utc);
            }
            true
        });
        if !ok {
            return Err(self.error.clone().unwrap_or_else(|| "cannot write".into()));
        }
        self.keep(rest)?;
        Ok(out)
    }

    fn keep(&mut self, rest: Rest) -> Result<(), String> {
        let saved = if self.path.as_os_str().is_empty() {
            Ok(())
        } else {
            save(&self.dir, &rest)
        };
        self.rest = Some(rest);
        saved.map_err(|e| format!("cannot keep it: {e}"))
    }

    /// `+` / `-`: the program on air ends `hours` later (earlier when
    /// negative), never earlier than [`MIN_AHEAD`] minutes from now nor
    /// past midnight. Says what it did.
    pub fn move_program_end(&mut self, hours: i64, utc: DateTime<Utc>) -> Result<String, String> {
        let p = self
            .program_on_air(utc)
            .cloned()
            .ok_or("no program on air")?;
        let earliest = program::floor_minute(utc) + TimeDelta::minutes(MIN_AHEAD);
        let mut ends = p.ends_at + TimeDelta::hours(hours);
        if hours < 0 && ends < earliest {
            if p.ends_at <= earliest {
                return Err(format!(
                    "{} ends at {}: not earlier than {MIN_AHEAD} min from now (x stops it)",
                    p.name,
                    hm(p.ends_at)
                ));
            }
            ends = earliest;
        }
        let date = super::local_date(p.started_at);
        if super::local_date(ends - TimeDelta::seconds(1)) != date {
            return Err(format!("{} cannot run past midnight", p.name));
        }
        let rest = self.rest_of(&p);
        let (added, dropped) =
            self.replan(utc, ends, rest, &format!("{} ends at {}", p.name, hm(ends)))?;
        let delta = (ends - p.ends_at).num_minutes();
        let delta = if delta % 60 == 0 {
            format!("{:+} h", delta / 60)
        } else {
            format!("{delta:+} min")
        };
        Ok(format!(
            "{} runs until {} now ({delta}){}",
            p.name,
            hm(ends),
            counts(added, dropped)
        ))
    }

    /// `n`: the news of the rest of the program on air moves on (every
    /// 15, 30, 60 min, none). Says what it did.
    pub fn cycle_program_news(&mut self, utc: DateTime<Utc>) -> Result<String, String> {
        let p = self
            .program_on_air(utc)
            .cloned()
            .ok_or("no program on air")?;
        let now = self.rest_view(utc).and_then(|v| v.news_every).unwrap_or(30);
        let to = next_news(now);
        let mut rest = self.rest_of(&p);
        rest.news_every = Some(to);
        let what = if to == 0 {
            "no news".to_string()
        } else {
            format!("news every {to} min ({})", news_text(to))
        };
        let (added, dropped) = self.replan(utc, p.ends_at, rest, &what)?;
        Ok(format!(
            "{what} for the rest of {}{}",
            p.name,
            counts(added, dropped)
        ))
    }

    /// `h`: the next speaker of the cast reads the rest of the program
    /// on air. Says what it did.
    pub fn cycle_program_host(&mut self, utc: DateTime<Utc>) -> Result<String, String> {
        let p = self
            .program_on_air(utc)
            .cloned()
            .ok_or("no program on air")?;
        if self.cast.speakers.len() < 2 {
            return Err("only one speaker in the cast: nobody else to read".into());
        }
        let mut rest = self.rest_of(&p);
        let old = rest
            .host
            .clone()
            .or_else(|| self.hosts_at(utc).and_then(|(_, h)| h))
            .or_else(|| self.cast.lead().map(str::to_string));
        let to = self
            .cast
            .next_after(old.as_deref().unwrap_or(""))
            .unwrap_or_default()
            .to_string();
        let mut out = (0, 0);
        let ok = self.edit(|d| {
            out = d.set_reader(&p.name, &to, old.as_deref(), utc);
            true
        });
        if !ok {
            return Err(self.error.clone().unwrap_or_else(|| "cannot write".into()));
        }
        rest.host = Some(to.clone());
        self.keep(rest)?;
        let (set, kept) = out;
        let mut said = format!(
            "{} reads the rest of {}: {set} jingle(s) to write",
            self.cast.call(&to),
            p.name
        );
        if kept > 0 {
            said.push_str(&format!(
                "; {kept} ready jingle(s) keep their reader; r rewrites one"
            ));
        }
        Ok(said)
    }
}

/// ": 4 slots added, 2 dropped" (nothing when nothing changed).
fn counts(added: usize, dropped: usize) -> String {
    let mut parts = vec![];
    if added > 0 {
        parts.push(format!("{added} slot(s) added"));
    }
    if dropped > 0 {
        parts.push(format!("{dropped} dropped"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(": {}", parts.join(", "))
    }
}
