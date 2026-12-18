//! The jingle studio's model: the list (schedule + jingles), the
//! selection, the dialogs (write/edit, schedule, playlist, settings), and
//! the actions (generate, write, edit, voice, air now, schedule, delete).
//! The music keeps playing through all of it: commands run as child
//! processes ([`crate::jobs`]) and files are written tmp + rename.
//!
//! No terminal here: [`crate::studio_view`] draws it, the TUI routes keys
//! to it, and headless mode calls [`Studio::act`] directly.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeDelta, Utc};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use serde_json::json;

use crate::jingles::{self, Dirs, Jingle, KINDS};
use crate::jobs::{self, JobKind, Jobs};
use crate::schedule::{self, When};
use crate::station::{Out, Station};

/// How often the list is read again from disk.
pub const REFRESH_EVERY: Duration = Duration::from_secs(1);
/// A second x within this long deletes.
pub const CONFIRM_FOR: Duration = Duration::from_secs(3);

/// What the user asked the studio to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    GitNews,
    Intro,
    Write {
        kind: String,
        text: String,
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
}

/// A small menu at a place on the screen (a right-click).
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub x: u16,
    pub y: u16,
    pub title: String,
    pub items: Vec<(String, MenuDo)>,
    pub choice: usize,
}

impl Menu {
    /// The menu for a jingle (and its schedule entry, if any).
    pub fn for_jingle(x: u16, y: u16, title: &str, key: &str, entry: Option<u64>) -> Self {
        let mut items = vec![
            ("▶ play now".to_string(), MenuDo::AirNow(key.to_string())),
            ("v voice".to_string(), MenuDo::Key(KeyCode::Char('v'))),
            ("e edit".to_string(), MenuDo::Key(KeyCode::Char('e'))),
        ];
        match entry {
            Some(n) => {
                items.push(("t reschedule".to_string(), MenuDo::Reschedule(n)));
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
        }
    }
}

/// The timeline row picked by a click: its place in the plan, and the
/// schedule entry it plans (which keeps it picked as the plan moves).
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub index: usize,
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
    confirm_delete: Option<(String, Instant)>,
    pending_note: Option<String>,
    /// The jingles list's and the schedule's first shown rows (kept
    /// between frames, so they scroll only when the selection leaves them).
    pub list_top: std::cell::Cell<usize>,
    pub schedule_top: std::cell::Cell<usize>,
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
            confirm_delete: None,
            pending_note: None,
            list_top: std::cell::Cell::new(0),
            schedule_top: std::cell::Cell::new(0),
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

    /// Reads the folders again.
    pub fn refresh(&mut self) {
        self.list = jingles::list(&self.dirs);
        self.next_refresh = Instant::now() + REFRESH_EVERY;
    }

    pub fn find(&self, key: &str) -> Option<&Jingle> {
        self.list.iter().find(|j| j.key == key)
    }

    /// The rows: schedule entries, then jingles.
    pub fn rows(&self, station: &Station) -> Vec<Sel> {
        station
            .schedule
            .entries
            .iter()
            .map(|e| Sel::Entry(e.n))
            .chain(self.list.iter().map(|j| Sel::Jingle(j.key.clone())))
            .collect()
    }

    /// The selected row's index (the first jingle when nothing is chosen).
    pub fn index(&self, station: &Station) -> Option<usize> {
        let rows = self.rows(station);
        let first_jingle = rows.iter().position(|r| matches!(r, Sel::Jingle(_)));
        match &self.selected {
            Some(sel) => rows.iter().position(|r| r == sel).or(first_jingle),
            None => first_jingle.or(if rows.is_empty() { None } else { Some(0) }),
        }
    }

    /// The selected jingle (for a schedule row: its jingle).
    pub fn selected_jingle(&self, station: &Station) -> Option<&Jingle> {
        let rows = self.rows(station);
        match rows.get(self.index(station)?)? {
            Sel::Jingle(key) => self.find(key),
            Sel::Entry(n) => {
                let e = station.schedule.entries.iter().find(|e| e.n == *n)?;
                self.find(&e.jingle)
            }
        }
    }

    pub fn select(&mut self, sel: Sel) {
        self.selected = Some(sel);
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

    /// Script ids being voiced, with seconds so far.
    pub fn voicing(&self, now: Instant) -> HashMap<String, u64> {
        let mut map: HashMap<String, u64> = self
            .jobs
            .rendering()
            .into_iter()
            .map(|(id, since)| (id, now.saturating_duration_since(since).as_secs()))
            .collect();
        if let Some((id, seconds)) = self
            .voice_worker()
            .and_then(|w| w.current.map(|id| (id, w.seconds)))
        {
            map.entry(id).or_insert(seconds);
        }
        map
    }

    /// The automatic voice worker (`radio-voice watch`), when it is running:
    /// every text-only script is in its queue.
    pub fn voice_worker(&self) -> Option<VoiceWorker> {
        let home = self.dirs.scripts.parent()?;
        VoiceWorker::read(home, chrono::Utc::now())
    }

    /// Time passes: finished jobs report, the list is re-read.
    pub fn tick(&mut self, station: &mut Station, now: Instant) -> Vec<serde_json::Value> {
        let mut logs = vec![];
        let done = self.jobs.poll(now);
        if !done.is_empty() || now >= self.next_refresh {
            self.refresh();
        }
        for d in done {
            logs.push(json!({
                "event": "job_done",
                "job": d.kind.name(),
                "tool": d.kind.tool(),
                "ok": d.ok,
                "message": d.message,
                "no_render": d.no_render,
            }));
            station.say(d.message);
        }
        logs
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
        let (ok, message) = match &action {
            Action::GitNews => match &self.repo {
                None => (
                    false,
                    "git-news: no repo (start the player in a git repo or set News repo in settings)"
                        .to_string(),
                ),
                Some(repo) => {
                    let args = jobs::git_news_args(repo, &self.dirs.scripts);
                    match self.jobs.start(JobKind::GitNews, args) {
                        Ok(()) => (true, format!("git-news: reading {}...", repo.display())),
                        Err(e) => (false, e),
                    }
                }
            },
            Action::Intro => match self.jobs.start(JobKind::Intro, jobs::intro_args(&self.dirs.scripts)) {
                Ok(()) => (true, "intro: writing...".to_string()),
                Err(e) => (false, e),
            },
            Action::Write { kind, text } => {
                match jingles::write_script(&self.dirs, kind, text, utc) {
                    Ok((id, _)) => {
                        self.refresh();
                        self.selected = Some(Sel::Jingle(format!("script:{id}")));
                        (
                            true,
                            if self.voice_worker().is_some() {
                                format!("wrote {id}: in the voice queue")
                            } else {
                                format!("wrote {id} (text only: press v to voice it)")
                            },
                        )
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
                    Some(script) => {
                        let args = jobs::render_args(script, &self.dirs.segments);
                        match self.jobs.start(JobKind::Render(j.id.clone()), args) {
                            Ok(()) => (true, format!("voicing {}...", j.id)),
                            Err(e) => (false, e),
                        }
                    }
                },
            },
            Action::AirNow { key } => match self.find(key).cloned() {
                None => (false, "that jingle is gone".to_string()),
                Some(j) => {
                    outs = station.air_now(&j, now);
                    let refused = outs.iter().any(|o| matches!(o, Out::Log(v) if v.get("refused").is_some()));
                    if refused {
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
                        (true, format!("deleted {} ({} files{extra})", j.title, files.len()))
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
        (outs, log)
    }

    /// A key on the main screen (no dialog open). `wide`: the two-column
    /// screen.
    pub fn key(&mut self, code: KeyCode, station: &Station, wide: bool) -> Handled {
        let focus_studio =
            (wide && self.focus == Focus::Studio) || self.dialog == Some(Dialog::Overlay);
        let selected = self.selected_jingle(station).cloned();
        let row = self
            .index(station)
            .and_then(|i| self.rows(station).get(i).cloned());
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
            KeyCode::Char('i') => Handled::Act(Action::Intro),
            KeyCode::Char('w') => {
                let ed = match self.take_draft(None) {
                    Some(d) => Editor::from_draft(d),
                    None => Editor::new(None, "WRITE A JINGLE".into(), 2, String::new()),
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
                                KINDS.iter().position(|k| *k == j.kind).unwrap_or(2),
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
                    let soon = (Local::now() + TimeDelta::minutes(10)).format("%H:%M");
                    self.dialog = Some(Dialog::Schedule(Picker {
                        key: j.key.clone(),
                        title: j.title.clone(),
                        kind: j.kind.clone(),
                        choice: 0,
                        minutes: 5,
                        clock: soon.to_string(),
                        error: None,
                        minutes_typed: false,
                    }));
                    Handled::Yes
                }
                None => Handled::Yes,
            },
            KeyCode::Char('x') => match (&row, &selected) {
                (Some(Sel::Entry(n)), _) => Handled::Act(Action::Unschedule { n: *n }),
                (_, Some(j)) if !j.deletable() => {
                    self.flash_reason(format!(
                        "{} is in the library and cannot be deleted",
                        j.title
                    ));
                    Handled::Yes
                }
                (_, Some(j)) => {
                    let confirmed = self
                        .confirm_delete
                        .as_ref()
                        .is_some_and(|(k, at)| *k == j.key && at.elapsed() < CONFIRM_FOR);
                    if confirmed {
                        self.confirm_delete = None;
                        Handled::Act(Action::Delete { key: j.key.clone() })
                    } else {
                        self.confirm_delete = Some((j.key.clone(), Instant::now()));
                        self.flash_reason(format!("press x again to delete {}", j.title));
                        Handled::Yes
                    }
                }
                _ => Handled::Yes,
            },
            KeyCode::Char('p') => {
                self.dialog = Some(Dialog::Playlist);
                Handled::Yes
            }
            _ => Handled::No,
        }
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

fn action_json(a: &Action) -> serde_json::Value {
    match a {
        Action::GitNews => json!({"do": "git-news"}),
        Action::Intro => json!({"do": "intro"}),
        Action::Write { kind, text } => json!({"do": "write", "kind": kind, "text": text}),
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
    /// The script being voiced now.
    pub current: Option<String>,
    /// Seconds spent on it so far (from the worker's message).
    pub seconds: u64,
    /// Scripts waiting after it.
    pub queue: u64,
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
            current: v["current"]
                .as_str()
                .filter(|_| state == "working")
                .map(String::from),
            seconds,
            queue: v["counters"]["queue"].as_u64().unwrap_or(0),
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
            r#"{"v":1,"track":"voice","state":"working","message":"rendering fx-007-news (16 s), 1 queued","updated_at":"2026-12-18T13:00:00Z","counters":{"queue":1},"current":"fx-007-news"}"#,
        );
        assert_eq!(
            VoiceWorker::read(&home, now),
            Some(VoiceWorker {
                current: Some("fx-007-news".into()),
                seconds: 16,
                queue: 1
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
