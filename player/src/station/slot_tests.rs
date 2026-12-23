//! The slot driver, headless: soft slots at a track end inside their
//! window or over the music, hard slots at their time, MANUAL vs AUTO,
//! skip, missed, ready derivation, the news rules at airing time, merge
//! news and air now. A fake clock (UTC passed to tick) and no mpv.

use super::*;
use crate::app::tests::episodes;
use crate::schedule::When;
use crate::segments::tests::fixtures;
use crate::settings::tests::temp_dir;
use crate::slots::tests::{friday, local_at};
use crate::slots::{ClockConfig, Desk, Hardness, Origin, Reason, SlotState};

struct Rig {
    s: Station,
    t0: Instant,
    /// Milliseconds of the fake monotonic clock so far.
    ms: u64,
    dir: PathBuf,
}

fn copy_fixture(id: &str, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for ext in ["segment.json", "m4a"] {
        std::fs::copy(
            fixtures().join(format!("{id}.{ext}")),
            to.join(format!("{id}.{ext}")),
        )
        .unwrap();
    }
}

/// A station on the program clock at 14:11 on Friday 18 Dec, the
/// library has fx-003 (station id); `edit` sets up the day file.
fn rig(name: &str, mode: AirMode, edit: impl FnOnce(&mut crate::slots::DayFile)) -> Rig {
    let dir = temp_dir(&format!("slots-station-{name}"));
    copy_fixture("fx-003-station-id", &dir.join("segments/library"));
    std::fs::create_dir_all(dir.join("segments")).unwrap();
    let path = crate::slots::store::path(&dir.join("state"), friday());
    crate::slots::store::update(
        &path,
        || ClockConfig::default().expand(friday()),
        |d| {
            edit(d);
            true
        },
    )
    .unwrap();
    let t0 = Instant::now();
    let settings = PlayerSettings {
        min_gap_minutes: 0.,
        air_mode: mode,
        ..PlayerSettings::default()
    };
    let spool = Spool {
        segments: dir.join("segments"),
        aired: dir.join("aired"),
    };
    let mut s = Station::new(
        App::new(episodes(3), 0, String::new(), 80),
        settings,
        spool,
        t0,
    );
    s.settings.transition.on = false;
    s.start(0., t0);
    s.music_event(&Event::Paused(false));
    s.music_event(&Event::Playing);
    let desk = Desk::new(dir.join("state"), ClockConfig::default());
    let s = s.with_slots(desk, None, local_at(friday(), 14, 11));
    Rig { s, t0, ms: 0, dir }
}

/// Makes `id` ready with the library station id.
fn ready(d: &mut crate::slots::DayFile, id: &str) {
    let s = d.get_mut(id).unwrap_or_else(|| panic!("no slot {id}"));
    s.state = SlotState::Ready;
    s.segment_id = Some("library/fx-003-station-id".into());
    s.headline = Some(format!("headline of {id}"));
}

impl Rig {
    /// Ticks once a second (fake monotonic time) with UTC = `utc`; the
    /// log events.
    fn tick(&mut self, utc: DateTime<Utc>) -> Vec<String> {
        self.ms += 1100;
        let out = self.s.tick(self.t0 + Duration::from_millis(self.ms), utc);
        let ev = events(&out);
        if !ev.is_empty() {
            println!(
                "    {} {ev:?}",
                crate::timefmt::hms(utc.with_timezone(&Local))
            );
        }
        ev
    }

    /// The music is at `pos` of a 3600 s episode.
    fn music_at(&mut self, pos: f64) {
        self.s.music_event(&Event::Duration(3600.));
        self.s.music_event(&Event::Position(pos));
    }

    fn state(&self, id: &str) -> (SlotState, Option<Reason>) {
        let s = self.s.slots.as_ref().unwrap().slot(id).unwrap();
        (s.state, s.reason)
    }

    /// The segment mpv says the jingle ended.
    fn jingle_ends(&mut self) -> Vec<String> {
        self.ms += 100;
        events(&self.s.segment_event(
            &Event::Ended(End::Finished),
            self.t0 + Duration::from_millis(self.ms),
        ))
    }

    /// Ticks until the jingle is on air (at most 5 ticks).
    fn until_on_air(&mut self, utc: DateTime<Utc>) -> bool {
        for _ in 0..5 {
            if self.tick(utc).contains(&"on_air".to_string()) {
                return true;
            }
        }
        false
    }
}

fn events(out: &[Out]) -> Vec<String> {
    out.iter()
        .filter_map(|o| match o {
            Out::Log(v) => Some(v["event"].as_str().unwrap_or_default().to_string()),
            _ => None,
        })
        .collect()
}

fn t(h: u32, m: u32) -> DateTime<Utc> {
    local_at(friday(), h, m)
}

const NEWS_1415: &str = "20261218-1415-news";

#[test]
fn auto_a_soft_slot_airs_at_the_track_end_inside_its_window() {
    println!("AUTO, 14:15 news ready, the mix ends at 14:20 (inside 14:15-14:30):");
    let mut r = rig("soft-boundary", AirMode::Auto, |d| ready(d, NEWS_1415));
    r.music_at(3600. - 9. * 60.); // ends 9 min after 14:11 = 14:20
    let first = r.tick(t(14, 11));
    assert!(
        first.iter().all(|e| e == "slot"),
        "only the morning's empty slots go missed: {first:?}"
    );
    assert!(r.s.schedule.entries.is_empty(), "not before its time");
    let ev = r.tick(t(14, 15));
    assert!(
        !ev.contains(&"duck".to_string()),
        "never cuts the mix: {ev:?}"
    );
    let e = &r.s.schedule.entries[0];
    assert_eq!(e.when, When::AfterTrack, "armed for the track end");
    for _ in 0..3 {
        assert!(!r.tick(t(14, 16)).contains(&"duck".to_string()));
    }
    // The mix ends: the slot airs between the tracks.
    r.music_at(3600.);
    let out = r.s.music_event(&Event::Ended(End::Finished));
    assert_eq!(events(&out), ["between_tracks"]);
    assert!(r.until_on_air(t(14, 20)));
    assert_eq!(r.jingle_ends(), ["aired"]);
    assert_eq!(r.state(NEWS_1415).0, SlotState::Aired);
    let slot = r.s.slots.as_ref().unwrap().slot(NEWS_1415).unwrap().clone();
    println!("  slot: {:?} aired_at {:?}", slot.state, slot.aired_at);
    assert!(slot.aired_at.is_some());
    assert!(r.dir.join("aired/fx-003-station-id.aired.json").exists());
    // On disk too, and valid for the contract.
    let disk = crate::slots::store::read(&r.s.slots.as_ref().unwrap().path)
        .unwrap()
        .unwrap();
    assert_eq!(disk.get(NEWS_1415).unwrap().state, SlotState::Aired);
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn auto_a_soft_slot_airs_over_the_mix_when_no_track_ends_in_its_window() {
    let mut r = rig("soft-over", AirMode::Auto, |d| ready(d, NEWS_1415));
    r.music_at(600.); // ends at 15:01
    r.tick(t(14, 11));
    let ev = r.tick(t(14, 15));
    println!("  14:15 news, the mix ends at 15:01: {ev:?}");
    assert!(ev.contains(&"duck".to_string()) || r.until_on_air(t(14, 15)));
    r.until_on_air(t(14, 15));
    assert_eq!(r.jingle_ends(), ["aired", "unduck"]);
    assert_eq!(r.state(NEWS_1415).0, SlotState::Aired);
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_hard_slot_breaks_in_at_its_time_in_auto() {
    let mut r = rig("hard", AirMode::Auto, |d| {
        let mut s = crate::slots::Slot::new(
            "20261218-1425-reminder-a1b2c3d4".into(),
            t(14, 25),
            "routine",
            Hardness::Hard,
            Origin::Reminder,
        );
        s.routine = Some("reminder".into());
        d.slots.push(s);
        ready(d, "20261218-1425-reminder-a1b2c3d4");
    });
    r.music_at(60.);
    r.tick(t(14, 20));
    assert_eq!(r.s.schedule.entries[0].when, When::At { at: t(14, 25) });
    assert!(
        !r.tick(t(14, 24)).contains(&"duck".to_string()),
        "not before 14:25"
    );
    assert!(r.until_on_air(t(14, 25)), "at 14:25, over the music");
    assert_eq!(r.jingle_ends(), ["aired", "unduck"]);
    assert_eq!(
        r.state("20261218-1425-reminder-a1b2c3d4").0,
        SlotState::Aired
    );
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn manual_ready_slots_wait_for_the_user_then_enter_airs_one() {
    let mut r = rig("manual", AirMode::Manual, |d| {
        ready(d, NEWS_1415);
        let mut s = crate::slots::Slot::new(
            "20261218-1425-reminder-a1b2c3d4".into(),
            t(14, 25),
            "routine",
            Hardness::Hard,
            Origin::Reminder,
        );
        s.routine = Some("reminder".into());
        d.slots.push(s);
        ready(d, "20261218-1425-reminder-a1b2c3d4");
    });
    r.music_at(600.);
    for m in [15, 20, 25, 26] {
        let ev = r.tick(t(14, m));
        assert!(
            !ev.contains(&"duck".to_string()),
            "MANUAL airs nothing by itself: {ev:?}"
        );
    }
    assert!(r.s.schedule.entries.is_empty(), "nothing armed");
    assert_eq!(r.state(NEWS_1415).0, SlotState::Ready, "a suggestion");
    // Enter on the 14:15 slot: it airs now (inside the news rules or not).
    let said = r.s.air_slot_now(NEWS_1415, t(14, 27)).unwrap();
    println!("  Enter: {said}");
    assert!(r.until_on_air(t(14, 27)));
    r.jingle_ends();
    assert_eq!(r.state(NEWS_1415).0, SlotState::Aired);
    // The window passes: the reminder (hard, 30 min grace) is missed late.
    r.tick(t(14, 56));
    assert_eq!(
        r.state("20261218-1425-reminder-a1b2c3d4"),
        (SlotState::Missed, Some(Reason::Late))
    );
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_slot_armed_in_auto_is_taken_back_when_the_mode_turns_manual() {
    let mut r = rig("auto-to-manual", AirMode::Auto, |d| {
        let mut s = crate::slots::Slot::new(
            "20261218-1425-reminder-a1b2c3d4".into(),
            t(14, 25),
            "routine",
            Hardness::Hard,
            Origin::Reminder,
        );
        s.routine = Some("reminder".into());
        d.slots.push(s);
        ready(d, "20261218-1425-reminder-a1b2c3d4");
    });
    r.music_at(600.);
    r.tick(t(14, 20));
    assert_eq!(r.s.schedule.entries.len(), 1, "AUTO arms the hard reminder");
    r.s.settings.air_mode = AirMode::Manual;
    for m in [21, 25, 26, 27] {
        let ev = r.tick(t(14, m));
        assert!(
            !ev.contains(&"duck".to_string()) && !ev.contains(&"on_air".to_string()),
            "MANUAL must not air the armed slot: {ev:?}"
        );
    }
    assert!(r.s.schedule.entries.is_empty(), "taken back");
    assert_eq!(
        r.state("20261218-1425-reminder-a1b2c3d4").0,
        SlotState::Ready,
        "still a suggestion"
    );
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_skipped_slot_is_taken_back_and_a_late_one_is_missed() {
    let mut r = rig("skip", AirMode::Auto, |d| {
        ready(d, NEWS_1415);
        ready(d, "20261218-1430-routine-weather");
    });
    r.music_at(3000.); // ends 14:21: inside the 14:15 window
    r.tick(t(14, 15));
    assert_eq!(
        r.s.schedule.entries.len(),
        1,
        "14:15 armed for the track end"
    );
    let desk = r.s.slots.as_mut().unwrap();
    assert_eq!(desk.skip(NEWS_1415, t(14, 16)), Some("skipped"));
    r.tick(t(14, 16));
    assert!(r.s.schedule.entries.is_empty(), "taken back");
    assert_eq!(r.state(NEWS_1415), (SlotState::Skipped, Some(Reason::User)));
    // The 14:30 weather: the player is paused through its window.
    r.s.app.paused = true;
    r.tick(t(14, 44));
    r.tick(t(14, 46));
    assert_eq!(
        r.state("20261218-1430-routine-weather"),
        (SlotState::Missed, Some(Reason::Late))
    );
    // Empty slots whose window passed are missed too.
    assert_eq!(
        r.state("20261218-1400-routine-time_check"),
        (SlotState::Missed, Some(Reason::Late))
    );
    assert_eq!(
        r.state("20261218-1500-routine-time_check").0,
        SlotState::Empty
    );
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_voiced_script_makes_its_slot_ready_and_the_news_rules_hold_it() {
    let mut r = rig("ready", AirMode::Auto, |d| {
        let s = d.get_mut(NEWS_1415).unwrap();
        s.state = SlotState::Voicing;
        s.script_id = Some("fx-003-station-id".into());
        // News aired at 14:10: the 14:15 news waits until 14:20.
        let mut aired = crate::slots::Slot::new(
            "20261218-1410-user-1".into(),
            t(14, 10),
            "news",
            Hardness::Hard,
            Origin::User,
        );
        aired.state = SlotState::Aired;
        aired.aired_at = Some(t(14, 10));
        aired.segment_id = Some("x".into());
        d.slots.push(aired);
    });
    r.music_at(60.);
    r.tick(t(14, 15));
    assert_eq!(r.state(NEWS_1415).0, SlotState::Voicing, "no segment yet");
    // The voice writes the segment for its script.
    copy_fixture("fx-003-station-id", &r.dir.join("segments"));
    let ev = r.tick(t(14, 16));
    println!("  voiced: {ev:?}");
    assert_eq!(r.state(NEWS_1415).0, SlotState::Ready);
    assert!(
        r.s.schedule.entries.is_empty(),
        "the news gap holds it until 14:20"
    );
    r.tick(t(14, 19));
    assert!(r.s.schedule.entries.is_empty());
    r.tick(t(14, 20));
    assert_eq!(r.s.schedule.entries.len(), 1, "free at 14:20");
    assert!(r.until_on_air(t(14, 20)));
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn merge_news_still_airs_in_manual_and_becomes_a_merge_slot() {
    let mut r = rig("merge", AirMode::Manual, |_| {});
    // fx-002 as merge news (air_asap).
    let mut seg: Value = serde_json::from_slice(
        &std::fs::read(fixtures().join("fx-002-roundup.segment.json")).unwrap(),
    )
    .unwrap();
    let id = "git-merge-4ddebbf1";
    seg["id"] = json!(id);
    seg["script_id"] = json!(id);
    seg["audio"] = json!(format!("{id}.m4a"));
    seg["air_asap"] = json!(true);
    std::fs::copy(
        fixtures().join("fx-002-roundup.m4a"),
        r.dir.join(format!("segments/{id}.m4a")),
    )
    .unwrap();
    std::fs::write(
        r.dir.join(format!("segments/{id}.segment.json")),
        seg.to_string(),
    )
    .unwrap();
    r.s.settings.asap_delay_seconds = 5.;
    let ev = r.tick(t(14, 12));
    assert!(ev.contains(&"scheduled".to_string()), "{ev:?}");
    let desk = r.s.slots.as_ref().unwrap();
    let merge = desk
        .slots()
        .iter()
        .find(|s| s.origin == Origin::Merge)
        .unwrap()
        .clone();
    println!(
        "  merge slot {} {:?} {:?}",
        merge.id, merge.hardness, merge.state
    );
    assert!(merge.id.ends_with("-merge-4ddebbf"), "{}", merge.id);
    assert_eq!(
        (merge.hardness, merge.state),
        (Hardness::Hard, SlotState::Ready)
    );
    assert!(r.until_on_air(t(14, 12) + chrono::TimeDelta::seconds(6)));
    r.jingle_ends();
    assert_eq!(r.state(&merge.id).0, SlotState::Aired);
    // It counts as news: the 14:15 news slot (if it were ready) would wait.
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn air_now_in_the_studio_logs_a_user_slot() {
    let mut r = rig("studio", AirMode::Manual, |_| {});
    r.tick(t(14, 12));
    let j = jingles::find(&r.s.dirs, "lib:fx-003-station-id").unwrap();
    r.ms += 100;
    r.s.air_now(&j, r.t0 + Duration::from_millis(r.ms), t(14, 12));
    assert!(r.until_on_air(t(14, 12)));
    r.jingle_ends();
    let desk = r.s.slots.as_ref().unwrap();
    let user: Vec<_> = desk
        .slots()
        .iter()
        .filter(|s| s.origin == Origin::User)
        .collect();
    assert_eq!(user.len(), 1);
    assert_eq!(user[0].state, SlotState::Aired);
    assert_eq!(user[0].segment_id.as_deref(), Some("fx-003-station-id"));
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_row_taken_off_or_moved_in_the_studio_changes_its_slot() {
    let mut r = rig("studio-rows", AirMode::Manual, |_| {});
    r.tick(t(14, 12));
    let now = t(14, 12);
    // t in the studio: "in 10 min" and "in 20 min" rows become user slots.
    let a =
        r.s.schedule
            .add(
                "lib:fx-003-station-id",
                "station id",
                "station_id",
                When::At {
                    at: now + chrono::TimeDelta::minutes(10),
                },
                "in 10 min",
                now,
            )
            .n;
    let b =
        r.s.schedule
            .add(
                "lib:fx-003-station-id",
                "station id",
                "station_id",
                When::At {
                    at: now + chrono::TimeDelta::minutes(20),
                },
                "in 20 min",
                now,
            )
            .n;
    r.tick(now);
    let users = |r: &Rig| -> Vec<crate::slots::Slot> {
        r.s.slots
            .as_ref()
            .unwrap()
            .slots()
            .iter()
            .filter(|s| s.origin == Origin::User)
            .cloned()
            .collect()
    };
    assert_eq!(users(&r).len(), 2);
    assert!(
        users(&r)
            .iter()
            .all(|s| s.hardness == Hardness::Hard && s.state == SlotState::Ready && s.locked)
    );
    // ] moves the first row 5 min later: its slot follows.
    r.s.schedule.set_when(
        a,
        When::At {
            at: now + chrono::TimeDelta::minutes(15),
        },
        "at 14:27",
    );
    r.tick(now);
    assert!(
        users(&r).iter().any(|s| s.at == t(14, 27)),
        "{:?}",
        users(&r)
    );
    // x takes the second row off: its slot goes.
    r.s.schedule.remove(b);
    r.tick(now);
    assert_eq!(users(&r).len(), 1);
    // The first still airs at 14:27 (a user slot airs in MANUAL too).
    assert!(r.until_on_air(t(14, 27)));
    r.jingle_ends();
    assert_eq!(users(&r)[0].state, SlotState::Aired);
    std::fs::remove_dir_all(r.dir).unwrap();
}

/// The 14:15 news (window to 14:30), news aired at 14:10: the gap holds
/// it until 14:20.
fn gap_rig(name: &str) -> Rig {
    rig(name, AirMode::Auto, |d| {
        ready(d, NEWS_1415);
        let mut aired = crate::slots::Slot::new(
            "20261218-1410-user-1".into(),
            t(14, 10),
            "news",
            Hardness::Hard,
            Origin::User,
        );
        aired.state = SlotState::Aired;
        aired.aired_at = Some(t(14, 10));
        aired.segment_id = Some("x".into());
        d.slots.push(aired);
    })
}

fn secs(h: u32, m: u32, s: i64) -> DateTime<Utc> {
    t(h, m) + chrono::TimeDelta::seconds(s)
}

#[test]
fn a_soft_slot_armed_for_a_track_end_that_never_comes_airs_over_the_music_in_its_window() {
    println!("14:15 news held by the gap until 14:20, armed for a 14:25 track end:");
    let mut r = gap_rig("soft-fallback");
    r.music_at(3600. - 5. * 60.); // 5 min left at every tick: the end keeps moving
    r.tick(t(14, 15));
    assert!(r.s.schedule.entries.is_empty(), "the gap holds it");
    r.tick(t(14, 20));
    assert_eq!(r.s.schedule.entries[0].when, When::AfterTrack);
    // The track end does not come (a seek back, a longer track): it still
    // waits while the window has room.
    r.music_at(60.);
    for m in [21, 25, 29] {
        let ev = r.tick(t(14, m));
        assert!(!ev.contains(&"duck".to_string()), "{ev:?}");
        assert_eq!(r.s.schedule.entries[0].when, When::AfterTrack);
    }
    // 30 s before the window closes: over the music, never missed.
    let ev = r.tick(secs(14, 29, 30));
    assert!(
        matches!(r.s.schedule.entries[0].when, When::At { .. }),
        "falls back to a break-in: {ev:?}"
    );
    assert_eq!(r.state(NEWS_1415).0, SlotState::Ready);
    assert!(r.until_on_air(secs(14, 29, 31)), "airs inside its window");
    // The window closes while it is on air: it is not missed.
    r.tick(secs(14, 30, 5));
    assert_eq!(r.state(NEWS_1415).0, SlotState::Ready);
    assert_eq!(r.jingle_ends(), ["aired", "unduck"]);
    assert_eq!(r.state(NEWS_1415), (SlotState::Aired, None));
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_track_end_close_to_the_window_end_is_not_waited_for() {
    // The mix ends at 14:29:45: past the fallback point (14:29:30), so the
    // slot breaks in at once rather than racing its window.
    let mut r = rig("soft-late-end", AirMode::Auto, |d| ready(d, NEWS_1415));
    r.music_at(3600. - (14. * 60. + 45.));
    r.tick(t(14, 11));
    r.tick(t(14, 15));
    assert!(
        matches!(r.s.schedule.entries[0].when, When::At { .. }),
        "{:?}",
        r.s.schedule.entries
    );
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn an_ended_player_never_waits_for_a_track_end() {
    println!("the playlist ended (ENDED, no break between tracks):");
    let mut r = rig("ended", AirMode::Auto, |d| ready(d, NEWS_1415));
    // The last position mpv sent was just short of the end.
    r.music_at(3599.5);
    r.s.app.state = State::Ended;
    assert_eq!(r.s.episode_end(t(14, 15)), None, "no end will come");
    r.tick(t(14, 11));
    r.tick(t(14, 15));
    assert!(
        matches!(r.s.schedule.entries[0].when, When::At { .. }),
        "armed at once, not for a track end: {:?}",
        r.s.schedule.entries
    );
    assert!(r.until_on_air(t(14, 15)), "airs over the silence at once");
    r.jingle_ends();
    assert_eq!(r.state(NEWS_1415).0, SlotState::Aired);
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn a_slot_armed_for_the_track_end_airs_at_once_when_the_player_ends_without_a_break() {
    let mut r = gap_rig("ended-after-arm");
    r.music_at(3600. - 5. * 60.);
    r.tick(t(14, 20));
    assert_eq!(r.s.schedule.entries[0].when, When::AfterTrack);
    // The player stops for good (a single file ended, or failed) with no
    // break between tracks: the row falls back now, not at 14:29:30.
    r.s.app.state = State::Ended;
    r.tick(secs(14, 21, 0));
    assert!(
        matches!(r.s.schedule.entries[0].when, When::At { .. }),
        "{:?}",
        r.s.schedule.entries
    );
    assert!(r.until_on_air(secs(14, 21, 1)));
    r.jingle_ends();
    assert_eq!(r.state(NEWS_1415).0, SlotState::Aired);
    std::fs::remove_dir_all(r.dir).unwrap();
}

#[test]
fn slots_missed_while_the_station_was_off_say_station_offline() {
    let mut r = rig("offline", AirMode::Auto, |d| {
        ready(d, "20261218-1430-routine-weather");
    });
    let slot = |r: &Rig, id: &str| {
        r.s.slots
            .as_ref()
            .unwrap()
            .slots()
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .clone()
    };
    // The player starts at 14:11: the morning passed with no station.
    r.tick(t(14, 11));
    let morning = slot(&r, "20261218-1000-routine-time_check");
    assert_eq!(morning.state, SlotState::Missed);
    assert!(morning.offline(), "{morning:?}");
    assert_eq!(morning.summary(), "missed: station offline");
    // On air, paused through the 15:00 time check's window: it is late, not offline.
    r.tick(t(14, 12));
    r.s.app.paused = true;
    for m in 13..=59 {
        r.tick(t(14, m));
    }
    for m in 0..=20 {
        r.tick(t(15, m));
    }
    let late = slot(&r, "20261218-1500-routine-time_check");
    assert_eq!(
        (late.state, late.reason),
        (SlotState::Missed, Some(Reason::Late))
    );
    assert!(!late.offline(), "{late:?}");
    assert_eq!(late.summary(), "missed: late");
    // The Mac sleeps 15:20-16:40: the 16:00 slot passed while off air.
    r.tick(t(16, 40));
    let asleep = slot(&r, "20261218-1600-routine-time_check");
    assert!(asleep.offline(), "{asleep:?}");
    std::fs::remove_dir_all(r.dir).unwrap();
}
