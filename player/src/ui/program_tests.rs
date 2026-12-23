//! Programs on the screen (docs/rundown-design.md P7.4, P8): the contract
//! fixture day (a Friday Workday at 14:12, inside the Sprint review) as
//! 170 x 60 and 80 x 30 golden files (tests/snapshots/ui-program-*.txt,
//! `UPDATE_SNAPSHOTS=1` rewrites them); the PROGRAM row's form (pending
//! end / news / host, the preview, apply, cancel; start now, the switch
//! confirm, S writing `auto` in config.toml, stop); E / > / C on the
//! RUNDOWN.

use std::sync::Arc;

use chrono::{DateTime, Local, NaiveDate, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use unicode_width::UnicodeWidthStr;

use super::*;
use crate::clock::FixedClock;
use crate::jobs::Jobs;
use crate::slots::program::{BlockState, Catalog};
use crate::slots::tests::local_at;
use crate::slots::{ClockConfig, DayFile, Desk};
use crate::station::blocks::Silence;

fn friday() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 8).unwrap()
}

pub(super) fn t(h: u32, m: u32) -> DateTime<Utc> {
    local_at(friday(), h, m)
}

/// The contract fixture's day, moved to this machine's time zone: the
/// fixture's wall times (UTC+1) become local wall times, so the screen
/// is the same in any zone.
fn fixture_day() -> DayFile {
    fn shift(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => {
                if let Ok(t) = DateTime::parse_from_rfc3339(s)
                    && s.ends_with('Z')
                {
                    let wall = (t.with_timezone(&Utc) + chrono::TimeDelta::hours(1)).naive_utc();
                    let local = wall.and_local_timezone(Local).earliest().unwrap();
                    *s = crate::slots::utc_secs::text(&local.with_timezone(&Utc));
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(shift),
            serde_json::Value::Object(o) => o.values_mut().for_each(shift),
            _ => {}
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/state/slots-2027-01-08.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    shift(&mut v);
    serde_json::from_value(v).unwrap()
}

pub(super) struct Rig {
    pub(super) ui: Ui,
    pub(super) home: std::path::PathBuf,
}

pub(super) fn rig(name: &str, at: DateTime<Utc>, edit: impl FnOnce(&mut DayFile)) -> Rig {
    let (home, dirs) = crate::jingles::tests::seed(&format!("ui-program-{name}"));
    let path = crate::slots::store::path(&dirs.state, friday());
    let mut made = fixture_day();
    edit(&mut made);
    crate::slots::store::update(&path, || made, |_| false).unwrap();
    let clock = FixedClock(at);
    let mut station = crate::compact_view::tests::station_of(crate::compact_view::tests::app());
    station.dirs = dirs.clone();
    let mut desk = Desk::new(dirs.state.clone(), ClockConfig::default());
    desk.config_path = Some(home.join("config.toml"));
    let station = station.with_slots(desk, None, clock.0);
    let studio = Studio::new(
        dirs.clone(),
        Jobs::new(home.join("logs"), dirs.scripts.clone()),
        None,
    );
    let form = crate::form::tests::form_in(&home);
    let (tx, _rx) = std::sync::mpsc::channel();
    let ui = Ui::new(station, studio, form, (170, 60), tx).with_clock(Arc::new(clock));
    Rig { ui, home }
}

/// Inside the Sprint review at 14:12: the silence the station holds.
fn in_the_meeting(r: &mut Rig) {
    r.ui.station.pin_silence(Silence {
        block: "20270108-1400-meeting-5e1f0a2b".into(),
        title: "Sprint review".into(),
        starts_at: t(14, 0),
        ends_at: t(14, 45),
        music_held: true,
        paused_at: r.ui.station.app.position,
        paused: true,
        welcome: None,
    });
    r.ui.station.app.paused = true;
    r.ui.station.app.state = crate::app::State::Paused;
}

impl Rig {
    pub(super) fn screen(&mut self, w: u16, h: u16) -> String {
        self.ui.size = (w, h);
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| self.ui.draw(f)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let mut screen = String::new();
        for y in 0..h {
            let mut skip = 0;
            let mut line = String::new();
            for x in 0..w {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let sym = buf[(x, y)].symbol();
                skip = sym.width().saturating_sub(1);
                line.push_str(sym);
            }
            screen.push_str(line.trim_end());
            screen.push('\n');
        }
        screen
    }

    pub(super) fn key(&mut self, code: KeyCode) -> Vec<Out> {
        let outs = self.ui.key(code, KeyModifiers::NONE, None);
        self.screen(170, 60);
        outs
    }

    /// A left click on `target` (as last drawn).
    pub(super) fn click(&mut self, target: Target) -> Vec<Out> {
        use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
        self.screen(170, 60);
        let r = self
            .ui
            .hits
            .find(&target)
            .unwrap_or_else(|| panic!("no {target:?} on screen"));
        let ev = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        let outs = self.ui.mouse(ev, None, std::time::Instant::now());
        self.screen(170, 60);
        outs
    }

    fn day(&self) -> DayFile {
        let path = self.ui.station.slots.as_ref().unwrap().path.clone();
        crate::slots::store::read(&path).unwrap().unwrap()
    }
}

fn golden(name: &str, screen: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("tests/snapshots/{name}.txt"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, screen).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (UPDATE_SNAPSHOTS=1 writes it)", path.display()));
    assert!(
        screen == want,
        "{name} differs from {}:\n{screen}",
        path.display()
    );
}

#[test]
fn program_snapshots_at_170x60_and_80x30() {
    for (w, h) in [(170u16, 60u16), (80, 30)] {
        let mut r = rig(&format!("snap-{w}"), t(14, 12), |_| {});
        in_the_meeting(&mut r);
        r.ui.studio.focus = crate::studio::Focus::Timeline;
        let screen = r.screen(w, h);
        assert_eq!(screen, r.screen(w, h), "the same twice");
        golden(&format!("ui-program-{w}x{h}"), &screen);
        std::fs::remove_dir_all(r.home).unwrap();
    }
}

#[test]
fn the_rundown_shows_the_program_its_dayparts_blocks_and_held_rows() {
    let mut r = rig("panel", t(14, 12), |_| {});
    in_the_meeting(&mut r);
    let s = r.screen(170, 60);
    println!("{s}");
    for part in [
        "RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 · talk cap 4 min/h",
        // The PROGRAM row on top: the program, its host, its end.
        "09:00 ▶ PROGRAM  Workday · Hanzō · until 18:00 · 3 h 48 min left",
        "11:45 – NEWS     skipped: talk cap",
        "13:00 – ID       held: quiet",
        "14:00 ■ MEETING  Sprint review · until 14:45",
        "14:00 – ID       held: meeting",
        "── now 14:12 · meeting silence ─",
        "▸14:12 ▶ music    paused for the meeting",
        "14:07 ● NEWS     late 5 min · Merged: program presets contract",
        "14:30 – NEWS     held: meeting (stories fold into 15:30)",
        "14:45 ● WELCOME  Welcome back from the Sprint review",
        "16:25 · REMIND   meeting reminder",
        "16:30 ■ MEETING  a meeting · until 16:50",
        "16:30 – NEWS     held: meeting",
        "16:50 · WELCOME  welcome back",
        // The header: the silence on now.
        "■ SILENCE · Sprint review 14:00–14:45 · 12/45 min · paused at 23:10",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    // The header's day bar: the program's span, now ●, the meetings to
    // come ┄, the jingles to come ▮.
    let bar = s
        .lines()
        .find(|l| l.contains(" 09:00 ") && l.contains(" 18:00 "))
        .unwrap();
    assert!(
        bar.contains('●') && bar.contains('┄') && bar.contains('▮'),
        "{bar}"
    );
    // A meeting's DETAIL: its keys.
    r.ui.studio.row_pick = Some("block:20270108-1400-meeting-5e1f0a2b".into());
    let s = r.screen(170, 60);
    for part in [
        "MEETING · 14:00–14:45",
        "silence: the music fades out, no jingles",
        "⏎ end now (welcome back) · t 5 more minutes",
        "d remove it: the program goes on",
        " d remove ",
    ] {
        assert!(s.contains(part), "missing `{part}`:\n{s}");
    }
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn meeting_keys_on_the_rundown() {
    let mut r = rig("meeting-keys", t(14, 12), |_| {});
    in_the_meeting(&mut r);
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    // On the meeting's row: t = 5 more minutes, ⏎ = it ends now, d = no silence.
    r.ui.studio.row_pick = Some("block:20270108-1400-meeting-5e1f0a2b".into());
    r.key(KeyCode::Char('t'));
    let d = r.day();
    let b = d.block("20270108-1400-meeting-5e1f0a2b").unwrap();
    assert_eq!(b.ends_at, t(14, 50));
    assert!(b.locked);
    assert_eq!(
        d.get("20270108-1445-reminder-5e1f0a2b-after").unwrap().at,
        t(14, 50)
    );
    r.key(KeyCode::Enter);
    let d = r.day();
    assert_eq!(
        d.block("20270108-1400-meeting-5e1f0a2b").unwrap().ends_at,
        t(14, 12)
    );
    // C on the next meeting (picked by its reminder row).
    r.ui.studio.slot_pick = Some("20270108-1625-reminder-9c3d7e10".into());
    r.ui.station.pin_silence(Silence {
        block: "none".into(),
        title: String::new(),
        starts_at: t(0, 0),
        ends_at: t(0, 0),
        music_held: false,
        paused_at: 0.,
        paused: false,
        welcome: None,
    });
    let mut r2 = rig("meeting-keys-c", t(14, 50), |_| {});
    r2.ui.studio.focus = crate::studio::Focus::Timeline;
    r2.ui.studio.row_pick = Some("block:20270108-1630-meeting-9c3d7e10".into());
    r2.key(KeyCode::Char('d'));
    let d = r2.day();
    let b = d.block("20270108-1630-meeting-9c3d7e10").unwrap();
    assert_eq!((b.state, b.locked), (BlockState::Cancelled, true));
    let n = d.get("20270108-1630-news").unwrap();
    assert_eq!(n.state, crate::slots::SlotState::Empty, "back to its rules");
    std::fs::remove_dir_all(r.home).unwrap();
    std::fs::remove_dir_all(r2.home).unwrap();
}

#[test]
fn x_on_a_held_row_unskips_it() {
    let mut r = rig("unskip", t(12, 40), |_| {});
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    r.ui.studio.slot_pick = Some("20270108-1300-routine-time_check".into());
    r.key(KeyCode::Char('d'));
    let s = r
        .day()
        .get("20270108-1300-routine-time_check")
        .unwrap()
        .clone();
    assert_eq!(
        (s.state, s.reason, s.locked),
        (crate::slots::SlotState::Empty, None, true)
    );
    std::fs::remove_dir_all(r.home).unwrap();
}

/// The day view's fast preview (not a check): `make tui-preview` draws the
/// fixture day at 170x60 with a few rows picked into PREVIEW_OUT.
#[test]
#[ignore]
fn tui_preview() {
    let out = std::env::var("PREVIEW_OUT").unwrap_or_else(|_| "/tmp/tui-preview.txt".into());
    let mut r = rig("preview", t(14, 12), |_| {});
    in_the_meeting(&mut r);
    // A written script for the 14:07 merge news, so its detail has words.
    let script = serde_json::json!({
        "v": "1", "id": "git-merge-7aa01c2f", "kind": "news", "priority": 95,
        "created_at": "2027-01-08T13:05:40Z", "target_seconds": 18.0,
        "text": "Flash from the engine room! The program presets contract just landed on master: four presets, from a two-hour focus block to the full workday, all in one settings file. Back to the music, folks!\n\n¡Buen trabajo, equipo!",
        "origin": "local", "model": "qwen3-4b-instruct-2507-q4_k_m", "speaker": "kenta",
        "title": "Merged: program presets contract",
        "sources": [{"type": "git", "title": "Merge track/prog-contract into master (3 commits)", "repo": "ryukzak/samurai-radio"},
                    {"type": "github", "title": "PR #42 program presets contract", "repo": "ryukzak/samurai-radio", "url": "https://github.com/ryukzak/samurai-radio/pull/42"}]
    });
    std::fs::write(
        r.ui.station
            .dirs
            .scripts
            .join("git-merge-7aa01c2f.script.json"),
        serde_json::to_string_pretty(&script).unwrap(),
    )
    .unwrap();
    r.ui.studio.refresh();
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    let mut text = String::new();
    let mut shot = |r: &mut Rig, what: &str| {
        text.push_str(&format!("=== {what}\n{}\n", r.screen(170, 60)));
    };
    shot(&mut r, "start: the mix on now picked");
    let (rows, _) = crate::day_view::rows(&r.ui.station, &r.ui.studio, t(14, 12));
    let keys: Vec<String> = rows.iter().filter_map(|x| x.key.clone()).collect();
    for want in ["slot:", "block:", "music:", "played:"] {
        if let Some(k) = keys.iter().find(|k| k.starts_with(want)) {
            r.ui.studio.row_pick = Some(k.clone());
            r.ui.studio.slot_pick = k.strip_prefix("slot:").map(str::to_string);
            r.ui.studio.timeline_follow = true;
            shot(&mut r, &format!("picked {k}"));
        }
    }
    // A ready news slot with text, if any.
    if let Some(k) = rows.iter().find_map(|x| {
        let id = x.slot_id()?;
        let s = r.ui.station.slots.as_ref()?.slot(id)?;
        (s.kind == "news" && s.state == crate::slots::SlotState::Ready).then(|| x.key.clone())?
    }) {
        r.ui.studio.row_pick = Some(k.clone());
        r.ui.studio.slot_pick = k.strip_prefix("slot:").map(str::to_string);
        shot(&mut r, &format!("picked ready news {k}"));
    }
    for _ in 0..3 {
        r.key(KeyCode::Down);
    }
    shot(&mut r, "after ↓↓↓");
    r.ui.breaking_src = Some(crate::breaking_src::Picker {
        choices: vec![
            crate::breaking_src::Choice::Auto,
            crate::breaking_src::Choice::Repo {
                name: "samurai-radio".into(),
                path: Some("~/src/samurai-radio".into()),
            },
            crate::breaking_src::Choice::Repo {
                name: "sansara".into(),
                path: Some("~/src/sansara".into()),
            },
            crate::breaking_src::Choice::Repo {
                name: "aidbox-docs".into(),
                path: None,
            },
        ],
        action: true,
        cursor: 1,
        duration: 2,
        info: Some(
            serde_json::json!({"line": "breaking news: samurai-radio (auto)", "how": "auto", "repo": "samurai-radio", "why": "auto: last activity 16:02 in ~/src/samurai-radio", "window_minutes": 30}),
        ),
        error: None,
    });
    shot(&mut r, "b: the breaking panel (air now picked)");
    r.key(KeyCode::Down);
    shot(&mut r, "b ↓: a breaking news source");
    std::fs::write(&out, text).unwrap();
}

fn breaking_slots(r: &Rig) -> Vec<crate::slots::Slot> {
    r.day()
        .slots
        .into_iter()
        .filter(|s| s.kind == "breaking" && s.origin == crate::slots::Origin::User)
        .collect()
}

/// The breaking panel as the writer would fill it: auto, two repos (one
/// GitHub only, so applying it fails before running the writer).
fn breaking_panel() -> crate::breaking_src::Picker {
    crate::breaking_src::Picker {
        choices: vec![
            crate::breaking_src::Choice::Auto,
            crate::breaking_src::Choice::Repo {
                name: "aidbox-docs".into(),
                path: None,
            },
        ],
        action: true,
        cursor: 0,
        duration: 0,
        info: Some(
            serde_json::json!({"line": "breaking news: samurai-radio (auto)", "how": "auto", "repo": "samurai-radio", "window_minutes": 30}),
        ),
        error: None,
    }
}

#[test]
fn b_opens_the_breaking_panel_and_b_again_adds_a_hard_breaking_slot() {
    let mut r = rig("breaking-b", t(14, 50), |_| {});
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    // One b: the panel, its top line picked; nothing airs yet.
    r.key(KeyCode::Char('b'));
    let p = r.ui.breaking_src.as_ref().expect("the breaking panel");
    assert!(p.action, "the top line is picked");
    assert!(breaking_slots(&r).is_empty(), "one b airs nothing");
    r.ui.breaking_src = Some(breaking_panel());
    let s = r.screen(170, 60);
    assert!(
        s.contains("▸ ⏎ / b  air breaking news now · from samurai-radio (auto), last 30 min"),
        "{s}"
    );
    // b again: the slot, two minutes ahead, hard; the panel closes.
    r.key(KeyCode::Char('b'));
    assert!(r.ui.breaking_src.is_none());
    let made = breaking_slots(&r);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].at, t(14, 52));
    assert_eq!(made[0].hardness, crate::slots::Hardness::Hard);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(made[0].id.as_str()));
}

#[test]
fn the_breaking_panel_enter_airs_esc_closes_and_a_source_row_applies() {
    let mut r = rig("breaking-panel", t(14, 50), |_| {});
    // Enter on the top line airs it.
    r.ui.breaking_src = Some(breaking_panel());
    r.key(KeyCode::Enter);
    assert!(r.ui.breaking_src.is_none());
    assert_eq!(breaking_slots(&r).len(), 1);
    // Esc (and B) close it, nothing made.
    for close in [KeyCode::Esc, KeyCode::Char('B')] {
        r.ui.breaking_src = Some(breaking_panel());
        r.key(close);
        assert!(r.ui.breaking_src.is_none(), "{close:?} closes it");
    }
    assert_eq!(breaking_slots(&r).len(), 1);
    // ↓ goes to the sources (←/→ the pin there), Enter applies the one picked.
    r.ui.breaking_src = Some(breaking_panel());
    r.key(KeyCode::Right);
    assert_eq!(
        r.ui.breaking_src.as_ref().unwrap().duration,
        0,
        "no pin on the top line"
    );
    r.key(KeyCode::Down);
    r.key(KeyCode::Down);
    r.key(KeyCode::Right);
    let p = r.ui.breaking_src.as_ref().unwrap();
    assert!(!p.action);
    assert_eq!((p.cursor, p.duration), (1, 1));
    r.key(KeyCode::Enter);
    let p =
        r.ui.breaking_src
            .as_ref()
            .expect("a failed apply keeps it open");
    assert!(
        p.error.as_deref().unwrap_or("").contains("no local clone"),
        "{:?}",
        p.error
    );
    assert_eq!(breaking_slots(&r).len(), 1, "a source is not a slot");
    // ↑↑: back to the top line.
    r.key(KeyCode::Up);
    r.key(KeyCode::Up);
    assert!(r.ui.breaking_src.as_ref().unwrap().action);
}

#[test]
fn one_b_breaking_button_opens_the_panel_and_its_lines_click() {
    let mut r = rig("breaking-click", t(14, 50), |_| {});
    let s = r.screen(170, 60);
    assert!(s.contains(" b breaking "), "{s}");
    assert!(!s.contains("breaking news now"), "the old button is gone");
    assert!(!s.contains("breaking from"), "the source button is gone");
    // The button opens the panel; again, it closes it.
    r.click(Target::ScheduleKey(KeyCode::Char('b')));
    assert!(r.ui.breaking_src.is_some());
    r.click(Target::ScheduleKey(KeyCode::Char('b')));
    assert!(r.ui.breaking_src.is_none());
    assert!(breaking_slots(&r).is_empty());
    // A source row: picked (a second click applies it); the top line airs.
    r.ui.breaking_src = Some(breaking_panel());
    r.click(Target::BreakingRow(Some(1)));
    let p = r.ui.breaking_src.as_ref().unwrap();
    assert!(!p.action && p.cursor == 1 && p.error.is_none());
    r.click(Target::BreakingRow(Some(1)));
    assert!(r.ui.breaking_src.as_ref().unwrap().error.is_some());
    r.click(Target::BreakingRow(None));
    assert!(r.ui.breaking_src.is_none());
    assert_eq!(breaking_slots(&r).len(), 1);
}

#[test]
fn day_view_keys_help_and_old_keys_are_dead() {
    let mut r = rig("day-keys", t(14, 12), |_| {});
    let episode = r.ui.station.app.episode().number;
    // ? shows the list; any key closes it.
    r.key(KeyCode::Char('?'));
    assert!(r.ui.help);
    r.key(KeyCode::Char('x'));
    assert!(!r.ui.help);
    // n: the next song (the playlist's first, else the feed's next).
    r.key(KeyCode::Char('n'));
    assert_eq!(r.ui.station.app.episode().number, episode - 1);
    // j (studio) belongs to older screens: nothing.
    r.key(KeyCode::Char('j'));
    assert_ne!(r.ui.studio.focus, crate::studio::Focus::Studio);
    // m mutes, m again unmutes.
    r.key(KeyCode::Char('m'));
    assert!(r.ui.station.muted);
    r.key(KeyCode::Char('m'));
    assert!(!r.ui.station.muted);
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_station_prepares_the_next_empty_slot_by_itself_once() {
    let mut r = rig("prepare", t(14, 12), |_| {});
    let utc = t(14, 12);
    let due: Vec<String> = r
        .day()
        .slots
        .iter()
        .filter(|s| s.state == crate::slots::SlotState::Empty && !s.locked)
        .filter(|s| s.at <= utc + chrono::TimeDelta::minutes(10) && s.deadline() > utc)
        .map(|s| s.id.clone())
        .collect();
    r.ui.prepare_due();
    let started = r.ui.studio.jobs.any_running();
    assert_eq!(started, !due.is_empty(), "due: {due:?}");
    if let Some(id) = due.first() {
        assert!(r.ui.prepared.contains(id), "started once, never again");
    }
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn muted_the_mixer_is_off() {
    let mut r = rig("muted-mixer", t(14, 12), |_| {});
    r.screen(170, 60);
    assert!(r.ui.hits.find(&Target::VolumeBar).is_some());
    r.key(KeyCode::Char('m'));
    r.screen(170, 60);
    assert!(
        r.ui.hits.find(&Target::VolumeBar).is_none(),
        "no slider while muted"
    );
    assert!(
        r.ui.hits
            .find(&Target::MixBar(crate::mouse::Mix::Music))
            .is_none(),
        "nor the music slider"
    );
    let v = r.ui.station.app.volume;
    r.key(KeyCode::Char('+'));
    assert_eq!(r.ui.station.app.volume, v, "+ does nothing while muted");
    r.key(KeyCode::Char('m'));
    r.screen(170, 60);
    assert!(r.ui.hits.find(&Target::VolumeBar).is_some());
    std::fs::remove_dir_all(r.home).unwrap();
}

fn logged(r: &Rig, text: &str) -> bool {
    r.ui.station.log_lines.iter().any(|(_, t)| t.contains(text))
}

fn state_of(d: &DayFile, id: &str) -> Option<crate::slots::SlotState> {
    d.get(id).map(|s| s.state)
}

use crate::program_form::{Field, Hit};

fn form(h: Hit) -> Target {
    Target::ProgramForm(h)
}

/// The place of program `name` in the form's list.
fn program_at(r: &Rig, name: &str) -> usize {
    let desk = r.ui.station.slots.as_ref().unwrap();
    desk.programs
        .all()
        .iter()
        .position(|p| p.name() == name)
        .unwrap()
}

#[test]
fn p_picks_the_program_row_and_its_form() {
    let mut r = rig("form-p", t(14, 12), |_| {});
    let s = r.screen(170, 60);
    assert!(
        s.contains("09:00 ▶ PROGRAM  Workday · Hanzō · until 18:00 · 3 h 48 min left"),
        "the PROGRAM row on top of the rundown: {s}"
    );
    r.key(KeyCode::Char('p'));
    assert_eq!(r.ui.studio.row_pick.as_deref(), Some("program"));
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Ends));
    let s = r.screen(170, 60);
    println!("{s}");
    for part in [
        "PROGRAM · Workday · on air since 09:00",
        "Ends      ◀       18:00       ▶",
        "News      ◀    as planned     ▶   :30",
        "Host      ◀   Hattori Hanzō   ▶",
        "Talk cap    4 min / hour",
        "Changes   none · ◀ ▶ change a value, then apply",
        " apply ",
        " cancel ",
        "PROGRAMS   start   stop",
        "4h half day",
        "Workday          09:00–18:00",
        "on air",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    // The old popup is gone: P is p on the day view.
    assert!(!s.contains("THE REST OF TODAY'S PROGRAM"));
    r.key(KeyCode::Esc);
    r.key(KeyCode::Up);
    r.key(KeyCode::Char('P'));
    assert_eq!(r.ui.studio.row_pick.as_deref(), Some("program"));
    assert!(!r.screen(170, 60).contains(" PROGRAMS "));
    // The RUNDOWN's [p program] button picks it too.
    r.key(KeyCode::Esc);
    r.key(KeyCode::Down);
    assert_ne!(r.ui.studio.row_pick.as_deref(), Some("program"));
    r.click(Target::ScheduleKey(KeyCode::Char('p')));
    assert_eq!(r.ui.studio.row_pick.as_deref(), Some("program"));
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_form_changes_pending_values_and_apply_writes_them() {
    use crate::slots::SlotState::{Empty, Skipped};
    let mut r = rig("form-apply", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    // → on Ends: an hour later, pending only.
    r.key(KeyCode::Right);
    let s = r.screen(170, 60);
    println!("{s}");
    assert!(s.contains("19:00"), "{s}");
    assert!(s.contains("+1 h, was 18:00"), "{s}");
    assert!(
        s.contains("until 19:00 (+1 h) → 4 jingle(s) added, 1 dropped, sign-off moves to 19:00"),
        "the preview: {s}"
    );
    let d = r.day();
    assert_eq!(d.program.as_ref().unwrap().ends_at, t(18, 0), "not written");
    assert_eq!(state_of(&d, "20270108-1900-routine-sign_off"), None);
    // ↓ News: as planned → every 15 → every 30; ↓ Host: the next one.
    r.key(KeyCode::Down);
    r.key(KeyCode::Right);
    r.key(KeyCode::Right);
    assert!(r.screen(170, 60).contains("every 30 min"));
    r.key(KeyCode::Down);
    r.key(KeyCode::Right);
    let s = r.screen(170, 60);
    assert!(s.contains("Gogo Yubari"), "{s}");
    assert!(
        s.contains("until 19:00 (+1 h), news every 30 min, Gogo reads the rest →"),
        "{s}"
    );
    let d = r.day();
    let p = d.program.as_ref().unwrap();
    assert_eq!(
        (p.ends_at, p.news_every, p.host_override.as_deref()),
        (t(18, 0), None, None),
        "nothing written before apply"
    );
    // ⏎ applies: the day file, one LOG line.
    r.key(KeyCode::Enter);
    let d = r.day();
    let p = d.program.as_ref().unwrap();
    assert_eq!(
        (p.ends_at, p.news_every, p.host_override.as_deref()),
        (t(19, 0), Some(30), Some("kaede"))
    );
    assert_eq!(state_of(&d, "20270108-1900-routine-sign_off"), Some(Empty));
    assert_eq!(state_of(&d, "20270108-1845-news"), Some(Empty));
    assert_eq!(
        d.get("20270108-1900-routine-sign_off")
            .unwrap()
            .speaker
            .as_deref(),
        Some("kaede")
    );
    assert!(logged(
        &r,
        "Workday: until 19:00 (+1 h), news every 30 min, Gogo reads the rest:"
    ));
    let s = r.screen(170, 60);
    assert!(s.contains("Changes   none"), "pending cleared: {s}");
    assert!(s.contains("PROGRAM  Workday · Gogo · until 19:00"), "{s}");
    // News none, by clicks: ◀ ▶ then [apply].
    r.click(form(Hit::Step(Field::News, true)));
    r.click(form(Hit::Step(Field::News, true)));
    assert!(r.screen(170, 60).contains("no news"));
    assert_eq!(r.day().program.unwrap().news_every, Some(30));
    r.click(form(Hit::Apply));
    let d = r.day();
    assert_eq!(d.program.as_ref().unwrap().news_every, Some(0));
    let open: Vec<&str> = d
        .slots
        .iter()
        .filter(|s| s.kind == "news" && s.at > t(14, 12) && !s.state.closed())
        .map(|s| s.id.as_str())
        .collect();
    assert!(open.is_empty(), "no news left: {open:?}");
    assert!(
        d.slots
            .iter()
            .any(|s| s.state == Skipped && s.note.as_deref() == Some("no news")),
        "the planned ones are superseded, so the writer leaves them"
    );
    assert!(logged(&r, "Workday: no news:"));
    let text = std::fs::read_to_string(r.home.join("config.toml")).unwrap_or_default();
    assert!(!text.contains("[[program]]"), "config.toml untouched");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn cancel_and_esc_drop_the_pending_values() {
    let mut r = rig("form-cancel", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Left);
    assert!(r.screen(170, 60).contains("-1 h, was 18:00"));
    r.click(form(Hit::Cancel));
    assert!(r.ui.studio.program_form.change.is_empty());
    assert!(r.screen(170, 60).contains("changes dropped"));
    r.click(form(Hit::Step(Field::Ends, true)));
    r.key(KeyCode::Esc);
    assert!(r.ui.studio.program_form.change.is_empty());
    assert_eq!(r.ui.studio.program_form.cursor, None);
    // ⏎ on the row enters the form again; apply with nothing pending.
    r.key(KeyCode::Enter);
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Ends));
    r.key(KeyCode::Enter);
    assert!(r.screen(170, 60).contains("nothing to apply"));
    assert_eq!(r.day().program.unwrap().ends_at, t(18, 0));
    // Leaving the row drops what is pending.
    r.key(KeyCode::Right);
    r.key(KeyCode::Esc);
    r.key(KeyCode::Right);
    r.click(form(Hit::Step(Field::Ends, true)));
    assert!(!r.ui.studio.program_form.change.is_empty());
    r.key(KeyCode::Esc);
    r.key(KeyCode::Down);
    assert!(r.ui.studio.program_form.change.is_empty());
    // Never earlier than 30 min from now: ◀ stops there.
    r.key(KeyCode::Char('p'));
    for _ in 0..5 {
        r.key(KeyCode::Left);
    }
    assert_eq!(r.ui.studio.program_form.change.ends, Some(t(14, 42)));
    assert!(
        r.screen(170, 60)
            .contains("not earlier than 30 min from now")
    );
    assert_eq!(r.day().program.unwrap().ends_at, t(18, 0));
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_form_starts_schedules_and_stops_programs() {
    let mut r = rig("form-start", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    let six = program_at(&r, "6h");
    // A click on 6h, [start]: asks first (Workday is on air), again switches.
    r.click(form(Hit::Pick(Field::Program(six))));
    r.click(form(Hit::Start));
    assert!(
        r.screen(170, 60)
            .contains("⏎ / start again: stop Workday and start 6h")
    );
    assert_eq!(r.day().program.unwrap().name, "Workday");
    r.click(form(Hit::Start));
    let d = r.day();
    let p = d.program.as_ref().unwrap();
    assert_eq!((p.name.as_str(), p.started_at), ("6h", t(14, 12)));
    assert!(d.get("20270108-1412-routine-sign_on").is_some());
    assert!(
        d.blocks
            .iter()
            .filter(|b| b.id.contains("meeting") && b.starts_at > t(14, 12))
            .all(|b| b.state == BlockState::Cancelled),
        "the old program's future meetings went with it"
    );
    assert!(
        r.screen(170, 60)
            .contains("PROGRAM · 6h · on air since 14:12")
    );
    // S on Workday (keys: ↓ to it): a [[program]] with auto = true.
    let workday = program_at(&r, "Workday");
    while r.ui.studio.program_form.cursor != Some(Field::Program(workday)) {
        r.key(KeyCode::Down);
    }
    r.key(KeyCode::Char('S'));
    let text = std::fs::read_to_string(r.home.join("config.toml")).unwrap();
    let c = Catalog::from_text(&text);
    let w = c.user.iter().find(|p| p.name() == "Workday").unwrap();
    assert!(w.auto() && w.preset.as_deref() == Some("workday"));
    assert!(
        r.screen(170, 60)
            .contains("Workday starts by itself at 09:00")
    );
    // [stop] stops the program on air.
    r.click(form(Hit::Stop));
    let d = r.day();
    assert!(d.program.as_ref().unwrap().stopped_at.is_some());
    let s = r.screen(170, 60);
    assert!(s.contains("PROGRAM · none on air"), "{s}");
    assert!(s.contains("PROGRAM  none on air · p to start one"), "{s}");
    // None on air: ⏎ on a program starts it at once.
    r.key(KeyCode::Char('p'));
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Program(0)));
    let first = r.ui.station.slots.as_ref().unwrap().programs.all()[0]
        .name()
        .to_string();
    r.key(KeyCode::Enter);
    let d = r.day();
    assert_eq!(d.program.as_ref().unwrap().name, first);
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Ends));
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_music_row_in_a_meeting_says_paused_and_plays_nothing_now() {
    let mut r = rig("music-meeting", t(14, 12), |_| {});
    in_the_meeting(&mut r);
    r.ui.studio.row_pick = Some("onnow".into());
    let s = r.screen(170, 60);
    let until = crate::slots::program::hm(t(14, 45));
    assert!(s.contains("MUSIC · paused for the meeting"), "{s}");
    assert!(
        s.contains(&format!("paused for Sprint review until {until}")),
        "{s}"
    );
    assert!(!s.contains("choose a song"), "{s}");
    assert!(!s.contains("n next song ─"), "{s}");
    assert!(s.contains("⏎ playlist for later"), "{s}");
    let current = r.ui.station.app.current;
    // n, [ and ]: nothing plays, the LOG says why.
    r.key(KeyCode::Char('n'));
    assert_eq!(r.ui.station.app.current, current);
    assert!(logged(&r, "waits for the meeting's end"));
    // ⏎ opens the list; ⏎ on a song does not play it; a queues it.
    r.key(KeyCode::Enter);
    assert!(r.ui.studio.music_cursor.is_some());
    let s = r.screen(170, 60);
    assert!(!s.contains("play now"), "{s}");
    r.key(KeyCode::Down);
    r.key(KeyCode::Enter);
    assert_eq!(r.ui.station.app.current, current, "played in the meeting");
    assert!(r.ui.station.app.up_next.is_empty());
    r.key(KeyCode::Char('a'));
    assert_eq!(r.ui.station.app.up_next.len(), 1, "a queues for later");
    // Space gave the music back: the usual keys again.
    let mut sil = r.ui.station.silence().unwrap().clone();
    sil.music_held = false;
    r.ui.station.pin_silence(sil);
    r.key(KeyCode::Esc);
    let s = r.screen(170, 60);
    assert!(s.contains("choose a song"), "{s}");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_station_line_fits_its_panel_drops_the_build_then_wraps() {
    use crate::studio_view::station_rows;
    let parts = || {
        vec![
            ("writer: writing 14:30 WEATHER".to_string(), true),
            ("voice: idle · 3 jingles today".to_string(), true),
            ("player: music · next 14:15 NEWS (ready)".to_string(), true),
            ("build a2ba17e".to_string(), true),
        ]
    };
    let width = |row: &[(String, bool)]| {
        row.iter().map(|p| p.0.width()).sum::<usize>() + 3 * row.len().saturating_sub(1)
    };
    // Room for all: one row, the build too.
    let rows = station_rows(parts(), 200);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].len(), 4);
    // A little short: the build goes first.
    let all = width(&parts());
    let rows = station_rows(parts(), all - 5);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].iter().all(|p| !p.0.starts_with("build")));
    // Narrow: two rows, cut between parts, nothing past the edge.
    let rows = station_rows(parts(), 70);
    assert_eq!(rows.len(), 2, "{rows:?}");
    for row in &rows {
        assert!(width(row) <= 70, "{row:?}");
    }
    assert_eq!(rows[0][0].0, "writer: writing 14:30 WEATHER");
    // Narrower still: what cannot fit ends in "…", never cut silently.
    let rows = station_rows(parts(), 30);
    assert_eq!(rows.len(), 2);
    let last = &rows[1].last().unwrap().0;
    assert!(last.ends_with('…'), "{rows:?}");
    for row in &rows {
        assert!(width(row) <= 30, "{row:?}");
    }
}

#[test]
fn no_setting_speaks_of_manual_mode() {
    for s in crate::player_settings::descriptor().settings {
        assert!(
            !s.help.to_lowercase().contains("manual"),
            "{}: {}",
            s.label,
            s.help
        );
    }
}

#[test]
fn a_after_a_row_click_adds_a_news_slot_not_the_rows_jingle() {
    // The 15:00 station id plays the library's take (voiced).
    let mut r = rig("add-after-click", t(14, 12), |d| {
        let s = d
            .slots
            .iter_mut()
            .find(|s| s.id == "20270108-1500-routine-time_check")
            .unwrap();
        s.segment_id = Some("library/lib-station-id-B".into());
    });
    let ids: Vec<String> = r.day().slots.iter().map(|s| s.id.clone()).collect();
    let id = ids
        .iter()
        .find(|id| r.ui.slot_jingle(id).is_some_and(|j| j.voiced()))
        .cloned()
        .expect("the 15:00 id plays a voiced jingle");
    r.click(Target::RundownRow(format!("slot:{id}")));
    assert!(
        matches!(r.ui.studio.selected, Some(Sel::Jingle(_))),
        "the click selects its jingle in the studio"
    );
    let before = r.day().slots.len();
    r.key(KeyCode::Char('a'));
    let day = r.day();
    assert_eq!(day.slots.len(), before + 1);
    let new = day
        .slots
        .iter()
        .find(|s| !ids.contains(&s.id))
        .expect("the new slot");
    assert_eq!(new.kind, "news", "{new:?}");
    assert!(new.segment_id.is_none(), "no jingle copied: {new:?}");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn q_closes_the_help_list_instead_of_quitting() {
    let mut r = rig("help-q", t(14, 12), |_| {});
    r.key(KeyCode::Char('?'));
    assert!(r.ui.help);
    let outs = r.key(KeyCode::Char('q'));
    assert!(!r.ui.help, "q closed the list");
    assert!(
        !outs
            .iter()
            .any(|o| matches!(o, Out::Music(crate::app::Command::Quit))),
        "q quit with the list up: {outs:?}"
    );
    // With the list closed, q quits.
    let outs = r.key(KeyCode::Char('q'));
    assert!(
        outs.iter()
            .any(|o| matches!(o, Out::Music(crate::app::Command::Quit))),
        "{outs:?}"
    );
    std::fs::remove_dir_all(r.home).unwrap();
}

/// The Host field cycles Hanzō → Gogo → random → Hanzō; random applied:
/// `host_override` = random (the writer draws), the slots the user's host
/// before was pinned to lose that pin, an H pin to someone else stays; the
/// PROGRAMS list shows a random program's hosts.
#[test]
fn the_host_field_offers_random() {
    let mut r = rig("form-random", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Down);
    r.key(KeyCode::Down);
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Host));
    // Gogo for the rest first: her pins.
    r.key(KeyCode::Right);
    r.key(KeyCode::Enter);
    let d = r.day();
    assert_eq!(
        d.program.as_ref().unwrap().host_override.as_deref(),
        Some("kaede")
    );
    let gogo: Vec<String> = d
        .slots
        .iter()
        .filter(|s| s.at > t(14, 12) && s.speaker_pinned == Some(true))
        .map(|s| s.id.clone())
        .collect();
    assert!(gogo.len() > 2, "{gogo:?}");
    // One the user pins to Hanzō with H (by hand, as H does).
    let users = gogo[0].clone();
    assert!(r.ui.station.slots.as_mut().unwrap().edit(|d| {
        let s = d.slots.iter_mut().find(|s| s.id == users).unwrap();
        s.speaker = Some("kenta".into());
        true
    }));
    // Gogo now → random → Hanzō: the cycle; back to random.
    r.key(KeyCode::Right);
    let s = r.screen(170, 60);
    assert!(s.contains("Host      ◀     at random     ▶"), "{s}");
    assert!(s.contains("readers drawn at random for the rest →"), "{s}");
    assert!(s.contains("to draw at random"), "{s}");
    r.key(KeyCode::Right);
    assert!(r.screen(170, 60).contains("Hattori Hanzō"));
    r.key(KeyCode::Left);
    assert_eq!(
        r.ui.studio.program_form.change.host.as_deref(),
        Some("random")
    );
    r.key(KeyCode::Enter);
    let d = r.day();
    let p = d.program.as_ref().unwrap();
    assert_eq!(
        (p.host_override.as_deref(), p.hosts.as_deref()),
        (Some("random"), Some("random"))
    );
    for id in &gogo {
        let s = d.get(id).unwrap();
        if *id == users {
            assert_eq!(
                (s.speaker.as_deref(), s.speaker_pinned),
                (Some("kenta"), Some(true))
            );
        } else {
            assert_eq!(s.speaker_pinned, None, "{id}: the writer may draw it");
        }
    }
    assert!(logged(&r, "Workday: readers drawn at random for the rest:"));
    // On air now: the Host field says random; ▶ goes on to Hanzō.
    let s = r.screen(170, 60);
    assert!(s.contains("Host      ◀     at random     ▶"), "{s}");
    assert!(s.contains("PROGRAM  Workday · Hanzō & Gogo ·"), "{s}");
    r.key(KeyCode::Right);
    assert_eq!(
        r.ui.studio.program_form.change.host.as_deref(),
        Some("kenta")
    );
    // The PROGRAMS list: a program with hosts = random in config.toml.
    let cfg = r.home.join("config.toml");
    std::fs::write(
        &cfg,
        "[[program]]\nname = \"Lucky\"\npreset = \"focus-2h\"\nhosts = \"random\"\n",
    )
    .unwrap();
    let desk = r.ui.station.slots.as_mut().unwrap();
    desk.programs = crate::slots::program::Catalog::load(&cfg);
    assert_eq!(desk.programs.find("Lucky").unwrap().hosts(), "random");
    let s = r.screen(170, 60);
    assert!(s.contains("Hanzō/Gogo · random"), "{s}");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn d_in_a_meeting_removes_it_and_the_program_goes_on() {
    let mut r = rig("meeting-remove", t(14, 12), |_| {});
    in_the_meeting(&mut r);
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    r.ui.studio.row_pick = Some("block:20270108-1400-meeting-5e1f0a2b".into());
    let s = r.screen(170, 60);
    assert!(s.contains(" d remove "), "{s}");
    r.key(KeyCode::Char('d'));
    let d = r.day();
    let b = d.block("20270108-1400-meeting-5e1f0a2b").unwrap();
    assert_eq!((b.state, b.locked), (BlockState::Cancelled, true));
    // No welcome back; the 14:30 news is back to its rules.
    let after = d.get("20270108-1445-reminder-5e1f0a2b-after").unwrap();
    assert_eq!(after.state, crate::slots::SlotState::Skipped);
    assert_eq!(
        d.get("20270108-1430-news").unwrap().state,
        crate::slots::SlotState::Empty
    );
    // The station lets go of the silence: the music plays again.
    let now = std::time::Instant::now();
    let mut outs = r.ui.station.tick(now, t(14, 12));
    outs.extend(
        r.ui.station
            .tick(now + std::time::Duration::from_secs(5), t(14, 12)),
    );
    assert!(r.ui.station.silence().is_none(), "the silence is gone");
    assert!(
        outs.iter()
            .any(|o| matches!(o, Out::Music(crate::app::Command::SetPaused(false)))),
        "the music plays again: {outs:?}"
    );
    let s = r.screen(170, 60);
    assert!(
        !s.lines()
            .any(|l| l.contains("┃ 14:00") && l.contains("Sprint review")),
        "the meeting left the rundown: {s}"
    );
    assert!(
        logged(&r, "removed: the program goes on from now"),
        "the LOG says so"
    );
    std::fs::remove_dir_all(r.home).unwrap();
}
