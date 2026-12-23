//! The jingle studio's model: the list (schedule + jingles), the
//! selection, the dialogs (write/edit, schedule, playlist, settings), and
//! the actions (generate, write, edit, voice, air now, schedule, delete).
//! The music keeps playing through all of it: commands run as child
//! processes ([`crate::jobs`]) and files are written tmp + rename.
//!
//! No terminal here: [`crate::studio_view`] draws it, the TUI routes keys
//! to it, and headless mode calls [`Studio::act`] directly.
//!
//! Here: the [`Studio`] state, reading the folders, the selection and
//! [`Studio::tick`]. Beside it: `actions` (one function per [`Action`]),
//! `keys` (the main screen's key-to-action table), `menu`, `editor` (the
//! write and schedule dialogs) and `gen` (the writer's jobs and what they
//! lead to).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeDelta, Utc};
use serde_json::json;

use crate::jingles::{self, Dirs, Jingle, KINDS};
use crate::jobs::{self, JobKind, Jobs};
use crate::kind::Kind;
use crate::schedule::When;
use crate::segments::AiredRec;
use crate::station::{Out, Station};
use crate::status::VoiceWorker;
use crate::timeline::{PendingRow, Progress};

/// How far back the timeline and the aired marks read `aired/`.
pub const AIRED_DAYS: i64 = 7;
/// At most this many airings are read.
pub const AIRED_KEEP: usize = 300;

/// How often the list is read again from disk.
pub const REFRESH_EVERY: Duration = Duration::from_secs(1);
/// A second x within this long deletes.
pub const CONFIRM_FOR: Duration = Duration::from_secs(3);

/// What a jingle key says when no jingle is picked.
pub const PICK_FIRST: &str = "pick a jingle in the timeline first";

mod actions;
mod editor;
mod r#gen;
mod keys;
mod menu;

pub use actions::Action;
pub use editor::{CLOSING_AT, Draft, Editor, Field, Picker, RETRO_AT, suggest};
pub use r#gen::{Gen, Pending, SPINNER, Slot, slot_info};
pub use menu::{Menu, MenuDo};

/// A row of the studio's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    Entry(u64),
    Jingle(String),
    /// A jingle being written ([`Pending::id`]): its placeholder row.
    Pending(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Write(Editor),
    Schedule(Picker),
    Playlist,
    Settings,
    /// The studio over the compact screen.
    Overlay,
    /// A right-click menu.
    Menu(Menu),
}

/// The timeline row picked (▸): its identity ([`crate::timeline::Row::id`],
/// resolved to a row each time the plan is drawn, so it stays on the same
/// row as estimated times move), and the schedule entry it plans.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub id: String,
    pub entry: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Timeline,
    Studio,
    Log,
}

pub struct Studio {
    pub dirs: Dirs,
    pub jobs: Jobs,
    pub list: Vec<Jingle>,
    pub selected: Option<Sel>,
    pub dialog: Option<Dialog>,
    pub focus: Focus,
    /// The timeline's scroll (rows above the default view).
    pub timeline_scroll: i32,
    /// The timeline row picked with the mouse.
    pub timeline_pick: Option<Pick>,
    /// The log's scroll (lines back from the newest).
    pub log_scroll: usize,
    /// Whose lines the LOG shows (its border buttons).
    pub log_filter: crate::log_story::Filter,
    /// The repo `g` reads (None: no git top level and no setting).
    pub repo: Option<PathBuf>,
    next_refresh: Instant,
    /// When the folders were last read, and their stamp then.
    refreshed: Option<(Instant, crate::spool_cache::Stamp)>,
    /// The first press of a destructive key (R, x) on a jingle, and when.
    confirm: Option<(char, String, Instant)>,
    pending_note: Option<String>,
    /// The jingles list's and the schedule's first shown rows (kept
    /// between frames, so they scroll only when the selection leaves them).
    pub list_top: std::cell::Cell<usize>,
    pub schedule_top: std::cell::Cell<usize>,
    /// Script ids whose last voicing failed, with why.
    pub voice_failed: HashMap<String, String>,
    /// How long our own last `v` render took.
    last_render_s: Option<f64>,
    /// The worker's script and failure count when we last looked.
    worker_seen: Option<(Option<String>, u64)>,
    /// The automatic voice worker as last read ([`Studio::sense_worker`],
    /// once per [`Studio::tick`]): what the screen shows.
    pub worker: Option<VoiceWorker>,
    /// Jingles that became voiced since the last tick (key, title).
    became_voiced: Vec<(String, String)>,
    /// Airings from `aired/` (last [`AIRED_DAYS`]), oldest first.
    pub aired: Vec<AiredRec>,
    /// Airings per script / segment id: how many, and the latest.
    pub aired_marks: HashMap<String, (usize, DateTime<Utc>)>,
    /// `h`: aired jingles are hidden from the list.
    pub hide_aired: bool,
    /// `f`: the kind shown (index into [`Kind::FILTER`]; 0 = all).
    pub kind_filter: usize,
    /// Jingles being written for a place in the timeline.
    pub pending: Vec<Pending>,
    /// The last pending write's id.
    pending_seq: u64,
    /// Script ids whose last job failed, and why.
    pub failed: HashMap<String, String>,
    /// An aired row picked in the timeline: its header and transcript.
    pub aired_view: Option<(String, String)>,
    /// The timeline keeps the picked row in view (keys moved it).
    pub timeline_follow: bool,
    /// Rendering these script ids was asked for by a generate-at-slot.
    auto_voice: HashSet<String>,
    /// The RUNDOWN panel's picked slot (its id).
    pub slot_pick: Option<String>,
    /// The day view's picked row (`day_view::Row::key`): a slot, a mix, a
    /// meeting. None: the picked slot, else the mix on now.
    pub row_pick: Option<String>,
    /// The DETAIL pane's scroll (lines).
    pub detail_scroll: u16,
    /// The music DETAIL's song list is in use (⏎ on the music row): the
    /// cursor's place in it (the playlist first, then every episode).
    pub music_cursor: Option<usize>,
    /// The PROGRAM row's form (its cursor and pending values).
    pub program_form: crate::program_form::ProgramForm,
    /// Where breaking news comes from now ("samurai-radio (auto)"), for the
    /// RUNDOWN's chip; refreshed by the UI now and then.
    pub breaking_chip: Option<String>,
    /// `h` in the RUNDOWN: past slots and mixes are hidden.
    pub slot_hide_past: bool,
    /// `m`: the slot being moved, and where it was (esc puts it back).
    pub slot_move: Option<(String, DateTime<Utc>)>,
}

/// What a key did.
#[derive(Debug, PartialEq)]
pub enum Handled {
    /// Not a studio key.
    No,
    Yes,
    Act(Action),
}

impl Studio {
    pub fn new(dirs: Dirs, jobs: Jobs, repo: Option<PathBuf>) -> Self {
        let mut s = Self {
            dirs,
            jobs,
            list: vec![],
            selected: None,
            dialog: None,
            focus: Focus::Timeline,
            timeline_scroll: 0,
            timeline_pick: None,
            log_scroll: 0,
            log_filter: crate::log_story::Filter::All,
            repo,
            next_refresh: Instant::now(),
            refreshed: None,
            confirm: None,
            pending_note: None,
            list_top: std::cell::Cell::new(0),
            schedule_top: std::cell::Cell::new(0),
            voice_failed: HashMap::new(),
            last_render_s: None,
            worker_seen: None,
            worker: None,
            became_voiced: vec![],
            aired: vec![],
            aired_marks: HashMap::new(),
            hide_aired: false,
            kind_filter: 0,
            pending: vec![],
            pending_seq: 0,
            failed: HashMap::new(),
            aired_view: None,
            timeline_follow: false,
            auto_voice: HashSet::new(),
            slot_pick: None,
            row_pick: None,
            detail_scroll: 0,
            music_cursor: None,
            program_form: Default::default(),
            breaking_chip: None,
            slot_hide_past: false,
            slot_move: None,
        };
        s.refresh();
        s
    }

    pub fn default_dirs(repo: Option<PathBuf>) -> Self {
        Self::new(Dirs::default_dirs(), Jobs::default_dirs(), repo)
    }

    /// Reads the folders again (and notes the jingles that became voiced).
    pub fn refresh(&mut self) {
        // The stamp before the read: a change meanwhile shows next time.
        self.refreshed = Some((Instant::now(), self.spool_stamp()));
        let list = jingles::list(&self.dirs);
        for j in list.iter().filter(|j| j.voiced()) {
            if self.list.iter().any(|o| o.key == j.key && !o.voiced()) {
                self.became_voiced.push((j.key.clone(), j.title.clone()));
            }
        }
        self.list = list;
        let since = Utc::now() - TimeDelta::days(AIRED_DAYS);
        self.aired = crate::segments::aired_records(&self.dirs.aired, since, AIRED_KEEP);
        // Older airings too for the marks (a jingle aired last month).
        self.aired_marks.clear();
        for a in
            crate::segments::aired_records(&self.dirs.aired, DateTime::<Utc>::MIN_UTC, usize::MAX)
        {
            let mut ids = vec![a.id.clone()];
            if a.script_id != a.id {
                ids.push(a.script_id.clone());
            }
            for id in ids {
                let m = self.aired_marks.entry(id).or_insert((0, a.aired_at));
                m.0 += 1;
                m.1 = m.1.max(a.aired_at);
            }
        }
        self.next_refresh = Instant::now() + REFRESH_EVERY;
    }

    /// The spool folders the studio lists from, as mtimes.
    fn spool_stamp(&self) -> crate::spool_cache::Stamp {
        let d = &self.dirs;
        crate::spool_cache::stamp(&[&d.scripts, &d.segments, &d.library, &d.aired])
    }

    /// The voice's work for the screen: who is voicing, who waits.
    pub fn voice_queue(&self, now: Instant) -> crate::voicing::Queue {
        let worker = &self.worker;
        let mut voicing: HashMap<String, u64> = self
            .jobs
            .rendering()
            .into_iter()
            .map(|(id, since)| (id, now.saturating_duration_since(since).as_secs()))
            .collect();
        if let Some(w) = &worker
            && let Some(id) = &w.current
        {
            voicing.entry(id.clone()).or_insert(w.seconds);
        }
        crate::voicing::Queue::new(
            &self.list,
            voicing,
            worker.as_ref(),
            &self.voice_failed,
            self.last_render_s,
            chrono::Utc::now(),
        )
    }

    /// The worker moved off a script without voicing it and counted a
    /// failure: that script failed.
    fn watch_worker(&mut self) {
        let worker = &self.worker;
        let seen = worker.as_ref().map(|w| (w.current.clone(), w.failed_today));
        if let (Some((Some(was), failed_before)), Some((now_on, failed_now))) =
            (&self.worker_seen, &seen)
            && now_on.as_ref() != Some(was)
            && failed_now > failed_before
            && self
                .find(&format!("script:{was}"))
                .is_some_and(|j| !j.voiced())
        {
            self.voice_failed
                .insert(was.clone(), "see the voice log".into());
        }
        if let Some((Some(id), _)) = &seen {
            self.voice_failed.remove(id);
        }
        self.worker_seen = seen;
    }

    pub fn find(&self, key: &str) -> Option<&Jingle> {
        crate::jingles::find_in(&self.list, key)
    }

    /// How often a jingle aired, and when last (from aired/).
    pub fn aired_of(&self, j: &Jingle) -> Option<(usize, DateTime<Utc>)> {
        let by_id = self.aired_marks.get(&j.id).copied();
        let by_segment = j
            .ready
            .as_ref()
            .and_then(|r| self.aired_marks.get(&r.segment.id).copied());
        match (by_id, by_segment) {
            (Some(a), Some(b)) => Some((a.0.max(b.0), a.1.max(b.1))),
            (a, b) => a.or(b),
        }
    }

    /// "✓ aired 14:05", "✓ aired 14:05 ×3", "" (never).
    pub fn aired_mark(&self, j: &Jingle) -> String {
        match self.aired_of(j) {
            None => String::new(),
            Some((n, at)) => {
                let local = at.with_timezone(&Local);
                let when = if local.date_naive() == Local::now().date_naive() {
                    local.format("%H:%M").to_string()
                } else {
                    local.format("%b %d").to_string()
                };
                if n > 1 {
                    format!("✓ aired {when} ×{n}")
                } else {
                    format!("✓ aired {when}")
                }
            }
        }
    }

    /// The kind the list shows (None: all).
    pub fn kind_shown(&self) -> Option<Kind> {
        Kind::FILTER[self.kind_filter % Kind::FILTER.len()]
    }

    /// The jingles the list shows (the kind filter, aired hidden or not).
    pub fn visible(&self) -> Vec<&Jingle> {
        let kind = self.kind_shown();
        self.list
            .iter()
            .filter(|j| kind.is_none_or(|k| j.info.kind == k))
            .filter(|j| !self.hide_aired || self.aired_of(j).is_none())
            .collect()
    }

    /// The jingles being written the list shows (newest first, as the
    /// jingles below them: a written one takes the same place).
    pub fn visible_pending(&self) -> Vec<&Pending> {
        let kind = self.kind_shown();
        let mut v: Vec<&Pending> = self
            .pending
            .iter()
            .filter(|p| kind.is_none_or(|k| p.info.kind == k))
            .collect();
        v.sort_by_key(|p| std::cmp::Reverse(p.id));
        v
    }

    /// The rows: schedule entries, the jingles being written, then the
    /// visible jingles.
    pub fn rows(&self, station: &Station) -> Vec<Sel> {
        station
            .schedule
            .entries
            .iter()
            .map(|e| Sel::Entry(e.n))
            .chain(
                self.visible_pending()
                    .into_iter()
                    .map(|p| Sel::Pending(p.id)),
            )
            .chain(
                self.visible()
                    .into_iter()
                    .map(|j| Sel::Jingle(j.key.clone())),
            )
            .collect()
    }

    /// The pending write a row is, if it is one.
    pub fn pending_of(&self, sel: &Sel) -> Option<&Pending> {
        match sel {
            Sel::Pending(id) => self.pending.iter().find(|p| p.id == *id),
            _ => None,
        }
    }

    /// The pending write filling this RUNDOWN slot, if any.
    pub fn pending_for_slot(&self, slot: &str) -> Option<&Pending> {
        self.pending
            .iter()
            .find(|p| p.slot_id.as_deref() == Some(slot))
    }

    /// What runs or failed per script, for the timeline and the list.
    pub fn progress(&self, now: Instant) -> Progress {
        Progress {
            voice: self.voice_queue(now),
            writing: self.jobs.regenerating().into_keys().collect(),
            failed: self.failed.clone(),
        }
    }

    /// The jingles being written for a place, as timeline rows.
    pub fn pending_rows(&self, now: Instant) -> Vec<PendingRow> {
        self.pending
            .iter()
            .filter_map(|p| Some((p, p.slot.as_ref()?)))
            .map(|(p, slot)| PendingRow {
                id: p.id,
                when: slot.when.clone(),
                info: p.info.clone(),
                state: match &p.failed {
                    Some(why) => format!("failed: {why} · x removes"),
                    None => format!(
                        "writing… {} s",
                        now.saturating_duration_since(p.started).as_secs()
                    ),
                },
            })
            .collect()
    }

    /// The selected row's index (the first jingle when nothing is chosen;
    /// None when the chosen row is not in the list, such as a hidden one).
    pub fn index(&self, station: &Station) -> Option<usize> {
        let rows = self.rows(station);
        match &self.selected {
            Some(sel) => rows.iter().position(|r| r == sel),
            None => rows
                .iter()
                .position(|r| matches!(r, Sel::Jingle(_)))
                .or(if rows.is_empty() { None } else { Some(0) }),
        }
    }

    /// The jingle a row is about (for a schedule row: its jingle).
    fn jingle_of(&self, sel: &Sel, station: &Station) -> Option<&Jingle> {
        match sel {
            Sel::Jingle(key) => self.find(key),
            Sel::Pending(_) => None,
            Sel::Entry(n) => {
                let e = station.schedule.entries.iter().find(|e| e.n == *n)?;
                self.find(&e.jingle)
            }
        }
    }

    /// The selected jingle, else the first one in the list (what the
    /// studio shows).
    pub fn selected_jingle(&self, station: &Station) -> Option<&Jingle> {
        match &self.selected {
            Some(sel) => self.jingle_of(sel, station),
            None => {
                let rows = self.rows(station);
                self.jingle_of(rows.get(self.index(station)?)?, station)
            }
        }
    }

    /// The jingle chosen on purpose (never the first one by default):
    /// what a destructive key (R, x) acts on.
    pub fn chosen_jingle(&self, station: &Station) -> Option<&Jingle> {
        self.jingle_of(self.selected.as_ref()?, station)
    }

    pub fn select(&mut self, sel: Sel) {
        self.selected = Some(sel);
        self.aired_view = None;
    }

    /// Moves the selection `by` rows (the wheel, ↑/↓).
    pub fn step(&mut self, station: &Station, by: i32) {
        let rows = self.rows(station);
        if rows.is_empty() {
            return;
        }
        let at = self.index(station).unwrap_or(0) as i32;
        let to = (at + by).clamp(0, rows.len() as i32 - 1) as usize;
        self.selected = Some(rows[to].clone());
    }

    /// The automatic voice worker (`radio-voice watch`), when it is running:
    /// every text-only script is in its queue.
    pub fn voice_worker(&self) -> Option<VoiceWorker> {
        let home = self.dirs.scripts.parent()?;
        VoiceWorker::read(home, chrono::Utc::now())
    }

    /// Reads the voice worker's status file into [`Studio::worker`].
    pub fn sense_worker(&mut self) {
        self.worker = self.voice_worker();
    }

    /// Time passes: finished jobs report (and what waited for them
    /// happens), the list is re-read.
    pub fn tick(&mut self, station: &mut Station, now: Instant) -> Vec<serde_json::Value> {
        let mut logs = vec![];
        let done = self.jobs.poll(now);
        // After the poll: every event of a job that ended is in by now.
        for v in self.jobs.progress() {
            if let Some(text) = crate::log_story::writer_story(&v) {
                station.note_from(crate::station_log::Source::Writer, Local::now(), text);
            }
        }
        if !done.is_empty() {
            self.refresh();
        } else if now >= self.next_refresh {
            // Only when a spool folder changed (or now and then anyway).
            let stamp = self.spool_stamp();
            let stale = self.refreshed.as_ref().is_none_or(|(at, seen)| {
                *seen != stamp
                    || !crate::spool_cache::settled(seen)
                    || now.saturating_duration_since(*at) >= crate::spool_cache::MAX_AGE
            });
            if stale {
                self.refresh();
            } else {
                self.next_refresh = now + REFRESH_EVERY;
            }
        }
        for d in &done {
            if let JobKind::Render(id) = &d.kind {
                if d.ok {
                    self.voice_failed.remove(id);
                    self.last_render_s = Some(d.seconds);
                } else if !d.no_render {
                    let why = d.message.split_once(": ").map_or(&*d.message, |(_, w)| w);
                    self.voice_failed.insert(id.clone(), why.to_string());
                }
            }
        }
        self.sense_worker();
        self.watch_worker();
        for d in done {
            logs.push(json!({
                "event": "job_done",
                "job": d.kind.name(),
                "tool": d.kind.tool(),
                "ok": d.ok,
                "message": d.message,
                "no_render": d.no_render,
                "unavailable": d.unavailable,
            }));
            station.say(d.message.clone());
            self.follow_up(&d, station, &mut logs);
        }
        for (key, title) in std::mem::take(&mut self.became_voiced) {
            let text = format!("ready to air: {title}");
            logs.push(json!({"event": "ready_to_air", "jingle": key, "title": title}));
            station.say(text);
        }
        logs
    }

    /// Scrolls the log `by` lines back (negative: toward the newest), at
    /// most to its oldest of `lines`.
    pub fn scroll_log(&mut self, by: i32, lines: usize) {
        let most = lines.saturating_sub(1) as i64;
        self.log_scroll = (self.log_scroll as i64 + i64::from(by)).clamp(0, most) as usize;
    }

    /// A message waiting to be said (the TUI passes it to the station).
    fn flash_reason(&mut self, text: String) {
        self.pending_note = Some(text);
    }

    /// A note the last key left for the screen.
    pub fn take_note(&mut self) -> Option<String> {
        self.pending_note.take()
    }
}

#[cfg(test)]
mod tests;
