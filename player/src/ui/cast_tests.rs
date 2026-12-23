//! The cast on screen (docs/cast-design.md 9): the contract's pending
//! cast day (a Monday Workday, by_daypart, at 10:05) as a 170 x 60
//! golden (tests/snapshots/ui-cast-170x60.txt, `UPDATE_SNAPSHOTS=1`
//! rewrites it); speaker chips, hand-off arrows, the pin, the duet label,
//! the header's hosts; NOW's name following a duet's line times; `H` on
//! each kind of slot (the day file and the `plan` commands it asks for);
//! the dangling take (6.3); `H` in the Programs picker.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use unicode_width::UnicodeWidthStr;

use super::*;
use crate::clock::FixedClock;
use crate::jobs::Jobs;
use crate::slots::tests::local_at;
use crate::slots::{ClockConfig, DayFile, Desk, Slot, SlotState};

const SIGN_ON: &str = "20270111-0900-routine-sign_on";
const NEWS_0945: &str = "20270111-0945-news";
const TIME_1000: &str = "20270111-1000-routine-time_check";
const NEWS_1015: &str = "20270111-1015-news";
const NEWS_1045: &str = "20270111-1045-news";
const RETRO: &str = "20270111-1730-retro";

fn monday() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 11).unwrap()
}

fn t(h: u32, m: u32) -> DateTime<Utc> {
    local_at(monday(), h, m)
}

fn pending(rel: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../contracts/fixtures/pending")
        .join(rel)
}

/// The fixture's wall times (UTC+1) as this machine's local wall times.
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

fn cast_day() -> DayFile {
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(pending("state/slots-2027-01-11.json")).unwrap())
            .unwrap();
    shift(&mut v);
    serde_json::from_value(v).unwrap()
}

struct Rig {
    ui: Ui,
    home: std::path::PathBuf,
    args: std::path::PathBuf,
}

/// The fixture's cast as the default cast now stands: the same ids, voices
/// and styles, the default names (Hattori Hanzō, Gogo Yubari).
fn default_names(cast: &str) -> String {
    cast.replace("Kenta Ikazuchi", "Hattori Hanzō")
        .replace("call = \"Kenta\"", "call = \"Hanzō\"")
        .replace("Кента Икадзути", "Хаттори Хандзо")
        .replace("teases Kenta", "teases Hanzō")
        .replace("Kaede Yūgure", "Gogo Yubari")
        .replace("call = \"Kaede\"", "call = \"Gogo\"")
        .replace("Каэдэ Югурэ", "Гого Юбари")
}

fn rig(name: &str, at: DateTime<Utc>, edit: impl FnOnce(&mut DayFile)) -> Rig {
    let (home, dirs) = crate::jingles::tests::seed(&format!("ui-cast-{name}"));
    let path = crate::slots::store::path(&dirs.state, monday());
    let mut made = cast_day();
    edit(&mut made);
    crate::slots::store::update(&path, || made, |_| false).unwrap();
    let config = home.join("config.toml");
    // The fixture's cast (contracts v1) with today's default names.
    let fixture = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/config/cast.toml"),
    )
    .unwrap();
    std::fs::write(&config, default_names(&fixture)).unwrap();
    let clock = FixedClock(at);
    let mut station = crate::compact_view::tests::station_of(crate::compact_view::tests::app());
    station.dirs = dirs.clone();
    let mut desk = Desk::new(dirs.state.clone(), ClockConfig::default());
    desk.programs = crate::slots::program::Catalog::load(&config);
    desk.cast = crate::cast::Cast::load(&config);
    desk.config_path = Some(config);
    let station = station.with_slots(desk, None, clock.0);
    let mut studio = Studio::new(
        dirs.clone(),
        Jobs::new(home.join("logs"), dirs.scripts.clone()),
        None,
    );
    // A stand-in writer: every `plan` it is asked for, one per line.
    let bin = home.join("fake-writer.sh");
    let args = home.join("args.txt");
    std::fs::write(
        &bin,
        format!("#!/bin/sh\necho \"$@\" >> {}\n", args.display()),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    studio.jobs.bins.insert("writer", bin);
    let form = crate::form::tests::form_in(&home);
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut ui = Ui::new(station, studio, form, (170, 60), tx).with_clock(Arc::new(clock));
    ui.studio.focus = crate::studio::Focus::Timeline;
    Rig { ui, home, args }
}

impl Rig {
    fn screen(&mut self, w: u16, h: u16) -> String {
        self.ui.size = (w, h);
        for line in self.ui.station.log_lines.iter_mut() {
            line.0 = t(10, 5).with_timezone(&Local);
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

    fn key(&mut self, code: KeyCode) {
        self.ui.key(code, KeyModifiers::NONE, None);
        self.screen(170, 60);
    }

    fn h_on(&mut self, id: &str) {
        self.ui.studio.slot_pick = Some(id.into());
        // The pick of the rundown, as a click on the row makes it.
        self.ui.studio.row_pick = Some(format!("slot:{id}"));
        self.key(KeyCode::Char('h'));
    }

    fn slot(&self, id: &str) -> Slot {
        let path = self.ui.station.slots.as_ref().unwrap().path.clone();
        crate::slots::store::read(&path)
            .unwrap()
            .unwrap()
            .get(id)
            .unwrap()
            .clone()
    }

    /// The `plan` commands the writer was asked for, sorted (they run in
    /// parallel), once every job is done.
    fn plans(&mut self, n: usize) -> Vec<String> {
        let done = (0..250).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            self.ui.studio.tick(&mut self.ui.station, Instant::now());
            !self.ui.studio.jobs.any_running()
                && std::fs::read_to_string(&self.args).is_ok_and(|a| a.lines().count() >= n)
        });
        if n == 0 {
            assert!(!self.args.exists(), "no plan expected");
            return vec![];
        }
        assert!(done, "{:?}", self.ui.station.log_lines);
        let mut v: Vec<String> = std::fs::read_to_string(&self.args)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        v.sort();
        v
    }

    /// The day file on disk passes the contract: its cast rules in Rust
    /// (cohost is not the speaker; a hand-off goes to a later slot of the
    /// file read by the other host), and contracts/validate.py when
    /// python3 + jsonschema are there.
    fn valid(&self) {
        let path = self.ui.station.slots.as_ref().unwrap().path.clone();
        let d = crate::slots::store::read(&path).unwrap().unwrap();
        for s in &d.slots {
            if s.cohost.is_some() {
                assert_ne!(s.cohost, s.speaker, "slot {}: cohost equals speaker", s.id);
            }
            let Some(h) = &s.handoff_to else { continue };
            let t = d
                .get(h)
                .unwrap_or_else(|| panic!("slot {}: handoff_to {h} is not in the file", s.id));
            assert!(t.at > s.at, "slot {}: handoff_to {h} is not later", s.id);
            assert_ne!(
                t.speaker, s.speaker,
                "slot {}: handoff_to {h} has the same speaker",
                s.id
            );
        }
        let validate =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/validate.py");
        if let Ok(out) = std::process::Command::new("python3")
            .arg(&validate)
            .arg(path.parent().unwrap())
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout).to_string()
                + &String::from_utf8_lossy(&out.stderr);
            if !text.contains("No module named") {
                assert!(out.status.success(), "{text}");
            }
        }
    }

    fn said(&self) -> String {
        self.ui
            .station
            .log_lines
            .back()
            .map(|l| l.1.clone())
            .unwrap_or_default()
    }

    fn done(self) {
        std::fs::remove_dir_all(self.home).unwrap();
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

fn row<'a>(screen: &'a str, hhmm: &str) -> &'a str {
    screen
        .lines()
        .find(|l| l.contains(&format!("┃ {hhmm} ")) || l.contains(&format!("┃▸{hhmm} ")))
        .unwrap_or_else(|| panic!("no {hhmm} row in\n{screen}"))
}

#[test]
fn the_cast_day_survives_a_read_modify_write_with_every_cast_field() {
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(pending("state/slots-2027-01-11.json")).unwrap())
            .unwrap();
    let day: DayFile = serde_json::from_value(raw.clone()).unwrap();
    let mut want = raw.clone();
    // An empty `blocks` is not written back (the same day).
    want.as_object_mut().unwrap().remove("blocks");
    assert_eq!(serde_json::to_value(&day).unwrap(), want);
    let s = day.get(NEWS_0945).unwrap();
    assert_eq!(s.speaker.as_deref(), Some("kenta"));
    assert_eq!(s.handoff_to.as_deref(), Some(TIME_1000));
    assert_eq!(day.get(NEWS_1045).unwrap().speaker_pinned, Some(true));
    assert_eq!(day.get(RETRO).unwrap().cohost.as_deref(), Some("kaede"));
    let p = day.program.as_ref().unwrap();
    assert_eq!(p.hosts.as_deref(), Some("by_daypart"));
    assert_eq!(p.dayparts[0].hosts.as_deref(), Some("alternate"));
    // The strict readers take the cast segments and scripts.
    for f in ["fx-013-handoff-news", "fx-014-retro-duet"] {
        let seg: crate::segments::Segment = serde_json::from_slice(
            &std::fs::read(pending(&format!("segments/{f}.segment.json"))).unwrap(),
        )
        .unwrap();
        assert!(seg.speaker.is_some(), "{f}");
    }
}

#[test]
fn the_rundown_shows_speakers_hand_offs_pins_and_duets() {
    let mut r = rig("snap", t(10, 5), |_| {});
    let s = r.screen(170, 60);
    golden("ui-cast-170x60", &s);
    // `make demo-cast-player` shows the header and the RUNDOWN panel.
    println!("{}", s.lines().nth(1).unwrap_or_default());
    for l in s
        .lines()
        .filter(|l| l.starts_with('┏') || l.starts_with('┃'))
    {
        println!("{}", l.split('│').next().unwrap_or(l));
    }
    // The PROGRAM row on top: the program and its hosts (alternate).
    assert!(
        row(&s, "09:00").contains("PROGRAM  Workday · Hanzō & Gogo · until 18:00"),
        "{s}"
    );
    // 09:45 hands off to 10:00, 10:00 takes it (the reader at the
    // row's right edge).
    assert!(row(&s, "09:45").contains("Hanzō →"), "{s}");
    assert!(row(&s, "10:00").contains("→ Gogo"), "{s}");
    // Tentative, pinned, duet.
    assert!(row(&s, "10:15").contains(" Hanzō "), "{s}");
    assert!(row(&s, "10:45").contains("•Hanzō"), "{s}");
    assert!(
        s.lines()
            .find(|l| l.contains("┃ 09:00 ✓ SIGN-ON"))
            .is_some_and(|l| l.contains("Han+Gog")),
        "{s}"
    );
    // The picked row's DETAIL: who reads it, the daypart it was written
    // for, the hand-off.
    r.ui.studio.slot_pick = Some(NEWS_0945.into());
    r.ui.studio.row_pick = Some(format!("slot:{NEWS_0945}"));
    let s = r.screen(170, 60);
    assert!(s.contains("read by Hattori Hanzō (voice C)"), "{s}");
    assert!(s.contains("program: Workday · Morning show"), "{s}");
    assert!(
        s.contains("Hattori Hanzō · hand-off to 10:00 (Gogo)"),
        "{s}"
    );
    r.ui.studio.slot_pick = Some(NEWS_1045.into());
    r.ui.studio.row_pick = Some(format!("slot:{NEWS_1045}"));
    assert!(r.screen(170, 60).contains("Hattori Hanzō (chosen by you)"));
    r.ui.studio.slot_pick = Some(NEWS_1015.into());
    r.ui.studio.row_pick = Some(format!("slot:{NEWS_1015}"));
    assert!(r.screen(170, 60).contains("Hattori Hanzō (tentative)"));
    r.done();
}

#[test]
fn rows_without_speakers_look_as_before() {
    let mut r = rig("none", t(10, 5), |d| {
        for s in d.slots.iter_mut() {
            s.speaker = None;
            s.cohost = None;
            s.speaker_pinned = None;
            s.handoff_to = None;
        }
    });
    let s = r.screen(170, 60);
    // No reader at the right edge: the title has the whole row.
    assert!(
        row(&s, "10:00").contains("◐ ID       Thanks, Kenta: ten o'clock  "),
        "{s}"
    );
    for hhmm in ["09:15", "09:45", "10:00", "10:15", "10:45", "17:30"] {
        let r = row(&s, hhmm).split('┃').nth(1).unwrap();
        for chip in ["Hanzō", "Gogo", "Han+Gog", "→", "•"] {
            assert!(!r.contains(chip), "{chip} in {r}");
        }
    }
    r.done();
}

#[test]
fn h_on_an_empty_slot_pins_the_other_speaker_and_writes_nothing() {
    let mut r = rig("h-empty", t(10, 5), |_| {});
    r.h_on(NEWS_1015);
    let s = r.slot(NEWS_1015);
    assert_eq!(s.speaker.as_deref(), Some("kaede"));
    assert_eq!(s.speaker_pinned, Some(true));
    assert_eq!(s.state, SlotState::Empty);
    assert_eq!(r.said(), "Gogo will read 10:15 (chosen by you)");
    assert!(row(&r.screen(170, 60), "10:15").contains("•Gogo"));
    assert_eq!(r.plans(0), Vec::<String>::new());
    // Again: back to Hanzō, still pinned.
    r.h_on(NEWS_1015);
    assert_eq!(r.slot(NEWS_1015).speaker.as_deref(), Some("kenta"));
    r.valid();
    r.done();
}

#[test]
fn h_on_a_written_slot_rewrites_it_and_its_hand_off_source() {
    let mut r = rig("h-written", t(9, 50), |_| {});
    r.h_on(TIME_1000);
    let s = r.slot(TIME_1000);
    assert_eq!(s.speaker.as_deref(), Some("kenta"));
    assert_eq!(s.speaker_pinned, Some(true));
    assert_eq!(
        r.said(),
        "Hanzō will read 10:00; rewriting 10:00 and 09:45; no hand-off from 09:45 now (same speaker)"
    );
    // 09:45 (Hanzō) handed off to 10:00: both Hanzō now, the link goes.
    assert_eq!(r.slot(NEWS_0945).handoff_to, None);
    r.valid();
    println!("H on 10:00 (voicing, Gogo; 09:45 hands off to it):");
    println!("  LOG: {}", r.said());
    println!("  day file: 10:00 speaker = kenta, speaker_pinned = true; 09:45 handoff_to dropped");
    println!("  contracts/validate.py on the day file: ok");
    let s = r.screen(170, 60);
    println!(
        "  10:00 row: {}",
        row(&s, "10:00")
            .split("┃│")
            .next()
            .unwrap_or_default()
            .trim_matches('┃')
    );
    let plans = r.plans(2);
    for p in &plans {
        println!("  the writer was asked: radio-writer {p}");
    }
    assert_eq!(
        plans,
        vec![
            format!("plan --slot {NEWS_0945} --json-progress --regenerate"),
            format!("plan --slot {TIME_1000} --json-progress --regenerate"),
        ]
    );
    r.done();
}

#[test]
fn h_on_a_hand_off_source_drops_the_link_when_both_ends_share_a_speaker() {
    // 09:45 (Hanzō) hands off to 10:00 (Gogo): H on 09:45 makes it
    // Gogo too, so the hand-off goes; the file still passes the contract
    // and the rows no longer draw the arrows.
    let mut r = rig("h-source", t(9, 40), |_| {});
    r.valid();
    r.h_on(NEWS_0945);
    let s = r.slot(NEWS_0945);
    assert_eq!(s.speaker.as_deref(), Some("kaede"));
    assert_eq!(s.handoff_to, None);
    assert_eq!(r.slot(TIME_1000).speaker.as_deref(), Some("kaede"));
    assert!(
        r.said()
            .ends_with("; no hand-off from 09:45 now (same speaker)"),
        "{}",
        r.said()
    );
    r.valid();
    let screen = r.screen(170, 60);
    assert!(
        !row(&screen, "09:45").contains('→'),
        "{}",
        row(&screen, "09:45")
    );
    assert!(
        !row(&screen, "10:00").contains('→'),
        "{}",
        row(&screen, "10:00")
    );
    // H again: Hanzō -> Gogo, different speakers, but the link stays
    // gone (the writer plans hand-offs; the player only drops them).
    r.h_on(NEWS_0945);
    assert_eq!(r.slot(NEWS_0945).speaker.as_deref(), Some("kenta"));
    assert_eq!(r.slot(NEWS_0945).handoff_to, None);
    r.valid();
    r.done();
}

#[test]
fn h_on_a_duet_swaps_lead_and_cohost() {
    let mut r = rig("h-duet", t(10, 5), |_| {});
    r.h_on(RETRO);
    let s = r.slot(RETRO);
    assert_eq!(s.speaker.as_deref(), Some("kaede"));
    assert_eq!(s.cohost.as_deref(), Some("kenta"));
    assert_eq!(
        r.said(),
        "Gogo (with Hanzō) will read 17:30 (chosen by you)"
    );
    assert!(row(&r.screen(170, 60), "17:30").contains("•Gog+Han"));
    r.valid();
    r.done();
}

/// A day file from before the rename (buster / viola): the rows name
/// Hanzō and Gogo, and H writes only the new ids.
#[test]
fn old_ids_in_the_day_file_show_and_swap_as_the_new_cast() {
    let old = |x: &mut Option<String>| {
        if let Some(id) = x.as_mut() {
            *id = match id.as_str() {
                "kenta" => "buster".into(),
                "kaede" => "viola".into(),
                o => o.to_string(),
            };
        }
    };
    let mut r = rig("legacy", t(9, 40), |d| {
        for s in d.slots.iter_mut() {
            old(&mut s.speaker);
            old(&mut s.cohost);
        }
    });
    assert_eq!(r.slot(RETRO).speaker.as_deref(), Some("buster"));
    let screen = r.screen(170, 60);
    assert!(row(&screen, "17:30").contains("Han+Gog"), "{screen}");
    assert!(row(&screen, "09:45").contains("Hanzō →"), "{screen}");
    assert!(
        !screen.contains("buster") && !screen.contains("viola"),
        "{screen}"
    );
    // A duet: lead and cohost swap, written as the new ids.
    r.h_on(RETRO);
    let s = r.slot(RETRO);
    assert_eq!(s.speaker.as_deref(), Some("kaede"));
    assert_eq!(s.cohost.as_deref(), Some("kenta"));
    // 09:45 (buster) hands off to 10:00 (viola): H makes 09:45 kaede, the
    // same speaker as "viola", so the link goes.
    r.h_on(NEWS_0945);
    assert_eq!(r.slot(NEWS_0945).speaker.as_deref(), Some("kaede"));
    assert_eq!(r.slot(NEWS_0945).handoff_to, None);
    r.valid();
    r.done();
}

#[test]
fn h_on_a_locked_slot_asks_first() {
    let mut r = rig("h-locked", t(9, 50), |d| {
        d.get_mut(TIME_1000).unwrap().locked = true;
    });
    r.h_on(TIME_1000);
    assert_eq!(
        r.slot(TIME_1000).speaker.as_deref(),
        Some("kaede"),
        "not yet"
    );
    assert!(
        r.said().contains("H again rewrites it as Hanzō"),
        "{}",
        r.said()
    );
    // Any other key keeps it.
    r.key(KeyCode::Down);
    r.h_on(TIME_1000);
    assert_eq!(r.slot(TIME_1000).speaker.as_deref(), Some("kaede"));
    // H, H: swapped and rewritten.
    r.key(KeyCode::Char('h'));
    assert_eq!(r.slot(TIME_1000).speaker.as_deref(), Some("kenta"));
    assert_eq!(r.plans(2).len(), 2);
    r.valid();
    r.done();
}

#[test]
fn h_refuses_aired_and_skipped_slots() {
    let mut r = rig("h-aired", t(10, 5), |d| {
        let s = d.get_mut(NEWS_1015).unwrap();
        s.state = SlotState::Skipped;
        s.reason = Some(crate::slots::Reason::User);
    });
    r.h_on(SIGN_ON);
    assert_eq!(r.slot(SIGN_ON).speaker.as_deref(), Some("kenta"));
    assert!(r.said().contains("already aired"), "{}", r.said());
    r.h_on(NEWS_1015);
    assert_eq!(r.slot(NEWS_1015).speaker.as_deref(), Some("kenta"));
    assert!(r.said().contains("skipped"), "{}", r.said());
    assert_eq!(r.plans(0), Vec::<String>::new());
    r.done();
}

#[test]
fn a_skipped_hand_off_source_rewrites_its_take_once() {
    // 09:45 hands off to 10:00 (voicing, 15 min away): 09:45 skipped.
    let mut r = rig("retake", t(9, 45), |d| {
        let s = d.get_mut(NEWS_0945).unwrap();
        s.state = SlotState::Skipped;
        s.reason = Some(crate::slots::Reason::User);
    });
    r.ui.retake_dangling();
    assert_eq!(
        r.said(),
        "09:45 did not air: rewriting 10:00 so it thanks nobody"
    );
    r.ui.retake_dangling();
    assert_eq!(
        r.plans(1),
        vec![format!(
            "plan --slot {TIME_1000} --json-progress --regenerate"
        )]
    );
    r.done();
    // Less than 3 minutes before it airs: it stays.
    let mut r = rig("retake-late", t(9, 58), |d| {
        let s = d.get_mut(NEWS_0945).unwrap();
        s.state = SlotState::Skipped;
        s.reason = Some(crate::slots::Reason::User);
    });
    r.ui.retake_dangling();
    assert_eq!(r.plans(0), Vec::<String>::new());
    r.done();
}

#[test]
fn now_names_the_speaker_and_follows_a_duets_line_times() {
    let mut r = rig("now", t(10, 5), |_| {});
    let seg: crate::segments::Segment = serde_json::from_slice(
        &std::fs::read(pending("segments/fx-014-retro-duet.segment.json")).unwrap(),
    )
    .unwrap();
    let mut at = |pos: f64| {
        crate::studio_view::tests::put_on_air(
            &mut r.ui.station,
            "retro",
            None,
            &seg.transcript,
            pos,
            25.1,
        );
        if let crate::station::Air::Airing { item, .. } = &mut r.ui.station.air {
            item.ready.as_mut().unwrap().segment = seg.clone();
        }
        r.ui.station.jingle_now().unwrap()
    };
    let j = at(1.0);
    assert_eq!(j.speaker.as_deref(), Some("Hattori Hanzō, with Gogo"));
    assert!(j.headline.starts_with("HANZŌ & GOGO · "), "{}", j.headline);
    assert_eq!(at(9.0).speaker.as_deref(), Some("Gogo Yubari, with Hanzō"));
    // In the gap after a line: still the one who just spoke.
    assert_eq!(at(16.1).speaker.as_deref(), Some("Gogo Yubari, with Hanzō"));
    assert_eq!(at(21.0).speaker.as_deref(), Some("Gogo Yubari, with Hanzō"));
    assert_eq!(
        at(17.0).speaker.as_deref(),
        Some("Hattori Hanzō, with Gogo")
    );
    // The day view: the header's rolling line opens with the jingle on air.
    let s = r.screen(170, 60);
    assert!(s.contains("ON AIR · HANZŌ & GOGO · "), "{s}");
    // The compact screen's NOW line names the speaker; narrower, a long
    // name gives way to its call name; the time stays whole.
    let s = r.screen(80, 24);
    assert!(
        s.contains("JINGLE · RETRO · Hattori Hanzō, with Gogo · 0:17 / 0:25"),
        "{s}"
    );
    let s = r.screen(70, 24);
    assert!(
        s.contains("JINGLE · RETRO · Hanzō, with Gogo · 0:17 / 0:25"),
        "{s}"
    );
    println!("NOW during the fx-014 duet at 0:17:");
    for l in s
        .lines()
        .filter(|l| l.contains("JINGLE ·") || l.contains("HANZŌ &"))
    {
        println!("  {}", l.split('│').nth(1).unwrap_or(l).trim_end());
    }
    // A single-voice segment: just the name.
    let one: crate::segments::Segment = serde_json::from_slice(
        &std::fs::read(pending("segments/fx-013-handoff-news.segment.json")).unwrap(),
    )
    .unwrap();
    crate::studio_view::tests::put_on_air(&mut r.ui.station, "news", None, "x", 2.0, 10.);
    if let crate::station::Air::Airing { item, .. } = &mut r.ui.station.air {
        item.ready.as_mut().unwrap().segment = one;
    }
    let j = r.ui.station.jingle_now().unwrap();
    assert_eq!(j.speaker.as_deref(), Some("Hattori Hanzō"));
    assert!(j.headline.starts_with("HANZŌ · "), "{}", j.headline);
    r.done();
}

#[test]
fn the_studio_list_shows_who_reads_each_jingle() {
    let mut r = rig("studio", t(10, 5), |_| {});
    let dirs = r.ui.studio.dirs.clone();
    for f in ["fx-013-handoff-news", "fx-014-retro-duet"] {
        std::fs::copy(
            pending(&format!("scripts/{f}.script.json")),
            dirs.scripts.join(format!("{f}.script.json")),
        )
        .unwrap();
    }
    r.ui.studio.refresh();
    // The day view: the JINGLE STUDIO takes DETAIL's place while focused.
    r.ui.studio.focus = crate::studio::Focus::Studio;
    let s = r.screen(170, 60);
    let line = |needle: &str| {
        s.lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle} in\n{s}"))
            .to_string()
    };
    assert!(line("RETRO").contains("Han+Gog "), "{s}");
    assert!(s.contains("Hanzō "), "{s}");
    // The duet's text: one line per speaker.
    r.ui.studio.select(crate::studio::Sel::Jingle(
        "script:fx-014-retro-duet".into(),
    ));
    let s = r.screen(170, 60);
    assert!(s.contains("read by Hattori Hanzō & Gogo Yubari"), "{s}");
    assert!(s.contains("HANZŌ: Well, Kaede, that's the week!"), "{s}");
    assert!(s.contains("GOGO: Not one, Kenta-san?"), "{s}");
    r.done();
}

#[test]
fn h_in_the_program_form_moves_the_hosts_mode_on() {
    let mut r = rig("picker", t(10, 5), |_| {});
    r.key(KeyCode::Char('p'));
    // Pick the preset focus-2h (the first program, hosts one).
    r.ui.studio.program_form.cursor = Some(crate::program_form::Field::Program(0));
    r.ui.studio.program_form.pick = 0;
    let s = r.screen(170, 60);
    let row = |s: &str| {
        s.lines()
            .find(|l| l.contains("▸ 2h focus"))
            .unwrap()
            .to_string()
    };
    assert!(row(&s).contains("Hanzō"), "{s}");
    r.key(KeyCode::Char('H'));
    let toml = std::fs::read_to_string(r.home.join("config.toml")).unwrap();
    assert!(toml.contains("hosts = \"alternate\""), "{toml}");
    // The cast and the other program are as they were.
    assert!(toml.contains("name = \"Cast workday\""), "{toml}");
    assert!(toml.contains("[[station.speakers]]"), "{toml}");
    let s = r.screen(170, 60);
    assert!(row(&s).contains("turns"), "{s}");
    r.done();
}

/// ⏎ on an aired duet: its replay shows a timeline on top of DETAIL
/// (elapsed / total, the speakers' spans, the line spoken now) and the
/// button reads "⏎/esc cancel"; esc stops it at once, the music comes
/// back, nothing is written to aired/, the LOG says so. ⏎ again on the
/// row cancels too; with another row picked, esc leaves it playing.
#[test]
fn a_replay_shows_its_timeline_and_esc_or_enter_cancels_it() {
    let mut r = rig("replay", t(17, 50), |d| {
        let s = d.get_mut(RETRO).unwrap();
        s.state = SlotState::Aired;
        s.aired_at = Some(t(17, 31));
        s.segment_id = Some("fx-014-retro-duet".into());
        s.script_id = None;
    });
    let segs = r.ui.studio.dirs.segments.clone();
    for f in ["fx-014-retro-duet.segment.json", "fx-011-desk-v2.m4a"] {
        std::fs::copy(pending(&format!("segments/{f}")), segs.join(f)).unwrap();
    }
    r.ui.studio.refresh();
    let aired_dir = r.ui.station.spool.aired.clone();
    let full = r.ui.station.music_volume(Instant::now());
    let play = |r: &mut Rig, pos: f64| {
        r.ui.studio.slot_pick = Some(RETRO.into());
        r.ui.studio.row_pick = Some(format!("slot:{RETRO}"));
        r.ui.key(KeyCode::Enter, KeyModifiers::NONE, None);
        // The duck, then the voice.
        let later = Instant::now() + Duration::from_secs(5);
        r.ui.station.tick(later, t(17, 50));
        assert!(
            matches!(r.ui.station.air, crate::station::Air::Airing { .. }),
            "{:?}",
            r.ui.station.log_lines
        );
        r.ui.station
            .segment_event(&crate::mpv::Event::Duration(25.1), later);
        r.ui.station
            .segment_event(&crate::mpv::Event::Position(pos), later);
    };
    play(&mut r, 9.0);
    let s = r.screen(170, 60);
    let detail = |s: &str| -> Vec<String> {
        s.lines()
            .filter_map(|l| l.split('│').nth(1).map(|x| x.trim_end().to_string()))
            .collect()
    };
    let d = detail(&s);
    let has = |needle: &str| d.iter().any(|l| l.contains(needle));
    assert!(s.contains("⏎/esc cancel"), "{s}");
    assert!(!s.contains("⏎ play again"), "{s}");
    assert!(has("▶ REPLAY · only you hear it, not aired"), "{s}");
    assert!(has("0:09 / 0:25"), "{s}");
    assert!(has("●"), "the playhead: {s}");
    assert!(has("▏HANZŌ") && has("▏GOGO"), "the spans: {s}");
    assert!(has("STATIC IN") || has("VOICE"), "{s}");
    // The line spoken now (Gogo, from 0:08), picked out.
    assert!(has("▶  0:08  GOGO    Not one, Kenta-san?"), "{s}");
    assert!(has("   0:00  HANZŌ   Well, Kaede"), "{s}");
    // The RUNDOWN: no "… preview · on air" row under now; the slot
    // itself is marked in its place, and the music is under the replay.
    let rundown: Vec<&str> = s
        .lines()
        .filter_map(|l| l.split('┃').nth(1).or_else(|| l.split('│').next()))
        .collect();
    let marked: Vec<&&str> = rundown.iter().filter(|l| l.contains("replaying")).collect();
    assert_eq!(marked.len(), 1, "{s}");
    assert!(
        marked[0].contains("17:30 ▶ RETRO") && marked[0].contains("replaying · "),
        "{s}"
    );
    assert!(!s.contains("preview · on air"), "{s}");
    assert!(
        s.contains("music    under the replay, back after it"),
        "{s}"
    );
    println!("RUNDOWN during the fx-014 duet replay:");
    for l in rundown
        .iter()
        .filter(|l| l.contains("17:") || l.contains("now"))
    {
        println!("  {}", l.trim_end());
    }
    println!("DETAIL during the fx-014 duet replay at 0:09:");
    for l in d.iter().take(16) {
        println!("  {l}");
    }
    // Another row picked: esc does nothing to it.
    r.ui.studio.slot_pick = Some(NEWS_1015.into());
    r.ui.studio.row_pick = Some(format!("slot:{NEWS_1015}"));
    let outs = r.ui.key(KeyCode::Esc, KeyModifiers::NONE, None);
    assert!(outs.is_empty());
    assert!(matches!(
        r.ui.station.air,
        crate::station::Air::Airing { .. }
    ));
    // Back on it: esc cancels, at once.
    r.ui.studio.slot_pick = Some(RETRO.into());
    r.ui.studio.row_pick = Some(format!("slot:{RETRO}"));
    let outs = r.ui.key(KeyCode::Esc, KeyModifiers::NONE, None);
    assert!(outs.contains(&Out::SegmentStop), "{outs:?}");
    assert!(!matches!(
        r.ui.station.air,
        crate::station::Air::Airing { .. }
    ));
    let said = |r: &Rig| {
        r.ui.station
            .log_lines
            .iter()
            .any(|(_, l)| l.contains("replay of") && l.contains("cancelled · back to the radio"))
    };
    assert!(said(&r), "{:?}", r.ui.station.log_lines);
    let s = r.screen(170, 60);
    assert!(!s.contains("replaying"), "the mark goes: {s}");
    assert!(!s.contains("under the replay"), "{s}");
    let back = Instant::now() + Duration::from_secs(30);
    r.ui.station.tick(back, t(17, 50));
    assert_eq!(
        r.ui.station.music_volume(back),
        full,
        "the music is back up"
    );
    assert!(
        std::fs::read_dir(&aired_dir).map_or(true, |d| d.count() == 0),
        "no aired record"
    );
    assert_eq!(
        r.slot(RETRO).state,
        SlotState::Aired,
        "the RUNDOWN unchanged"
    );
    let s = r.screen(170, 60);
    assert!(s.contains("⏎ play again"), "{s}");
    // ⏎ again on the row while it plays: cancelled too.
    r.ui.station.log_lines.clear();
    r.ui.station.tick(back + Duration::from_secs(30), t(17, 50));
    play(&mut r, 17.0);
    let s = r.screen(170, 60);
    assert!(
        detail(&s).iter().any(|l| l.contains("▶  0:16  HANZŌ")),
        "{s}"
    );
    let outs = r.ui.key(KeyCode::Enter, KeyModifiers::NONE, None);
    assert!(outs.contains(&Out::SegmentStop), "{outs:?}");
    assert!(said(&r));
    r.done();
}
