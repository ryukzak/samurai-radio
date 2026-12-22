//! The rest of today's program: the picker's `+` / `-` / `n` / `h` on the
//! program on air. Its end an hour later or earlier, its news grid (every
//! 15, 30, 60 min or none) and its host, from now to its end. Only today's
//! running program changes, never config.toml.
//!
//! All three live in the day file's `program` (slots v1 `day_program`):
//! `ends_at`, `news_every`, `host_override`. The writer plans by them and
//! keeps them; a restart reads them back. A re-plan expands the program
//! again with these settings (same start, so the same slot ids) and merges
//! only the part after now ([`DayFile::replan_program`]). The player's
//! older `state/program-rest.json` (from before these fields) is ignored.

use chrono::{DateTime, Local, TimeDelta, Utc};

use super::program::{self, Expansion, Program, hm};
use super::{DayFile, Desk, Origin, Reason, Slot, SlotState};

/// What `n` cycles through (minutes; 0: no news).
pub const NEWS_STEPS: [u32; 4] = [15, 30, 60, 0];

/// No end earlier than this many minutes from now.
pub const MIN_AHEAD: i64 = 30;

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
    /// slot the user pinned to someone else than `old` keeps theirs); the
    /// program's `host_override` says so to the writer.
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
            p.host_override = Some(host.to_string());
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
    /// The user's news grid for the program on air, if they changed it.
    pub fn news_override(&self, utc: DateTime<Utc>) -> Option<u32> {
        self.program_on_air(utc)?.news_every
    }

    /// Who announces at `utc`: the user's host for the program on air,
    /// else the day file's (see [`program::DayProgram::hosts_at`]).
    pub fn hosts_at(&self, utc: DateTime<Utc>) -> Option<(String, Option<String>)> {
        self.program_on_air(utc)?
            .hosts_at(utc)
            .map(|(m, h)| (m.to_string(), h.map(str::to_string)))
    }

    /// The rest of the program on air, as it is now.
    pub fn rest_view(&self, utc: DateTime<Utc>) -> Option<RestView> {
        let p = self.program_on_air(utc)?;
        let part = self
            .running(utc)
            .map(|r| r.part(p.daypart_at(utc).map(|d| d.name.as_str())))
            .unwrap_or_default()
            .filled();
        let (news_every, news_text) = match p.news_every {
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

    /// Re-plans the program on air to end at `ends` with news every
    /// `news_every` minutes (None: its own grid), kept in the day file's
    /// program, and its host override, if any. (added, dropped).
    fn replan(
        &mut self,
        utc: DateTime<Utc>,
        ends: DateTime<Utc>,
        news_every: Option<u32>,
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
        let exp = shaped(&prog, p.started_at, ends, news_every).expand(p.started_at, p.started_by);
        let base = shaped(&prog, p.started_at, ends, None).expand(p.started_at, p.started_by);
        let host = p.host_override.clone();
        let mut out = (0, 0);
        let ok = self.edit(|d| {
            out = d.replan_program(&exp, &base, utc, why);
            if let Some(dp) = d.program.as_mut().filter(|x| x.name == p.name) {
                dp.news_every = news_every;
            }
            if let Some(h) = &host {
                d.set_reader(&p.name, h, Some(h), utc);
            }
            true
        });
        if !ok {
            return Err(self.error.clone().unwrap_or_else(|| "cannot write".into()));
        }
        Ok(out)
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
        let (added, dropped) = self.replan(
            utc,
            ends,
            p.news_every,
            &format!("{} ends at {}", p.name, hm(ends)),
        )?;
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
        let what = if to == 0 {
            "no news".to_string()
        } else {
            format!("news every {to} min ({})", news_text(to))
        };
        let (added, dropped) = self.replan(utc, p.ends_at, Some(to), &what)?;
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
        let old = self
            .hosts_at(utc)
            .and_then(|(_, h)| h)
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
