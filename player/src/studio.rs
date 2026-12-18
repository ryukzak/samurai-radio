//! The jingle studio's model: the list (schedule + jingles), the
//! selection, the dialogs (write/edit, schedule, playlist, settings), and
//! the actions (generate, write, edit, voice, air now, schedule, delete).
//! The music keeps playing through all of it: commands run as child
//! processes ([`crate::jobs`]) and files are written tmp + rename.
//!
//! No terminal here: [`crate::studio_view`] draws it, the TUI routes keys
//! to it, and headless mode calls [`Studio::act`] directly.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeDelta, Utc};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use serde_json::json;

use crate::jingles::{self, Dirs, Jingle, KINDS, Origin};
use crate::jobs::{self, JobKind, Jobs};
use crate::kind::{Kind, KindInfo, ROUTINES};
use crate::schedule::{self, When};
use crate::segments::AiredRec;
use crate::station::{Out, Station};
use crate::timeline::{PendingRow, Progress};

/// How far back the timeline and the aired marks read `aired/`.
pub const AIRED_DAYS: i64 = 7;
/// At most this many airings are read.
pub const AIRED_KEEP: usize = 300;
/// "closing" suggests this time.
pub const CLOSING_AT: &str = "17:30";
/// "retro" suggests the end of the day (before the closing).
pub const RETRO_AT: &str = "17:15";

/// What the writer is asked to write.
#[derive(Clone, Debug, PartialEq)]
pub enum Gen {
    /// `git-news`: the writer decides news or breaking.
    News,
    /// `routine <name>` (contract value: intro, station_id, ...).
    Routine(String),
    /// `retro --period day|week`.
    Retro(String),
}

impl Gen {
    pub fn job(&self) -> JobKind {
        match self {
            Gen::News => JobKind::GitNews,
            Gen::Routine(r) => JobKind::Routine(r.clone()),
            Gen::Retro(p) => JobKind::Retro(p.clone()),
        }
    }

    /// The kind the jingle will (most likely) have, for its placeholder.
    pub fn info(&self) -> KindInfo {
        match self {
            Gen::News => KindInfo::of("news"),
            Gen::Routine(r) => {
                let mut k = KindInfo::of("routine");
                k.routine = Some(r.clone());
                k
            }
            Gen::Retro(p) => {
                let mut k = KindInfo::of("retro");
                k.covers = Some(crate::kind::Covers {
                    label: Some(if p == "week" { "this week" } else { "today" }.into()),
                    ..Default::default()
                });
                k
            }
        }
    }

    /// What the writer would run to write `j` again (None: it cannot,
    /// with the reason).
    pub fn for_jingle(j: &Jingle) -> Result<Gen, String> {
        if j.origin == Origin::Library {
            return Err(format!(
                "{} is in the library: it cannot be regenerated",
                j.title
            ));
        }
        if j.hand {
            return Err(format!("{} was written by hand: e edits it", j.title));
        }
        if j.script.is_none() {
            return Err(format!("{} has no script to regenerate", j.title));
        }
        Ok(match j.info.kind {
            Kind::Routine => match j.info.routine.as_deref() {
                Some("reminder") => {
                    return Err(
                        "writer: command not available (reminders come from the calendar)".into(),
                    );
                }
                Some(r) => Gen::Routine(r.to_string()),
                None => Gen::Routine("station_id".into()),
            },
            Kind::Retro => {
                let week = j
                    .info
                    .covers
                    .as_ref()
                    .and_then(|c| c.label.as_deref())
                    .is_some_and(|l| l.contains("week"));
                Gen::Retro(if week { "week" } else { "day" }.into())
            }
            _ => Gen::News,
        })
    }
}

/// Where a generated jingle lands in the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub when: When,
    /// "after this track", "at 14:50".
    pub said: String,
}

impl Slot {
    pub fn of(when: When) -> Self {
        let said = match &when {
            When::AfterTrack => "after this track".to_string(),
            When::At { at } => format!("at {}", at.with_timezone(&Local).format("%H:%M")),
            When::BeforeEpisode { label, .. } => format!("before {label}"),
        };
        Self { when, said }
    }
}

/// A jingle the writer is writing for a place (or failed to).
#[derive(Clone, Debug)]
pub struct Pending {
    /// Stable for the row's life (the timeline's `pending:<id>`, x drops
    /// this write and no other).
    pub id: u64,
    pub job: JobKind,
    /// `state/gen/<id>/`: the writer writes here, so a script another
    /// write lands in scripts/ meanwhile is never taken for this one.
    pub dir: PathBuf,
    pub slot: Slot,
    pub info: KindInfo,
    pub started: Instant,
    pub failed: Option<String>,
}

/// How often the list is read again from disk.
pub const REFRESH_EVERY: Duration = Duration::from_secs(1);
/// A second x within this long deletes.
pub const CONFIRM_FOR: Duration = Duration::from_secs(3);

/// What a jingle key says when no jingle is picked.
pub const PICK_FIRST: &str = "pick a jingle in the timeline first";

/// What the user asked the studio to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// `g`: git news, text only (same as Generate News without a slot).
    GitNews,
    /// The intro (same as Generate Routine intro without a slot).
    Intro,
    /// The writer writes a jingle; with a slot it is voiced and scheduled
    /// there when it is written.
    Generate {
        what: Gen,
        slot: Option<Slot>,
    },
    /// The writer writes this jingle again (same kind / routine /
    /// sources): new text, text only, the old files in state/replaced/.
    Regenerate {
        key: String,
    },
    /// Listen to a voiced jingle through the live radio sound, without
    /// airing it (no aired/ file).
    Preview {
        key: String,
    },
    /// A schedule entry moves to a new time.
    Move {
        n: u64,
        when: When,
    },
    /// A jingle being written for a place: forget it (its row goes).
    DropPending {
        id: u64,
    },
    Write {
        kind: String,
        text: String,
        /// Voice it and schedule it here once written.
        slot: Option<Slot>,
    },
    Edit {
        key: String,
        text: String,
    },
    Voice {
        key: String,
    },
    AirNow {
        key: String,
    },
    Schedule {
        key: String,
        when: When,
        said: String,
    },
    Unschedule {
        n: u64,
    },
    Delete {
        key: String,
    },
}

/// A row of the studio's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    Entry(u64),
    Jingle(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Text,
    Kind,
}

/// The write / edit dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Editor {
    /// Editing this jingle's script (None: a new one).
    pub key: Option<String>,
    pub title: String,
    pub kind: usize,
    pub text: String,
    pub field: Field,
    /// The text cursor, in chars from the start.
    pub cursor: usize,
    /// The text it opened with (a draft is kept only when it differs).
    pub original: String,
    /// A new jingle for this place in the timeline (voiced and scheduled
    /// there once saved).
    pub slot: Option<Slot>,
}

/// An unsaved write / edit text (tui-3, tui-5), kept in
/// `state/player-draft.json` (player-private) when the dialog is closed
/// without saving or the player exits (a station restart) with it open.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    /// The jingle being edited (None: a new one).
    pub key: Option<String>,
    pub title: String,
    pub kind: usize,
    pub text: String,
    pub original: String,
    /// The player exited with the dialog open: open it again on start.
    pub reopen: bool,
}

impl Editor {
    pub fn new(key: Option<String>, title: String, kind: usize, text: String) -> Self {
        let cursor = text.chars().count();
        Self {
            key,
            title,
            kind,
            text,
            field: Field::Text,
            cursor,
            original: String::new(),
            slot: None,
        }
        .pristine()
    }

    /// The text as it is now counts as unchanged.
    fn pristine(mut self) -> Self {
        self.original = self.text.clone();
        self
    }

    fn from_draft(d: Draft) -> Self {
        let mut ed = Self::new(d.key, d.title, d.kind, d.text);
        ed.original = d.original;
        ed
    }

    pub fn kind(&self) -> &'static str {
        KINDS[self.kind % KINDS.len()]
    }

    /// The byte offset of char `n`.
    fn byte(&self, n: usize) -> usize {
        self.text
            .char_indices()
            .nth(n)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    /// (line, column) of the cursor, in chars.
    pub fn line_col(&self) -> (usize, usize) {
        let before: String = self.text.chars().take(self.cursor).collect();
        let line = before.matches('\n').count();
        let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count());
        (line, col)
    }

    /// The cursor at (line, col), col clamped to the line.
    fn go(&mut self, line: usize, col: usize) {
        let mut n = 0;
        for (i, l) in self.text.split('\n').enumerate() {
            let len = l.chars().count();
            if i == line {
                self.cursor = n + col.min(len);
                return;
            }
            n += len + 1;
        }
    }

    fn insert(&mut self, c: char) {
        let b = self.byte(self.cursor);
        self.text.insert(b, c);
        self.cursor += 1;
    }

    /// A key in the text field.
    fn text_key(&mut self, code: KeyCode) {
        let chars = self.text.chars().count();
        self.cursor = self.cursor.min(chars);
        let (line, col) = self.line_col();
        let lines = self.text.split('\n').count();
        match code {
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(chars),
            KeyCode::Up if line > 0 => self.go(line - 1, col),
            KeyCode::Up => self.cursor = 0,
            KeyCode::Down if line + 1 < lines => self.go(line + 1, col),
            KeyCode::Down => self.cursor = chars,
            KeyCode::Home => self.go(line, 0),
            KeyCode::End => self.go(line, usize::MAX),
            KeyCode::Backspace if self.cursor > 0 => {
                let b = self.byte(self.cursor - 1);
                self.text.remove(b);
                self.cursor -= 1;
            }
            KeyCode::Delete if self.cursor < chars => {
                let b = self.byte(self.cursor);
                self.text.remove(b);
            }
            _ => {}
        }
    }
}

/// The schedule dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub key: String,
    pub title: String,
    pub kind: String,
    /// 0 after this track, 1 in N minutes, 2 at HH:MM.
    pub choice: usize,
    pub minutes: u32,
    pub clock: String,
    pub error: Option<String>,
    /// The minutes were typed (not the preset): digits add to them.
    pub minutes_typed: bool,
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

/// What a menu item does.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuDo {
    /// Airs this jingle now.
    AirNow(String),
    /// Presses a studio key on the selection.
    Key(KeyCode),
    /// Opens the schedule dialog; the new time replaces entry `n`.
    Reschedule(u64),
    /// Carries out an action.
    Act(Action),
    /// Opens the write dialog for a new jingle at this place.
    WriteAt(Slot),
    /// Says something (an item that is not available yet).
    Note(String),
}

/// A small menu at a place on the screen (a right-click).
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub x: u16,
    pub y: u16,
    pub title: String,
    pub items: Vec<(String, MenuDo)>,
    pub choice: usize,
    /// Drawn in the middle of the screen (opened by a key, not a click).
    pub centered: bool,
}

impl Menu {
    /// A menu in the middle of the screen.
    pub fn centered(title: &str, items: Vec<(String, MenuDo)>) -> Self {
        Self {
            x: 0,
            y: 0,
            title: title.to_string(),
            items,
            choice: 0,
            centered: true,
        }
    }

    /// `i`: which routine to write (`slot`: where it lands).
    pub fn routines(slot: Option<Slot>) -> Self {
        let items = ROUTINES
            .iter()
            .map(|(label, value)| {
                (
                    (*label).to_string(),
                    MenuDo::Act(Action::Generate {
                        what: Gen::Routine((*value).to_string()),
                        slot: slot.clone(),
                    }),
                )
            })
            .collect();
        Self::centered("WRITE A ROUTINE JINGLE", items)
    }

    /// `r`: a retro of today or this week.
    pub fn retros(slot: Option<Slot>) -> Self {
        let items = [("today", "day"), ("this week", "week")]
            .iter()
            .map(|(label, p)| {
                (
                    (*label).to_string(),
                    MenuDo::Act(Action::Generate {
                        what: Gen::Retro((*p).to_string()),
                        slot: slot.clone(),
                    }),
                )
            })
            .collect();
        Self::centered("WRITE A RETRO", items)
    }

    /// A new jingle at a place in the timeline: which kind.
    pub fn add_at(slot: Slot) -> Self {
        let mut items = vec![(
            "news (git news; the writer decides news or breaking)".to_string(),
            MenuDo::Act(Action::Generate {
                what: Gen::News,
                slot: Some(slot.clone()),
            }),
        )];
        for (label, value) in ROUTINES {
            items.push((
                format!("routine: {label}"),
                MenuDo::Act(Action::Generate {
                    what: Gen::Routine(value.to_string()),
                    slot: Some(slot.clone()),
                }),
            ));
        }
        for (label, p) in [("today", "day"), ("this week", "week")] {
            items.push((
                format!("retro: {label}"),
                MenuDo::Act(Action::Generate {
                    what: Gen::Retro(p.to_string()),
                    slot: Some(slot.clone()),
                }),
            ));
        }
        items.push((
            "reminder from the calendar (later)".to_string(),
            MenuDo::Note("reminders come from the calendar: not available yet".into()),
        ));
        items.push(("write my own…".to_string(), MenuDo::WriteAt(slot.clone())));
        Self::centered(&format!("ADD A JINGLE {}", slot.said), items)
    }

    /// The menu for a jingle (and its schedule entry, if any).
    pub fn for_jingle(x: u16, y: u16, title: &str, key: &str, entry: Option<u64>) -> Self {
        let mut items = vec![
            ("▶ air now".to_string(), MenuDo::AirNow(key.to_string())),
            (
                "o preview (listen, not aired)".to_string(),
                MenuDo::Act(Action::Preview {
                    key: key.to_string(),
                }),
            ),
            (
                "R regenerate text".to_string(),
                MenuDo::Act(Action::Regenerate {
                    key: key.to_string(),
                }),
            ),
            (
                "v voice / re-voice".to_string(),
                MenuDo::Key(KeyCode::Char('v')),
            ),
            ("e edit text".to_string(), MenuDo::Key(KeyCode::Char('e'))),
        ];
        match entry {
            Some(n) => {
                items.push((
                    "t reschedule (after track / in N min / at HH:MM)".to_string(),
                    MenuDo::Reschedule(n),
                ));
                items.push((
                    "[ 1 min earlier".to_string(),
                    MenuDo::Key(KeyCode::Char('[')),
                ));
                items.push(("] 1 min later".to_string(), MenuDo::Key(KeyCode::Char(']'))));
                items.push((
                    "x remove from the schedule".to_string(),
                    MenuDo::Key(KeyCode::Char('x')),
                ));
            }
            None => {
                items.push(("t schedule".to_string(), MenuDo::Key(KeyCode::Char('t'))));
                items.push(("x delete".to_string(), MenuDo::Key(KeyCode::Char('x'))));
            }
        }
        Self {
            x,
            y,
            title: title.to_string(),
            items,
            choice: 0,
            centered: false,
        }
    }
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
    /// The repo `g` reads (None: no git top level and no setting).
    pub repo: Option<PathBuf>,
    next_refresh: Instant,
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
            repo,
            next_refresh: Instant::now(),
            confirm: None,
            pending_note: None,
            list_top: std::cell::Cell::new(0),
            schedule_top: std::cell::Cell::new(0),
            voice_failed: HashMap::new(),
            last_render_s: None,
            worker_seen: None,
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
        };
        s.refresh();
        s
    }

    fn draft_path(&self) -> PathBuf {
        self.dirs.state.join("player-draft.json")
    }

    /// Keeps the write / edit dialog's text if it was changed; true if kept.
    pub fn stash_draft(&mut self, reopen: bool) -> bool {
        let Some(Dialog::Write(ed)) = &self.dialog else {
            return false;
        };
        if ed.text.trim().is_empty() || ed.text == ed.original {
            return false;
        }
        let d = Draft {
            key: ed.key.clone(),
            title: ed.title.clone(),
            kind: ed.kind,
            text: ed.text.clone(),
            original: ed.original.clone(),
            reopen,
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&d) else {
            return false;
        };
        crate::home::write_atomically(&self.draft_path(), &bytes).is_ok()
    }

    /// Closes the write / edit dialog; a changed text is kept as a draft
    /// that `w` (or `e` on the same jingle) brings back.
    pub fn close_write(&mut self) {
        if self.stash_draft(false) {
            self.pending_note = Some("draft kept: press w (or e) again to go on".into());
        }
        self.dialog = None;
    }

    /// The draft for this jingle (None: a new one), taken from the file.
    fn take_draft(&self, key: Option<&str>) -> Option<Draft> {
        let path = self.draft_path();
        let d: Draft = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
        if d.key.as_deref() != key {
            return None;
        }
        let _ = std::fs::remove_file(path);
        Some(d)
    }

    /// On start: a dialog that was open when the player exited opens again.
    pub fn reopen_draft(&mut self) {
        let path = self.draft_path();
        let Some(d) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Draft>(&b).ok())
        else {
            return;
        };
        if d.reopen {
            let _ = std::fs::remove_file(path);
            self.dialog = Some(Dialog::Write(Editor::from_draft(d)));
        }
    }

    pub fn default_dirs(repo: Option<PathBuf>) -> Self {
        Self::new(Dirs::default_dirs(), Jobs::default_dirs(), repo)
    }

    /// Reads the folders again (and notes the jingles that became voiced).
    pub fn refresh(&mut self) {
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

    /// The voice's work for the screen: who is voicing, who waits.
    pub fn voice_queue(&self, now: Instant) -> crate::voicing::Queue {
        let worker = self.voice_worker();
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
        let worker = self.voice_worker();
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
        self.list.iter().find(|j| j.key == key)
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

    /// The rows: schedule entries, then the visible jingles.
    pub fn rows(&self, station: &Station) -> Vec<Sel> {
        station
            .schedule
            .entries
            .iter()
            .map(|e| Sel::Entry(e.n))
            .chain(
                self.visible()
                    .into_iter()
                    .map(|j| Sel::Jingle(j.key.clone())),
            )
            .collect()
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
            .map(|p| PendingRow {
                id: p.id,
                when: p.slot.when.clone(),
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

    /// Time passes: finished jobs report (and what waited for them
    /// happens), the list is re-read.
    pub fn tick(&mut self, station: &mut Station, now: Instant) -> Vec<serde_json::Value> {
        let mut logs = vec![];
        let done = self.jobs.poll(now);
        if !done.is_empty() || now >= self.next_refresh {
            self.refresh();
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

    /// `state/regen/<id>/`: where the writer writes a script again.
    fn regen_dir(&self, id: &str) -> PathBuf {
        self.dirs.state.join("regen").join(id)
    }

    /// What a finished job leads to: a regenerated text replaces the old
    /// one; a jingle written for a place is scheduled there and voiced; a
    /// failure is kept for the row (and said in the LOG).
    fn follow_up(
        &mut self,
        d: &jobs::Done,
        station: &mut Station,
        logs: &mut Vec<serde_json::Value>,
    ) {
        match &d.kind {
            JobKind::Render(id) => {
                self.auto_voice.remove(id);
                if d.ok {
                    self.failed.remove(id);
                } else {
                    self.failed.insert(id.clone(), d.message.clone());
                }
            }
            JobKind::Regenerate(id) => {
                let dir = self.regen_dir(id);
                let key = format!("script:{id}");
                let result = match (d.ok, d.new_scripts.first(), self.find(&key).cloned()) {
                    (false, _, _) => Err(d.message.clone()),
                    (true, None, _) => Err("the writer wrote nothing".to_string()),
                    (true, _, None) => Err("the jingle is gone".to_string()),
                    (true, Some(path), Some(j)) => {
                        jingles::replace_text(&self.dirs, &j, path).map_err(|e| format!("{e:#}"))
                    }
                };
                let _ = std::fs::remove_dir_all(&dir);
                self.refresh();
                let (ok, text) = match result {
                    Ok(e) => {
                        self.failed.remove(id);
                        let aside = e
                            .moved_aside
                            .map(|p| format!(" (old files in {})", short_path(&p)))
                            .unwrap_or_default();
                        (
                            true,
                            format!("regenerated {id}: new text, text only{aside}"),
                        )
                    }
                    Err(why) => {
                        self.failed.insert(id.clone(), why.clone());
                        (false, format!("regenerate {id} failed: {why}"))
                    }
                };
                logs.push(json!({"event": "regenerated", "id": id, "ok": ok, "message": text}));
                station.say(text);
            }
            kind => {
                // Only one job of a kind runs at a time: this write is the
                // one waiting for it.
                let Some(i) = self
                    .pending
                    .iter()
                    .position(|p| &p.job == kind && p.failed.is_none())
                else {
                    // A dropped write: what it wrote is never scheduled.
                    self.forget_dropped_writes();
                    return;
                };
                // The job wrote into this write's own dir: what is there is
                // its script, never another write's.
                let dir = self.pending[i].dir.clone();
                let landed = if d.ok {
                    move_new_script(&dir, &self.dirs.scripts)
                } else {
                    Err(d.message.clone())
                };
                let _ = std::fs::remove_dir_all(&dir);
                match landed {
                    Err(why) => self.pending[i].failed = Some(why),
                    Ok(id) => {
                        let p = self.pending.remove(i);
                        self.land(&id, &p.slot, station, logs);
                    }
                }
            }
        }
    }

    /// Removes `state/gen/<id>/` dirs no pending write owns (a dropped
    /// write's job wrote there after its row went).
    fn forget_dropped_writes(&self) {
        let Ok(dirs) = std::fs::read_dir(self.dirs.state.join("gen")) else {
            return;
        };
        for d in dirs.filter_map(|e| e.ok()).map(|e| e.path()) {
            if !self.pending.iter().any(|p| p.dir == d) {
                let _ = std::fs::remove_dir_all(&d);
            }
        }
    }

    /// A script written for a place: scheduled there, and voiced.
    fn land(
        &mut self,
        id: &str,
        slot: &Slot,
        station: &mut Station,
        logs: &mut Vec<serde_json::Value>,
    ) {
        self.refresh();
        let key = format!("script:{id}");
        let Some(j) = self.find(&key).cloned() else {
            station.say(format!("{id} is not in scripts/: not scheduled"));
            return;
        };
        let e = station.schedule.add(
            &j.key,
            &j.title,
            &j.kind,
            slot.when.clone(),
            &slot.said,
            Utc::now(),
        );
        let voicing = match &j.script {
            Some(script) => {
                let args = jobs::render_args(script, &self.dirs.segments);
                match self.jobs.start(JobKind::Render(j.id.clone()), args) {
                    Ok(()) => {
                        self.auto_voice.insert(j.id.clone());
                        "voicing…".to_string()
                    }
                    Err(e) => {
                        self.failed.insert(j.id.clone(), e.clone());
                        format!("not voiced: {e}")
                    }
                }
            }
            None => "no script".into(),
        };
        let text = format!("scheduled {} {} ({voicing})", j.title, slot.said);
        logs.push(json!({"event": "landed", "jingle": j.key, "entry": e.n, "when": slot.said, "voicing": voicing}));
        self.selected = Some(Sel::Entry(e.n));
        station.say(text);
    }

    /// Starts the writer for `gen`; with a slot, a placeholder row waits
    /// in the timeline until it is written.
    fn generate(&mut self, what: &Gen, slot: &Option<Slot>) -> (bool, String) {
        // With a slot the writer writes into the write's own dir (moved to
        // scripts/ when it ends); without one, straight into scripts/.
        let id = self.pending_seq + 1;
        let gen_dir = self.dirs.state.join("gen").join(id.to_string());
        let out = if slot.is_some() {
            let _ = std::fs::remove_dir_all(&gen_dir);
            if let Err(e) = std::fs::create_dir_all(&gen_dir) {
                return (false, format!("cannot make {}: {e}", gen_dir.display()));
            }
            gen_dir.clone()
        } else {
            self.dirs.scripts.clone()
        };
        let args = match what {
            Gen::News => match &self.repo {
                None => {
                    return (
                        false,
                        "git-news: no repo (start the player in a git repo or set News repo in settings)"
                            .to_string(),
                    );
                }
                Some(repo) => jobs::git_news_args(repo, &out),
            },
            Gen::Routine(r) => jobs::routine_args(r, &out),
            Gen::Retro(p) => jobs::retro_args(p, self.repo.as_deref(), &out),
        };
        let job = what.job();
        match self.jobs.start(job.clone(), args) {
            Ok(()) => {
                let place = match slot {
                    Some(slot) => {
                        self.pending_seq = id;
                        self.pending.push(Pending {
                            id,
                            dir: gen_dir,
                            job: job.clone(),
                            slot: slot.clone(),
                            info: what.info(),
                            started: Instant::now(),
                            failed: None,
                        });
                        format!(" ({})", slot.said)
                    }
                    None => String::new(),
                };
                (true, format!("{}: writing{place}…", job.name()))
            }
            Err(e) => {
                if slot.is_some() {
                    let _ = std::fs::remove_dir_all(&gen_dir);
                }
                (false, e)
            }
        }
    }

    /// Carries out an action. Returns the station's outs (airing) and a
    /// JSON line for headless mode.
    pub fn act(
        &mut self,
        action: Action,
        station: &mut Station,
        now: Instant,
        utc: DateTime<Utc>,
    ) -> (Vec<Out>, serde_json::Value) {
        let mut outs = vec![];
        // The station already said it (a refused air now): no second line.
        let mut already_said = false;
        let mut landed = vec![];
        let (ok, message) = match &action {
            Action::GitNews => match self.repo.clone() {
                Some(repo) => {
                    let (ok, m) = self.generate(&Gen::News, &None);
                    if ok {
                        (true, format!("git-news: reading {}...", repo.display()))
                    } else {
                        (false, m)
                    }
                }
                None => self.generate(&Gen::News, &None),
            },
            Action::Intro => self.generate(&Gen::Routine("intro".into()), &None),
            Action::Generate { what, slot } => self.generate(what, slot),
            Action::Regenerate { key } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => match Gen::for_jingle(&j) {
                    Err(why) => (false, why),
                    Ok(what) => {
                        let dir = self.regen_dir(&j.id);
                        let _ = std::fs::remove_dir_all(&dir);
                        let _ = std::fs::create_dir_all(&dir);
                        let args = match &what {
                            Gen::News => self.repo.as_ref().map(|r| jobs::git_news_args(r, &dir)),
                            Gen::Routine(r) => Some(jobs::routine_args(r, &dir)),
                            Gen::Retro(p) => Some(jobs::retro_args(p, self.repo.as_deref(), &dir)),
                        };
                        match args {
                            None => (false, "git-news: no repo to regenerate from".to_string()),
                            Some(args) => {
                                match self.jobs.start(JobKind::Regenerate(j.id.clone()), args) {
                                    Ok(()) => {
                                        self.failed.remove(&j.id);
                                        (
                                            true,
                                            format!(
                                                "regenerating {} ({})…",
                                                j.id,
                                                what.job().name()
                                            ),
                                        )
                                    }
                                    Err(e) => (false, e),
                                }
                            }
                        }
                    }
                },
            },
            Action::Preview { key } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => match &j.ready {
                    None => (
                        false,
                        format!("{} is text only: v voices it first", j.title),
                    ),
                    Some(r) => {
                        outs = station.preview(
                            &j.title,
                            r.audio_path.clone(),
                            r.segment.wants_radio_effect(),
                            now,
                        );
                        let refused = outs
                            .iter()
                            .any(|o| matches!(o, Out::Log(v) if v.get("refused").is_some()));
                        if refused {
                            already_said = true;
                            (false, "busy: something is on air".to_string())
                        } else {
                            (true, format!("preview {} (not aired)", j.title))
                        }
                    }
                },
            },
            Action::Move { n, when } => {
                let said = Slot::of(when.clone()).said;
                match station.schedule.set_when(*n, when.clone(), &said) {
                    Some(e) => (true, format!("moved {} {said}", e.title)),
                    None => (false, "not in the schedule".to_string()),
                }
            }
            Action::DropPending { id } => {
                match self.pending.iter().position(|p| p.id == *id) {
                    Some(i) => {
                        let p = self.pending.remove(i);
                        // A job still running writes into a dir that is
                        // gone: its script is never scheduled.
                        let _ = std::fs::remove_dir_all(&p.dir);
                        (
                            true,
                            format!("{} for {}: removed", p.job.name(), p.slot.said),
                        )
                    }
                    None => (false, "that write is gone".to_string()),
                }
            }
            Action::Write { kind, text, slot } => {
                match jingles::write_script(&self.dirs, kind, text, utc) {
                    Ok((id, _)) => {
                        self.refresh();
                        self.selected = Some(Sel::Jingle(format!("script:{id}")));
                        if let Some(slot) = slot {
                            landed.push((id.clone(), slot.clone()));
                            (true, format!("wrote {id}"))
                        } else {
                            if self.voice_worker().is_some() {
                                (true, format!("wrote {id}: in the voice queue"))
                            } else {
                                (true, format!("wrote {id} (text only: press v to voice it)"))
                            }
                        }
                    }
                    Err(e) => (false, format!("not written: {e:#}")),
                }
            }
            Action::Edit { key, text } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) if !j.editable() => (false, format!("{} has no script to edit", j.title)),
                Some(j) => match jingles::edit_script(&self.dirs, &j, text) {
                    Ok(e) => {
                        self.refresh();
                        let extra = if e.moved_aside.is_some() {
                            " (old voice moved aside: text only again)"
                        } else {
                            ""
                        };
                        (true, format!("edited {}{extra}", j.id))
                    }
                    Err(e) => (false, format!("not saved: {e:#}")),
                },
            },
            Action::Voice { key } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => match &j.script {
                    None => (false, format!("{} is already voiced", j.title)),
                    Some(_) if self.jobs.running(&JobKind::Render(j.id.clone())) => {
                        (false, format!("render {} is already running", j.id))
                    }
                    Some(script) => {
                        // A re-voice: the old voice goes to state/replaced/ first.
                        let again = match &j.segment_json {
                            Some(seg) => match jingles::move_aside(&self.dirs, seg) {
                                Ok(_) => " again (old voice moved aside)",
                                Err(_) => " again",
                            },
                            None => "",
                        };
                        self.refresh();
                        let args = jobs::render_args(script, &self.dirs.segments);
                        match self.jobs.start(JobKind::Render(j.id.clone()), args) {
                            Ok(()) => {
                                self.failed.remove(&j.id);
                                (true, format!("voicing {}{again}...", j.id))
                            }
                            Err(e) => {
                                self.failed.insert(j.id.clone(), e.clone());
                                (false, e)
                            }
                        }
                    }
                },
            },
            Action::AirNow { key } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => {
                    outs = station.air_now(&j, now, utc);
                    let refused = outs
                        .iter()
                        .any(|o| matches!(o, Out::Log(v) if v.get("refused").is_some()));
                    let waiting = outs
                        .iter()
                        .any(|o| matches!(o, Out::Log(v) if v.get("waiting").is_some()));
                    if waiting {
                        // Still being written or voiced: it airs once voiced.
                        already_said = true;
                        let why = station
                            .log_lines
                            .back()
                            .map(|(_, t)| t.clone())
                            .unwrap_or_else(|| "waiting to be voiced".into());
                        (true, why)
                    } else if refused {
                        already_said = true;
                        let why = station
                            .log_lines
                            .back()
                            .map(|(_, t)| t.clone())
                            .unwrap_or_else(|| "refused".into());
                        (false, why)
                    } else {
                        (true, format!("air now: {}", j.title))
                    }
                }
            },
            Action::Schedule { key, when, said } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => {
                    station
                        .schedule
                        .add(&j.key, &j.title, &j.kind, when.clone(), said, utc);
                    match station.schedule.error.clone() {
                        Some(err) => (false, format!("scheduled, but not saved: {err}")),
                        None => (true, format!("scheduled {} {said}", j.title)),
                    }
                }
            },
            Action::Unschedule { n } => match station.schedule.remove(*n) {
                Some(e) => (true, format!("unscheduled {} ({})", e.title, e.said)),
                None => (false, "not in the schedule".to_string()),
            },
            Action::Delete { key } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => match jingles::delete(&j) {
                    Ok(files) => {
                        let unscheduled = station.schedule.forget(&j.key);
                        self.refresh();
                        let extra = if unscheduled > 0 {
                            format!(", {unscheduled} unscheduled")
                        } else {
                            String::new()
                        };
                        (
                            true,
                            format!("deleted {} ({} files{extra})", j.title, files.len()),
                        )
                    }
                    Err(e) => (false, format!("{e:#}")),
                },
            },
        };
        if !already_said {
            station.say(message.clone());
        }
        let mut log = json!({"event": "studio", "ok": ok, "message": message});
        log["action"] = action_json(&action);
        let mut more = vec![];
        for (id, slot) in landed {
            self.land(&id, &slot, station, &mut more);
        }
        if !more.is_empty() {
            log["then"] = json!(more);
        }
        (outs, log)
    }

    /// A key on the main screen (no dialog open). `wide`: the two-column
    /// screen.
    pub fn key(&mut self, code: KeyCode, station: &Station, wide: bool) -> Handled {
        let focus_studio =
            (wide && self.focus == Focus::Studio) || self.dialog == Some(Dialog::Overlay);
        let selected = self.selected_jingle(station).cloned();
        // R and x never fall back to the first jingle in the list.
        let chosen = self.chosen_jingle(station).cloned();
        let row = self.selected.clone();
        match code {
            KeyCode::Tab | KeyCode::BackTab if wide => {
                let forward = code == KeyCode::Tab;
                self.focus = match (self.focus, forward) {
                    (Focus::Timeline, true) | (Focus::Log, false) => Focus::Studio,
                    (Focus::Studio, true) | (Focus::Timeline, false) => Focus::Log,
                    (Focus::Log, true) | (Focus::Studio, false) => Focus::Timeline,
                };
                Handled::Yes
            }
            KeyCode::Char('j') => {
                if wide {
                    self.focus = Focus::Studio;
                } else {
                    self.dialog = Some(Dialog::Overlay);
                }
                Handled::Yes
            }
            KeyCode::Esc if self.dialog == Some(Dialog::Overlay) => {
                self.dialog = None;
                Handled::Yes
            }
            KeyCode::Esc if focus_studio || (wide && self.focus == Focus::Log) => {
                self.focus = Focus::Timeline;
                Handled::Yes
            }
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                if wide && self.focus == Focus::Log =>
            {
                let by = match code {
                    KeyCode::Up => 1,
                    KeyCode::Down => -1,
                    KeyCode::PageUp => 5,
                    _ => -5,
                };
                self.scroll_log(by);
                Handled::Yes
            }
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown if focus_studio => {
                let by = match code {
                    KeyCode::Up => -1,
                    KeyCode::Down => 1,
                    KeyCode::PageUp => -10,
                    _ => 10,
                };
                self.step(station, by);
                Handled::Yes
            }
            KeyCode::Up | KeyCode::Down if wide => {
                self.timeline_scroll += if code == KeyCode::Up { 1 } else { -1 };
                Handled::Yes
            }
            KeyCode::Enter if focus_studio => match (&row, &selected) {
                (_, Some(j)) => Handled::Act(Action::AirNow { key: j.key.clone() }),
                _ => Handled::Yes,
            },
            KeyCode::Char('g') => Handled::Act(Action::GitNews),
            KeyCode::Char('i') => {
                self.dialog = Some(Dialog::Menu(Menu::routines(None)));
                Handled::Yes
            }
            KeyCode::Char('r') => {
                self.dialog = Some(Dialog::Menu(Menu::retros(None)));
                Handled::Yes
            }
            KeyCode::Char('o') => match &selected {
                Some(j) => Handled::Act(Action::Preview { key: j.key.clone() }),
                None => Handled::Yes,
            },
            KeyCode::Char('R') => match &chosen {
                // A voiced jingle loses its voice: press again to confirm.
                Some(j) if j.voiced() && !self.confirmed('R', &j.key) => {
                    self.flash_reason(format!(
                        "press R again to write {} again (its voice is dropped)",
                        j.title
                    ));
                    Handled::Yes
                }
                Some(j) => Handled::Act(Action::Regenerate { key: j.key.clone() }),
                None => {
                    self.flash_reason(PICK_FIRST.into());
                    Handled::Yes
                }
            },
            KeyCode::Char('h') => {
                self.hide_aired = !self.hide_aired;
                self.flash_reason(if self.hide_aired {
                    "studio: aired jingles hidden (h shows them)".into()
                } else {
                    "studio: aired jingles shown".into()
                });
                Handled::Yes
            }
            KeyCode::Char('f') => {
                self.kind_filter = (self.kind_filter + 1) % Kind::FILTER.len();
                self.flash_reason(format!(
                    "studio: {}",
                    self.kind_shown().map_or("all kinds", |k| k.as_str())
                ));
                Handled::Yes
            }
            KeyCode::Char('w') => {
                let ed = match self.take_draft(None) {
                    Some(d) => Editor::from_draft(d),
                    None => Editor::new(None, "WRITE A JINGLE".into(), 0, String::new()),
                };
                self.dialog = Some(Dialog::Write(ed));
                Handled::Yes
            }
            KeyCode::Char('e') => {
                match &selected {
                    Some(j) if j.editable() => {
                        let ed = match self.take_draft(Some(&j.key)) {
                            Some(d) => Editor::from_draft(d),
                            None => Editor::new(
                                Some(j.key.clone()),
                                format!("EDIT {}", j.id),
                                KINDS
                                    .iter()
                                    .position(|k| *k == j.info.kind.as_str())
                                    .unwrap_or(0),
                                j.text.clone(),
                            ),
                        };
                        self.dialog = Some(Dialog::Write(ed));
                        Handled::Yes
                    }
                    Some(j) => {
                        self.flash_reason(format!("{} has no script to edit (library and voice-only items cannot be edited)", j.title));
                        Handled::Yes
                    }
                    None => Handled::Yes,
                }
            }
            KeyCode::Char('v') => match &selected {
                Some(j) => Handled::Act(Action::Voice { key: j.key.clone() }),
                None => Handled::Yes,
            },
            KeyCode::Char('t') => match &selected {
                Some(j) => {
                    let (choice, minutes, clock) = suggest(j, Local::now());
                    self.dialog = Some(Dialog::Schedule(Picker {
                        key: j.key.clone(),
                        title: j.title.clone(),
                        kind: j.info.badge(),
                        choice,
                        minutes,
                        clock,
                        error: None,
                        minutes_typed: false,
                    }));
                    Handled::Yes
                }
                None => Handled::Yes,
            },
            KeyCode::Char('x') => match (&row, &chosen) {
                (Some(Sel::Entry(n)), _) => Handled::Act(Action::Unschedule { n: *n }),
                (_, Some(j)) if !j.deletable() => {
                    self.flash_reason(format!(
                        "{} is in the library and cannot be deleted",
                        j.title
                    ));
                    Handled::Yes
                }
                (_, Some(j)) => {
                    if self.confirmed('x', &j.key) {
                        Handled::Act(Action::Delete { key: j.key.clone() })
                    } else {
                        self.flash_reason(format!("press x again to delete {}", j.title));
                        Handled::Yes
                    }
                }
                _ => {
                    self.flash_reason(PICK_FIRST.into());
                    Handled::Yes
                }
            },
            KeyCode::Char('p') => {
                self.dialog = Some(Dialog::Playlist);
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    /// x on a write's row: the first press asks, the second (within
    /// [`CONFIRM_FOR`]) drops this write (by its id, whatever finished
    /// meanwhile).
    pub fn drop_pending_key(&mut self, id: u64) -> Option<Action> {
        let Some(p) = self.pending.iter().find(|p| p.id == id) else {
            self.flash_reason("that write is gone".into());
            return None;
        };
        let what = format!("{} for {}", p.job.name(), p.slot.said);
        if self.confirmed('x', &format!("pending:{id}")) {
            Some(Action::DropPending { id })
        } else {
            self.flash_reason(format!("press x again to drop {what}"));
            None
        }
    }

    /// True when `key` was pressed on this jingle a moment ago (the second
    /// press of a destructive key); else this press is the first.
    fn confirmed(&mut self, key: char, jingle: &str) -> bool {
        let again = self
            .confirm
            .as_ref()
            .is_some_and(|(c, k, at)| *c == key && k == jingle && at.elapsed() < CONFIRM_FOR);
        self.confirm = if again {
            None
        } else {
            Some((key, jingle.to_string(), Instant::now()))
        };
        again
    }

    /// Scrolls the log `by` lines back (negative: toward the newest).
    pub fn scroll_log(&mut self, by: i32) {
        self.log_scroll = (self.log_scroll as i64 + i64::from(by)).clamp(0, 500) as usize;
    }

    /// A key while a right-click menu is up: ↑/↓ choose, enter runs the
    /// item (returned), esc closes.
    pub fn menu_key(&mut self, code: KeyCode) -> Option<MenuDo> {
        let Some(Dialog::Menu(m)) = &mut self.dialog else {
            return None;
        };
        match code {
            KeyCode::Up => m.choice = m.choice.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => {
                m.choice = (m.choice + 1).min(m.items.len().saturating_sub(1))
            }
            KeyCode::Enter => {
                let item = m.items.get(m.choice).map(|(_, d)| d.clone());
                self.dialog = None;
                return item;
            }
            KeyCode::Esc => self.dialog = None,
            _ => {}
        }
        None
    }

    /// A message waiting to be said (the TUI passes it to the station).
    fn flash_reason(&mut self, text: String) {
        self.pending_note = Some(text);
    }

    /// A key while the write / edit dialog is up.
    pub fn editor_key(&mut self, code: KeyCode, mods: KeyModifiers) -> Handled {
        let Some(Dialog::Write(ed)) = &mut self.dialog else {
            return Handled::No;
        };
        let save = (mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('s'))
            || (ed.field == Field::Kind && code == KeyCode::Enter);
        if save {
            let action = match &ed.key {
                Some(key) => Action::Edit {
                    key: key.clone(),
                    text: ed.text.clone(),
                },
                None => Action::Write {
                    kind: ed.kind().to_string(),
                    text: ed.text.clone(),
                    slot: ed.slot.clone(),
                },
            };
            if ed.text.trim().is_empty() {
                self.pending_note = Some("the text is empty".into());
                return Handled::Yes;
            }
            self.dialog = None;
            return Handled::Act(action);
        }
        match code {
            KeyCode::Esc => self.close_write(),
            KeyCode::Tab | KeyCode::BackTab => {
                ed.field = match ed.field {
                    Field::Text if ed.key.is_none() => Field::Kind,
                    _ => Field::Text,
                }
            }
            KeyCode::Left | KeyCode::Right if ed.field == Field::Kind => {
                let n = KINDS.len();
                ed.kind = if code == KeyCode::Left {
                    (ed.kind + n - 1) % n
                } else {
                    (ed.kind + 1) % n
                };
            }
            // In the kind field, a kind's first letter picks it.
            KeyCode::Char(c) if ed.field == Field::Kind => {
                if let Some(i) = KINDS.iter().position(|k| k.starts_with(c)) {
                    ed.kind = i;
                }
            }
            KeyCode::Enter if ed.text.chars().count() < jingles::MAX_TEXT => ed.insert('\n'),
            KeyCode::Char(c)
                if ed.field == Field::Text
                    && !mods.contains(KeyModifiers::CONTROL)
                    && ed.text.chars().count() < jingles::MAX_TEXT =>
            {
                ed.insert(c);
            }
            code if ed.field == Field::Text => ed.text_key(code),
            _ => {}
        }
        Handled::Yes
    }

    /// A key while the schedule dialog is up.
    pub fn picker_key(&mut self, code: KeyCode, utc: DateTime<Utc>) -> Handled {
        let Some(Dialog::Schedule(p)) = &mut self.dialog else {
            return Handled::No;
        };
        match code {
            KeyCode::Esc => self.dialog = None,
            KeyCode::Up => p.choice = p.choice.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => p.choice = (p.choice + 1).min(2),
            KeyCode::Left if p.choice == 1 => p.minutes = p.minutes.saturating_sub(1).max(1),
            KeyCode::Right if p.choice == 1 => p.minutes = (p.minutes + 1).min(24 * 60),
            KeyCode::Char(c) if p.choice == 1 && c.is_ascii_digit() => {
                // The first digit replaces the preset; later ones add.
                let typed = if p.minutes_typed {
                    format!("{}{c}", p.minutes)
                } else {
                    c.to_string()
                };
                p.minutes_typed = true;
                p.minutes = typed.parse::<u32>().unwrap_or(p.minutes).clamp(1, 24 * 60);
                p.error = None;
            }
            KeyCode::Backspace if p.choice == 1 => {
                p.minutes_typed = true;
                p.minutes = (p.minutes / 10).max(1);
            }
            KeyCode::Char(c) if p.choice == 2 && (c.is_ascii_digit() || c == ':') => {
                // A full "HH:MM" starts over on the next key.
                if p.clock.len() >= 5 {
                    p.clock.clear();
                }
                if c == ':' {
                    // One colon, after the hour: "9:" or "13:" (the colon
                    // after two digits is already there).
                    if !p.clock.is_empty() && !p.clock.contains(':') {
                        p.clock.push(':');
                    }
                } else {
                    p.clock.push(c);
                    if p.clock.len() == 2 && !p.clock.contains(':') {
                        p.clock.push(':');
                    }
                }
                p.error = None;
            }
            KeyCode::Backspace if p.choice == 2 => {
                p.clock.pop();
            }
            KeyCode::Enter => {
                let (when, said) = match p.choice {
                    0 => (When::AfterTrack, "after this track".to_string()),
                    1 => (
                        schedule::in_minutes(p.minutes, utc),
                        format!("in {} min", p.minutes),
                    ),
                    _ => match schedule::at_clock(&p.clock, utc) {
                        Ok(w) => (w, format!("at {}", p.clock.trim())),
                        Err(e) => {
                            p.error = Some(format!("{e:#}"));
                            return Handled::Yes;
                        }
                    },
                };
                let key = p.key.clone();
                self.dialog = None;
                return Handled::Act(Action::Schedule { key, when, said });
            }
            _ => {}
        }
        Handled::Yes
    }

    /// A note the last key left for the screen.
    pub fn take_note(&mut self) -> Option<String> {
        self.pending_note.take()
    }
}

/// The schedule dialog's suggestion for a jingle's kind: (choice,
/// minutes, HH:MM). Station id and time check: after this track; closing:
/// 17:30; retro: the end of the day; a reminder: 5 min before its event;
/// breaking: in 1 min; the rest after this track.
pub fn suggest(j: &Jingle, now: DateTime<Local>) -> (usize, u32, String) {
    let soon = (now + TimeDelta::minutes(10)).format("%H:%M").to_string();
    let info = &j.info;
    if info.is_reminder() {
        if let Some(t) = info.event.as_ref().and_then(|e| e.starts_at) {
            let at = t.with_timezone(&Local) - TimeDelta::minutes(5);
            if at > now {
                return (2, 5, at.format("%H:%M").to_string());
            }
        }
        return (1, 1, soon);
    }
    match (info.kind, info.routine.as_deref()) {
        (Kind::Routine, Some("closing")) => (2, 5, CLOSING_AT.into()),
        (Kind::Retro, _) => (2, 5, RETRO_AT.into()),
        (Kind::Breaking, _) => (1, 1, soon),
        _ => (0, 5, soon),
    }
}

/// `p` shortened under the home folder (for messages).
/// Moves the script a write left in its own `dir` into `scripts` (one
/// rename, so readers never see half a file). Returns its id.
fn move_new_script(dir: &Path, scripts: &Path) -> Result<String, String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(jingles::SCRIPT_SUFFIX))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let Some(name) = names.first() else {
        return Err("the writer wrote nothing".into());
    };
    std::fs::create_dir_all(scripts).map_err(|e| format!("scripts/: {e}"))?;
    let to = scripts.join(name);
    std::fs::rename(dir.join(name), &to)
        .map_err(|e| format!("cannot move {name} to scripts/: {e}"))?;
    Ok(name.trim_end_matches(jingles::SCRIPT_SUFFIX).to_string())
}

fn short_path(p: &Path) -> String {
    let s = p.display().to_string();
    match s.find("/state/") {
        Some(i) => s[i + 1..].to_string(),
        None => s,
    }
}

fn action_json(a: &Action) -> serde_json::Value {
    let slot_json = |s: &Option<Slot>| s.as_ref().map(|s| s.said.clone());
    match a {
        Action::GitNews => json!({"do": "git-news"}),
        Action::Intro => json!({"do": "intro"}),
        Action::Generate { what, slot } => {
            json!({"do": "generate", "job": what.job().name(), "at": slot_json(slot)})
        }
        Action::Regenerate { key } => json!({"do": "regenerate", "jingle": key}),
        Action::Preview { key } => json!({"do": "preview", "jingle": key}),
        Action::Move { n, when } => {
            json!({"do": "move", "entry": n, "to": Slot::of(when.clone()).said})
        }
        Action::DropPending { id } => json!({"do": "drop_pending", "id": id}),
        Action::Write { kind, text, slot } => {
            json!({"do": "write", "kind": kind, "text": text, "at": slot_json(slot)})
        }
        Action::Edit { key, text } => json!({"do": "edit", "jingle": key, "text": text}),
        Action::Voice { key } => json!({"do": "voice", "jingle": key}),
        Action::AirNow { key } => json!({"do": "air_now", "jingle": key}),
        Action::Schedule { key, said, .. } => {
            json!({"do": "schedule", "jingle": key, "when": said})
        }
        Action::Unschedule { n } => json!({"do": "unschedule", "entry": n}),
        Action::Delete { key } => json!({"do": "delete", "jingle": key}),
    }
}

/// What `status/voice.status.json` says about the automatic voice worker.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceWorker {
    /// Its state is `working` (not `idle`).
    pub working: bool,
    /// The script being voiced now.
    pub current: Option<String>,
    /// Seconds spent on it so far (from the worker's message).
    pub seconds: u64,
    /// Scripts waiting after it.
    pub queue: u64,
    /// How long its last render took (counters.last_render_s).
    pub last_render_s: Option<f64>,
    /// Scripts it could not voice today (counters.failed_today).
    pub failed_today: u64,
}

impl VoiceWorker {
    /// None when there is no worker, it stopped, failed, or its status is stale.
    pub fn read(home: &std::path::Path, now: chrono::DateTime<chrono::Utc>) -> Option<Self> {
        let bytes = std::fs::read(home.join("status/voice.status.json")).ok()?;
        let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let state = v["state"].as_str()?;
        if !matches!(state, "working" | "idle") {
            return None;
        }
        let at = chrono::DateTime::parse_from_rfc3339(v["updated_at"].as_str()?).ok()?;
        if (now - at.with_timezone(&chrono::Utc)).num_seconds() > 90 {
            return None;
        }
        let message = v["message"].as_str().unwrap_or("");
        let seconds = message
            .split_once(" (")
            .and_then(|(_, t)| t.split_once(" s)"))
            .and_then(|(n, _)| n.trim().parse().ok())
            .unwrap_or(0);
        Some(Self {
            working: state == "working",
            current: v["current"]
                .as_str()
                .filter(|_| state == "working")
                .map(String::from),
            seconds,
            queue: v["counters"]["queue"].as_u64().unwrap_or(0),
            last_render_s: v["counters"]["last_render_s"].as_f64(),
            failed_today: v["counters"]["failed_today"].as_u64().unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod voice_worker_tests {
    use super::VoiceWorker;

    fn write(home: &std::path::Path, body: &str) {
        std::fs::create_dir_all(home.join("status")).unwrap();
        std::fs::write(home.join("status/voice.status.json"), body).unwrap();
    }

    #[test]
    fn reads_a_fresh_working_worker_and_ignores_stale_or_stopped() {
        let home = std::env::temp_dir().join(format!("vw-{}", std::process::id()));
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-18T13:00:30Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        write(
            &home,
            r#"{"v":1,"track":"voice","state":"working","message":"rendering fx-007-news (16 s), 1 queued","updated_at":"2026-12-18T13:00:00Z","counters":{"queue":1,"last_render_s":34.6,"failed_today":2},"current":"fx-007-news"}"#,
        );
        assert_eq!(
            VoiceWorker::read(&home, now),
            Some(VoiceWorker {
                working: true,
                current: Some("fx-007-news".into()),
                seconds: 16,
                queue: 1,
                last_render_s: Some(34.6),
                failed_today: 2,
            })
        );
        let later = now + chrono::TimeDelta::seconds(120);
        assert_eq!(VoiceWorker::read(&home, later), None, "stale");
        write(
            &home,
            r#"{"v":1,"track":"voice","state":"stopped","message":"","updated_at":"2026-12-18T13:00:00Z"}"#,
        );
        assert_eq!(VoiceWorker::read(&home, now), None, "stopped");
        let _ = std::fs::remove_dir_all(&home);
    }
}
