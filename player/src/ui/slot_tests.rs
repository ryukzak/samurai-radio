//! The RUNDOWN panel on a pinned day (Friday 18 Dec, 14:11 local): the
//! 170 x 60 and 80 x 30 screens as golden files (tests/snapshots/
//! ui-slots-*.txt, `UPDATE_SNAPSHOTS=1` rewrites them), and every slot key
//! and click changing the day file as docs/slots-design.md 7.2 says.

use std::sync::Arc;

use chrono::{DateTime, Local, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use unicode_width::UnicodeWidthStr;

use super::*;
use crate::clock::FixedClock;
use crate::jobs::Jobs;
use crate::slots::tests::{friday, local_at};
use crate::slots::{
    Anchor, AnchorKind, ClockConfig, DayFile, Desk, Hardness, Origin, Reason, Slot, SlotState,
};

pub(super) fn t(h: u32, m: u32) -> DateTime<Utc> {
    local_at(friday(), h, m)
}

const LIB: &str = "library/lib-station-id-B";

/// A day like the contract fixture, in local time.
fn day() -> DayFile {
    let mut d = ClockConfig::default().expand(friday());
    for s in d.slots.iter_mut().filter(|s| s.at < t(13, 0)) {
        match s.kind.as_str() {
            "news" => {
                s.state = SlotState::Skipped;
                s.reason = Some(Reason::NothingNew);
            }
            _ if s.routine.as_deref() == Some("weather") => {
                s.state = SlotState::Skipped;
                s.reason = Some(Reason::NothingChanged);
            }
            _ => {
                s.state = SlotState::Aired;
                s.aired_at = Some(s.at + chrono::TimeDelta::minutes(2));
                s.segment_id = Some(LIB.into());
            }
        }
    }
    let set = |d: &mut DayFile, id: &str, f: &dyn Fn(&mut Slot)| {
        f(d.get_mut(id).unwrap_or_else(|| panic!("{id}")))
    };
    set(&mut d, "20261218-1300-routine-time_check", &|s| {
        s.state = SlotState::Aired;
        s.aired_at = Some(t(13, 3));
        s.segment_id = Some(LIB.into());
        s.headline = Some("One o'clock, Samurai Radio".into());
    });
    set(&mut d, "20261218-1315-news", &|s| {
        s.state = SlotState::Skipped;
        s.reason = Some(Reason::NewsGap);
        s.note = Some("merge news at 13:12".into());
    });
    set(&mut d, "20261218-1330-routine-weather", &|s| {
        s.state = SlotState::Skipped;
        s.reason = Some(Reason::NothingChanged);
    });
    set(&mut d, "20261218-1345-news", &|s| {
        s.state = SlotState::Missed;
        s.reason = Some(Reason::Late);
        s.headline = Some("codegen 0.9 released; sansara CI back to green".into());
    });
    set(&mut d, "20261218-1400-routine-time_check", &|s| {
        s.state = SlotState::Aired;
        s.aired_at = Some(t(14, 4));
        s.segment_id = Some(LIB.into());
    });
    set(&mut d, "20261218-1415-news", &|s| {
        s.state = SlotState::Ready;
        s.segment_id = Some(LIB.into());
        s.headline = Some("codegen 0.9 released; sansara CI back to green".into());
    });
    set(&mut d, "20261218-1430-routine-weather", &|s| {
        s.state = SlotState::Writing;
        s.headline = Some("sansara: 2 red runs since 13:30".into());
    });
    set(&mut d, "20261218-1445-news", &|s| {
        s.state = SlotState::Voicing;
        s.script_id = Some("d-1218-1412-codegen-docs-v2".into());
        s.headline = Some("codegen docs site (edited)".into());
        s.locked = true;
    });
    let mut merge = Slot::new(
        "20261218-1312-merge-4ddebbf".into(),
        t(13, 12),
        "news",
        Hardness::Hard,
        Origin::Merge,
    );
    merge.state = SlotState::Aired;
    merge.aired_at = Some(t(13, 12));
    merge.segment_id = Some("git-merge-4ddebbf1".into());
    merge.headline = Some("Merged: p-lane airing state machine".into());
    let mut migrated = Slot::new(
        "20261218-1418-migrated-3".into(),
        t(14, 18),
        "routine",
        Hardness::Soft,
        Origin::Migrated,
    );
    migrated.routine = Some("station_id".into());
    migrated.window_minutes = Some(1440);
    migrated.anchor = Some(Anchor {
        kind: AnchorKind::AfterTrack,
        url: None,
        label: None,
    });
    migrated.state = SlotState::Ready;
    migrated.segment_id = Some(LIB.into());
    migrated.headline = Some("Station id (was: after this track)".into());
    migrated.locked = true;
    let mut reminder = Slot::new(
        "20261218-1425-reminder-a1b2c3d4".into(),
        t(14, 25),
        "routine",
        Hardness::Hard,
        Origin::Reminder,
    );
    reminder.routine = Some("reminder".into());
    reminder.state = SlotState::Voicing;
    reminder.script_id = Some("reminder-fixture-standup-1430".into());
    reminder.headline = Some("Daily stand-up at 14:30, Kyoto room".into());
    let mut user = Slot::new(
        "20261218-1440-user-1".into(),
        t(14, 40),
        "news",
        Hardness::Soft,
        Origin::User,
    );
    user.window_minutes = Some(20);
    user.state = SlotState::Planned;
    user.brief = Some("Say happy birthday to Kostya from the whole team.".into());
    user.headline = Some("Birthday shout-out".into());
    d.slots.extend([merge, migrated, reminder, user]);
    d.sort();
    d
}

pub(super) struct Rig {
    pub(super) ui: Ui,
    pub(super) home: std::path::PathBuf,
    pub(super) t: Instant,
}

pub(super) fn rig(name: &str) -> Rig {
    let (home, dirs) = crate::jingles::tests::seed(&format!("ui-slots-{name}"));
    let path = crate::slots::store::path(&dirs.state, friday());
    let made = day();
    crate::slots::store::update(&path, || made, |_| false).unwrap();
    let clock = FixedClock(t(14, 11));
    let mut station = crate::compact_view::tests::station_of(crate::compact_view::tests::app());
    station.dirs = dirs.clone();
    let station = station.with_slots(
        Desk::new(dirs.state.clone(), ClockConfig::default()),
        None,
        clock.0,
    );
    let studio = Studio::new(
        dirs.clone(),
        Jobs::new(home.join("logs"), dirs.scripts.clone()),
        None,
    );
    let form = crate::form::tests::form_in(&home);
    let (tx, _rx) = std::sync::mpsc::channel();
    let ui = Ui::new(station, studio, form, (170, 60), tx).with_clock(Arc::new(clock));
    Rig {
        ui,
        home,
        t: Instant::now(),
    }
}

impl Rig {
    pub(super) fn screen(&mut self, w: u16, h: u16) -> String {
        self.ui.size = (w, h);
        // The LOG's times: the pinned clock's.
        for line in self.ui.station.log_lines.iter_mut() {
            line.0 = t(14, 11).with_timezone(&Local);
        }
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
        self.key_with(code, KeyModifiers::NONE)
    }

    fn key_with(&mut self, code: KeyCode, mods: KeyModifiers) -> Vec<Out> {
        let outs = self.ui.key(code, mods, None);
        self.screen(170, 60);
        outs
    }

    pub(super) fn slot(&self, id: &str) -> Slot {
        // From disk: what the writer would read.
        let path = self.ui.station.slots.as_ref().unwrap().path.clone();
        crate::slots::store::read(&path)
            .unwrap()
            .unwrap()
            .get(id)
            .unwrap()
            .clone()
    }

    pub(super) fn click(&mut self, target: &Target, double: bool) -> Vec<Out> {
        self.screen(170, 60);
        let r = self
            .ui
            .hits
            .find(target)
            .unwrap_or_else(|| panic!("no {target:?} on screen"));
        let ev = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        self.t += Duration::from_secs(2);
        let mut outs = self.ui.mouse(ev, None, self.t);
        if double {
            self.t += Duration::from_millis(100);
            outs.extend(self.ui.mouse(ev, None, self.t));
        }
        outs
    }
}

#[test]
fn schedule_snapshots_at_170x60_and_80x30() {
    for (w, h) in [(170u16, 60u16), (80, 30)] {
        let mut r = rig(&format!("snap-{w}"));
        let screen = r.screen(w, h);
        assert_eq!(screen, r.screen(w, h), "the same twice");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/snapshots/ui-slots-{w}x{h}.txt"));
        if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
            std::fs::write(&path, &screen).unwrap();
        }
        let want = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (UPDATE_SNAPSHOTS=1 writes it)", path.display()));
        assert!(
            screen == want,
            "{w}x{h} differs from {}:\n{screen}",
            path.display()
        );
        std::fs::remove_dir_all(r.home).unwrap();
    }
}

#[test]
fn the_schedule_panel_shows_slots_music_and_now() {
    let mut r = rig("panel");
    let s = r.screen(170, 60);
    print!("{}", s.lines().take(46).collect::<Vec<_>>().join("\n"));
    println!();
    for part in [
        "RUNDOWN · Fri 18 Dec · clock 09-18 · lead 45 min",
        "PROGRAM  none on air · p to start one",
        "13:12 ✓ NEWS     Merged: p-lane airing state machine",
        "13:15 – NEWS     skipped: news gap (merge news at 13:12)",
        "13:45 ✗ NEWS     missed: late",
        "── now 14:11 ─",
        // Music is a time interval: until the next jingle.
        "▸14:11 ▶ music    4 min more · until 14:15",
        "14:15 ● NEWS     codegen 0.9 released; sansara CI back to green",
        "14:15 ♪ music    3 min · until 14:18",
        "14:18 ● ID       Station id (was: after this track)",
        "14:25 ◐ REMIND   Daily stand-up at 14:30, Kyoto room",
        "14:30 ◐ WEATHER  sansara: 2 red runs since 13:30",
        "14:40 ○ NEWS     Birthday shout-out",
        "14:45 ◐ NEWS     codegen docs site (edited)",
        // DETAIL: the music on now (the picked row).
        "MUSIC · on air now",
        "next 14:15  NEWS  ready",
        "writer: writing 14:30 WEATHER",
        "↑/↓ pick  b breaking  B source  p program",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    assert!(!s.contains("TIMELINE"), "the RUNDOWN took its place");
    // The picked slot's DETAIL: its state, how it airs, its actions.
    r.ui.studio.slot_pick = Some("20261218-1415-news".into());
    let s = r.screen(170, 60);
    for part in [
        "▸14:15 ● NEWS",
        "NEWS · 14:15 · program clock   ● ready",
        "14:15  AIR      soft until 14:30 · over the mix",
        "⏎ air now ─ o listen ─ r write again ─ e edit ─ t time ─ d drop",
    ] {
        assert!(s.contains(part), "missing `{part}`:\n{s}");
    }
    r.ui.studio.slot_pick = Some("20261218-1445-news".into());
    let s = r.screen(170, 60);
    assert!(
        s.contains("NEWS · 14:45 · program clock   ◐ voicing…"),
        "{s}"
    );
    std::fs::remove_dir_all(r.home).unwrap();
}

/// The RUNDOWN row drawn picked (`▸hh:mm`), on the wide screen.
fn picked_row(r: &mut Rig) -> String {
    let screen = r.screen(170, 60);
    let picked = |l: &str| {
        let i = l.find('▸')?;
        let after: Vec<char> = l[i..].chars().skip(1).take(5).collect();
        (after.len() == 5 && after[2] == ':' && after[0].is_ascii_digit())
            .then(|| l[i..].to_string())
    };
    screen.lines().find_map(picked).unwrap_or_default()
}

#[test]
fn slot_keys_change_the_day_file() {
    let mut r = rig("keys");
    r.screen(170, 60);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), None);
    assert!(
        picked_row(&mut r).contains("14:11 ▶ music"),
        "the music on now is picked at first: {}",
        picked_row(&mut r)
    );
    // ↓ goes row by row: the next slot, its music, the slot after.
    r.key(KeyCode::Down);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some("20261218-1415-news"));
    assert!(
        picked_row(&mut r).contains("14:15 ● NEWS"),
        "{}",
        picked_row(&mut r)
    );
    r.key(KeyCode::Down);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), None, "a music row");
    r.key(KeyCode::Down);
    assert_eq!(
        r.ui.studio.slot_pick.as_deref(),
        Some("20261218-1418-migrated-3")
    );
    assert!(
        picked_row(&mut r).contains("14:18"),
        "{}",
        picked_row(&mut r)
    );
    r.key(KeyCode::Up);
    r.key(KeyCode::Up);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some("20261218-1415-news"));
    let id = "20261218-1415-news";
    // d drops (skipped, reason user), d again un-skips (ready again).
    r.key(KeyCode::Char('d'));
    assert_eq!(
        (r.slot(id).state, r.slot(id).reason),
        (SlotState::Skipped, Some(Reason::User))
    );
    r.key(KeyCode::Char('d'));
    assert_eq!(r.slot(id).state, SlotState::Ready);
    // t: ↓ +5, shift+↑ -1, enter: moved 4 min; the id stays.
    r.key(KeyCode::Char('t'));
    // The LOG says the move's keys.
    assert!(
        r.screen(170, 60)
            .contains("move: ↑/↓ ±5 min, shift ±1 min, enter done, esc cancel")
    );
    r.key(KeyCode::Down);
    r.key_with(KeyCode::Up, KeyModifiers::SHIFT);
    r.key(KeyCode::Enter);
    assert_eq!(r.slot(id).at, t(14, 19));
    // m then esc: back where it was.
    r.key(KeyCode::Char('t'));
    r.key(KeyCode::Down);
    r.key(KeyCode::Down);
    r.key(KeyCode::Esc);
    assert_eq!(r.slot(id).at, t(14, 19));
    // a: a user slot 5 min after the picked one.
    r.key(KeyCode::Char('a'));
    let user = r.ui.studio.slot_pick.clone().unwrap();
    println!("  a made {user}");
    assert_eq!(r.slot(&user).at, t(14, 24));
    assert_eq!(
        (r.slot(&user).origin, r.slot(&user).state),
        (Origin::User, SlotState::Empty)
    );
    // X on a user slot deletes it.
    r.key(KeyCode::Char('d'));
    assert!(r.ui.station.slots.as_ref().unwrap().slot(&user).is_none());
    // Enter on the ready 14:15 slot: armed to air now, whatever the mode.
    r.ui.studio.slot_pick = Some(id.into());
    r.key(KeyCode::Enter);
    let desk = r.ui.station.slots.as_ref().unwrap();
    assert!(desk.air_soon.contains(id));
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn f_runs_the_writer_plan_for_the_slot() {
    let mut r = rig("fill");
    let bin = r.home.join("fake-writer.sh");
    let args = r.home.join("args.txt");
    std::fs::write(
        &bin,
        format!("#!/bin/sh\necho \"$@\" > {}\n", args.display()),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    r.ui.studio.jobs.bins.insert("writer", bin);
    r.ui.studio.slot_pick = Some("20261218-1500-routine-time_check".into());
    r.key(KeyCode::Char('r'));
    let done = (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        r.ui.studio.tick(&mut r.ui.station, Instant::now());
        args.exists() && !r.ui.studio.jobs.any_running()
    });
    assert!(done, "{:?}", r.ui.station.log_lines);
    let said = std::fs::read_to_string(&args).unwrap();
    println!("  writer ran: radio-writer {}", said.trim());
    assert_eq!(
        said.trim(),
        "plan --slot 20261218-1500-routine-time_check --json-progress"
    );
    // r on a written slot: --regenerate (the stub writer leaves it empty, so
    // its written-again path is pressed directly).
    let _ = r.ui.schedule_key(KeyCode::Char('R'), KeyModifiers::NONE);
    let done = (0..200).any(|_| {
        std::thread::sleep(Duration::from_millis(20));
        r.ui.studio.tick(&mut r.ui.station, Instant::now());
        !r.ui.studio.jobs.any_running()
            && std::fs::read_to_string(&args)
                .unwrap()
                .contains("--regenerate")
    });
    assert!(done);
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn clicks_pick_a_slot_and_a_double_click_airs_it() {
    let mut r = rig("mouse");
    let id = "20261218-1418-migrated-3".to_string();
    // The day view's rows: `slot:<id>`.
    let row = format!("slot:{id}");
    r.click(&Target::RundownRow(row.clone()), false);
    assert_eq!(r.ui.studio.slot_pick.as_deref(), Some(id.as_str()));
    assert_eq!(r.ui.studio.focus, Focus::Timeline);
    r.click(&Target::RundownRow(row.clone()), true);
    assert!(
        r.ui.station.slots.as_ref().unwrap().air_soon.contains(&id),
        "double-click airs it"
    );
    // The wheel scrolls the panel.
    r.screen(170, 60);
    let rect = r.ui.hits.find(&Target::RundownRow(row.clone())).unwrap();
    let ev = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    };
    r.ui.mouse(ev, None, Instant::now());
    assert_eq!(r.ui.studio.timeline_scroll, 2);
    std::fs::remove_dir_all(r.home).unwrap();
}
