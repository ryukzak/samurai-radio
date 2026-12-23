//! The rest of today's program: the PROGRAM row's form (ui/programs.rs)
//! on the program on air. Its end, its news grid (every 15, 30, 60 min or
//! none) and its host, from now to its end, previewed on a copy of the day
//! file ([`Desk::preview_rest`]) and written on apply ([`Desk::apply_rest`]).
//! Only today's running program changes, never config.toml.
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

/// The form's news choices (None: the program's own grid; 0: no news).
pub const NEWS_STEPS: [Option<u32>; 5] = [None, Some(15), Some(30), Some(60), Some(0)];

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

impl DayFile {
    /// `random` reads the rest of program `name` (after `utc`): the
    /// writer draws each slot's reader. The slots the user's host before
    /// (`old`, a `host_override`) was pinned to lose that pin, so the
    /// writer may draw them; a slot the user pinned with H to someone
    /// else keeps its reader, and so do the written ones. The program's
    /// `host_override` = random says so to the writer.
    /// (to draw, kept): kept = written ones with a reader.
    pub fn set_random(
        &mut self,
        name: &str,
        old: Option<&str>,
        utc: DateTime<Utc>,
    ) -> (usize, usize) {
        let (mut set, mut kept) = (0, 0);
        for s in self.slots.iter_mut() {
            if s.program.as_deref() != Some(name) || s.at <= utc || s.state.closed() {
                continue;
            }
            if !unwritten(s) {
                kept += usize::from(s.speaker.is_some());
                continue;
            }
            if s.speaker_pinned == Some(true) {
                if old.is_none() || s.speaker.as_deref() != old {
                    continue;
                }
                s.speaker_pinned = None;
                s.updated_at = Some(utc);
            }
            set += 1;
        }
        if let Some(p) = self.program.as_mut().filter(|p| p.name == name) {
            p.hosts = Some(program::RANDOM.into());
            p.host_override = Some(program::RANDOM.into());
        }
        (set, kept)
    }
}

/// The rest of the program on air, as it runs now (the form's values).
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
}

/// The program form's pending edit of the rest of the program on air:
/// None leaves that part as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RestChange {
    /// Its new end.
    pub ends: Option<DateTime<Utc>>,
    /// Its news grid (None inside: the program's own).
    pub news_every: Option<Option<u32>>,
    /// The speaker who reads the rest.
    pub host: Option<String>,
}

impl RestChange {
    pub fn is_empty(&self) -> bool {
        self.ends.is_none() && self.news_every.is_none() && self.host.is_none()
    }
}

/// What a [`RestChange`] does (or would do) to the day file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RestOutcome {
    /// Slots it adds and drops (of the program).
    pub added: usize,
    pub dropped: usize,
    /// Written jingles (ready, voicing) among the dropped.
    pub written_dropped: usize,
    /// The program's sign-off before and after.
    pub sign_off: (Option<DateTime<Utc>>, Option<DateTime<Utc>>),
    /// Jingles the new host will write, and written ones that keep their
    /// reader.
    pub host_set: usize,
    pub host_kept: usize,
}

impl RestOutcome {
    /// "4 jingle(s) added, 1 dropped, sign-off moves to 19:00".
    pub fn text(&self, host: Option<&str>) -> String {
        let mut parts = vec![];
        if self.added > 0 {
            parts.push(format!("{} jingle(s) added", self.added));
        }
        if self.dropped > 0 {
            let written = if self.written_dropped > 0 {
                format!(" ({} written)", self.written_dropped)
            } else {
                String::new()
            };
            parts.push(format!("{} dropped{written}", self.dropped));
        }
        if let (Some(a), Some(b)) = self.sign_off
            && a != b
        {
            parts.push(format!("sign-off moves to {}", hm(b)));
        }
        if let Some(h) = host {
            if h == program::RANDOM {
                parts.push(format!("{} to draw at random", self.host_set));
            } else {
                parts.push(format!("{} to write for {h}", self.host_set));
            }
            if self.host_kept > 0 {
                parts.push(format!("{} ready keep their reader", self.host_kept));
            }
        }
        if parts.is_empty() {
            "nothing else changes".into()
        } else {
            parts.join(", ")
        }
    }
}

/// A [`RestChange`] made ready to run on a day file (the real one, or a
/// copy for the preview).
struct RestJob {
    name: String,
    /// The program again with the new end / news: (its expansion, its own
    /// grid's, why, the news kept in the day file).
    replan: Option<(Expansion, Expansion, String, Option<u32>)>,
    /// The new host, and the one before.
    host: Option<(String, Option<String>)>,
    /// The host override to keep on new slots (no new host).
    keep_host: Option<String>,
}

/// The open sign-off of program `name`.
fn sign_off(d: &DayFile, name: &str) -> Option<DateTime<Utc>> {
    d.slots
        .iter()
        .find(|s| {
            s.program.as_deref() == Some(name)
                && s.routine.as_deref() == Some("sign_off")
                && !s.state.closed()
        })
        .map(|s| s.at)
}

impl RestJob {
    fn run(&self, d: &mut DayFile, utc: DateTime<Utc>) -> RestOutcome {
        let name = self.name.as_str();
        let mut out = RestOutcome {
            sign_off: (sign_off(d, name), None),
            ..RestOutcome::default()
        };
        let written: Vec<String> = d
            .slots
            .iter()
            .filter(|s| s.program.as_deref() == Some(name) && s.at > utc)
            .filter(|s| !s.state.closed() && !unwritten(s))
            .map(|s| s.id.clone())
            .collect();
        if let Some((exp, base, why, news)) = &self.replan {
            (out.added, out.dropped) = d.replan_program(exp, base, utc, why);
            if let Some(dp) = d.program.as_mut().filter(|x| x.name == name) {
                dp.news_every = *news;
            }
            // Random: the writer draws the new slots' readers.
            if self.host.is_none()
                && let Some(h) = self.keep_host.as_ref().filter(|h| *h != program::RANDOM)
            {
                d.set_reader(name, h, Some(h), utc);
            }
        }
        if let Some((to, old)) = &self.host {
            (out.host_set, out.host_kept) = if to == program::RANDOM {
                d.set_random(name, old.as_deref(), utc)
            } else {
                d.set_reader(name, to, old.as_deref(), utc)
            };
        }
        out.written_dropped = written
            .iter()
            .filter(|id| d.get(id).is_none_or(|s| s.state.closed()))
            .count();
        out.sign_off.1 = sign_off(d, name);
        out
    }
}

/// Midnight after the day `started` is in: no program runs past it.
pub fn midnight_after(started: DateTime<Utc>) -> DateTime<Utc> {
    let next = super::local_date(started) + chrono::Days::new(1);
    next.and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(started + TimeDelta::days(1))
}

/// The earliest end from `utc` ([`MIN_AHEAD`] minutes on).
pub fn earliest_end(utc: DateTime<Utc>) -> DateTime<Utc> {
    program::floor_minute(utc) + TimeDelta::minutes(MIN_AHEAD)
}

/// The form's ◀ ▶ on the end: `from` an hour later (earlier when
/// `hours` < 0), never earlier than [`MIN_AHEAD`] minutes from now nor
/// past midnight (it stops at either first).
pub fn step_end(
    name: &str,
    started: DateTime<Utc>,
    from: DateTime<Utc>,
    hours: i64,
    utc: DateTime<Utc>,
) -> Result<DateTime<Utc>, String> {
    let earliest = earliest_end(utc);
    let midnight = midnight_after(started);
    let to = from + TimeDelta::hours(hours);
    if hours < 0 && to < earliest {
        if from <= earliest {
            return Err(format!(
                "{name} ends at {}: not earlier than {MIN_AHEAD} min from now (stop ends it now)",
                hm(from)
            ));
        }
        return Ok(earliest);
    }
    if hours > 0 && to > midnight {
        if from >= midnight {
            return Err(format!("{name} cannot run past midnight"));
        }
        return Ok(midnight);
    }
    Ok(to)
}

/// "+1 h", "-30 min".
pub fn delta_text(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    let delta = (to - from).num_minutes();
    if delta % 60 == 0 {
        format!("{:+} h", delta / 60)
    } else {
        format!("{delta:+} min")
    }
}

/// "every 15 min", "none", "as planned".
pub fn news_word(n: Option<u32>) -> String {
    match n {
        Some(0) => "no news".into(),
        Some(n) => format!("news every {n} min"),
        None => "news as planned".into(),
    }
}

impl Desk {
    /// `c` made ready to run, checked: the end at least [`MIN_AHEAD`]
    /// minutes from now and not past midnight, the host one of the cast.
    fn rest_job(&self, c: &RestChange, utc: DateTime<Utc>) -> Result<RestJob, String> {
        let p = self
            .program_on_air(utc)
            .cloned()
            .ok_or("no program on air")?;
        let ends = c.ends.unwrap_or(p.ends_at);
        let news = c.news_every.unwrap_or(p.news_every);
        if ends != p.ends_at {
            if ends < earliest_end(utc) {
                return Err(format!(
                    "{} cannot end before {}: {MIN_AHEAD} min from now",
                    p.name,
                    hm(earliest_end(utc))
                ));
            }
            if ends > midnight_after(p.started_at) {
                return Err(format!("{} cannot run past midnight", p.name));
            }
        }
        let mut why = vec![];
        if ends != p.ends_at {
            why.push(format!("{} ends at {}", p.name, hm(ends)));
        }
        if news != p.news_every {
            why.push(news_word(news));
        }
        let replan = if why.is_empty() {
            None
        } else {
            let prog = self
                .running(utc)
                .cloned()
                .ok_or_else(|| format!("{} is not in config.toml any more", p.name))?;
            let exp = shaped(&prog, p.started_at, ends, news).expand(p.started_at, p.started_by);
            let base = shaped(&prog, p.started_at, ends, None).expand(p.started_at, p.started_by);
            Some((exp, base, why.join(", "), news))
        };
        let host = match c.host.as_deref() {
            Some(program::RANDOM) if self.cast.speakers.len() < 2 => {
                return Err("only one speaker in the cast: nobody to draw from".into());
            }
            Some(program::RANDOM) if p.host_override.as_deref() != Some(program::RANDOM) => {
                // The user's host before (their pins to undo), if any.
                Some((program::RANDOM.to_string(), p.host_override.clone()))
            }
            Some(program::RANDOM) => None,
            Some(h) if self.cast.get(h).is_none() => {
                return Err(format!("{h} is not in the cast"));
            }
            Some(h) if Some(h) != p.host_override.as_deref() => {
                let old = self
                    .hosts_at(utc)
                    .and_then(|(_, h)| h)
                    .or_else(|| self.cast.lead().map(str::to_string));
                Some((h.to_string(), old))
            }
            _ => None,
        };
        Ok(RestJob {
            name: p.name.clone(),
            replan,
            host,
            keep_host: p.host_override.clone(),
        })
    }

    /// What `c` would do, on a copy of the day file (nothing written).
    pub fn preview_rest(&self, c: &RestChange, utc: DateTime<Utc>) -> Result<RestOutcome, String> {
        let job = self.rest_job(c, utc)?;
        let mut d = self.day.clone().ok_or("no day file")?;
        Ok(job.run(&mut d, utc))
    }

    /// Applies `c` to the day file: the program's end, news grid and host
    /// for the rest of today's run (kept in the day file's program, where
    /// the writer plans by them; never config.toml).
    pub fn apply_rest(
        &mut self,
        c: &RestChange,
        utc: DateTime<Utc>,
    ) -> Result<RestOutcome, String> {
        let job = self.rest_job(c, utc)?;
        let mut out = RestOutcome::default();
        let ok = self.edit(|d| {
            out = job.run(d, utc);
            true
        });
        if !ok {
            return Err(self.error.clone().unwrap_or_else(|| "cannot write".into()));
        }
        Ok(out)
    }

    /// "until 19:00 (+1 h), news every 15 min, Gogo reads the rest".
    pub fn change_text(&self, c: &RestChange, utc: DateTime<Utc>) -> String {
        let Some(p) = self.program_on_air(utc) else {
            return String::new();
        };
        let mut parts = vec![];
        if let Some(e) = c.ends.filter(|e| *e != p.ends_at) {
            parts.push(format!("until {} ({})", hm(e), delta_text(p.ends_at, e)));
        }
        if let Some(n) = c.news_every.filter(|n| *n != p.news_every) {
            parts.push(news_word(n));
        }
        match c.host.as_deref() {
            Some(program::RANDOM) => parts.push("readers drawn at random for the rest".into()),
            Some(h) => parts.push(format!("{} reads the rest", self.cast.call(h))),
            None => {}
        }
        parts.join(", ")
    }
}
