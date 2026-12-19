//! The settings screen's model: one tab per track, each a generic form
//! drawn from that track's settings descriptor. A number is a slider
//! (←/→ by its step), a bool a toggle, a choice cycles, a text is edited in
//! place. Every change is saved at once to the track's table of
//! `config.toml` (format-preserving: comments and other tables stay).
//!
//! No terminal and no mpv here: [`crate::settings_view`] draws it and the
//! TUI routes keys to it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::{self, Config};
use crate::settings;
use crate::settings::{Descriptor, Kind, Setting, SettingValue};

/// Where a tab's form comes from.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Source {
    Ready {
        descriptor: Descriptor,
        config: Config,
        /// The track's binary (None for the player itself).
        bin: Option<PathBuf>,
        /// Set when the config file could not be read: the form shows the
        /// defaults and refuses to save over the file.
        broken: Option<String>,
    },
    /// The binary is not installed, or did not describe itself.
    Missing(String),
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub track: String,
    pub source: Source,
}

impl Tab {
    /// A tab from a descriptor and the track's config file.
    pub fn ready(descriptor: Descriptor, path: &Path, bin: Option<PathBuf>) -> Self {
        let (config, broken) = match Config::load(path, &descriptor.track) {
            Ok(c) => (c, None),
            Err(e) => (
                Config {
                    path: path.to_path_buf(),
                    track: descriptor.track.clone(),
                    table: Default::default(),
                },
                Some(format!("{e:#}")),
            ),
        };
        Self {
            track: descriptor.track.clone(),
            source: Source::Ready {
                descriptor,
                config,
                bin,
                broken,
            },
        }
    }

    /// The writer's or the voice's tab: runs `<binary> settings --schema`.
    pub fn discover(track: &str) -> Self {
        let source = match settings::locate(track) {
            Err(why) => Source::Missing(why),
            Ok(bin) => match settings::describe(&bin, track) {
                Ok(d) => return Self::ready(d, &config::config_path(track), Some(bin)),
                Err(e) => Source::Missing(format!("{}: {e:#}", bin.display())),
            },
        };
        Self {
            track: track.into(),
            source,
        }
    }

    pub fn title(&self) -> String {
        match &self.source {
            Source::Ready { descriptor, .. } => descriptor.title.clone(),
            Source::Missing(_) => capitalized(&self.track),
        }
    }

    pub fn installed(&self) -> bool {
        matches!(self.source, Source::Ready { .. })
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Keys the form understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
    /// Back to the default value.
    Reset,
    Preview,
    NextTab,
    PrevTab,
    Char(char),
    Backspace,
    /// Leave text editing without saving.
    Cancel,
}

/// What the form asks of the rest of the player.
#[derive(Clone, Debug, PartialEq)]
pub enum FormOut {
    Nothing,
    /// A value of `track` was saved (the player reloads its own).
    Changed {
        track: String,
        key: String,
    },
    /// Run this preview command and play the audio it prints.
    Preview {
        track: String,
        argv: Vec<String>,
    },
    /// The player's own preview: replay a dry segment through the live
    /// radio effect, to tune it by ear.
    PreviewEffect,
}

pub const NOTE_FOR: Duration = Duration::from_millis(2500);

#[derive(Clone, Debug)]
pub struct Form {
    pub tabs: Vec<Tab>,
    pub tab: usize,
    /// The selected setting, as a place in the tab's screen order.
    pub row: usize,
    /// The text being typed, while editing a text setting.
    pub editing: Option<String>,
    note: Option<(String, Instant)>,
    /// "config.toml: reloaded 14:32:05", or what is wrong with it.
    pub file_status: Option<(String, bool)>,
    /// While typing a repo of the Writer tab: its place in the list (the
    /// list's length: a new one).
    pub editing_repo: Option<usize>,
}

impl Form {
    pub fn new(tabs: Vec<Tab>) -> Self {
        Self {
            tabs,
            tab: 0,
            row: 0,
            editing: None,
            note: None,
            file_status: None,
            editing_repo: None,
        }
    }

    /// The player's tab (built in) plus the writer's and the voice's, if
    /// their binaries are found.
    pub fn discover() -> Self {
        let player = crate::player_settings::descriptor();
        let others = ["writer", "voice"].map(|t| (t, settings::locate(t).ok()));
        let described: Vec<Descriptor> = others
            .iter()
            .filter_map(|(t, bin)| bin.as_ref().and_then(|b| settings::describe(b, t).ok()))
            .collect();
        // config.toml is created (from the old files) before it is read.
        let mut all = vec![&player];
        all.extend(described.iter());
        let created = crate::config::ensure(&crate::home::radio_home(), &all);
        let mut tabs = vec![Tab::ready(player.clone(), &crate::config::path(), None)];
        for (t, bin) in others {
            tabs.push(match described.iter().find(|d| d.track == t) {
                Some(d) => Tab::ready(d.clone(), &crate::config::path(), bin),
                None => Tab::discover(t),
            });
        }
        let mut f = Self::new(tabs);
        f.file_status = Some(match created {
            Ok(crate::config::Ensured::Created(from)) if from.is_empty() => (
                "config.toml: created with every setting listed".into(),
                true,
            ),
            Ok(crate::config::Ensured::Created(from)) => (
                format!(
                    "config.toml: made from {} old file(s), renamed *.migrated",
                    from.len()
                ),
                true,
            ),
            Ok(_) => ("config.toml: read".into(), true),
            Err(e) => (format!("config.toml: {e:#}"), false),
        });
        f
    }

    pub fn current_tab(&self) -> &Tab {
        &self.tabs[self.tab]
    }

    /// The note to show now ("saved", errors), if any.
    pub fn note(&self, now: Instant) -> Option<&str> {
        self.note
            .as_ref()
            .filter(|(_, at)| now.saturating_duration_since(*at) < NOTE_FOR)
            .map(|(t, _)| t.as_str())
    }

    fn say(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), Instant::now()));
    }

    /// Shows a note (a preview's progress, an mpv complaint).
    pub fn say_now(&mut self, text: impl Into<String>) {
        self.say(text);
    }

    /// Looks again for tracks that were not installed.
    pub fn rediscover_missing(&mut self) {
        for t in &mut self.tabs {
            if !t.installed() {
                *t = Tab::discover(&t.track.clone());
            }
        }
    }

    /// The selected setting and its value.
    pub fn selected(&self) -> Option<(&Setting, SettingValue)> {
        let Source::Ready {
            descriptor, config, ..
        } = &self.current_tab().source
        else {
            return None;
        };
        let order = descriptor.screen_order();
        let s = &descriptor.settings[*order.get(self.row)?];
        Some((s, config.value(s)))
    }

    /// A track's config, if its tab is ready.
    pub fn config(&self, track: &str) -> Option<&Config> {
        self.tabs.iter().find_map(|t| match &t.source {
            Source::Ready { config, .. } if t.track == track => Some(config),
            _ => None,
        })
    }

    /// Re-reads a track's table (the file changed on disk). A file that
    /// does not parse leaves the last good values in force (and the tab
    /// refuses to save over it); a value that does not fit (type or range)
    /// keeps its last good value. Returns what is wrong, and unknown keys
    /// (warnings).
    pub fn reload(&mut self, track: &str) -> (Vec<String>, Vec<String>) {
        let mut errors = vec![];
        let mut unknown = vec![];
        for t in &mut self.tabs {
            if t.track != track {
                continue;
            }
            if let Source::Ready {
                config,
                broken,
                descriptor,
                ..
            } = &mut t.source
            {
                match Config::load(&config.path, track) {
                    Ok(mut c) => {
                        let (unk, bad) = crate::config::problems(descriptor, &c.table);
                        for b in &bad {
                            // Keep the last good value of a key that does not fit.
                            let key = b.split(':').next().unwrap_or("").to_string();
                            if let Some(s) = descriptor.get(&key).cloned() {
                                match config.is_set(&s) {
                                    true => c.set(&s, &config.value(&s)),
                                    false => c.reset(&s),
                                }
                            }
                        }
                        errors.extend(
                            bad.into_iter()
                                .map(|b| format!("[{track}] {b} (kept the last good value)")),
                        );
                        unknown.extend(unk.into_iter().map(|k| format!("[{track}] {k}")));
                        *config = c;
                        *broken = None;
                    }
                    Err(e) => {
                        // One line: the parser's first line says where.
                        let why = format!("{e:#}");
                        let why = why.lines().next().unwrap_or("").trim().to_string();
                        errors.push(format!("{why} (kept the last good values)"));
                        *broken = Some(why);
                    }
                }
            }
        }
        (errors, unknown)
    }

    /// Re-reads every track's table; notes the result for the settings
    /// screen. Returns (errors, unknown keys).
    pub fn reload_all(&mut self) -> (Vec<String>, Vec<String>) {
        let tracks: Vec<String> = self.tabs.iter().map(|t| t.track.clone()).collect();
        let mut errors = vec![];
        let mut unknown = vec![];
        for t in tracks {
            let (e, u) = self.reload(&t);
            errors.extend(e);
            unknown.extend(u);
        }
        let mut errs: Vec<String> = errors.clone();
        errs.dedup();
        self.file_status = Some(match errs.first() {
            None => (
                format!(
                    "config.toml: reloaded {}",
                    chrono::Local::now().format("%H:%M:%S")
                ),
                true,
            ),
            Some(e) => (format!("config.toml: {e}"), false),
        });
        (errs, unknown)
    }

    fn rows(&self) -> usize {
        match &self.current_tab().source {
            Source::Ready { descriptor, .. } => {
                descriptor.settings.len() + self.repos().map_or(0, |r| r.len() + 1)
            }
            Source::Missing(_) => 0,
        }
    }

    /// The Writer tab's repos list (`[[writer.repos]]`), when it is open.
    pub fn repos(&self) -> Option<Vec<crate::config::Repo>> {
        let tab = self.current_tab();
        match &tab.source {
            Source::Ready { config, .. } if tab.track == "writer" => {
                Some(crate::config::Repo::list(&config.table))
            }
            _ => None,
        }
    }

    /// The selected repo (its place; the list's length: the "add" row).
    pub fn selected_repo(&self) -> Option<usize> {
        let Source::Ready { descriptor, .. } = &self.current_tab().source else {
            return None;
        };
        let n = self.repos()?.len();
        let i = self.row.checked_sub(descriptor.settings.len())?;
        (i <= n).then_some(i)
    }

    /// Saves repo `i` (None: removes it) into config.toml and re-reads the
    /// Writer tab.
    fn save_repo(&mut self, i: usize, repo: Option<crate::config::Repo>) -> FormOut {
        let Some(config) = self.config("writer") else {
            return FormOut::Nothing;
        };
        let path = config.path.clone();
        let count = self.repos().map_or(0, |r| r.len());
        if repo.is_none() && i >= count {
            return FormOut::Nothing;
        }
        match crate::config::save_repo(&path, i, repo.as_ref()) {
            Ok(()) => {
                self.reload("writer");
                // Saved either way; a path that is not a git repo is said.
                let check = |r: &crate::config::Repo| match r.check() {
                    Ok(ok) if ok.is_empty() => String::new(),
                    Ok(ok) => format!(" ({ok})"),
                    Err(why) => format!(" (✗ {why})"),
                };
                self.say(match &repo {
                    Some(r) if i == count => format!("repo added: {}{}", r.text(), check(r)),
                    Some(r) => format!("repo saved: {}{}", r.text(), check(r)),
                    None => "repo removed".into(),
                });
                // The selection stays on the list.
                self.row = self.row.min(self.rows().saturating_sub(1));
                FormOut::Changed {
                    track: "writer".into(),
                    key: "repos".into(),
                }
            }
            Err(e) => {
                self.say(format!("not saved: {e:#}"));
                FormOut::Nothing
            }
        }
    }

    pub fn key(&mut self, key: FormKey) -> FormOut {
        if self.editing.is_some() {
            return self.edit_key(key);
        }
        if let Some(i) = self.selected_repo() {
            let repos = self.repos().unwrap_or_default();
            match key {
                FormKey::Enter => {
                    self.editing = Some(repos.get(i).map(|r| r.text()).unwrap_or_default());
                    self.editing_repo = Some(i);
                    return FormOut::Nothing;
                }
                FormKey::Reset | FormKey::Char('x') if i < repos.len() => {
                    return self.save_repo(i, None);
                }
                FormKey::Left | FormKey::Right | FormKey::Reset | FormKey::Char(_) => {
                    return FormOut::Nothing;
                }
                _ => {}
            }
        }
        match key {
            FormKey::Up => self.row = self.row.saturating_sub(1),
            FormKey::Down => self.row = (self.row + 1).min(self.rows().saturating_sub(1)),
            FormKey::NextTab | FormKey::PrevTab => {
                let n = self.tabs.len();
                self.tab = if key == FormKey::NextTab {
                    (self.tab + 1) % n
                } else {
                    (self.tab + n - 1) % n
                };
                self.row = 0;
            }
            FormKey::Left | FormKey::Right | FormKey::Enter => {
                let dir = if key == FormKey::Left { -1 } else { 1 };
                let Some((s, value)) = self.selected() else {
                    return FormOut::Nothing;
                };
                let new = match (s.kind, &value) {
                    (Kind::Number, SettingValue::Number(n)) if key != FormKey::Enter => {
                        SettingValue::Number(s.stepped(*n, dir))
                    }
                    (Kind::Number, _) => {
                        self.say("←/→ change it");
                        return FormOut::Nothing;
                    }
                    (Kind::Bool, SettingValue::Bool(b)) => SettingValue::Bool(!b),
                    (Kind::Choice, SettingValue::Text(t)) => SettingValue::Text(s.cycled(t, dir)),
                    (Kind::Text, SettingValue::Text(t)) => {
                        if key == FormKey::Enter {
                            self.editing = Some(t.clone());
                        }
                        return FormOut::Nothing;
                    }
                    _ => return FormOut::Nothing,
                };
                if new != value {
                    return self.save(Some(new));
                }
            }
            FormKey::Reset => return self.save(None),
            FormKey::Preview => {
                let tab = self.current_tab();
                if tab.track == "player" {
                    return FormOut::PreviewEffect;
                }
                if let Source::Ready {
                    descriptor, bin, ..
                } = &tab.source
                {
                    match &descriptor.preview {
                        Some(argv) => {
                            return FormOut::Preview {
                                track: tab.track.clone(),
                                argv: resolve(argv, bin.as_deref()),
                            };
                        }
                        None => self.say(format!("{} has no preview", tab.title())),
                    }
                }
            }
            FormKey::Char(_) | FormKey::Backspace | FormKey::Cancel => {}
        }
        FormOut::Nothing
    }

    /// Sets one setting of a track (as if picked and changed here), e.g.
    /// the player's `air_mode` from the screen's `A`. Nothing when that
    /// tab is not ready.
    pub fn set_setting(&mut self, track: &str, key: &str, value: SettingValue) -> FormOut {
        let Some(t) = self.tabs.iter().position(|t| t.track == track) else {
            return FormOut::Nothing;
        };
        let Source::Ready { descriptor, .. } = &self.tabs[t].source else {
            return FormOut::Nothing;
        };
        let order = descriptor.screen_order();
        let Some(row) = order
            .iter()
            .position(|&i| descriptor.settings[i].key == key)
        else {
            return FormOut::Nothing;
        };
        let (tab, at) = (self.tab, self.row);
        self.tab = t;
        self.row = row;
        let out = self.save(Some(value));
        self.tab = tab;
        self.row = at;
        out
    }

    /// Opens tab `i` (a click on it). Ignored while typing.
    pub fn select_tab(&mut self, i: usize) {
        if self.editing.is_none() && i < self.tabs.len() && i != self.tab {
            self.tab = i;
            self.row = 0;
        }
    }

    /// Selects row `row` of the current tab (a click on it). Ignored while
    /// typing.
    pub fn select_row(&mut self, row: usize) {
        if self.editing.is_none() && row < self.rows() {
            self.row = row;
        }
    }

    /// Sets the selected number setting to the point `t` (0–1) along its
    /// slider, on its step (a click or drag on the slider).
    pub fn set_fraction(&mut self, t: f64) -> FormOut {
        if self.editing.is_some() {
            return FormOut::Nothing;
        }
        let Some((s, value)) = self.selected() else {
            return FormOut::Nothing;
        };
        if s.kind != Kind::Number {
            return FormOut::Nothing;
        }
        let (min, max) = (s.min.unwrap_or(0.), s.max.unwrap_or(1.));
        let n = min + t.clamp(0., 1.) * (max - min);
        let new = SettingValue::Number(s.stepped(n, 0));
        if new == value {
            return FormOut::Nothing;
        }
        self.save(Some(new))
    }

    fn edit_key(&mut self, key: FormKey) -> FormOut {
        let Some(text) = &mut self.editing else {
            return FormOut::Nothing;
        };
        match key {
            FormKey::Char(c) => text.push(c),
            FormKey::Backspace => {
                text.pop();
            }
            FormKey::Cancel => {
                self.editing = None;
                self.editing_repo = None;
            }
            FormKey::Enter => {
                let text = self.editing.take().unwrap_or_default();
                if let Some(i) = self.editing_repo.take() {
                    return match crate::config::Repo::parse(&text) {
                        Ok(repo) => self.save_repo(i, repo),
                        Err(e) => {
                            self.say(format!("not saved: {e:#}"));
                            self.editing = Some(text);
                            self.editing_repo = Some(i);
                            FormOut::Nothing
                        }
                    };
                }
                return self.save(Some(SettingValue::Text(text)));
            }
            _ => {}
        }
        FormOut::Nothing
    }

    /// Sets the selected setting (None: back to its default) and saves the
    /// file.
    fn save(&mut self, value: Option<SettingValue>) -> FormOut {
        let row = self.row;
        let tab = &mut self.tabs[self.tab];
        let track = tab.track.clone();
        let Source::Ready {
            descriptor,
            config,
            broken,
            ..
        } = &mut tab.source
        else {
            return FormOut::Nothing;
        };
        if let Some(why) = broken {
            let why = why.clone();
            self.say(format!("not saved: {why}"));
            return FormOut::Nothing;
        }
        let Some(&index) = descriptor.screen_order().get(row) else {
            return FormOut::Nothing;
        };
        let s = descriptor.settings[index].clone();
        let mut next = config.clone();
        match &value {
            Some(v) => next.set(&s, v),
            None => next.reset(&s),
        }
        if next == *config {
            return FormOut::Nothing;
        }
        // Only this key changes: the rest of the table comes from the file
        // as it is now (an edit made by hand since the last reload stays).
        if let Ok(mut fresh) = Config::load(&config.path, &config.track) {
            match &value {
                Some(v) => fresh.set(&s, v),
                None => fresh.reset(&s),
            }
            next = fresh;
        }
        match next.save_with(descriptor) {
            Ok(()) => {
                *config = next;
                let shown = s.show(&config.value(&s));
                let what = if value.is_some() { "" } else { " (default)" };
                self.say(format!("{} = {shown}{what}", s.label));
                FormOut::Changed {
                    track,
                    key: s.key.clone(),
                }
            }
            Err(e) => {
                self.say(format!("not saved: {e:#}"));
                FormOut::Nothing
            }
        }
    }
}

/// The preview command, with its program replaced by the track's binary
/// when it names it (`radio-voice preview` with `$RADIO_VOICE_BIN` set).
fn resolve(argv: &[String], bin: Option<&Path>) -> Vec<String> {
    let mut argv = argv.to_vec();
    if let (Some(first), Some(bin)) = (argv.first_mut(), bin)
        && bin.file_name().and_then(|n| n.to_str()) == Some(first.as_str())
    {
        *first = bin.display().to_string();
    }
    argv
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::tests::{temp_dir, voice_fixture};

    pub(crate) fn form_in(dir: &Path) -> Form {
        let player = Tab::ready(
            crate::player_settings::descriptor(),
            &dir.join("config.toml"),
            None,
        );
        let voice = Tab::ready(
            Descriptor::parse(&voice_fixture()).unwrap(),
            &dir.join("config.toml"),
            Some(PathBuf::from("/opt/fake/radio-voice")),
        );
        let writer = Tab {
            track: "writer".into(),
            source: Source::Missing("not installed: radio-writer is not on PATH".into()),
        };
        Form::new(vec![player, writer, voice])
    }

    /// The live lines of `[track]` in config.toml (comments left out).
    pub(crate) fn file(dir: &Path, track: &str) -> String {
        let text = std::fs::read_to_string(dir.join("config.toml")).unwrap_or_default();
        let mut on = false;
        let mut out = String::new();
        for l in text.lines() {
            let t = l.trim();
            if t.starts_with('[') {
                on = t == format!("[{track}]") || t.starts_with(&format!("[{track}."));
                if on && t != format!("[{track}]") {
                    out.push_str(l);
                    out.push('\n');
                }
                continue;
            }
            if on && !t.is_empty() && !t.starts_with('#') {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn clicks_pick_tabs_rows_and_slider_points() {
        let dir = temp_dir("form-clicks");
        let mut f = form_in(&dir);
        f.select_row(2);
        assert_eq!(f.selected().unwrap().0.key, "hum");
        assert_eq!(
            f.set_fraction(1.),
            FormOut::Changed {
                track: "player".into(),
                key: "hum".into()
            }
        );
        assert_eq!(file(&dir, "player"), "hum = 1.0\n");
        // Low cut 200–500 by 10: 0.5 is 350 Hz.
        f.select_row(3);
        f.set_fraction(0.5);
        assert_eq!(f.selected().unwrap().1, SettingValue::Number(350.));
        assert_eq!(f.set_fraction(0.5), FormOut::Nothing, "already there");
        f.select_tab(2);
        assert_eq!((f.tab, f.row), (2, 0));
        f.select_row(99);
        assert_eq!(f.row, 0, "out of range: ignored");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn breaking_skips_gap_is_a_toggle_on_the_player_tab() {
        let dir = temp_dir("form-breaking");
        let mut f = form_in(&dir);
        while f.selected().unwrap().0.key != "breaking_skips_gap" {
            f.key(FormKey::Down);
        }
        let (s, v) = f.selected().unwrap();
        assert_eq!(s.label, "Breaking news skips the minimum gap");
        assert_eq!(s.group.as_deref(), Some(crate::player_settings::ON_AIR));
        assert_eq!(v, SettingValue::Bool(true));
        assert_eq!(
            f.key(FormKey::Enter),
            FormOut::Changed {
                track: "player".into(),
                key: "breaking_skips_gap".into()
            }
        );
        assert_eq!(file(&dir, "player"), "breaking_skips_gap = false\n");
        let p = crate::player_settings::PlayerSettings::from_config(
            &crate::player_settings::descriptor(),
            f.config("player").unwrap(),
        );
        assert!(!p.breaking_skips_gap);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sliders_step_and_save_at_once() {
        let dir = temp_dir("form-sliders");
        let mut f = form_in(&dir);
        assert_eq!(f.selected().unwrap().0.key, "hiss");
        assert_eq!(
            f.key(FormKey::Right),
            FormOut::Changed {
                track: "player".into(),
                key: "hiss".into()
            }
        );
        assert_eq!(file(&dir, "player"), "hiss = 0.4\n");
        f.key(FormKey::Left);
        f.key(FormKey::Left);
        assert_eq!(file(&dir, "player"), "hiss = 0.3\n");
        assert_eq!(f.note(Instant::now()), Some("Hiss = 0.30"));
        // Band low cut: whole Hz, kept within 200–500.
        f.key(FormKey::Down);
        f.key(FormKey::Down);
        f.key(FormKey::Down);
        assert_eq!(f.selected().unwrap().0.key, "low_cut");
        for _ in 0..40 {
            f.key(FormKey::Right);
        }
        assert!(file(&dir, "player").contains("low_cut = 500\n"));
        assert_eq!(f.key(FormKey::Right), FormOut::Nothing, "at the max");
        assert_eq!(f.note(Instant::now()), Some("Band low cut = 500 Hz"));
        f.key(FormKey::Reset);
        assert!(!file(&dir, "player").contains("low_cut"));
        assert_eq!(
            f.note(Instant::now()),
            Some("Band low cut = 300 Hz (default)")
        );
        assert_eq!(f.key(FormKey::Enter), FormOut::Nothing, "enter on a number");
        // The last row stays the last.
        for _ in 0..30 {
            f.key(FormKey::Down);
        }
        assert_eq!(f.selected().unwrap().0.key, "mouse");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tabs_toggles_and_a_missing_track() {
        let dir = temp_dir("form-tabs");
        let mut f = form_in(&dir);
        f.key(FormKey::NextTab);
        assert_eq!(f.current_tab().track, "writer");
        assert!(!f.current_tab().installed());
        assert!(f.selected().is_none());
        assert_eq!(f.key(FormKey::Right), FormOut::Nothing);
        f.key(FormKey::NextTab);
        assert_eq!(f.current_tab().title(), "Voice");
        for _ in 0..4 {
            f.key(FormKey::Down);
        }
        assert_eq!(f.selected().unwrap().0.key, "stings");
        f.key(FormKey::Enter);
        assert_eq!(file(&dir, "voice"), "stings = false\n");
        f.key(FormKey::Left);
        assert_eq!(file(&dir, "voice"), "stings = true\n");
        assert_eq!(
            f.key(FormKey::Preview),
            FormOut::Preview {
                track: "voice".into(),
                argv: vec!["/opt/fake/radio-voice".into(), "preview".into()]
            }
        );
        f.key(FormKey::PrevTab);
        f.key(FormKey::PrevTab);
        assert_eq!(f.current_tab().track, "player");
        assert_eq!(f.key(FormKey::Preview), FormOut::PreviewEffect);
        f.key(FormKey::PrevTab);
        assert_eq!(f.current_tab().track, "voice", "wraps");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_and_choice_settings() {
        let dir = temp_dir("form-text");
        let mut d = Descriptor::parse(&voice_fixture()).unwrap();
        d.settings.truncate(1);
        d.settings[0].key = "style.mood".into();
        d.settings[0].kind = Kind::Choice;
        d.settings[0].choices = Some(vec!["calm".into(), "showman".into()]);
        d.settings[0].default = serde_json::json!("showman");
        let mut name = d.settings[0].clone();
        name.key = "station".into();
        name.kind = Kind::Text;
        name.choices = None;
        name.default = serde_json::json!("Samurai Radio");
        d.settings.push(name);
        d.check().unwrap();
        let mut f = Form::new(vec![Tab::ready(d, &dir.join("config.toml"), None)]);
        f.key(FormKey::Right);
        assert!(file(&dir, "voice").contains("mood = \"calm\""));
        f.key(FormKey::Down);
        f.key(FormKey::Enter);
        assert_eq!(f.editing.as_deref(), Some("Samurai Radio"));
        for _ in 0.."Radio".len() {
            f.key(FormKey::Backspace);
        }
        for c in "Wireless".chars() {
            f.key(FormKey::Char(c));
        }
        assert_eq!(f.key(FormKey::Up), FormOut::Nothing, "typing, not moving");
        assert_eq!(f.row, 1);
        f.key(FormKey::Enter);
        assert!(f.editing.is_none());
        assert!(file(&dir, "voice").contains("station = \"Samurai Wireless\""));
        f.key(FormKey::Enter);
        f.key(FormKey::Char('!'));
        f.key(FormKey::Cancel);
        assert!(file(&dir, "voice").contains("station = \"Samurai Wireless\"\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_is_not_overwritten() {
        let dir = temp_dir("form-broken");
        std::fs::write(dir.join("config.toml"), "[player]\nhiss = [").unwrap();
        let mut f = form_in(&dir);
        assert_eq!(f.key(FormKey::Right), FormOut::Nothing);
        assert!(f.note(Instant::now()).unwrap().starts_with("not saved:"));
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).unwrap(),
            "[player]\nhiss = ["
        );
        std::fs::write(dir.join("config.toml"), "[player]\nhiss = 0.1 # mine\n").unwrap();
        f.reload("player");
        assert!(matches!(f.key(FormKey::Right), FormOut::Changed { .. }));
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).unwrap(),
            "[player]\nhiss = 0.15 # mine\n",
            "in place, the trailing comment kept"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn previews_use_the_found_binary() {
        let argv = vec!["radio-voice".to_string(), "preview".into()];
        assert_eq!(
            resolve(&argv, Some(Path::new("/x/radio-voice"))),
            ["/x/radio-voice", "preview"]
        );
        assert_eq!(resolve(&argv, Some(Path::new("/x/fake-voice.sh"))), argv);
        assert_eq!(resolve(&argv, None), argv);
    }
}
