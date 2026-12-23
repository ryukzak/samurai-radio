use super::rules::{self, News};
use super::*;
use crate::settings::tests::temp_dir;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts/fixtures")
}

pub(crate) fn friday() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()
}

/// Local `h:m` on `date`, in UTC.
pub(crate) fn local_at(date: NaiveDate, h: u32, m: u32) -> DateTime<Utc> {
    date.and_hms_opt(h, m, 0)
        .unwrap()
        .and_local_timezone(Local)
        .earliest()
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn the_contract_fixture_reads_and_writes_back_the_same() {
    let path = fixture_dir().join("state/slots-2026-12-18.json");
    let day = store::read(&path).unwrap().unwrap();
    assert_eq!(day.slots.len(), 15);
    let states: HashSet<SlotState> = day.slots.iter().map(|s| s.state).collect();
    assert_eq!(states.len(), 8, "every state: {states:?}");
    let text = serde_json::to_string(&day).unwrap();
    let again: DayFile = serde_json::from_str(&text).unwrap();
    assert_eq!(again, day);
    let orig: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let ours: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(orig, ours, "same JSON, field for field");
}

#[test]
fn the_default_clock_makes_36_slots_on_a_weekday_and_none_on_saturday() {
    let c = ClockConfig::default();
    let day = c.expand(friday());
    println!(
        "  Fri 18 Dec: {} slots, first {} last {}",
        day.slots.len(),
        day.slots[0].id,
        day.slots.last().unwrap().id
    );
    assert_eq!(day.slots.len(), 36);
    assert_eq!(day.slots[0].id, "20261218-0900-routine-time_check");
    assert_eq!(day.slots[0].at, local_at(friday(), 9, 0));
    assert!(day.get("20261218-1730-retro").is_some());
    assert!(
        day.get("20261218-1730-routine-weather").is_none(),
        "the retro replaces it"
    );
    assert!(day.get("20261218-1745-news").is_some());
    assert!(
        day.get("20261218-1800-routine-time_check").is_none(),
        "18:00 is closed"
    );
    let news = day.get("20261218-1415-news").unwrap();
    assert_eq!(
        (news.policy, news.window_minutes, news.hardness, news.origin),
        (
            Some(Policy::IfNews),
            Some(15),
            Hardness::Soft,
            Origin::Clock
        )
    );
    assert_eq!(c.expand(friday()), day, "same input, same file");
    let saturday = friday().succ_opt().unwrap();
    assert!(c.expand(saturday).slots.is_empty());
    let off = ClockConfig {
        enabled: false,
        ..ClockConfig::default()
    };
    assert!(off.expand(friday()).slots.is_empty());
}

#[test]
fn the_schedule_table_of_config_toml_is_read_with_defaults() {
    let dir = temp_dir("slots-config");
    let path = dir.join("config.toml");
    assert_eq!(ClockConfig::load(&path), ClockConfig::default(), "no file");
    std::fs::write(
        &path,
        "[player]\nair_mode = \"auto\"\n\n[schedule]\nhours = \"10:00-12:00\"\nlead_minutes = 30\n",
    )
    .unwrap();
    let c = ClockConfig::load(&path);
    assert_eq!(c.hours, "10:00-12:00");
    assert_eq!(c.lead_minutes, 30);
    assert_eq!(c.clock, ClockConfig::default().clock, "the default clock");
    assert_eq!(
        c.expand(friday()).slots.len(),
        9,
        "8 hourly + the daily retro"
    );
    assert_ne!(c.hash(), ClockConfig::default().hash());
    // The fixture TOML is the default clock.
    let fx = std::fs::read_to_string(fixture_dir().join("config/schedule.toml")).unwrap();
    std::fs::write(&path, fx).unwrap();
    assert_eq!(ClockConfig::load(&path), ClockConfig::default());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_writers_keep_every_change() {
    let dir = temp_dir("slots-flock");
    let path = store::path(&dir, friday());
    let c = ClockConfig::default();
    let mut handles = vec![];
    for t in 0..2 {
        let path = path.clone();
        let c = c.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..50 {
                // A write gives up after a short wait ("busy") and the
                // station tries again on its next tick: so does this test
                // (on a loaded machine one writer can wait past it).
                let mut tries = 0;
                loop {
                    let r = store::update(
                        &path,
                        || c.expand(friday()),
                        |d| {
                            let at = d.slots[0].at;
                            let mut s = Slot::new(
                                format!("20261218-0900-user-{t}_{i}"),
                                at,
                                "news",
                                Hardness::Soft,
                                Origin::User,
                            );
                            s.window_minutes = Some(15);
                            d.slots.push(s);
                            true
                        },
                    );
                    match r {
                        Ok(_) => break,
                        Err(e) if e.to_string().contains("is busy") && tries < 100 => tries += 1,
                        Err(e) => panic!("{e:#}"),
                    }
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let day = store::read(&path).unwrap().unwrap();
    assert_eq!(day.slots.len(), 36 + 100, "no change lost");
    assert_eq!(day.rev, 100);
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

fn news_slot(at: DateTime<Utc>) -> Slot {
    let mut s = Slot::new("x".into(), at, "news", Hardness::Soft, Origin::Clock);
    s.window_minutes = Some(15);
    s
}

#[test]
fn news_rules_gap_and_cap() {
    let c = ClockConfig::default();
    let t = |h, m| local_at(friday(), h, m);
    // A merge news at 13:12: the 13:15 slot waits until 13:22 (inside its
    // window), the 13:45 one is free.
    let airings = [t(13, 12)];
    assert_eq!(
        rules::check(&news_slot(t(13, 15)), t(13, 15), &airings, &c),
        News::Wait(t(13, 22))
    );
    assert_eq!(
        rules::check(&news_slot(t(13, 45)), t(13, 45), &airings, &c),
        News::Go
    );
    // A 5-minute window cannot wait that long: skipped for the gap.
    let mut short = news_slot(t(13, 15));
    short.window_minutes = Some(5);
    assert_eq!(
        rules::check(&short, t(13, 15), &airings, &c),
        News::Skip(Reason::NewsGap)
    );
    // Three in the hour: the fourth waits for the first to be an hour old.
    let three = [t(13, 0), t(13, 20), t(13, 40)];
    assert_eq!(
        rules::check(&news_slot(t(13, 55)), t(13, 55), &three, &c),
        News::Wait(t(14, 0))
    );
    let mut tight = news_slot(t(13, 52));
    tight.window_minutes = Some(5);
    assert_eq!(
        rules::check(&tight, t(13, 52), &three, &c),
        News::Skip(Reason::NewsCap)
    );
    // Not news: always free.
    let mut weather = news_slot(t(13, 15));
    weather.kind = "routine".into();
    weather.routine = Some("weather".into());
    assert_eq!(rules::check(&weather, t(13, 15), &airings, &c), News::Go);
    let mut breaking = news_slot(t(13, 15));
    breaking.origin = Origin::Breaking;
    assert_eq!(rules::check(&breaking, t(13, 15), &airings, &c), News::Go);
}

#[test]
fn desk_edits_lock_skip_move_add_and_reopen() {
    let dir = temp_dir("slots-desk");
    let mut desk = Desk::new(dir.clone(), ClockConfig::default());
    let utc = local_at(friday(), 14, 11);
    assert!(desk.refresh(utc), "made from the clock");
    assert!(desk.path.ends_with("slots-2026-12-18.json"));
    assert_eq!(desk.slots().len(), 36);
    let id = "20261218-1415-news";
    assert_eq!(desk.toggle_lock(id, utc), Some(true));
    assert_eq!(desk.skip(id, utc), Some("skipped"));
    assert_eq!(desk.slot(id).unwrap().reason, Some(Reason::User));
    assert_eq!(desk.skip(id, utc), Some("un-skipped"));
    assert_eq!(desk.slot(id).unwrap().state, SlotState::Empty);
    let to = desk.move_by(id, 5, utc).unwrap();
    assert_eq!(to, local_at(friday(), 14, 20));
    assert_eq!(desk.slot(id).unwrap().at, to, "same id, new time");
    let user = desk
        .add_user(
            local_at(friday(), 14, 40),
            "news",
            None,
            Hardness::Soft,
            Some("Say happy birthday"),
            None,
            utc,
        )
        .unwrap();
    assert_eq!(user, "20261218-1440-user-1");
    assert_eq!(desk.skip(&user, utc), Some("deleted"));
    assert!(desk.slot(&user).is_none());
    // Another program wrote: the next refresh reads it.
    store::update(
        &desk.path,
        || unreachable!(),
        |d| {
            d.get_mut("20261218-1430-routine-weather").unwrap().state = SlotState::Skipped;
            d.get_mut("20261218-1430-routine-weather").unwrap().reason =
                Some(Reason::NothingChanged);
            true
        },
    )
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    desk.refresh(utc);
    assert_eq!(
        desk.slot("20261218-1430-routine-weather").unwrap().state,
        SlotState::Skipped
    );
    assert!(desk.reopen("20261218-1430-routine-weather", utc));
    assert_eq!(
        desk.slot("20261218-1430-routine-weather").unwrap().state,
        SlotState::Empty
    );
    let rev = desk.day.as_ref().unwrap().rev;
    assert_eq!(rev, 8, "one rev per change");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn player_schedule_json_moves_into_migrated_slots_once() {
    let dir = temp_dir("slots-migrate");
    let dirs = crate::jingles::Dirs::under(&dir);
    let lib = dirs.library.clone();
    std::fs::create_dir_all(&lib).unwrap();
    let fx = fixture_dir().join("segments");
    for ext in ["segment.json", "m4a"] {
        std::fs::copy(
            fx.join(format!("fx-003-station-id.{ext}")),
            lib.join(format!("fx-003-station-id.{ext}")),
        )
        .unwrap();
    }
    let sched = dir.join("state/player-schedule.json");
    let utc = local_at(friday(), 14, 0);
    let mut old = Schedule::load(&sched);
    old.add(
        "lib:fx-003-station-id",
        "station id",
        "station_id",
        When::AfterTrack,
        "after this track",
        utc,
    );
    old.add(
        "lib:fx-003-station-id",
        "station id",
        "station_id",
        When::At {
            at: local_at(friday(), 14, 30),
        },
        "at 14:30",
        utc,
    );
    old.add(
        "lib:fx-003-station-id",
        "station id",
        "station_id",
        When::BeforeEpisode {
            url: "u78".into(),
            label: "#78 Artist".into(),
        },
        "before #78 Artist",
        utc,
    );
    old.add(
        "script:gone",
        "gone",
        "news",
        When::At {
            at: local_at(friday(), 15, 0),
        },
        "at 15:00",
        utc,
    );
    let mut desk = Desk::new(dirs.state.clone(), ClockConfig::default());
    desk.refresh(utc);
    let list = crate::jingles::list(&dirs);
    assert_eq!(migrate::migrate(&mut desk, &sched, &list, utc), 4);
    assert!(!sched.exists() && dir.join("state/player-schedule.json.migrated").exists());
    let migrated: Vec<&Slot> = desk
        .slots()
        .iter()
        .filter(|s| s.origin == Origin::Migrated)
        .collect();
    for s in &migrated {
        println!(
            "  {} {:?} {:?} {:?} {:?}",
            s.id,
            s.hardness,
            s.state,
            s.anchor.as_ref().map(|a| a.kind),
            s.headline
        );
    }
    assert_eq!(migrated.len(), 4);
    let timed = migrated
        .iter()
        .find(|s| s.at == local_at(friday(), 14, 30))
        .unwrap();
    assert_eq!(
        (timed.hardness, timed.state, timed.locked),
        (Hardness::Hard, SlotState::Ready, true)
    );
    assert_eq!(
        timed.segment_id.as_deref(),
        Some("library/fx-003-station-id")
    );
    assert_eq!(
        migrate::jingle_for(timed, &list).unwrap().key,
        "lib:fx-003-station-id"
    );
    assert!(migrated.iter().any(|s| {
        s.anchor
            .as_ref()
            .is_some_and(|a| a.kind == AnchorKind::AfterTrack)
    }));
    assert!(migrated.iter().any(|s| {
        s.anchor
            .as_ref()
            .is_some_and(|a| a.kind == AnchorKind::BeforeEpisode && a.url.as_deref() == Some("u78"))
    }));
    let gone = migrated
        .iter()
        .find(|s| s.script_id.as_deref() == Some("gone"))
        .unwrap();
    assert_eq!(
        gone.state,
        SlotState::Voicing,
        "waits for its script's voice"
    );
    assert_eq!(migrate::migrate(&mut desk, &sched, &list, utc), 0, "once");
    std::fs::remove_dir_all(dir).unwrap();
}

use crate::schedule::{Schedule, When};

#[test]
fn a_slot_of_an_old_library_take_finds_the_station_voice_take() {
    use crate::jingles::{self, STATION_VOICE, tests::add_take};
    let (home, dirs) = jingles::tests::seed("slot-library-voice");
    let mut slot = Slot::new(
        "s1".into(),
        local_at(friday(), 14, 30),
        "routine",
        Hardness::Hard,
        Origin::User,
    );
    slot.segment_id = Some("library/lib-station-id-B".into());
    let list = jingles::list(&dirs);
    assert_eq!(
        migrate::jingle_for(&slot, &list).unwrap().key,
        "lib:lib-station-id-B"
    );
    // The station voice's take arrives and the B one is moved away.
    add_take(&dirs, &format!("lib-station-id-{STATION_VOICE}"));
    for ext in [".segment.json", ".m4a"] {
        std::fs::remove_file(dirs.library.join(format!("lib-station-id-B{ext}"))).unwrap();
    }
    let list = jingles::list(&dirs);
    assert_eq!(
        migrate::jingle_for(&slot, &list).unwrap().key,
        format!("lib:lib-station-id-{STATION_VOICE}")
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_broken_day_file_is_kept_aside_and_a_fresh_day_made() {
    let dir = temp_dir("slots-broken");
    std::fs::create_dir_all(&dir).unwrap();
    let path = store::path(&dir, friday());
    std::fs::write(&path, "{ not json").unwrap();
    let mut desk = Desk::new(dir.clone(), ClockConfig::default());
    let utc = local_at(friday(), 14, 11);
    assert!(desk.refresh(utc), "a fresh day");
    assert_eq!(desk.slots().len(), 36);
    let note = desk.error.clone().expect("the LOG is told");
    assert!(
        note.contains("was broken") && note.contains(".broken-"),
        "{note}"
    );
    let aside: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".broken-"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(
        std::fs::read_to_string(dir.join(&aside[0])).unwrap(),
        "{ not json"
    );
    assert!(store::read(&path).unwrap().is_some(), "the new file parses");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_held_lock_makes_a_write_give_up_instead_of_hanging() {
    use std::os::fd::AsRawFd as _;
    let dir = temp_dir("slots-busy");
    std::fs::create_dir_all(&dir).unwrap();
    let path = store::path(&dir, friday());
    let lock = std::fs::File::create(dir.join("slots-2026-12-18.json.lock")).unwrap();
    // SAFETY: flock on a descriptor we own.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    let t = std::time::Instant::now();
    let r = store::update(&path, || ClockConfig::default().expand(friday()), |_| false);
    assert!(r.is_err());
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        t.elapsed()
    );
    drop(lock);
    assert!(store::update(&path, || ClockConfig::default().expand(friday()), |_| false).is_ok());
    std::fs::remove_dir_all(dir).unwrap();
}
