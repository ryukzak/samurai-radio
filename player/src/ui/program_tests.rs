//! Programs on the screen (docs/rundown-design.md P7.4, P8): the contract
//! fixture day (a Friday Workday at 14:12, inside the Sprint review) as
//! 170 x 60 and 80 x 30 golden files (tests/snapshots/ui-program-*.txt,
//! `UPDATE_SNAPSHOTS=1` rewrites them); the picker's keys (start now,
//! the switch confirm, S writing `auto` in config.toml, x); E / > / C on
//! the RUNDOWN.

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
        "ON AIR: Workday · Afternoon · until 17:00",
        "■ MEETING Sprint review · until 14:45",
        "talk 0:00/4:00 this hour",
        "── now 14:12 · silence · music paused at 23:10",
        "RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 · talk cap 4 min/h",
        "── Afternoon 13:30–17:00 · news :30 · weather 15:00",
        "┌ 14:00–14:45 MEETING Sprint review · silence · active",
        "│ 14:00 – ROUTINE·time_check held: meeting",
        "│ 14:07 ● NEWS HARD merge ready · Merged: program presets contract",
        "└ 14:45 ● ROUTINE·meeting_after HARD reminder ready",
        "┌ 16:30–16:50 MEETING a meeting · silence · upcoming",
        "■ SILENCE · Sprint review 14:00–14:45 · 12/45 min · paused at 23:10",
        "14:45 welcome back (ready) → music → 1 held · E end  > +5  C cancel",
        "on a MEETING: E end now > extend C cancel silence   P programs",
        "–skipped/held",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    // The ribbon: meetings █, lunch ░, now ▲.
    let ribbon = s
        .lines()
        .find(|l| l.contains(" 09 ") && l.contains('▲'))
        .unwrap();
    assert!(ribbon.contains('█') && ribbon.contains('░'), "{ribbon}");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_picker_starts_switches_schedules_and_stops() {
    let mut r = rig("picker", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    let s = r.screen(170, 60);
    println!("{s}");
    for part in [
        "PROGRAMS",
        "ON AIR  Workday · started 09:00 (picked here) · ends 18:00 · now: Afternoon until 17:00",
        "2h focus",
        "4h half day",
        "▸ Workday",
        "09:00–18:00",
        ":15 :45 / :30",
        "MEETING a meeting 16:30–16:50 · silence · reminder 16:25 · welcome back 16:50",
        "Enter start now (ends 18:00)",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    // ↑ to 6h, Enter: asks first (Workday is on air), Enter again switches.
    r.key(KeyCode::Up);
    r.key(KeyCode::Enter);
    assert!(
        r.screen(170, 60)
            .contains("Enter again: stop Workday and start 6h")
    );
    assert_eq!(r.day().program.unwrap().name, "Workday");
    r.key(KeyCode::Enter);
    assert!(r.ui.programs.is_none(), "closed");
    let d = r.day();
    let p = d.program.as_ref().unwrap();
    assert_eq!(p.name, "6h");
    assert_eq!(p.started_at, t(14, 12));
    assert!(d.get("20270108-1412-routine-sign_on").is_some());
    assert!(
        d.blocks
            .iter()
            .filter(|b| b.id.contains("meeting") && b.starts_at > t(14, 12))
            .all(|b| b.state == BlockState::Cancelled),
        "the old program's future meetings went with it"
    );
    // S on Workday: a [[program]] with auto = true in config.toml.
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Down);
    r.key(KeyCode::Char('S'));
    let text = std::fs::read_to_string(r.home.join("config.toml")).unwrap();
    println!("{text}");
    let c = Catalog::from_text(&text);
    let w = c.user.iter().find(|p| p.name() == "Workday").unwrap();
    assert!(w.auto() && w.preset.as_deref() == Some("workday"));
    assert!(
        r.screen(170, 60)
            .contains("Workday starts by itself at 09:00")
    );
    // S on a "now" preset says why not.
    r.key(KeyCode::Home);
    r.ui.programs.as_mut().unwrap().pick = 0;
    r.key(KeyCode::Char('S'));
    assert!(r.screen(170, 60).contains("2h focus starts \"now\""));
    // x stops the program on air.
    r.key(KeyCode::Char('x'));
    let d = r.day();
    assert!(d.program.as_ref().unwrap().stopped_at.is_some());
    assert!(r.ui.programs.is_none());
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
        cursor: 1,
        duration: 2,
        info: Some(
            serde_json::json!({"line": "breaking news: samurai-radio (auto)", "how": "auto", "repo": "samurai-radio", "why": "auto: last activity 16:02 in ~/src/samurai-radio", "window_minutes": 30}),
        ),
        error: None,
    });
    shot(&mut r, "W: breaking news source");
    std::fs::write(&out, text).unwrap();
}

#[test]
fn b_adds_a_hard_breaking_slot_three_minutes_ahead_and_writes_it() {
    let mut r = rig("breaking-b", t(14, 50), |_| {});
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    r.key(KeyCode::Char('b'));
    let day = r.day();
    let s = day
        .slots
        .iter()
        .find(|s| s.kind == "breaking" && s.origin == crate::slots::Origin::User)
        .expect("a breaking slot");
    assert_eq!(s.at, t(14, 52));
    assert_eq!(s.hardness, crate::slots::Hardness::Hard);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(s.id.as_str()));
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

#[test]
fn plus_and_minus_move_the_end_of_the_program_on_air() {
    use crate::slots::SlotState::{Empty, Ready};
    let mut r = rig("rest-end", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    let s = r.screen(170, 60);
    println!("{s}");
    for part in [
        "THE REST OF TODAY'S PROGRAM",
        "until 18:00 (3 h 48 min more)",
        "news every 60 min (:30)",
        "read by Hanzō",
        "+/- end  n news  h host",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    r.key(KeyCode::Char('+'));
    assert!(logged(
        &r,
        "Workday runs until 19:00 now (+1 h): 4 slot(s) added, 1 dropped"
    ));
    let d = r.day();
    assert_eq!(d.program.as_ref().unwrap().ends_at, t(19, 0));
    assert_eq!(state_of(&d, "20270108-1900-routine-sign_off"), Some(Empty));
    assert_eq!(
        state_of(&d, "20270108-1800-routine-sign_off"),
        None,
        "moved"
    );
    assert_eq!(
        state_of(&d, "20270108-1800-routine-time_check"),
        Some(Empty)
    );
    assert_eq!(state_of(&d, "20270108-1815-news"), Some(Empty));
    assert!(r.screen(170, 60).contains("until 19:00 (4 h 48 min more)"));
    // Two hours earlier: 17:00; what was past it goes, one-offs stay.
    r.key(KeyCode::Char('-'));
    r.key(KeyCode::Char('-'));
    let d = r.day();
    assert_eq!(d.program.as_ref().unwrap().ends_at, t(17, 0));
    assert_eq!(state_of(&d, "20270108-1700-routine-sign_off"), Some(Empty));
    for gone in [
        "20270108-1900-routine-sign_off",
        "20270108-1715-news",
        "20270108-1745-news",
        "20270108-1700-routine-time_check",
    ] {
        assert_eq!(state_of(&d, gone), None, "{gone}");
    }
    assert_eq!(
        state_of(&d, "20270108-1445-reminder-5e1f0a2b-after"),
        Some(Ready)
    );
    assert_eq!(
        state_of(&d, "20270108-1330-news"),
        Some(crate::slots::SlotState::Aired)
    );
    // Never earlier than 30 min from now.
    for _ in 0..3 {
        r.key(KeyCode::Char('-'));
    }
    assert_eq!(r.day().program.unwrap().ends_at, t(14, 42));
    r.key(KeyCode::Char('-'));
    assert_eq!(r.day().program.unwrap().ends_at, t(14, 42));
    assert!(
        r.screen(170, 60)
            .contains("not earlier than 30 min from now")
    );
    let text = std::fs::read_to_string(r.home.join("config.toml")).unwrap_or_default();
    assert!(!text.contains("[[program]]"), "config.toml untouched");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn n_moves_the_news_of_the_future_slots_only() {
    use crate::slots::SlotState::{Aired, Empty, Ready, Skipped};
    let mut r = rig("rest-news", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Char('n'));
    assert!(logged(&r, "no news for the rest of Workday"));
    let d = r.day();
    for id in ["20270108-1530-news", "20270108-1715-news"] {
        let s = d.get(id).unwrap();
        assert_eq!(
            (s.state, s.reason, s.note.as_deref()),
            (
                Skipped,
                Some(crate::slots::Reason::Superseded),
                Some("no news")
            )
        );
    }
    assert_eq!(
        state_of(&d, "20270108-1330-news"),
        Some(Aired),
        "the past stays"
    );
    r.key(KeyCode::Char('n'));
    assert!(logged(
        &r,
        "news every 15 min (:15 :30 :45) for the rest of Workday"
    ));
    let d = r.day();
    for id in [
        "20270108-1415-news",
        "20270108-1515-news",
        "20270108-1530-news",
        "20270108-1545-news",
        "20270108-1615-news",
    ] {
        assert_eq!(state_of(&d, id), Some(Empty), "{id}");
    }
    // A written one at a time the next grid keeps stays as it is.
    let desk = r.ui.station.slots.as_mut().unwrap();
    desk.edit(|d| {
        let s = d.get_mut("20270108-1615-news").unwrap();
        s.state = Ready;
        s.script_id = Some("news-1615".into());
        true
    });
    r.key(KeyCode::Char('n'));
    let d = r.day();
    assert_eq!(state_of(&d, "20270108-1615-news"), Some(Ready));
    assert_eq!(state_of(&d, "20270108-1545-news"), Some(Empty));
    assert_eq!(state_of(&d, "20270108-1530-news"), Some(Skipped));
    assert!(
        r.screen(170, 60)
            .contains("news every 30 min (:15 :45) · n: every 15, 30, 60 min, none")
    );
    // Kept in the day file's program, where the writer plans by it; a
    // later + keeps it.
    assert_eq!(r.day().program.unwrap().news_every, Some(30));
    r.key(KeyCode::Char('+'));
    let d = r.day();
    assert_eq!(d.program.as_ref().unwrap().news_every, Some(30));
    assert_eq!(state_of(&d, "20270108-1845-news"), Some(Empty));
    assert!(!r.home.join("state/program-rest.json").exists());
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn h_gives_the_unwritten_rest_to_the_next_host() {
    let mut r = rig("rest-host", t(14, 12), |d| {
        d.get_mut("20270108-1445-reminder-5e1f0a2b-after")
            .unwrap()
            .speaker = Some("kenta".into());
    });
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Char('h'));
    assert!(logged(
        &r,
        "Gogo reads the rest of Workday: 11 jingle(s) to write; 1 ready jingle(s) keep their reader; r rewrites one"
    ));
    let d = r.day();
    for id in ["20270108-1500-routine-time_check", "20270108-1530-news"] {
        let s = d.get(id).unwrap();
        assert_eq!(
            (s.speaker.as_deref(), s.speaker_pinned),
            (Some("kaede"), Some(true)),
            "{id}"
        );
    }
    let ready = d.get("20270108-1445-reminder-5e1f0a2b-after").unwrap();
    assert_eq!(ready.speaker.as_deref(), Some("kenta"), "written: keeps it");
    assert!(r.screen(170, 60).contains("read by Gogo"));
    let p = d.program.as_ref().unwrap();
    assert_eq!(
        (
            p.host_override.as_deref(),
            p.hosts.as_deref(),
            p.host.as_deref()
        ),
        (Some("kaede"), Some("one"), Some("kaede")),
        "kept in the day file's program for the writer"
    );
    // A later + keeps the host on the new slots.
    r.key(KeyCode::Char('+'));
    let d = r.day();
    let off = d.get("20270108-1900-routine-sign_off").unwrap();
    assert_eq!(off.speaker.as_deref(), Some("kaede"));
    assert_eq!(
        d.program.as_ref().unwrap().host_override.as_deref(),
        Some("kaede")
    );
    // A restart reads it back from the day file.
    let mut desk = Desk::new(r.home.join("state"), ClockConfig::default());
    desk.refresh(t(14, 13));
    assert_eq!(
        desk.hosts_at(t(15, 0)),
        Some(("one".to_string(), Some("kaede".to_string())))
    );
    std::fs::remove_dir_all(r.home).unwrap();
}
