//! Programs on air, headless (docs/rundown-design.md P7, P11 "Player"):
//! a meeting's silence (the music fades out and pauses, every jingle is
//! held, the welcome back airs at the end, the music resumes where it
//! paused, then the held merge news), MANUAL like AUTO; a restart inside a
//! meeting; E / > / C; a quiet block holds a merge news but lets the
//! reminder air; the talk cap at airing time; program start, switch, stop
//! and auto start. A fake clock (UTC passed to tick) and no mpv: the
//! test plays mpv's part (Paused events for SetPaused commands).

use super::*;
use crate::app::tests::episodes;
use crate::segments::tests::fixtures;
use crate::settings::tests::temp_dir;
use crate::slots::program::{Block, BlockAction, BlockKind, BlockState, Catalog};
use crate::slots::tests::{friday, local_at};
use crate::slots::{ClockConfig, DayFile, Desk, Hardness, Origin, Reason, Slot, SlotState};

const LIB: &str = "library/fx-003-station-id";
const MEETING: &str = "20261218-1430-meeting-5e1f0a2b";
const BEFORE: &str = "20261218-1425-reminder-5e1f0a2b";
const AFTER: &str = "20261218-1450-reminder-5e1f0a2b-after";
const MERGE: &str = "20261218-1435-merge-7aa01c2";

struct Rig {
    s: Station,
    t0: Instant,
    ms: u64,
    dir: PathBuf,
    /// Every log event so far, with the local time.
    log: Vec<(String, String)>,
    /// The music's volumes sent, with the local time.
    volumes: Vec<(String, f64)>,
}

fn t(h: u32, m: u32) -> DateTime<Utc> {
    local_at(friday(), h, m)
}

fn ts(h: u32, m: u32, s: i64) -> DateTime<Utc> {
    t(h, m) + chrono::TimeDelta::seconds(s)
}

fn hms(utc: DateTime<Utc>) -> String {
    crate::timefmt::hms(utc.with_timezone(&Local))
}

/// A ready slot with the library station id.
fn ready_slot(id: &str, at: DateTime<Utc>, kind: &str, hard: Hardness, origin: Origin) -> Slot {
    let mut s = Slot::new(id.into(), at, kind, hard, origin);
    s.state = SlotState::Ready;
    s.segment_id = Some(LIB.into());
    s.headline = Some(format!("headline of {id}"));
    s
}

fn meeting(id: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Block {
    Block {
        id: id.into(),
        kind: BlockKind::Meeting,
        starts_at: from,
        ends_at: to,
        action: BlockAction::Silence,
        state: BlockState::Upcoming,
        locked: false,
        title: Some("Sprint review".into()),
        title_hidden: None,
        label: None,
        event_uid: Some("fixture-sprint-review".into()),
        daypart: None,
        updated_at: None,
        extra: Default::default(),
    }
}

/// The 2h focus started at 14:00 with a Sprint review 14:30-14:50: its
/// reminder at 14:25 and its welcome back at 14:50 ready, a merge news
/// ready at 14:35 (it comes in during the meeting).
fn focus_with_meeting(d: &mut DayFile) {
    let e = Catalog::builtin()
        .find("2h focus")
        .unwrap()
        .expand(t(14, 0), crate::slots::program::StartedBy::User);
    d.start_program(&e, &ClockConfig::default().expand(friday()), t(14, 0));
    d.blocks.push(meeting(MEETING, t(14, 30), t(14, 50)));
    let mut before = ready_slot(
        BEFORE,
        t(14, 25),
        "routine",
        Hardness::Hard,
        Origin::Reminder,
    );
    before.routine = Some("meeting_before".into());
    before.block_id = Some(MEETING.into());
    before.event_uid = Some("fixture-sprint-review".into());
    let mut after = ready_slot(
        AFTER,
        t(14, 50),
        "routine",
        Hardness::Hard,
        Origin::Reminder,
    );
    after.routine = Some("meeting_after".into());
    after.block_id = Some(MEETING.into());
    after.event_uid = Some("fixture-sprint-review".into());
    let merge = ready_slot(MERGE, t(14, 35), "news", Hardness::Hard, Origin::Merge);
    d.slots.extend([before, after, merge]);
    d.sort();
    d.sort_blocks();
}

fn rig(name: &str, mode: AirMode, at: DateTime<Utc>, edit: impl FnOnce(&mut DayFile)) -> Rig {
    let dir = temp_dir(&format!("blocks-station-{name}"));
    let lib = dir.join("segments/library");
    std::fs::create_dir_all(&lib).unwrap();
    for ext in ["segment.json", "m4a"] {
        std::fs::copy(
            fixtures().join(format!("fx-003-station-id.{ext}")),
            lib.join(format!("fx-003-station-id.{ext}")),
        )
        .unwrap();
    }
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
    s.music_event(&Event::Duration(3600.));
    s.music_event(&Event::Position(600.));
    let desk = Desk::new(dir.join("state"), ClockConfig::default());
    let s = s.with_slots(desk, None, at);
    Rig {
        s,
        t0,
        ms: 0,
        dir,
        log: vec![],
        volumes: vec![],
    }
}

impl Rig {
    /// One tick at `utc` (the monotonic clock moves 1 s): mpv's answers
    /// to pause commands go back to the station; a jingle ends 2 s after
    /// it went on air.
    fn tick(&mut self, utc: DateTime<Utc>) {
        self.ms += 1000;
        let now = self.t0 + Duration::from_millis(self.ms);
        let out = self.s.tick(now, utc);
        self.take(&out, utc);
        if let Air::Airing { started, .. } = &self.s.air
            && now.saturating_duration_since(*started) >= Duration::from_secs(2)
        {
            let out = self.s.segment_event(&Event::Ended(End::Finished), now);
            self.take(&out, utc);
        }
    }

    fn take(&mut self, out: &[Out], utc: DateTime<Utc>) {
        for o in out {
            match o {
                Out::Log(v) => {
                    let ev = v["event"].as_str().unwrap_or_default().to_string();
                    let what = match ev.as_str() {
                        "on_air" => format!("on_air {}", self.airing_slot().unwrap_or_default()),
                        "slot" => format!("slot {}", v["text"].as_str().unwrap_or_default()),
                        _ => ev.clone(),
                    };
                    if ev != "slot" {
                        println!("    {} {what}", hms(utc));
                    }
                    self.log.push((hms(utc), what));
                }
                Out::MusicVolume(v) => self.volumes.push((hms(utc), *v)),
                Out::Music(Command::SetPaused(p)) => {
                    println!("    {} mpv: pause {p}", hms(utc));
                    self.log.push((hms(utc), format!("mpv pause {p}")));
                    self.s.music_event(&Event::Paused(*p));
                }
                _ => {}
            }
        }
    }

    /// The slot the jingle on air came from.
    fn airing_slot(&self) -> Option<String> {
        let n = self.s.on_air()?.entry?;
        self.s.slots.as_ref()?.links.get(&n).cloned()
    }

    /// Ticks once a second from `a` to `b` (inclusive).
    fn run(&mut self, a: DateTime<Utc>, b: DateTime<Utc>) {
        let mut t = a;
        while t <= b {
            self.tick(t);
            t += chrono::TimeDelta::seconds(1);
        }
    }

    fn slot(&self, id: &str) -> Slot {
        self.s.slots.as_ref().unwrap().slot(id).unwrap().clone()
    }

    fn block(&self, id: &str) -> Block {
        let d = self.s.slots.as_ref().unwrap().day.as_ref().unwrap();
        d.block(id).unwrap().clone()
    }

    fn when(&self, what: &str) -> Option<String> {
        self.log
            .iter()
            .find(|(_, w)| w == what)
            .map(|(t, _)| t.clone())
    }

    fn on_disk(&self) -> DayFile {
        crate::slots::store::read(&self.s.slots.as_ref().unwrap().path)
            .unwrap()
            .unwrap()
    }
}

/// The day file on disk passes the contract: contracts/validate.py when
/// python3 + jsonschema are there, and its cross-field rules in Rust
/// (every slot's program is the day's, dayparts and blocks exist).
fn valid(r: &Rig) {
    let d = r.on_disk();
    let prog = d.program.as_ref();
    let parts: Vec<&str> = prog
        .map(|p| p.dayparts.iter().map(|d| d.name.as_str()).collect())
        .unwrap_or_default();
    for s in &d.slots {
        if let Some(n) = &s.program {
            assert_eq!(Some(n), prog.map(|p| &p.name), "slot {}", s.id);
        }
        if let Some(dp) = &s.daypart {
            assert!(parts.contains(&dp.as_str()), "slot {} daypart {dp}", s.id);
        }
        if let Some(b) = &s.block_id {
            assert!(d.block(b).is_some(), "slot {} block {b}", s.id);
        }
    }
    for b in &d.blocks {
        if let Some(dp) = &b.daypart {
            assert!(parts.contains(&dp.as_str()), "block {} daypart {dp}", b.id);
        }
    }
    let path = &r.s.slots.as_ref().unwrap().path;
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

fn meeting_silence_in(mode: AirMode) {
    let mut r = rig(
        &format!("silence-{mode:?}"),
        mode,
        t(14, 24),
        focus_with_meeting,
    );
    r.run(ts(14, 24, 50), ts(14, 25, 10));
    assert_eq!(
        r.slot(BEFORE).state,
        SlotState::Aired,
        "the reminder airs by itself"
    );
    assert!(r.when(&format!("on_air {BEFORE}")).is_some());
    // The fade: 6 s before the start.
    r.run(ts(14, 29, 40), ts(14, 30, 5));
    let start = r.when("meeting_silence").expect("the silence starts");
    assert_eq!(start, "14:29:54", "meeting_fade_seconds (6) before 14:30");
    assert_eq!(r.when("mpv pause true").as_deref(), Some("14:30:00"));
    let ramp: Vec<f64> = r
        .volumes
        .iter()
        .filter(|(t, _)| t.as_str() >= "14:29:54" && t.as_str() <= "14:30:00")
        .map(|(_, v)| *v)
        .collect();
    println!("  music volume during the fade: {ramp:?}");
    assert!(ramp.len() >= 4, "the volume ramps: {ramp:?}");
    assert!(ramp.windows(2).all(|w| w[1] <= w[0]), "down only: {ramp:?}");
    assert_eq!(*ramp.last().unwrap(), 0.);
    assert_eq!(r.block(MEETING).state, BlockState::Active);
    let paused_at = r.s.app.position;
    // Inside: the merge news comes due at 14:35 and waits.
    r.run(ts(14, 34, 55), ts(14, 36, 0));
    assert_eq!(r.slot(MERGE).state, SlotState::Ready, "held");
    assert_eq!(
        r.slot(MERGE).note.as_deref(),
        Some("held: meeting until 14:50")
    );
    assert!(r.s.app.paused, "the music stays paused");
    assert!(r.s.on_air().is_none());
    assert!(r.s.silence().is_some());
    // The end: welcome back, the music, then the merge news.
    r.run(ts(14, 49, 58), ts(14, 50, 30));
    let welcome = r
        .when(&format!("on_air {AFTER}"))
        .expect("the welcome back airs");
    let resume = r.when("mpv pause false").expect("the music resumes");
    let merge = r
        .when(&format!("on_air {MERGE}"))
        .expect("then the merge news");
    println!("  welcome back {welcome}, music {resume}, merge news {merge}");
    assert!(welcome.as_str() >= "14:50:00");
    assert!(welcome < resume && resume <= merge, "in that order");
    assert_eq!(r.s.app.position, paused_at, "where it paused");
    assert!(!r.s.app.paused);
    assert_eq!(r.block(MEETING).state, BlockState::Done);
    assert_eq!(r.slot(AFTER).state, SlotState::Aired);
    assert_eq!(r.slot(MERGE).state, SlotState::Aired);
    assert_eq!(r.slot(MERGE).note, None, "the held note is gone");
    assert!(r.s.silence().is_none());
    // Nothing aired inside the meeting.
    let inside: Vec<&(String, String)> = r
        .log
        .iter()
        .filter(|(t, w)| {
            w.starts_with("on_air") && t.as_str() > "14:30:00" && t.as_str() < "14:50:00"
        })
        .collect();
    assert!(inside.is_empty(), "{inside:?}");
    let disk = r.on_disk();
    assert_eq!(disk.block(MEETING).unwrap().state, BlockState::Done);
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn a_meeting_is_planned_silence_with_a_reminder_and_a_welcome_back_in_manual() {
    meeting_silence_in(AirMode::Manual);
}

#[test]
fn a_meeting_is_planned_silence_with_a_reminder_and_a_welcome_back_in_auto() {
    meeting_silence_in(AirMode::Auto);
}

#[test]
fn a_restart_inside_a_meeting_starts_paused_and_resumes_at_the_end() {
    let mut r = rig("restart", AirMode::Manual, t(14, 40), |d| {
        focus_with_meeting(d);
        d.block_mut(MEETING).unwrap().state = BlockState::Active;
        d.get_mut(BEFORE).unwrap().state = SlotState::Aired;
    });
    r.run(ts(14, 40, 0), ts(14, 40, 2));
    assert_eq!(
        r.when("mpv pause true").as_deref(),
        Some("14:40:00"),
        "no fade"
    );
    r.run(ts(14, 49, 59), ts(14, 50, 20));
    assert!(r.when(&format!("on_air {AFTER}")).is_some());
    assert!(r.when("mpv pause false").is_some());
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn end_now_extend_and_cancel() {
    // > at 14:40: the end and the welcome back move to 14:55.
    let mut r = rig("extend", AirMode::Manual, t(14, 29), focus_with_meeting);
    r.run(ts(14, 29, 50), ts(14, 30, 2));
    r.s.meeting_key('>', None, t(14, 40));
    assert_eq!(r.block(MEETING).ends_at, t(14, 55));
    assert!(r.block(MEETING).locked);
    assert_eq!(r.slot(AFTER).at, t(14, 55));
    r.run(ts(14, 50, 0), ts(14, 50, 10));
    assert!(
        r.when(&format!("on_air {AFTER}")).is_none(),
        "not at 14:50 any more"
    );
    r.run(ts(14, 55, 0), ts(14, 55, 20));
    assert!(r.when(&format!("on_air {AFTER}")).is_some(), "at 14:55");
    std::fs::remove_dir_all(&r.dir).unwrap();
    // E at 14:33: the welcome back airs at once, the music resumes.
    let mut r = rig("end-now", AirMode::Manual, t(14, 29), focus_with_meeting);
    r.run(ts(14, 29, 50), ts(14, 30, 2));
    r.s.meeting_key('E', None, ts(14, 33, 0));
    r.run(ts(14, 33, 0), ts(14, 33, 20));
    let w = r.when(&format!("on_air {AFTER}")).unwrap();
    assert!(w.starts_with("14:33"), "{w}");
    assert!(r.when("mpv pause false").is_some());
    assert_eq!(r.block(MEETING).state, BlockState::Done);
    std::fs::remove_dir_all(&r.dir).unwrap();
    // C at 14:33: no welcome back, the music fades in, the merge news
    // airs at its time.
    let mut r = rig("cancel", AirMode::Manual, t(14, 29), focus_with_meeting);
    r.run(ts(14, 29, 50), ts(14, 30, 2));
    r.s.meeting_key('C', None, ts(14, 33, 0));
    r.run(ts(14, 33, 0), ts(14, 33, 5));
    assert!(r.when("mpv pause false").is_some());
    assert_eq!(r.block(MEETING).state, BlockState::Cancelled);
    assert_eq!(r.slot(AFTER).state, SlotState::Skipped);
    r.run(ts(14, 35, 0), ts(14, 35, 10));
    assert!(r.when(&format!("on_air {MERGE}")).is_some());
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn a_welcome_back_not_ready_in_two_minutes_is_missed_and_the_music_comes_back() {
    let mut r = rig("no-welcome", AirMode::Manual, t(14, 29), |d| {
        focus_with_meeting(d);
        let a = d.get_mut(AFTER).unwrap();
        a.state = SlotState::Voicing;
        a.segment_id = None;
        a.script_id = Some("welcome-not-voiced".into());
    });
    r.run(ts(14, 29, 50), ts(14, 30, 2));
    r.run(ts(14, 50, 0), ts(14, 51, 30));
    assert!(r.when("mpv pause false").is_none(), "it waits up to 2 min");
    r.run(ts(14, 51, 59), ts(14, 52, 5));
    assert!(r.when("mpv pause false").is_some());
    assert_eq!(
        (r.slot(AFTER).state, r.slot(AFTER).reason),
        (SlotState::Missed, Some(Reason::Late))
    );
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn a_quiet_block_keeps_the_music_holds_the_merge_news_and_airs_the_reminder() {
    let mut r = rig("quiet", AirMode::Manual, t(14, 19), |d| {
        focus_with_meeting(d);
        d.blocks.retain(|b| b.id != MEETING);
        d.slots.retain(|s| s.id != AFTER);
        let b = d.get_mut(BEFORE).unwrap();
        b.at = t(14, 25);
        d.blocks.push(Block {
            kind: BlockKind::Quiet,
            action: BlockAction::MusicOnly,
            title: None,
            event_uid: None,
            label: Some("Tea".into()),
            ..meeting("20261218-1420-quiet-tea", t(14, 20), t(14, 40))
        });
        d.sort_blocks();
    });
    r.run(ts(14, 20, 0), ts(14, 25, 10));
    assert_eq!(
        r.slot(BEFORE).state,
        SlotState::Aired,
        "the reminder airs inside"
    );
    assert_eq!(r.block("20261218-1420-quiet-tea").state, BlockState::Active);
    r.run(ts(14, 35, 0), ts(14, 36, 0));
    assert_eq!(r.slot(MERGE).state, SlotState::Ready, "waits for the end");
    assert!(r.when("mpv pause true").is_none(), "the music plays");
    r.run(ts(14, 40, 0), ts(14, 40, 10));
    assert_eq!(r.slot(MERGE).state, SlotState::Aired, "at the end");
    assert_eq!(r.block("20261218-1420-quiet-tea").state, BlockState::Done);
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn the_talk_cap_drops_a_news_at_airing_time_but_not_the_sign_off() {
    // 2h focus at 14:00 (cap 3:00). This hour already had 2:59 of talk.
    let mut r = rig("talk-cap", AirMode::Auto, t(14, 44), |d| {
        let e = Catalog::builtin()
            .find("2h focus")
            .unwrap()
            .expand(t(14, 0), crate::slots::program::StartedBy::User);
        d.start_program(&e, &ClockConfig::default().expand(friday()), t(14, 0));
        let mut talk = Slot::new(
            "20261218-1410-user-1".into(),
            t(14, 10),
            "news",
            Hardness::Hard,
            Origin::User,
        );
        talk.state = SlotState::Aired;
        talk.aired_at = Some(t(14, 10));
        talk.seconds = Some(179.);
        d.slots.push(talk);
        let n = d.get_mut("20261218-1445-news").unwrap();
        n.state = SlotState::Ready;
        n.segment_id = Some(LIB.into());
        d.sort();
    });
    r.run(ts(14, 45, 0), ts(14, 45, 5));
    let n = r.slot("20261218-1445-news");
    println!("  14:45 news: {:?} {:?} ({:?})", n.state, n.reason, n.note);
    assert_eq!(
        (n.state, n.reason),
        (SlotState::Skipped, Some(Reason::TalkCap))
    );
    assert!(n.note.unwrap().contains("2:59 of 3:00"));
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn start_switch_stop_and_auto_start() {
    let mut r = rig("programs", AirMode::Auto, t(14, 7), |_| {});
    let out = r.s.start_program("2h focus", t(14, 7));
    r.take(&out, t(14, 7));
    assert_eq!(
        r.s.settings.air_mode,
        AirMode::Auto,
        "a preset's old mode is ignored"
    );
    let d = r.on_disk();
    assert_eq!(d.program.as_ref().unwrap().name, "2h focus");
    assert!(d.get("20261218-1407-routine-sign_on").is_some());
    valid(&r);
    // Switch within the sign-on's minute window: the old, still empty
    // sign-on goes; nothing left names the old program.
    let out = r.s.start_program("4h half day", t(14, 8));
    r.take(&out, t(14, 8));
    let d = r.on_disk();
    let old = d.get("20261218-1407-routine-sign_on");
    assert!(old.is_none_or(|s| s.state.closed()), "{old:?}");
    assert!(
        d.slots
            .iter()
            .all(|s| s.program.as_deref() != Some("2h focus"))
    );
    valid(&r);
    let out = r.s.start_program("2h focus", t(14, 20));
    r.take(&out, t(14, 20));
    valid(&r);
    let out = r.s.start_program("4h half day", t(14, 20));
    r.take(&out, t(14, 20));
    let d = r.on_disk();
    assert_eq!(d.program.as_ref().unwrap().name, "4h half day");
    assert!(d.get("20261218-1607-routine-sign_off").is_none());
    valid(&r);
    let out = r.s.stop_program(t(14, 30));
    r.take(&out, t(14, 30));
    assert!(r.when("program_stop").is_some());
    let d = r.on_disk();
    assert!(d.program.as_ref().unwrap().stopped_at.is_some());
    valid(&r);
    assert!(
        d.get("20261218-1500-routine-time_check")
            .unwrap()
            .program
            .is_none()
    );
    std::fs::remove_dir_all(&r.dir).unwrap();
    // Auto start: the user's auto program starts by itself on its day.
    let mut r = rig("auto-start", AirMode::Manual, t(8, 59), |_| {});
    let text = "[[program]]\nname = \"My workday\"\npreset = \"workday\"\nauto = true\n";
    r.s.slots.as_mut().unwrap().programs = Catalog::from_text(text);
    r.run(ts(8, 59, 58), ts(9, 0, 1));
    assert_eq!(r.when("program_start").as_deref(), Some("09:00:00"));
    let d = r.on_disk();
    let p = d.program.as_ref().unwrap();
    assert_eq!(
        (p.name.as_str(), p.started_by),
        ("My workday", crate::slots::program::StartedBy::Auto)
    );
    assert!(d.get("20261218-0900-routine-sign_on").is_some());
    std::fs::remove_dir_all(&r.dir).unwrap();
}

/// Two meetings in one silence (P6.6 step 5): the Sprint review
/// 14:30-14:50 and a second one from `from` to `to`, joined (a gap under
/// meeting_join_gap_minutes) or overlapping. The first welcome back and
/// the second reminder are ready (as if the writer had not seen the
/// join): they are skipped, the music stays paused through the gap, and
/// one welcome back at the second's end brings it back.
fn joined_meetings(name: &str, from: DateTime<Utc>, to: DateTime<Utc>) {
    let hm = |t: DateTime<Utc>| t.with_timezone(&Local).format("%H%M").to_string();
    let second = format!("20261218-{}-meeting-d351gn", hm(from));
    let before2 = format!(
        "20261218-{}-reminder-d351gn",
        hm(from - chrono::TimeDelta::minutes(5))
    );
    let after2 = format!("20261218-{}-reminder-d351gn-after", hm(to));
    let (b2, a2, sec) = (before2.clone(), after2.clone(), second.clone());
    let mut r = rig(name, AirMode::Auto, self::t(14, 24), move |d| {
        focus_with_meeting(d);
        let mut m = meeting(&sec, from, to);
        m.title = Some("Design sync".into());
        m.event_uid = Some("fixture-design-sync".into());
        d.blocks.push(m);
        let mut before = ready_slot(
            &b2,
            from - chrono::TimeDelta::minutes(5),
            "routine",
            Hardness::Hard,
            Origin::Reminder,
        );
        before.routine = Some("meeting_before".into());
        before.block_id = Some(sec.clone());
        before.event_uid = Some("fixture-design-sync".into());
        let mut after = ready_slot(&a2, to, "routine", Hardness::Hard, Origin::Reminder);
        after.routine = Some("meeting_after".into());
        after.block_id = Some(sec.clone());
        after.event_uid = Some("fixture-design-sync".into());
        d.slots.extend([before, after]);
        d.sort();
        d.sort_blocks();
    });
    r.run(ts(14, 29, 50), ts(14, 30, 5));
    assert!(r.s.app.paused, "the first meeting paused the music");
    let end = to + chrono::TimeDelta::seconds(30);
    for m in 31..49 {
        r.tick(t(14, m));
    }
    r.run(t(14, 49), end);
    let joined = r.when("meeting_joined").expect("the meetings join");
    assert_eq!(joined, "14:50:00");
    let to_s = hms(to);
    let resume = r.when("mpv pause false").expect("the music comes back");
    assert!(resume > to_s, "only after the second meeting: {resume}");
    let loud: Vec<&(String, f64)> = r
        .volumes
        .iter()
        .filter(|(t, v)| *v > 0. && t.as_str() > "14:30:00" && *t < to_s)
        .collect();
    assert!(loud.is_empty(), "no music between the meetings: {loud:?}");
    let aired: Vec<String> = r
        .log
        .iter()
        .filter(|(t, w)| w.starts_with("on_air") && t.as_str() > "14:30:00")
        .map(|(t, w)| format!("{t} {w}"))
        .collect();
    println!("  aired after 14:30: {aired:?}");
    assert!(
        aired[0].ends_with(&after2),
        "one welcome back first: {aired:?}"
    );
    assert!(aired[0].as_str() >= to_s.as_str());
    for (id, why) in [
        (AFTER, "first welcome back"),
        (before2.as_str(), "second reminder"),
    ] {
        let s = r.slot(id);
        assert_eq!(
            (s.state, s.reason),
            (SlotState::Skipped, Some(Reason::Meeting)),
            "{why}"
        );
    }
    assert_eq!(r.slot(&after2).state, SlotState::Aired);
    assert_eq!(r.slot(MERGE).state, SlotState::Aired, "after the music");
    assert_eq!(r.block(MEETING).state, BlockState::Done);
    assert_eq!(r.block(&second).state, BlockState::Done);
    assert!(r.s.silence().is_none());
    valid(&r);
    std::fs::remove_dir_all(&r.dir).unwrap();
}

#[test]
fn joined_meetings_share_one_silence() {
    joined_meetings("joined", t(14, 55), t(15, 10));
}

#[test]
fn overlapping_meetings_share_one_silence() {
    joined_meetings("overlap", t(14, 45), t(15, 5));
}
