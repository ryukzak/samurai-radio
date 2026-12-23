//! The PROGRAM form's Starts and Length (the picked program, not on air):
//! the defaults are today's (now, its own length), 8 h writes ends_at =
//! start + 8 h, a later start writes the future started_at and nothing of
//! it airs before; x calls a later one off.

use super::program_tests::{rig, t};
use super::*;
use crate::program_form::{Field, Hit};
use crate::slots::DayFile;

fn form(h: Hit) -> Target {
    Target::ProgramForm(h)
}

fn program_at(r: &super::program_tests::Rig, name: &str) -> usize {
    let desk = r.ui.station.slots.as_ref().unwrap();
    desk.programs
        .all()
        .iter()
        .position(|p| p.name() == name)
        .unwrap()
}

fn day(r: &super::program_tests::Rig) -> DayFile {
    let path = r.ui.station.slots.as_ref().unwrap().path.clone();
    crate::slots::store::read(&path).unwrap().unwrap()
}

/// At 14:12 with Workday stopped: the form on program `name`.
fn picked(id: &str, name: &str) -> super::program_tests::Rig {
    let mut r = rig(id, t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Char('x'));
    assert!(day(&r).program.unwrap().stopped_at.is_some());
    let i = program_at(&r, name);
    r.click(form(Hit::Pick(Field::Program(i))));
    r
}

#[test]
fn the_defaults_are_now_for_its_own_length() {
    let mut r = rig("start-default", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    // The on-air program has no Starts / Length (its Ends is above).
    let workday = program_at(&r, "Workday");
    r.click(form(Hit::Pick(Field::Program(workday))));
    assert!(!r.screen(170, 60).contains("── start Workday"));
    let six = program_at(&r, "6h");
    r.click(form(Hit::Pick(Field::Program(six))));
    let s = r.screen(170, 60);
    println!("{s}");
    for part in [
        "── start 6h ──",
        "Starts    ◀        now        ▶   14:12",
        "Length    ◀        6 h        ▶   ends 20:12 · its own length",
        "⏎ start · ◀ ▶ its Starts / Length",
    ] {
        assert!(s.contains(part), "missing `{part}`");
    }
    // ⏎ on Length: asks (Workday is on air), again switches: as before.
    r.click(form(Hit::Pick(Field::Length)));
    r.key(KeyCode::Enter);
    assert_eq!(day(&r).program.unwrap().name, "Workday");
    r.key(KeyCode::Enter);
    let p = day(&r).program.unwrap();
    assert_eq!(
        (p.name.as_str(), p.started_at, p.ends_at),
        ("6h", t(14, 12), t(20, 12))
    );
    let desk = r.ui.station.slots.as_ref().unwrap();
    let own = desk.programs.find("6h").unwrap().ends(t(14, 12));
    assert_eq!(p.ends_at, own, "the program's own length, as ⏎ did");
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Ends));
    std::fs::remove_dir_all(&r.home).unwrap();
}

#[test]
fn eight_hours_end_eight_hours_after_the_start() {
    let mut r = picked("start-8h", "2h focus");
    // 2 h → 8 h: ↓↓ from the program to Length, six ▶ by key, six by click.
    r.key(KeyCode::Down);
    r.key(KeyCode::Down);
    assert_eq!(r.ui.studio.program_form.cursor, Some(Field::Length));
    for _ in 0..6 {
        r.key(KeyCode::Right);
    }
    for _ in 0..6 {
        r.click(form(Hit::Step(Field::Length, true)));
    }
    let s = r.screen(170, 60);
    println!("{s}");
    assert!(
        s.contains("Length    ◀        8 h        ▶   ends 22:12"),
        "{s}"
    );
    assert!(day(&r).program.unwrap().stopped_at.is_some(), "not written");
    // 12 h at most (past midnight: tomorrow), back to 8 h.
    for _ in 0..9 {
        r.key(KeyCode::Right);
    }
    let s = r.screen(170, 60);
    assert!(s.contains("ends 02:12 tomorrow"), "{s}");
    assert!(s.contains("12 h at most"), "{s}");
    for _ in 0..8 {
        r.key(KeyCode::Left);
    }
    r.click(form(Hit::Start));
    let d = day(&r);
    let p = d.program.as_ref().unwrap();
    assert_eq!(
        (p.name.as_str(), p.started_at, p.ends_at, p.stopped_at),
        ("2h focus", t(14, 12), t(22, 12), None)
    );
    assert!(d.get("20270108-2212-routine-sign_off").is_some());
    assert!(
        r.screen(170, 60)
            .contains("PROGRAM · 2h focus · on air since 14:12")
    );
    assert!(logged(&r, "program 2h focus on air until 22:12"));
    // Its end stays editable: Ends ◀ is 21:12.
    r.key(KeyCode::Left);
    assert_eq!(r.ui.studio.program_form.change.ends, Some(t(21, 12)));
    std::fs::remove_dir_all(&r.home).unwrap();
}

#[test]
fn a_clock_program_runs_to_its_own_end_by_default() {
    let mut r = picked("start-clock", "Workday");
    let s = r.screen(170, 60);
    assert!(
        s.contains("Length    ◀      3 h 48       ▶   ends 18:00 · its own length"),
        "{s}"
    );
    r.click(form(Hit::Step(Field::Length, false)));
    assert!(r.screen(170, 60).contains("3 h 30"));
    r.click(form(Hit::Step(Field::Length, true)));
    assert!(r.screen(170, 60).contains("4 h        ▶   ends 18:12"));
    // 1 h at least.
    for _ in 0..8 {
        r.click(form(Hit::Step(Field::Length, false)));
    }
    let s = r.screen(170, 60);
    assert!(
        s.contains("1 h at least") && s.contains("ends 15:12"),
        "{s}"
    );
    std::fs::remove_dir_all(&r.home).unwrap();
}

#[test]
fn a_later_start_writes_the_future_start_and_airs_nothing_before() {
    let mut r = picked("start-later", "4h half day");
    // now → 14:15 → 14:30 → 14:45 → 15:00; ◀ from 14:15 is now again.
    r.click(form(Hit::Step(Field::Starts, false)));
    assert!(r.screen(170, 60).contains("not earlier than now"));
    for _ in 0..4 {
        r.click(form(Hit::Step(Field::Starts, true)));
    }
    let s = r.screen(170, 60);
    println!("{s}");
    assert!(
        s.contains("Starts    ◀       15:00       ▶   in 48 min"),
        "{s}"
    );
    assert!(s.contains("ends 19:00 · its own length"), "{s}");
    r.key(KeyCode::Enter);
    let d = day(&r);
    let p = d.program.clone().unwrap();
    assert_eq!(
        (p.name.as_str(), p.started_at, p.ends_at, p.stopped_at),
        ("4h half day", t(15, 0), t(19, 0), None)
    );
    let desk = r.ui.station.slots.as_ref().unwrap();
    assert!(desk.program_on_air(t(14, 59)).is_none(), "not on air yet");
    assert_eq!(
        desk.program_pending(t(14, 30)).map(|p| p.started_at),
        Some(t(15, 0))
    );
    assert!(desk.program_on_air(t(15, 0)).is_some());
    let early: Vec<&str> = d
        .slots
        .iter()
        .filter(|s| s.program.as_deref() == Some("4h half day") && s.at < t(15, 0))
        .map(|s| s.id.as_str())
        .collect();
    assert!(early.is_empty(), "nothing of it before 15:00: {early:?}");
    assert!(d.get("20270108-1500-routine-sign_on").is_some());
    let s = r.screen(170, 60);
    assert!(
        s.contains("PROGRAM  none on air · 4h half day at 15:00–19:00"),
        "{s}"
    );
    assert!(s.contains("4h half day starts at 15:00 (until 19:00) · x calls it off"));
    assert!(logged(
        &r,
        "program 4h half day starts at 15:00, until 19:00"
    ));
    // x calls it off: it never airs, the clock is back.
    r.key(KeyCode::Char('x'));
    let d = day(&r);
    let p = d.program.as_ref().unwrap();
    assert_eq!(p.stopped_at, Some(t(15, 0)));
    assert!(!p.on_air(t(15, 0)) && !p.pending(t(14, 12)));
    assert!(d.get("20270108-1500-routine-sign_on").is_none());
    assert!(logged(&r, "program 4h half day at 15:00 called off"));
    std::fs::remove_dir_all(&r.home).unwrap();
}

#[test]
fn a_later_start_while_one_is_on_air_asks_first() {
    let mut r = rig("start-later-switch", t(14, 12), |_| {});
    r.key(KeyCode::Char('p'));
    let six = program_at(&r, "6h");
    r.click(form(Hit::Pick(Field::Program(six))));
    for _ in 0..8 {
        r.click(form(Hit::Step(Field::Starts, true)));
    }
    r.click(form(Hit::Start));
    assert!(
        r.screen(170, 60)
            .contains("⏎ / start again: stop Workday and start 6h at 16:00")
    );
    r.click(form(Hit::Start));
    let p = day(&r).program.unwrap();
    assert_eq!(
        (p.name.as_str(), p.started_at, p.ends_at),
        ("6h", t(16, 0), t(22, 0))
    );
    std::fs::remove_dir_all(&r.home).unwrap();
}

fn logged(r: &super::program_tests::Rig, text: &str) -> bool {
    r.ui.station.log_lines.iter().any(|(_, t)| t.contains(text))
}
