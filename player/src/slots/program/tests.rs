//! Programs: the presets resolve to the documented plans (P4, P11), the
//! day file's new parts round-trip, start / stop / switch, the user's
//! meeting edits, the talk estimates.

use super::*;
use crate::slots::ClockConfig;
use crate::slots::store;
use crate::slots::tests::local_at;

fn fixture_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures")
}

/// Monday 4 Jan 2027 and Friday 8 Jan 2027.
fn monday() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 4).unwrap()
}

fn friday() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 8).unwrap()
}

fn ids(e: &Expansion) -> Vec<String> {
    e.slots.iter().map(|s| s.id.clone()).collect()
}

fn times(e: &Expansion, pred: impl Fn(&Slot) -> bool) -> Vec<String> {
    e.slots
        .iter()
        .filter(|s| pred(s))
        .map(|s| hm(s.at))
        .collect()
}

#[test]
fn the_presets_are_the_contract_fixture() {
    let ours = PRESETS_TOML;
    let theirs = std::fs::read_to_string(fixture_dir().join("config/programs.toml")).unwrap();
    assert_eq!(ours, theirs, "src/slots/program/presets.toml is a copy");
    let c = Catalog::builtin();
    let names: Vec<&str> = c.presets.iter().map(|p| p.name()).collect();
    assert_eq!(names, ["2h focus", "4h half day", "6h", "Workday"]);
}

#[test]
fn the_fixture_day_reads_and_writes_back_the_same() {
    let path = fixture_dir().join("state/slots-2027-01-08.json");
    let day = store::read(&path).unwrap().unwrap();
    let p = day.program.as_ref().unwrap();
    assert_eq!((p.name.as_str(), p.dayparts.len()), ("Workday", 4));
    assert_eq!(day.blocks.len(), 4);
    let text = serde_json::to_string(&day).unwrap();
    let orig: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let ours: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(orig, ours, "same JSON, field for field");
    // Unknown fields are kept.
    let mut v = orig.clone();
    v["future_field"] = serde_json::json!({"x": 1});
    v["slots"][0]["future_slot_field"] = serde_json::json!(true);
    v["blocks"][0]["future_block_field"] = serde_json::json!("y");
    let d: DayFile = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&d).unwrap(),
        v,
        "unknown fields survive"
    );
}

#[test]
fn workday_on_a_monday_makes_the_27_slots_of_p4() {
    let c = Catalog::builtin();
    let w = c.find("Workday").unwrap();
    let e = w.expand(local_at(monday(), 9, 0), StartedBy::Auto);
    for s in &e.slots {
        println!(
            "  {} {:<28} {:<14} {}",
            hm(s.at),
            s.id,
            s.daypart.as_deref().unwrap_or("-"),
            s.reason.map(|r| r.text()).unwrap_or("")
        );
    }
    assert_eq!(e.slots.len(), 27);
    let held: Vec<String> = e
        .slots
        .iter()
        .filter(|s| s.reason == Some(Reason::Quiet))
        .map(|s| s.id.clone())
        .collect();
    assert_eq!(
        held,
        [
            "20270104-1245-news",
            "20270104-1300-routine-time_check",
            "20270104-1315-news"
        ]
    );
    assert_eq!(e.slots[0].id, "20270104-0900-routine-sign_on");
    assert_eq!(
        times(&e, |s| s.routine.as_deref() == Some("time_check")),
        [
            "10:00", "11:00", "12:00", "13:00", "14:00", "15:00", "16:00", "17:00"
        ]
    );
    assert_eq!(
        times(&e, |s| s.kind == "news"),
        [
            "09:15", "09:45", "10:15", "10:45", "11:15", "11:45", "12:15", "12:45", "13:15",
            "13:30", "14:30", "15:30", "16:30", "17:15", "17:45"
        ]
    );
    assert_eq!(
        times(&e, |s| s.routine.as_deref() == Some("weather")),
        ["15:00"]
    );
    let retro = e.slots.iter().find(|s| s.kind == "retro").unwrap();
    assert_eq!(
        (hm(retro.at), retro.label.as_deref()),
        ("17:30".into(), Some("end of day"))
    );
    assert_eq!(e.slots.last().unwrap().id, "20270104-1800-routine-sign_off");
    assert_eq!(e.slots.last().unwrap().daypart.as_deref(), Some("Wrap-up"));
    assert_eq!(e.blocks.len(), 1);
    assert_eq!(e.blocks[0].id, "20270104-1230-quiet-lunch");
    assert_eq!(e.program.dayparts.len(), 4);
    assert_eq!(hm(e.program.ends_at), "18:00");
    // Same input, same ids (the writer expands the same way).
    assert_eq!(
        ids(&w.expand(local_at(monday(), 9, 0), StartedBy::Auto)),
        ids(&e)
    );
    // On a Friday the retro is the week's.
    let f = w.expand(local_at(friday(), 9, 0), StartedBy::User);
    let retro = f.slots.iter().find(|s| s.kind == "retro").unwrap();
    assert_eq!(retro.label.as_deref(), Some("end of week"));
    assert!(w.runs_on(friday()) && !w.runs_on(friday().succ_opt().unwrap()));
}

#[test]
fn focus_2h_started_at_14_07() {
    let c = Catalog::builtin();
    let e = c
        .find("2h focus")
        .unwrap()
        .expand(local_at(monday(), 14, 7), StartedBy::User);
    let all: Vec<String> = e
        .slots
        .iter()
        .map(|s| format!("{} {}", hm(s.at), s.badge()))
        .collect();
    println!("  {all:?}");
    assert_eq!(
        all,
        [
            "14:07 ROUTINE·sign_on",
            "14:15 NEWS",
            "14:45 NEWS",
            "15:00 ROUTINE·time_check",
            "15:15 NEWS",
            "15:45 NEWS",
            // P6.3: every HH:00 inside the span (P11's list leaves 16:00
            // out; the rule keeps it: decision in the checkpoint).
            "16:00 ROUTINE·time_check",
            "16:07 ROUTINE·sign_off"
        ]
    );
    assert!(e.blocks.is_empty());
    assert_eq!(c.find("2h focus").unwrap().base().talk_cap_seconds(), 180.);
}

#[test]
fn half_day_and_6h() {
    let c = Catalog::builtin();
    let e = c
        .find("4h half day")
        .unwrap()
        .expand(local_at(monday(), 10, 0), StartedBy::User);
    assert_eq!(
        times(&e, |s| s.routine.as_deref() == Some("weather")),
        ["10:05", "12:05"]
    );
    assert_eq!(times(&e, |s| s.kind == "retro"), ["13:45"]);
    assert_eq!(
        times(&e, |s| s.routine.as_deref() == Some("sign_off")),
        ["14:00"]
    );
    let e = c
        .find("6h")
        .unwrap()
        .expand(local_at(monday(), 10, 0), StartedBy::User);
    assert_eq!(
        times(&e, |s| s.routine.as_deref() == Some("weather")),
        ["10:05", "12:05", "14:05"]
    );
    assert_eq!(
        times(&e, |s| s.routine.as_deref() == Some("tease")),
        ["12:30"]
    );
}

#[test]
fn a_user_program_overrides_its_preset_only_where_it_says() {
    let text = std::fs::read_to_string(fixture_dir().join("config/programs.user.toml")).unwrap();
    let c = Catalog::from_text(&text);
    assert!(c.error.is_none(), "{:?}", c.error);
    let mine = c.find("My workday").unwrap();
    assert!(mine.auto());
    assert_eq!(mine.base().talk_cap_seconds(), 180.);
    assert_eq!(mine.dayparts().len(), 4, "the preset's dayparts");
    assert_eq!(
        mine.cfg.quiet.as_ref().unwrap()[0].label.as_deref(),
        Some("Tea")
    );
    let deep = c.find("Deep work").unwrap();
    assert_eq!(deep.span_text(), "1h30m");
    assert_eq!(deep.meetings(), "remind");
    assert_eq!(deep.hosts(), RANDOM, "the writer draws its readers");
    assert!(deep.base().news_minutes().is_empty());
    // The auto program is due inside its span on its days.
    assert_eq!(
        c.auto_due(local_at(monday(), 10, 0)).map(|p| p.name()),
        Some("My workday")
    );
    assert!(c.auto_due(local_at(monday(), 8, 59)).is_none());
    assert!(
        c.auto_due(local_at(monday().pred_opt().unwrap(), 10, 0))
            .is_none(),
        "Sunday"
    );
}

fn clock_day(date: NaiveDate) -> DayFile {
    ClockConfig::default().expand(date)
}

#[test]
fn start_stop_and_switch_on_a_day_file() {
    let c = Catalog::builtin();
    let mut day = clock_day(monday());
    let now = local_at(monday(), 14, 7);
    // A [schedule] slot that is ready stays (superseded), an empty one goes.
    day.get_mut("20270104-1430-routine-weather").unwrap().state = SlotState::Ready;
    let e = c.find("2h focus").unwrap().expand(now, StartedBy::User);
    day.start_program(&e, &clock_day(monday()), now);
    assert_eq!(on_air(&day, now).map(|p| p.name.as_str()), Some("2h focus"));
    let w = day.get("20270104-1430-routine-weather").unwrap();
    assert_eq!(
        (w.state, w.reason),
        (SlotState::Skipped, Some(Reason::Superseded))
    );
    assert!(
        day.get("20270104-1530-routine-weather").is_none(),
        "empty: gone"
    );
    let news = day.get("20270104-1415-news").unwrap();
    assert_eq!(
        news.program.as_deref(),
        Some("2h focus"),
        "the same id joins"
    );
    assert!(
        day.get("20270104-0900-routine-time_check").is_some(),
        "the past stays"
    );
    // Switch to the 4h half day at 14:30.
    let later = local_at(monday(), 14, 30);
    let e4 = c
        .find("4h half day")
        .unwrap()
        .expand(later, StartedBy::User);
    day.start_program(&e4, &clock_day(monday()), later);
    assert_eq!(day.program.as_ref().unwrap().name, "4h half day");
    assert!(
        day.get("20270104-1607-routine-sign_off").is_none(),
        "the old one's future went"
    );
    assert!(day.get("20270104-1830-routine-sign_off").is_some());
    // Stop: the [schedule] clock is back for the rest of the day.
    let stop = local_at(monday(), 15, 2);
    assert!(day.stop_program(&clock_day(monday()), stop));
    assert!(on_air(&day, stop).is_none());
    assert_eq!(day.program.as_ref().unwrap().stopped_at, Some(stop));
    assert!(day.get("20270104-1830-routine-sign_off").is_none());
    assert!(day.get("20270104-1515-news").unwrap().program.is_none());
    let text = serde_json::to_string_pretty(&day).unwrap();
    let again: DayFile = serde_json::from_str(&text).unwrap();
    assert_eq!(again, day);
}

#[test]
fn the_users_meeting_edits() {
    let path = fixture_dir().join("state/slots-2027-01-08.json");
    let mut day = store::read(&path).unwrap().unwrap();
    let now = local_at(friday(), 14, 12);
    let m = day.meeting_for(None, now).unwrap().id.clone();
    assert_eq!(m, "20270108-1400-meeting-5e1f0a2b");
    assert!(day.extend_meeting(&m, 5, now));
    let after = "20270108-1445-reminder-5e1f0a2b-after";
    assert_eq!(hm(day.get(after).unwrap().at), "14:50");
    assert!(day.block(&m).unwrap().locked);
    assert!(day.end_meeting(&m, now));
    assert_eq!(day.block(&m).unwrap().ends_at, now);
    assert_eq!(day.get(after).unwrap().at, now);
    let mut day = store::read(&path).unwrap().unwrap();
    assert!(day.cancel_silence(&m, now));
    assert_eq!(day.block(&m).unwrap().state, BlockState::Cancelled);
    assert_eq!(day.get(after).unwrap().state, SlotState::Skipped);
    let news = day.get("20270108-1430-news").unwrap();
    assert_eq!(
        (news.state, news.reason),
        (SlotState::Empty, None),
        "back to its rules"
    );
    // The next one, from its reminder slot.
    let next = day
        .meeting_for(Some("20270108-1625-reminder-9c3d7e10"), now)
        .unwrap();
    assert_eq!(next.id, "20270108-1630-meeting-9c3d7e10");
    assert_eq!(next.name(), "a meeting");
}

#[test]
fn talk_estimates_and_priorities() {
    let path = fixture_dir().join("state/slots-2027-01-08.json");
    let day = store::read(&path).unwrap().unwrap();
    let at = |id: &str| day.get(id).unwrap();
    assert_eq!(estimate(at("20270108-1500-routine-time_check")), 8.);
    assert_eq!(estimate(at("20270108-1730-retro")), 90.);
    assert_eq!(priority(at("20270108-1445-reminder-5e1f0a2b-after")), 1);
    assert_eq!(priority(at("20270108-1500-routine-weather")), 6);
    assert!(priority(at("20270108-1730-retro")) < priority(at("20270108-1530-news")));
    // 13:30 news (15.1 s) aired in the 14:00 hour local? It aired 13:31.
    let t = aired_talk(&day, local_at(friday(), 13, 59));
    assert!(
        (t - (15.1 + 11.8)).abs() < 0.01,
        "13:31 news + 13:55 reminder: {t}"
    );
    assert_eq!(mmss(240.), "4:00");
}

/// H in the picker: one -> alternate -> random -> by_daypart (with
/// dayparts) -> one.
#[test]
fn hosts_cycle_through_random() {
    let mut seen = vec!["one"];
    for _ in 0..4 {
        seen.push(next_hosts(seen.last().unwrap(), true));
    }
    assert_eq!(seen, ["one", "alternate", "random", "by_daypart", "one"]);
    assert_eq!(next_hosts("random", false), "one");
}
