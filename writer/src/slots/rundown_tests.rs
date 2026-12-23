//! The rundown pass with a fake clock and fake meetings, in +01:00 (docs/rundown-design.md P11).

use super::*;
use crate::slots::program::Programs;
use chrono::FixedOffset;

fn cet() -> FixedOffset {
    FixedOffset::east_opt(3600).unwrap()
}

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// 14 Dec 2026 is a Monday; 18 Dec a Friday.
fn date(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn presets() -> Programs {
    Programs::from_doc(&toml::Table::new()).unwrap()
}

fn ev(uid: &str, title: &str, s: &str, e: &str) -> MeetingEv {
    MeetingEv {
        uid: uid.into(),
        starts_at: at(s),
        ends_at: at(e),
        title_on_air: (!title.is_empty()).then(|| title.to_string()),
        title_hidden: title.is_empty().then_some("deny_word"),
        place: Place::None,
        maybe: false,
    }
}

/// A day file with `name` started at `s` (local `now` = `s`), refreshed with `events`.
fn started(
    ps: &Programs,
    name: &str,
    d: &str,
    now: &str,
    events: Option<&[MeetingEv]>,
) -> (DayFile, Running) {
    let sched = Schedule::default();
    let p = ps.find(name).unwrap();
    let (s, e) = p.span_for_start(at(now), None, &cet()).unwrap();
    let r = Running::new(p, s, e, None, &cet());
    let mut day = sched.new_day(date(d), &cet());
    day.program = Some(r.day_program("user"));
    let ctx = Ctx {
        sched: &sched,
        programs: ps,
        tz: &cet(),
        now: at(now),
        events,
    };
    refresh(&mut day, &ctx);
    (day, r)
}

fn ids(d: &DayFile) -> Vec<String> {
    d.slots.iter().map(|s| s.id.clone()).collect()
}

fn state(d: &DayFile, id: &str) -> (String, Option<String>) {
    let s = d
        .slot(id)
        .unwrap_or_else(|| panic!("no slot {id} in {:#?}", ids(d)));
    (s.state.clone(), s.reason.clone())
}

#[test]
fn workday_monday_is_the_27_slots_of_p4() {
    let ps = presets();
    let (d, _) = started(
        &ps,
        "Workday",
        "2026-12-14",
        "2026-12-14T08:00:00Z",
        Some(&[]),
    );
    let want = [
        "0900-routine-sign_on",
        "0915-news",
        "0945-news",
        "1000-routine-time_check",
        "1015-news",
        "1045-news",
        "1100-routine-time_check",
        "1115-news",
        "1145-news",
        "1200-routine-time_check",
        "1215-news",
        "1245-news",
        "1300-routine-time_check",
        "1315-news",
        "1330-news",
        "1400-routine-time_check",
        "1430-news",
        "1500-routine-time_check",
        "1500-routine-weather",
        "1530-news",
        "1600-routine-time_check",
        "1630-news",
        "1700-routine-time_check",
        "1715-news",
        "1730-retro",
        "1745-news",
        "1800-routine-sign_off",
    ];
    let want: Vec<String> = want.iter().map(|w| format!("20261214-{w}")).collect();
    assert_eq!(ids(&d), want);
    let held: Vec<&str> = d
        .slots
        .iter()
        .filter(|s| s.reason.as_deref() == Some("quiet"))
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(
        held,
        [
            "20261214-1245-news",
            "20261214-1300-routine-time_check",
            "20261214-1315-news"
        ]
    );
    assert!(
        d.slots
            .iter()
            .all(|s| s.program.as_deref() == Some("Workday"))
    );
    assert_eq!(
        d.slot("20261214-1730-retro").unwrap().label.as_deref(),
        Some("end of day")
    );
    assert_eq!(d.blocks.len(), 1);
    assert_eq!(d.blocks[0].id, "20261214-1230-quiet-lunch");
    assert_eq!(
        d.slot("20261214-1530-news").unwrap().daypart.as_deref(),
        Some("Afternoon")
    );
    let dp = d.program.as_ref().unwrap();
    assert_eq!(dp.dayparts.len(), 4);
    assert_eq!(dp.dayparts[1].quiet, Some(true));
}

#[test]
fn friday_workday_ends_with_the_week_retro() {
    let ps = presets();
    let (d, _) = started(
        &ps,
        "Workday",
        "2026-12-18",
        "2026-12-18T08:00:00Z",
        Some(&[]),
    );
    assert_eq!(
        d.slot("20261218-1730-retro").unwrap().label.as_deref(),
        Some("end of week")
    );
}

#[test]
fn focus_2h_at_14_07() {
    let ps = presets();
    let (d, _) = started(
        &ps,
        "2h focus",
        "2026-12-14",
        "2026-12-14T13:07:00Z",
        Some(&[]),
    );
    let prog: Vec<String> = d
        .slots
        .iter()
        .filter(|s| s.program.is_some())
        .map(|s| s.id[9..].to_string())
        .collect();
    assert_eq!(
        prog,
        [
            "1407-routine-sign_on",
            "1415-news",
            "1445-news",
            "1500-routine-time_check",
            "1515-news",
            "1545-news",
            "1607-routine-sign_off"
        ]
    );
    // The [schedule] clock: before the start, and nothing after it for the rest of the day.
    assert!(
        d.slot("20261214-1400-routine-time_check").is_none()
            || d.slot("20261214-1400-routine-time_check")
                .unwrap()
                .program
                .is_none()
    );
    assert!(d.slot("20261214-1630-routine-weather").is_none());
    assert!(
        d.slots
            .iter()
            .all(|s| s.at_utc().unwrap() >= at("2026-12-14T13:07:00Z") || s.program.is_none())
    );
}

#[test]
fn half_day_and_six_hours() {
    let ps = presets();
    let (d, _) = started(
        &ps,
        "4h half day",
        "2026-12-14",
        "2026-12-14T09:00:00Z",
        Some(&[]),
    );
    for id in [
        "1005-routine-weather",
        "1205-routine-weather",
        "1345-retro",
        "1400-routine-sign_off",
    ] {
        assert!(
            d.slot(&format!("20261214-{id}")).is_some(),
            "{id}: {:?}",
            ids(&d)
        );
    }
    assert!(d.slot("20261214-1405-routine-weather").is_none());
    let (d, _) = started(&ps, "6h", "2026-12-14", "2026-12-14T08:00:00Z", Some(&[]));
    for id in [
        "0905-routine-weather",
        "1105-routine-weather",
        "1305-routine-weather",
        "1130-routine-tease",
        "1445-retro",
        "1500-routine-sign_off",
    ] {
        assert!(
            d.slot(&format!("20261214-{id}")).is_some(),
            "{id}: {:?}",
            ids(&d)
        );
    }
}

#[test]
fn meeting_block_before_after_and_held() {
    let ps = presets();
    let evs = [ev(
        "sprint",
        "Sprint review",
        "2026-12-14T13:00:00Z",
        "2026-12-14T13:45:00Z",
    )];
    let (d, _) = started(
        &ps,
        "Workday",
        "2026-12-14",
        "2026-12-14T08:00:00Z",
        Some(&evs),
    );
    let key = key8("sprint", at("2026-12-14T13:00:00Z"));
    let bid = format!("20261214-1400-meeting-{key}");
    let b = d.block(&bid).unwrap();
    assert_eq!(
        (b.state.as_str(), b.title.as_deref(), b.daypart.as_deref()),
        ("upcoming", Some("Sprint review"), Some("Afternoon"))
    );
    let before = d.slot(&format!("20261214-1355-reminder-{key}")).unwrap();
    assert_eq!(before.routine.as_deref(), Some("meeting_before"));
    assert_eq!(before.hardness, "hard");
    assert_eq!(before.block_id.as_deref(), Some(bid.as_str()));
    let after = d
        .slot(&format!("20261214-1445-reminder-{key}-after"))
        .unwrap();
    assert_eq!(after.routine.as_deref(), Some("meeting_after"));
    assert_eq!(
        state(&d, "20261214-1400-routine-time_check"),
        ("skipped".into(), Some("meeting".into()))
    );
    assert_eq!(
        state(&d, "20261214-1430-news"),
        ("skipped".into(), Some("meeting".into()))
    );
    assert_eq!(state(&d, "20261214-1500-routine-time_check").0, "empty");
    // Idempotent.
    let mut again = d.clone();
    let sched = Schedule::default();
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &cet(),
        now: at("2026-12-14T08:00:00Z"),
        events: Some(&evs),
    };
    assert!(!refresh(&mut again, &ctx));
    // The meeting moves to 15:00: the old block cancelled, its slots superseded, the held
    // slots back; a new block with new slots.
    let moved = [ev(
        "sprint",
        "Sprint review",
        "2026-12-14T14:00:00Z",
        "2026-12-14T14:30:00Z",
    )];
    let ctx = Ctx {
        events: Some(&moved),
        ..ctx
    };
    assert!(refresh(&mut again, &ctx));
    assert_eq!(again.block(&bid).unwrap().state, "cancelled");
    assert_eq!(
        state(&again, &format!("20261214-1355-reminder-{key}")),
        ("skipped".into(), Some("superseded".into()))
    );
    assert_eq!(state(&again, "20261214-1400-routine-time_check").0, "empty");
    assert_eq!(
        state(&again, "20261214-1500-routine-time_check"),
        ("skipped".into(), Some("meeting".into()))
    );
    let k2 = key8("sprint", at("2026-12-14T14:00:00Z"));
    assert!(
        again
            .slot(&format!("20261214-1455-reminder-{k2}"))
            .is_some()
    );
    assert!(
        again
            .slot(&format!("20261214-1530-reminder-{k2}-after"))
            .is_some()
    );
    // Deleted: cancelled too.
    let ctx = Ctx {
        events: Some(&[]),
        ..ctx
    };
    refresh(&mut again, &ctx);
    assert!(
        again
            .blocks
            .iter()
            .filter(|b| b.kind == "meeting")
            .all(|b| b.state == "cancelled")
    );
    assert_eq!(state(&again, "20261214-1500-routine-time_check").0, "empty");
}

#[test]
fn joined_meetings_share_one_silence() {
    let ps = presets();
    let evs = [
        ev(
            "a",
            "Planning",
            "2026-12-14T13:00:00Z",
            "2026-12-14T13:30:00Z",
        ),
        ev("b", "", "2026-12-14T13:35:00Z", "2026-12-14T14:00:00Z"),
    ];
    let (d, _) = started(
        &ps,
        "Workday",
        "2026-12-14",
        "2026-12-14T08:00:00Z",
        Some(&evs),
    );
    let (ka, kb) = (
        key8("a", at("2026-12-14T13:00:00Z")),
        key8("b", at("2026-12-14T13:35:00Z")),
    );
    assert_eq!(
        state(&d, &format!("20261214-1355-reminder-{ka}")).0,
        "empty"
    );
    assert_eq!(
        state(&d, &format!("20261214-1430-reminder-{ka}-after")),
        ("skipped".into(), Some("meeting".into()))
    );
    assert_eq!(
        state(&d, &format!("20261214-1430-reminder-{kb}")),
        ("skipped".into(), Some("meeting".into()))
    );
    assert_eq!(
        state(&d, &format!("20261214-1500-reminder-{kb}-after")).0,
        "empty"
    );
    let b = d.block(&format!("20261214-1435-meeting-{kb}")).unwrap();
    assert_eq!(
        (b.title.as_deref(), b.title_hidden.as_deref()),
        (None, Some("deny_word"))
    );
}

#[test]
fn meeting_at_the_start_moves_the_sign_on_and_over_the_end_folds_the_sign_off() {
    let ps = presets();
    let evs = [
        ev(
            "early",
            "Standup",
            "2026-12-14T13:00:00Z",
            "2026-12-14T13:20:00Z",
        ),
        ev(
            "late",
            "Long call",
            "2026-12-14T14:50:00Z",
            "2026-12-14T15:30:00Z",
        ),
    ];
    let (d, _) = started(
        &ps,
        "2h focus",
        "2026-12-14",
        "2026-12-14T13:07:00Z",
        Some(&evs),
    );
    assert!(d.slot("20261214-1407-routine-sign_on").is_none());
    assert_eq!(state(&d, "20261214-1420-routine-sign_on").0, "empty");
    let ke = key8("early", at("2026-12-14T13:00:00Z"));
    assert!(
        !d.slots.iter().any(|s| s.id.contains(&ke)),
        "no reminder, no welcome back: {:?}",
        ids(&d)
    );
    let kl = key8("late", at("2026-12-14T14:50:00Z"));
    assert_eq!(
        state(&d, &format!("20261214-1545-reminder-{kl}")).0,
        "empty"
    );
    assert!(
        !d.slots
            .iter()
            .any(|s| s.id.ends_with(&format!("{kl}-after")))
    );
    assert_eq!(
        state(&d, "20261214-1607-routine-sign_off"),
        ("skipped".into(), Some("meeting".into()))
    );
    // The late block keeps the meeting's real end (past the program's end).
    let b = d.block(&format!("20261214-1550-meeting-{kl}")).unwrap();
    assert_eq!(b.ends_at, "2026-12-14T15:30:00Z");
}

#[test]
fn quiet_holds_lunch_and_a_user_quiet_span() {
    let t = "[[program]]\nname = \"Mine\"\npreset = \"workday\"\nquiet = [{ from = \"16:00\", to = \"16:20\", label = \"Tea\" }]\n";
    let ps = Programs::from_doc(&t.parse().unwrap()).unwrap();
    let (d, _) = started(&ps, "Mine", "2026-12-14", "2026-12-14T08:00:00Z", Some(&[]));
    assert!(d.block("20261214-1600-quiet-tea").is_some());
    assert_eq!(
        state(&d, "20261214-1600-routine-time_check"),
        ("skipped".into(), Some("quiet".into()))
    );
    assert_eq!(state(&d, "20261214-1630-news").0, "empty");
    // A merge news at 12:40 waits for the end of Lunch.
    let mut d = d;
    d.slots
        .push(merge("20261214-1240-merge-x", "2026-12-14T11:40:00Z", 20.0));
    d.sort();
    let sched = Schedule::default();
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &cet(),
        now: at("2026-12-14T11:40:30Z"),
        events: Some(&[]),
    };
    refresh(&mut d, &ctx);
    let m = d.slot("20261214-1240-merge-x").unwrap();
    assert_eq!(m.block_id.as_deref(), Some("20261214-1230-quiet-lunch"));
    assert_eq!(m.note.as_deref(), Some("held: quiet until 13:30"));
    assert_eq!(m.state, "voicing");
}

fn merge(id: &str, t: &str, secs: f64) -> Slot {
    let mut s = Slot::new(id.into(), at(t), "news", "merge");
    s.hardness = "hard".into();
    s.state = day::VOICING.into();
    s.script_id = Some(format!("git-{id}"));
    s.seconds = Some(secs);
    s
}

fn fill(d: &mut DayFile, id: &str) {
    let s = d.slot_mut(id).unwrap();
    s.state = day::VOICING.into();
    s.script_id = Some(format!("slot-{id}"));
}

#[test]
fn talk_cap_drops_tease_then_weather_then_station_id_never_the_reminder() {
    // 6h from 08:00 local: tease at 10:30 local (+2:30) is in the 10:00 hour with the 10:00
    // station id and a weather at 10:05? No: weather at 09:05, 11:05. Use a program of our own.
    let t = "[[program]]\nname = \"Cap\"\nlength = \"3h\"\nweather_at = [\"+1:05\"]\ntease_at = [\"+1:30\"]\nnews_every = 0\ntalk_cap_min_per_hour = 3\n";
    let ps = Programs::from_doc(&t.parse().unwrap()).unwrap();
    let evs = [ev(
        "m",
        "Retro",
        "2026-12-14T10:00:00Z",
        "2026-12-14T10:30:00Z",
    )];
    let (mut d, _) = started(&ps, "Cap", "2026-12-14", "2026-12-14T08:00:00Z", Some(&evs));
    // The 10:00 local hour: station id 10:00, weather 10:05, tease 10:30, the reminder 10:55.
    for id in [
        "20261214-1000-routine-time_check",
        "20261214-1005-routine-weather",
        "20261214-1030-routine-tease",
    ] {
        fill(&mut d, id);
    }
    let k = key8("m", at("2026-12-14T10:00:00Z"));
    fill(&mut d, &format!("20261214-1055-reminder-{k}"));
    let sched = Schedule::default();
    let mut ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &cet(),
        now: at("2026-12-14T08:01:00Z"),
        events: Some(&evs),
    };
    assert!(!refresh(&mut d, &ctx), "8 + 20 + 15 + 12 s fits in 3 min");
    // Three merges of 50 s: 205 s > 180 s: the tease goes (205 - 15 = 190 > 180: the weather too).
    for (i, m) in ["1010", "1015", "1020"].iter().enumerate() {
        d.slots.push(merge(
            &format!("20261214-{m}-merge-{i}"),
            &format!("2026-12-14T09:{}:00Z", &m[2..]),
            50.0,
        ));
    }
    d.sort();
    refresh(&mut d, &ctx);
    assert_eq!(
        state(&d, "20261214-1030-routine-tease"),
        ("skipped".into(), Some("talk_cap".into()))
    );
    assert_eq!(
        state(&d, "20261214-1005-routine-weather"),
        ("skipped".into(), Some("talk_cap".into()))
    );
    assert_eq!(state(&d, "20261214-1000-routine-time_check").0, "voicing");
    // A fourth merge: the station id goes, never the reminder.
    d.slots
        .push(merge("20261214-1025-merge-3", "2026-12-14T09:25:00Z", 50.0));
    d.sort();
    refresh(&mut d, &ctx);
    assert_eq!(
        state(&d, "20261214-1000-routine-time_check"),
        ("skipped".into(), Some("talk_cap".into()))
    );
    assert_eq!(
        state(&d, &format!("20261214-1055-reminder-{k}")).0,
        "voicing"
    );
    // Room again (two merges gone): the station id comes back first, then the weather.
    d.slots
        .retain(|s| !s.id.ends_with("merge-3") && !s.id.ends_with("merge-2"));
    ctx.now = at("2026-12-14T08:02:00Z");
    refresh(&mut d, &ctx);
    assert_eq!(state(&d, "20261214-1000-routine-time_check").0, "empty");
    assert_eq!(state(&d, "20261214-1005-routine-weather").0, "empty");
    assert_eq!(state(&d, "20261214-1030-routine-tease").0, "empty");
}

#[test]
fn talk_cap_3_vs_5_at_plan_time() {
    let ps = presets();
    let (mut d, r) = started(
        &ps,
        "4h half day",
        "2026-12-14",
        "2026-12-14T09:00:00Z",
        Some(&[]),
    );
    d.slots.push(merge(
        "20261214-1110-merge-a",
        "2026-12-14T10:10:00Z",
        200.0,
    ));
    d.sort();
    let w = d.slot("20261214-1100-routine-time_check").unwrap().clone();
    let h = hour_of(&cet(), w.at_utc().unwrap());
    // Cap 4 min: 200 + 8 fits; 200 + 8 + 15 (news) fits; +15 more does not.
    assert!(!fit_hour(
        &mut d.clone(),
        &r,
        &cet(),
        h,
        at("2026-12-14T09:00:00Z"),
        Some(&w)
    ));
    fill(&mut d, "20261214-1100-routine-time_check");
    fill(&mut d, "20261214-1115-news");
    let n2 = d.slot("20261214-1145-news").unwrap().clone();
    // Cap 4: 200 + 8 + 15 + 15 = 238 s fits.
    assert!(!fit_hour(
        &mut d.clone(),
        &r,
        &cet(),
        h,
        at("2026-12-14T09:00:00Z"),
        Some(&n2)
    ));
    let mut tight = r.clone();
    for p in tight.parts.iter_mut() {
        p.s.talk_cap_min_per_hour = 3.0;
    }
    assert!(
        fit_hour(
            &mut d.clone(),
            &tight,
            &cet(),
            h,
            at("2026-12-14T09:00:00Z"),
            Some(&n2)
        ),
        "cap 3: 200 + 8 + 15 + 15 > 180"
    );
    let mut loose = r.clone();
    for p in loose.parts.iter_mut() {
        p.s.talk_cap_min_per_hour = 5.0;
    }
    assert!(!fit_hour(
        &mut d.clone(),
        &loose,
        &cet(),
        h,
        at("2026-12-14T09:00:00Z"),
        Some(&n2)
    ));
}

#[test]
fn stop_cancels_future_blocks_and_gives_the_clock_back() {
    let ps = presets();
    let evs = [ev(
        "m",
        "Sync",
        "2026-12-14T14:00:00Z",
        "2026-12-14T14:30:00Z",
    )];
    let (mut d, _) = started(
        &ps,
        "Workday",
        "2026-12-14",
        "2026-12-14T08:00:00Z",
        Some(&evs),
    );
    if let Some(p) = d.program.as_mut() {
        p.stopped_at = Some("2026-12-14T11:00:00Z".into());
    }
    let sched = Schedule::default();
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &cet(),
        now: at("2026-12-14T11:00:00Z"),
        events: Some(&evs),
    };
    refresh(&mut d, &ctx);
    assert!(
        d.blocks
            .iter()
            .filter(|b| b.kind == "meeting")
            .all(|b| b.state == "cancelled")
    );
    assert!(
        d.blocks
            .iter()
            .filter(|b| b.kind == "quiet" && b.start().unwrap() > ctx.now)
            .all(|b| b.state == "cancelled")
    );
    let k = key8("m", at("2026-12-14T14:00:00Z"));
    assert!(
        d.slot(&format!("20261214-1455-reminder-{k}")).is_none(),
        "an empty meeting_before goes"
    );
    // The [schedule] clock is back from the stop: 15:30 weather.
    assert!(d.slot("20261214-1530-routine-weather").is_some());
    assert!(d.slot("20261214-1800-routine-sign_off").is_none());
    assert!(
        d.slot("20261214-1100-routine-time_check").is_some(),
        "the past stays"
    );
}

#[test]
fn auto_start_once() {
    let t = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../contracts/fixtures/config/programs.user.toml"
    ))
    .unwrap();
    let ps = Programs::from_doc(&t.parse().unwrap()).unwrap();
    let sched = Schedule::default();
    let d = sched.new_day(date("2026-12-14"), &cet());
    assert!(auto_start(&d, None, &ps, at("2026-12-14T07:59:00Z"), &cet()).is_none());
    let r = auto_start(&d, None, &ps, at("2026-12-14T08:00:30Z"), &cet()).unwrap();
    assert_eq!(r.started_at, at("2026-12-14T08:00:00Z"));
    // Seen at 09:40: from then.
    let r = auto_start(&d, None, &ps, at("2026-12-14T08:40:00Z"), &cet()).unwrap();
    assert_eq!(r.started_at, at("2026-12-14T08:40:00Z"));
    // Saturday: no.
    let sat = sched.new_day(date("2026-12-19"), &cet());
    assert!(auto_start(&sat, None, &ps, at("2026-12-19T08:30:00Z"), &cet()).is_none());
    // Stopped by the user: not again.
    let mut d2 = d.clone();
    d2.program = Some(r.day_program("auto"));
    d2.program.as_mut().unwrap().stopped_at = Some("2026-12-14T09:00:00Z".into());
    assert!(auto_start(&d2, None, &ps, at("2026-12-14T10:00:00Z"), &cet()).is_none());
}

#[test]
fn the_contract_fixture_day_round_trips_with_unknown_fields() {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../contracts/fixtures/state/slots-2027-01-08.json"
    );
    let raw = std::fs::read_to_string(p).unwrap();
    let want: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let d: DayFile = serde_json::from_str(&raw).unwrap();
    let got: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
    assert_eq!(got, want, "a field of the fixture is lost on rewrite");
    // A field from a newer contract survives too, at every level.
    let mut v = want.clone();
    v["future"] = serde_json::json!({"x": 1});
    v["program"]["future"] = serde_json::json!(2);
    v["blocks"][0]["future"] = serde_json::json!(3);
    v["slots"][0]["future"] = serde_json::json!(4);
    let d: DayFile = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(serde_json::to_value(&d).unwrap(), v);
}

#[test]
fn the_fixture_day_at_14_12_keeps_the_active_meeting_and_the_past() {
    // The fixture's Friday at 14:12 inside the Sprint review: a plan pass may add what its
    // excerpt left out, but never touches the active block, its held merge, or the past.
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../contracts/fixtures/state/slots-2027-01-08.json"
    );
    let mut d: DayFile = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let before = d.clone();
    let ps = presets();
    let sched = Schedule::default();
    let evs = [
        ev(
            "fixture-sprint-review",
            "Sprint review",
            "2027-01-08T13:00:00Z",
            "2027-01-08T13:45:00Z",
        ),
        ev(
            "fixture-private-1630",
            "",
            "2027-01-08T15:30:00Z",
            "2027-01-08T15:50:00Z",
        ),
    ];
    let now = at("2027-01-08T13:12:00Z");
    let ctx = Ctx {
        sched: &sched,
        programs: &ps,
        tz: &cet(),
        now,
        events: Some(&evs),
    };
    refresh(&mut d, &ctx);
    for b in &before.blocks {
        if b.state != "upcoming" {
            assert_eq!(d.block(&b.id), Some(b), "{}", b.id);
        }
    }
    for s in &before.slots {
        if s.at_utc().unwrap() < now {
            assert_eq!(d.slot(&s.id), Some(s), "{}", s.id);
        } else if s.origin != "clock" {
            let n = d.slot(&s.id).unwrap_or_else(|| panic!("{} gone", s.id));
            assert_eq!(
                (&n.state, &n.block_id, &n.script_id),
                (&s.state, &s.block_id, &s.script_id),
                "{}",
                s.id
            );
        }
    }
    // No second block for the same occurrence (the fixture's keys are not this writer's).
    assert_eq!(
        d.blocks
            .iter()
            .filter(|b| b.kind == "meeting" && b.state != "cancelled")
            .count(),
        2
    );
    assert_eq!(
        state(&d, "20270108-1630-news"),
        ("skipped".into(), Some("meeting".into()))
    );
}

/// The player's picker set news every 15 min for the rest of the run (`news_every` in the day
/// file's `program`) and added the new grid's slots: a plan pass keeps them, adds the ones it
/// lacks and keeps the override; the past stays. Without the override the pass drops them.
#[test]
fn the_users_news_grid_sticks_across_a_plan_pass() {
    let ps = presets();
    let sched = Schedule::default();
    let pass = |d: &mut DayFile, now: &str| {
        let ctx = Ctx {
            sched: &sched,
            programs: &ps,
            tz: &cet(),
            now: at(now),
            events: Some(&[]),
        };
        refresh(d, &ctx);
    };
    let (base, _) = started(
        &ps,
        "Workday",
        "2026-12-14",
        "2026-12-14T08:00:00Z",
        Some(&[]),
    );
    let added = |d: &mut DayFile| {
        let mut s = Slot::new(
            "20261214-1130-news".into(),
            at("2026-12-14T10:30:00Z"),
            "news",
            "clock",
        );
        s.program = Some("Workday".into());
        s.daypart = Some("Morning show".into());
        d.slots.push(s);
        d.sort();
    };
    // Before: a slot off the program's grid goes on the next pass.
    let mut plain = base.clone();
    added(&mut plain);
    pass(&mut plain, "2026-12-14T10:12:00Z");
    assert!(plain.slot("20261214-1130-news").is_none());
    // With the override it stays, and the rest of the grid joins.
    let mut d = base.clone();
    d.program.as_mut().unwrap().news_every = Some(15);
    added(&mut d);
    for now in ["2026-12-14T10:12:00Z", "2026-12-14T10:20:00Z"] {
        pass(&mut d, now);
        assert_eq!(d.program.as_ref().unwrap().news_every, Some(15), "kept");
        for id in [
            "1130-news",
            "1415-news",
            "1430-news",
            "1445-news",
            "1615-news",
        ] {
            assert_eq!(state(&d, &format!("20261214-{id}")).0, "empty", "{id}");
        }
    }
    assert!(d.slot("20261214-0915-news").is_some(), "the past stays");
    let json = d.to_json();
    assert!(json.contains("\"news_every\": 15"), "{json}");
    // None at all: no news slot to air after now (held ones stay held).
    d.program.as_mut().unwrap().news_every = Some(0);
    pass(&mut d, "2026-12-14T10:20:00Z");
    let future_news: Vec<&str> = d
        .slots
        .iter()
        .filter(|s| s.kind == "news" && s.state != day::SKIPPED)
        .filter(|s| s.at_utc().is_some_and(|a| a > at("2026-12-14T10:20:00Z")))
        .map(|s| s.id.as_str())
        .collect();
    assert!(future_news.is_empty(), "{future_news:?}");
    assert!(d.slot("20261214-0915-news").is_some(), "the past stays");
}

/// The player's picker gave the rest of the run to Gogo (`host_override`): the cast pass
/// resolves hosts = one with her and gives her every slot not final yet; a plan pass keeps the
/// override; a written slot keeps its reader.
#[test]
fn the_users_host_sticks_across_a_plan_pass() {
    use crate::slots::speakers;
    let st = crate::cast::Station::default();
    let ps = presets();
    let (mut d, r) = started(
        &ps,
        "Workday",
        "2026-12-14",
        "2026-12-14T08:00:00Z",
        Some(&[]),
    );
    speakers::resolve_program(&mut d, &r);
    speakers::assign(&mut d, &st, &|_| false);
    assert_eq!(
        d.slot("20261214-1530-news").unwrap().speaker.as_deref(),
        Some("kenta")
    );
    {
        let s = d.slot_mut("20261214-1430-news").unwrap();
        s.state = day::READY.into();
        s.script_id = Some("news-1430".into());
    }
    d.program.as_mut().unwrap().host_override = Some("kaede".into());
    for _ in 0..2 {
        let sched = Schedule::default();
        let ctx = Ctx {
            sched: &sched,
            programs: &ps,
            tz: &cet(),
            now: at("2026-12-14T10:12:00Z"),
            events: Some(&[]),
        };
        refresh(&mut d, &ctx);
        let r = running_of(&d, &ps, &cet()).unwrap();
        speakers::resolve_program(&mut d, &r);
        speakers::assign(&mut d, &st, &|_| false);
        let p = d.program.as_ref().unwrap();
        assert_eq!(
            (
                p.host_override.as_deref(),
                p.hosts.as_deref(),
                p.host.as_deref()
            ),
            (Some("kaede"), Some("one"), Some("kaede"))
        );
        for id in [
            "1530-news",
            "1700-routine-time_check",
            "1800-routine-sign_off",
        ] {
            let s = d.slot(&format!("20261214-{id}")).unwrap();
            assert_eq!(s.speaker.as_deref(), Some("kaede"), "{id}");
        }
        assert_eq!(
            d.slot("20261214-1430-news").unwrap().speaker.as_deref(),
            Some("kenta"),
            "written: keeps its reader"
        );
    }
}

/// Review fix: a day file whose program ends at (or before) its start is no running program
/// (it used to panic in `part_at`, killing `watch`).
#[test]
fn an_empty_program_span_is_not_running() {
    let ps = presets();
    let (mut d, _) = started(&ps, "2h focus", "2026-12-14", "2026-12-14T09:00:00Z", None);
    for end in ["2026-12-14T09:00:00Z", "2026-12-14T08:00:00Z"] {
        d.program.as_mut().unwrap().ends_at = end.into();
        assert!(running_of(&d, &ps, &cet()).is_none(), "{end}");
        let sched = Schedule::default();
        let ctx = Ctx {
            sched: &sched,
            programs: &ps,
            tz: &cet(),
            now: at("2026-12-14T09:10:00Z"),
            events: Some(&[]),
        };
        refresh(&mut d, &ctx);
        let _ = crate::slots::view::render(&d, None, at("2026-12-14T09:10:00Z"), &cet());
    }
}

fn random_programs() -> Programs {
    let doc: toml::Table = toml::from_str(
        "[[program]]\nname = \"Lucky day\"\npreset = \"workday\"\nhosts = \"random\"\n",
    )
    .unwrap();
    Programs::from_doc(&doc).unwrap()
}

/// hosts = random, run start `now`: the day after the pass, and its talk slots' readers.
fn random_day(ps: &Programs, now: &str) -> DayFile {
    let st = crate::cast::Station::default();
    let (mut d, r) = started(ps, "Lucky day", "2026-12-14", now, Some(&[]));
    crate::slots::speakers::resolve_program(&mut d, &r);
    crate::slots::speakers::assign(&mut d, &st, &|_| false);
    d
}

fn readers(d: &DayFile) -> Vec<(String, String)> {
    d.slots
        .iter()
        .filter(|s| s.program.is_some() && crate::slots::speakers::is_talk(s))
        .filter_map(|s| Some((s.id.clone(), s.speaker.clone()?)))
        .collect()
}

/// hosts = random: a whole Workday drawn at random (both hosts, repeats allowed), the same
/// for the same run on every pass, another for another run; pins and the user's host win, and
/// `host_override = random` brings the run's draw back.
#[test]
fn random_hosts_are_drawn_once_per_run() {
    use crate::slots::speakers;
    let st = crate::cast::Station::default();
    let ps = random_programs();
    let d = random_day(&ps, "2026-12-14T08:00:00Z");
    assert_eq!(d.program.as_ref().unwrap().hosts.as_deref(), Some("random"));
    let seq = readers(&d);
    assert!(seq.len() >= 16, "a 9 h day has many talk slots: {seq:?}");
    eprintln!(
        "random Workday: {}",
        seq.iter()
            .map(|(id, sp)| format!("{} {sp}", &id[9..13]))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let who: Vec<&str> = seq.iter().map(|x| x.1.as_str()).collect();
    assert!(who.contains(&"kenta") && who.contains(&"kaede"), "{who:?}");
    assert!(
        who.windows(2).any(|w| w[0] == w[1]),
        "fully random: someone reads two in a row: {who:?}"
    );
    assert!(
        who.windows(2).any(|w| w[0] != w[1]),
        "and they do change: {who:?}"
    );
    // The same run: the same draw, whenever planned.
    assert_eq!(readers(&random_day(&ps, "2026-12-14T08:00:00Z")), seq);
    // Re-planning later in the run never reshuffles.
    let mut d2 = d.clone();
    for now in ["2026-12-14T10:12:00Z", "2026-12-14T13:40:00Z"] {
        let sched = Schedule::default();
        let ctx = Ctx {
            sched: &sched,
            programs: &ps,
            tz: &cet(),
            now: at(now),
            events: Some(&[]),
        };
        refresh(&mut d2, &ctx);
        let r = running_of(&d2, &ps, &cet()).unwrap();
        speakers::resolve_program(&mut d2, &r);
        speakers::assign(&mut d2, &st, &|_| false);
        for (id, sp) in readers(&d2) {
            if let Some((_, was)) = seq.iter().find(|x| x.0 == id) {
                assert_eq!(&sp, was, "{id} at {now}");
            }
        }
    }
    // Another run (a different start) draws another sequence.
    let other = readers(&random_day(&ps, "2026-12-14T08:20:00Z"));
    let differs = other
        .iter()
        .filter(|(id, sp)| seq.iter().any(|x| &x.0 == id && &x.1 != sp))
        .count();
    assert!(differs > 0, "{other:?} vs {seq:?}");
    // A pinned slot keeps its reader; the user's host takes every other one.
    let mut d3 = d.clone();
    let (pin_id, pin_was) = seq[3].clone();
    let flip = if pin_was == "kenta" { "kaede" } else { "kenta" };
    {
        let s = d3.slot_mut(&pin_id).unwrap();
        s.speaker = Some(flip.into());
        s.speaker_pinned = Some(true);
    }
    d3.program.as_mut().unwrap().host_override = Some("kenta".into());
    let r = running_of(&d3, &ps, &cet()).unwrap();
    speakers::resolve_program(&mut d3, &r);
    speakers::assign(&mut d3, &st, &|_| false);
    for (id, sp) in readers(&d3) {
        let want = if id == pin_id { flip } else { "kenta" };
        assert_eq!(sp, want, "{id}");
    }
    // host_override = random: the run's own draw again (the pin still wins).
    d3.program.as_mut().unwrap().host_override = Some("random".into());
    speakers::resolve_program(&mut d3, &r);
    assert_eq!(
        d3.program.as_ref().unwrap().hosts.as_deref(),
        Some("random")
    );
    speakers::assign(&mut d3, &st, &|_| false);
    for (id, sp) in readers(&d3) {
        let was = &seq.iter().find(|x| x.0 == id).unwrap().1;
        let want = if id == pin_id { flip } else { was.as_str() };
        assert_eq!(sp, want, "{id}");
    }
}
