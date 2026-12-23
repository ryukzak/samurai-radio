use super::*;
use crate::app::tests::episodes;
use crate::segments::tests::{at, fixtures};
use crate::settings::tests::temp_dir;

struct Rig {
    s: Station,
    t0: Instant,
    dir: PathBuf,
}

/// A station in auto mode with these fixture segments, the radio
/// break-in off (the plain duck these tests were written for; the
/// break-in has its own tests below).
fn rig(name: &str, segments: &[&str]) -> Rig {
    let mut r = rig_with(name, segments);
    r.s.settings.transition.on = false;
    r
}

fn rig_with(name: &str, segments: &[&str]) -> Rig {
    let dir = temp_dir(&format!("station-{name}"));
    let seg_dir = dir.join("segments");
    std::fs::create_dir_all(&seg_dir).unwrap();
    for id in segments {
        for ext in ["segment.json", "m4a"] {
            std::fs::copy(
                fixtures().join(format!("{id}.{ext}")),
                seg_dir.join(format!("{id}.{ext}")),
            )
            .unwrap();
        }
    }
    let t0 = Instant::now();
    let settings = PlayerSettings {
        min_gap_minutes: 0.,
        air_mode: AirMode::Auto,
        ..PlayerSettings::default()
    };
    let spool = Spool {
        segments: seg_dir,
        aired: dir.join("aired"),
    };
    let mut s = Station::new(
        App::new(episodes(3), 0, String::new(), 80),
        settings,
        spool,
        t0,
    );
    s.start(0., t0);
    s.music_event(&Event::Paused(false));
    s.music_event(&Event::Playing);
    Rig { s, t0, dir }
}

fn ms(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

fn logs(out: &[Out]) -> Vec<String> {
    out.iter()
        .filter_map(|o| match o {
            Out::Log(v) => Some(v["event"].as_str().unwrap().to_string()),
            _ => None,
        })
        .collect()
}

fn volumes(out: &[Out]) -> Vec<f64> {
    out.iter()
        .filter_map(|o| match o {
            Out::MusicVolume(v) => Some(*v),
            _ => None,
        })
        .collect()
}

const NOW: &str = "2026-12-18T12:00:00Z";

#[test]
fn ramps() {
    let t0 = Instant::now();
    let r = Ramp::new(1., 0., t0, Duration::from_secs(1));
    assert_eq!(r.at(t0), 1.);
    assert_eq!(r.at(ms(t0, 250)), 0.75);
    assert_eq!(r.at(ms(t0, 2000)), 0.);
    assert!(!r.done(ms(t0, 999)) && r.done(ms(t0, 1000)));
    assert_eq!(Ramp::hold(0.3, t0).at(t0), 0.3);
    assert!((duck_factor(0.15) - 0.5313).abs() < 1e-3);
}

#[test]
fn seek_inside_a_jingle_and_skip_it() {
    println!("seek inside a jingle, then skip it:");
    let Rig { mut s, t0, dir } = rig("jingle-seek", &["fx-001-breaking"]);
    s.tick(t0, at(NOW));
    let out = s.tick(ms(t0, 700), at(NOW));
    assert_eq!(logs(&out), ["on_air"]);
    s.segment_event(&Event::Position(2.), ms(t0, 2700));
    let (pos, length, badge) = s.jingle_progress().expect("a jingle airs");
    println!("  on air: {badge} at {pos} of {length} s (the NOW bar is the jingle's)");
    assert_eq!((pos, badge.as_str()), (2., "BREAKING"));
    // → seeks the jingle (not the music): +5 s.
    let out = s.key(Key::Forward, Some(600.), 10, ms(t0, 2800));
    println!("  → : {out:?}");
    assert!(out.contains(&Out::SegmentSeek(7.)), "{out:?}");
    assert!(
        !out.iter().any(|o| matches!(o, Out::Music(_))),
        "the music stays"
    );
    // ← twice: back to the start (clamped).
    s.key(Key::Back, None, 10, ms(t0, 2900));
    let out = s.key(Key::Back, None, 10, ms(t0, 3000));
    assert!(out.contains(&Out::SegmentSeek(0.)), "{out:?}");
    // A click on the bar: 80 % of the jingle.
    let out = s.seek_jingle_to(0.8 * length);
    let to = out.iter().find_map(|o| match o {
        Out::SegmentSeek(t) => Some(*t),
        _ => None,
    });
    println!("  bar click at 80 %: seek to {to:?}");
    assert!((to.unwrap() - 0.8 * length).abs() < 0.01);
    // Past the end is clamped inside the jingle.
    let out = s.seek_jingle_to(999.);
    assert!(out.contains(&Out::SegmentSeek(((length - 0.2) * 100.).round() / 100.)));
    s.seek_jingle_to(6.5);
    s.segment_event(&Event::Position(6.5), ms(t0, 3100));
    // k: fade out, stop, aired as skipped at 0:06, the music comes back.
    let out = s.skip_jingle(ms(t0, 3200));
    assert_eq!(logs(&out), ["skip"]);
    let out = s.tick(ms(t0, 3400), at(NOW));
    let fading: Vec<f64> = out
        .iter()
        .filter_map(|o| match o {
            Out::SegmentVolume(v) => Some(*v),
            _ => None,
        })
        .collect();
    assert!(
        fading.len() == 1 && fading[0] < 80. && fading[0] > 0.,
        "{fading:?}"
    );
    let out = s.tick(ms(t0, 3700), at(NOW));
    println!("  skip: {:?}", logs(&out));
    assert!(out.contains(&Out::SegmentStop), "{out:?}");
    assert_eq!(logs(&out), ["aired", "unduck"]);
    assert!(s.jingle_progress().is_none());
    let aired = std::fs::read_to_string(dir.join("aired/fx-001-breaking.aired.json")).unwrap();
    println!(
        "  aired/fx-001-breaking.aired.json: {}",
        aired.replace('\n', " ")
    );
    assert!(
        aired.contains(r#""completed": false"#) && aired.contains(r#""played_seconds": 6.5"#),
        "{aired}"
    );
    assert!(says(&s, "skipped fx-001-breaking at 0:06"));
    let Some(Past::Jingle { how, completed, .. }) = s.history.last() else {
        panic!()
    };
    assert_eq!((*how, *completed), (Some(How::Auto), false));
    // With nothing on air, → seeks the music again.
    let out = s.key(Key::Forward, Some(600.), 10, ms(t0, 9000));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Music(Command::SeekTo(_))))
    );
    assert!(s.skip_jingle(ms(t0, 9100)).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

fn says(s: &Station, text: &str) -> bool {
    s.log_lines.iter().any(|(_, t)| t.contains(text))
}

#[test]
fn airs_by_priority_ducks_and_writes_aired() {
    let Rig { mut s, t0, dir } = rig(
        "airs",
        &["fx-003-station-id", "fx-001-breaking", "fx-004-expired"],
    );
    let out = s.tick(t0, at(NOW));
    assert_eq!(logs(&out), ["skipped", "duck"]);
    assert!(statics(&out).is_empty(), "no static with the break-in off");
    let Air::Ducking { item, .. } = &s.air else {
        panic!("{:?}", s.air)
    };
    assert_eq!(item.id, "fx-001-breaking", "priority 90 first");
    // Halfway down, then down.
    let out = s.tick(ms(t0, 350), at(NOW));
    let v = volumes(&out);
    assert!(v.len() == 1 && v[0] < 80. && v[0] > 42., "{v:?}");
    let out = s.tick(ms(t0, 700), at(NOW));
    let play = out.iter().find_map(|o| match o {
        Out::SegmentPlay {
            path,
            graph,
            volume,
        } => Some((path.clone(), graph.clone(), *volume)),
        _ => None,
    });
    let (path, graph, volume) = play.expect("plays");
    assert!(path.ends_with("fx-001-breaking.m4a"));
    assert_eq!(
        (graph, volume),
        (jingle_graph(None, 6.), 80.),
        "no effect asked: only the jingle boost"
    );
    assert_eq!(jingle_graph(None, 0.), None, "0 dB: as rendered");
    assert_eq!(logs(&out), ["on_air"]);
    assert!((s.music_volume(ms(t0, 700)) - 80. * duck_factor(0.15)).abs() < 1e-9);
    // Nothing new starts while on air.
    assert!(logs(&s.tick(ms(t0, 2000), at(NOW))).is_empty());
    s.segment_event(&Event::Position(5.), ms(t0, 5000));
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 11000));
    assert_eq!(logs(&out), ["aired", "unduck"]);
    let aired = std::fs::read_to_string(dir.join("aired/fx-001-breaking.aired.json")).unwrap();
    assert!(
        aired.contains(r#""completed": true"#) && aired.contains(r#""played_seconds": 10.7"#),
        "{aired}"
    );
    let out = s.tick(ms(t0, 11000 + 700), at(NOW));
    assert_eq!(logs(&out), ["music_back"]);
    assert_eq!(volumes(&out), [80.]);
    // The next one: station id. The expired one is never reported twice.
    // The gap (0 min) counts from the end of the last airing.
    let out = s.tick(ms(t0, 11000 + 701), at("2026-12-18T12:00:11Z"));
    assert_eq!(logs(&out), ["duck"]);
    assert_eq!(s.on_air().unwrap().id, "fx-003-station-id");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_policy_holds_and_pauses_hold() {
    let Rig { mut s, t0, dir } = rig("policy", &["fx-003-station-id"]);
    s.settings.min_gap_minutes = 5.;
    std::fs::create_dir_all(dir.join("aired")).unwrap();
    std::fs::copy(
        fixtures().join("../aired/fx-003-station-id.aired.json"),
        dir.join("aired/other.aired.json"),
    )
    .unwrap();
    // fx-003 has aired (per aired/): nothing to air at all.
    assert!(logs(&s.tick(t0, at("2026-12-18T10:06:00Z"))).is_empty());
    assert_eq!(s.hold, None);
    std::fs::remove_dir_all(dir.join("aired")).unwrap();
    std::fs::create_dir_all(dir.join("aired")).unwrap();
    let mut log =
        std::fs::read_to_string(fixtures().join("../aired/fx-003-station-id.aired.json")).unwrap();
    log = log.replace("fx-003-station-id\"", "fx-099-old\"");
    std::fs::write(dir.join("aired/fx-099-old.aired.json"), log).unwrap();
    // Aired 10:05:00 for 3.1 s: free from 10:10:03.1.
    assert!(logs(&s.tick(ms(t0, 1000), at("2026-12-18T10:08:00Z"))).is_empty());
    assert!(
        s.hold.as_deref().unwrap().contains("min gap"),
        "{:?}",
        s.hold
    );
    // Paused: nothing airs either.
    s.music_event(&Event::Paused(true));
    assert!(logs(&s.tick(ms(t0, 2000), at("2026-12-18T10:20:00Z"))).is_empty());
    assert_eq!(s.hold.as_deref(), Some("paused"));
    s.music_event(&Event::Paused(false));
    assert_eq!(
        logs(&s.tick(ms(t0, 3000), at("2026-12-18T10:20:00Z"))),
        ["duck"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn breaking_news_skips_the_min_gap_when_the_setting_says_so() {
    for skips in [true, false] {
        let Rig { mut s, t0, dir } = rig(&format!("breaking-gap-{skips}"), &["fx-001-breaking"]);
        s.settings.min_gap_minutes = 5.;
        s.settings.breaking_skips_gap = skips;
        std::fs::create_dir_all(dir.join("aired")).unwrap();
        std::fs::copy(
            fixtures().join("../aired/fx-003-station-id.aired.json"),
            dir.join("aired/fx-003-station-id.aired.json"),
        )
        .unwrap();
        // Aired 10:05:00 for 3.1 s: the gap runs to 10:10:03.1.
        let out = s.tick(t0, at("2026-12-18T10:06:00Z"));
        if skips {
            assert_eq!(logs(&out), ["duck"], "breaking airs inside the gap");
            assert_eq!(s.on_air().unwrap().id, "fx-001-breaking");
        } else {
            assert!(logs(&out).is_empty());
            assert!(
                s.hold.as_deref().unwrap().contains("min gap"),
                "{:?}",
                s.hold
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn effect_segments_get_the_graph_and_live_changes() {
    let Rig { mut s, t0, dir } = rig("effect", &[]);
    let json = std::fs::read_to_string(fixtures().join("fx-003-station-id.segment.json"))
        .unwrap()
        .replace("\"transcript\"", "\"effect\": \"am_1930s\", \"transcript\"");
    std::fs::write(dir.join("segments/fx-003-station-id.segment.json"), json).unwrap();
    std::fs::copy(
        fixtures().join("fx-003-station-id.m4a"),
        dir.join("segments/fx-003-station-id.m4a"),
    )
    .unwrap();
    s.tick(t0, at(NOW));
    let out = s.tick(ms(t0, 700), at(NOW));
    let graph = out.iter().find_map(|o| match o {
        Out::SegmentPlay { graph, .. } => graph.clone(),
        _ => None,
    });
    assert!(graph.unwrap().contains("highpass@lc1=f=300"));
    let mut new = s.settings.clone();
    new.radio.hiss = 1.;
    let out = s.set_settings(new.clone(), ms(t0, 1000));
    match &out[..] {
        [Out::SegmentFilter(c)] => assert_eq!(c[0].target, "amix@mix"),
        other => panic!("{other:?}"),
    }
    new.radio.wow = 0.;
    new.jingle_gain_db = 6.;
    match &s.set_settings(new.clone(), ms(t0, 1100))[..] {
        // The rebuilt graph keeps the jingle's boost and limiter (AIR-5).
        [Out::SegmentGraph(g)] => assert_eq!(
            Some(g.clone()),
            jingle_graph(Some(new.radio.graph()), 6.),
            "{g}"
        ),
        other => panic!("{other:?}"),
    }
    assert!(
        s.set_settings(new.clone(), ms(t0, 1200)).is_empty(),
        "no change"
    );
    // The duck level follows at once.
    new.duck_level = 0.6;
    s.set_settings(new, ms(t0, 1300));
    assert!((s.music_volume(ms(t0, 1600)) - 80. * duck_factor(0.6)).abs() < 1e-9);
    // Quitting mid-air records an interrupted airing.
    s.segment_event(&Event::Position(1.2), ms(t0, 1700));
    let out = s.shutdown(ms(t0, 1800));
    assert_eq!(logs(&out), ["aired", "unduck"]);
    let aired = std::fs::read_to_string(dir.join("aired/fx-003-station-id.aired.json")).unwrap();
    assert!(
        aired.contains(r#""completed": false"#) && aired.contains(r#""played_seconds": 1.2"#),
        "{aired}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn space_fades_out_before_pausing_and_in_after() {
    let Rig { mut s, t0, dir } = rig("fade", &[]);
    s.tick(t0, at(NOW));
    let out = s.key(Key::PlayPause, None, 10, t0);
    assert_eq!(logs(&out), ["fade"]);
    assert!(
        !out.contains(&Out::Music(Command::SetPaused(true))),
        "not yet"
    );
    let v = volumes(&s.tick(ms(t0, 350), at(NOW)));
    assert_eq!(v, [40.]);
    let out = s.tick(ms(t0, 700), at(NOW));
    assert_eq!(volumes(&out), [0.]);
    assert!(out.contains(&Out::Music(Command::SetPaused(true))));
    s.music_event(&Event::Paused(true));
    // Resume: volume 0 first, then unpause, then up over 0.7 s.
    let out = s.key(Key::PlayPause, None, 10, ms(t0, 2000));
    assert_eq!(
        &out[..2],
        [Out::MusicVolume(0.), Out::Music(Command::SetPaused(false))]
    );
    s.music_event(&Event::Paused(false));
    assert_eq!(volumes(&s.tick(ms(t0, 2350), at(NOW))), [40.]);
    assert_eq!(volumes(&s.tick(ms(t0, 2700), at(NOW))), [80.]);
    // Space during the fade-out cancels it.
    s.key(Key::PlayPause, None, 10, ms(t0, 3000));
    s.tick(ms(t0, 3350), at(NOW));
    let out = s.key(Key::PlayPause, None, 10, ms(t0, 3350));
    assert_eq!(logs(&out), ["fade"]);
    let out = s.tick(ms(t0, 5000), at(NOW));
    assert!(!out.contains(&Out::Music(Command::SetPaused(true))));
    assert_eq!(s.music_volume(ms(t0, 5000)), 80.);
    // A zero fade pauses at once.
    s.settings.fade_seconds = 0.;
    let out = s.key(Key::PlayPause, None, 10, ms(t0, 6000));
    assert!(out.contains(&Out::Music(Command::SetPaused(true))));
    // Volume keys scale the ducked, faded volume.
    let out = s.key(Key::VolumeDown, None, 10, ms(t0, 7000));
    assert_eq!(out, [Out::MusicVolume(75.), Out::SegmentVolume(75.)]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn previews_duck_and_write_nothing() {
    let Rig { mut s, t0, dir } = rig("preview", &[]);
    let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), false, t0);
    assert_eq!(logs(&out), ["duck"]);
    let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), true, t0);
    assert_eq!(logs(&out), ["preview"], "busy");
    s.tick(ms(t0, 700), at(NOW));
    assert_eq!(s.on_air().unwrap().kind, "preview");
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 4000));
    assert_eq!(logs(&out), ["preview_done", "unduck"]);
    assert!(!dir.join("aired").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A rig in manual mode with the station id in the library.
fn manual_rig(name: &str) -> Rig {
    let mut r = rig(name, &["fx-001-breaking"]);
    r.s.settings.air_mode = AirMode::Manual;
    let lib = r.dir.join("segments/library");
    std::fs::create_dir_all(&lib).unwrap();
    for ext in ["segment.json", "m4a"] {
        std::fs::copy(
            fixtures().join(format!("fx-003-station-id.{ext}")),
            lib.join(format!("fx-003-station-id.{ext}")),
        )
        .unwrap();
    }
    r
}

fn library() -> &'static str {
    "lib:fx-003-station-id"
}

#[test]
fn manual_mode_never_airs_a_ready_segment_on_its_own() {
    let Rig { mut s, t0, dir } = manual_rig("manual");
    for i in 0..5 {
        let out = s.tick(ms(t0, i * 1100), at(NOW));
        assert!(logs(&out).is_empty(), "{out:?}");
    }
    assert_eq!(s.air, Air::Idle);
    assert!(!dir.join("aired").exists());
    // Enter on it in the studio airs it.
    let j = jingles::find(&s.dirs, "seg:fx-001-breaking").unwrap();
    let out = s.air_now(&j, ms(t0, 6000), at(NOW));
    assert_eq!(logs(&out), ["air_now", "duck"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_timed_entry_airs_once_over_the_music_and_leaves_the_schedule() {
    let Rig { mut s, t0, dir } = manual_rig("timed");
    let now = at(NOW);
    s.schedule.add(
        library(),
        "station id",
        "station_id",
        crate::schedule::in_minutes(2, now),
        "in 2 min",
        now,
    );
    assert!(logs(&s.tick(ms(t0, 0), now)).is_empty(), "not yet");
    let later = now + chrono::TimeDelta::minutes(2);
    assert_eq!(logs(&s.tick(ms(t0, 1100), later)), ["duck"]);
    let out = s.tick(ms(t0, 1900), later);
    assert_eq!(logs(&out), ["on_air"]);
    assert!(s.schedule.entries.is_empty(), "removed when it went on air");
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 5000));
    assert_eq!(logs(&out), ["aired", "unduck"]);
    assert!(dir.join("aired/fx-003-station-id.aired.json").exists());
    s.tick(ms(t0, 6000), later);
    for i in 0..4 {
        let out = s.tick(ms(t0, 7000 + i * 1100), later);
        assert!(!logs(&out).contains(&"duck".to_string()), "aired once");
    }
    assert!(matches!(
        s.history.last(),
        Some(Past::Jingle {
            completed: true,
            ..
        })
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn after_this_track_holds_the_next_episode_until_the_jingle_aired() {
    let Rig { mut s, t0, dir } = manual_rig("between");
    let now = at(NOW);
    s.schedule.add(
        library(),
        "station id",
        "station_id",
        crate::schedule::When::AfterTrack,
        "after this track",
        now,
    );
    s.music_event(&Event::Duration(3847.));
    s.music_event(&Event::Position(3600.));
    let out = s.music_event(&Event::Ended(End::Finished));
    assert!(
        !out.iter().any(|o| matches!(o, Out::Music(_))),
        "the next episode waits"
    );
    // The finished episode's row ends at its own length, not the next
    // one's.
    assert!(
        matches!(s.history.last(), Some(Past::Music { number: 3, to, .. }) if *to == 3847.),
        "{:?}",
        s.history.last()
    );
    assert_eq!(logs(&out), ["between_tracks"]);
    assert!(s.between_tracks());
    let out = s.tick(ms(t0, 100), now);
    assert!(out.is_empty() || logs(&out).is_empty());
    let out = s.tick(ms(t0, 130), now);
    assert_eq!(logs(&out), ["on_air"]);
    assert!(out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })));
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 3000));
    assert_eq!(logs(&out), ["aired"], "no unduck: the music was stopped");
    let out = s.tick(ms(t0, 3030), now);
    assert!(
        matches!(&out[..], [Out::Music(Command::Play { url, .. }), ..] if url.ends_with("/2.mp3")),
        "{out:?}"
    );
    assert_eq!(logs(&out), ["music_resumes"]);
    assert!(!s.between_tracks());
    assert!(s.schedule.entries.is_empty());
    assert!(matches!(
        s.history.first(),
        Some(Past::Music { number: 3, .. })
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_jingle_before_a_later_episode_waits_for_that_boundary() {
    let Rig { mut s, t0, dir } = manual_rig("before-episode");
    let now = at(NOW);
    let len = s.app.episodes.len();
    let next = crate::playlist::next_index(s.app.current, len);
    let later = crate::playlist::next_index(next, len);
    let when = crate::schedule::before_episode(&s.app.episodes[later]);
    s.schedule
        .add(library(), "station id", "station_id", when, "before", now);
    // This track ends: the next one starts at once (not its boundary).
    s.music_event(&Event::Duration(3847.));
    s.music_event(&Event::Position(3600.));
    let out = s.music_event(&Event::Ended(End::Finished));
    assert!(out.iter().any(|o| matches!(o, Out::Music(_))), "{out:?}");
    assert!(!s.between_tracks());
    assert_eq!(s.schedule.after_track().len(), 0);
    let _ = s.music_event(&Event::Playing);
    // A long pause and a seek back change nothing: it waits for the end
    // of this track.
    let _ = s.tick(ms(t0, 15_000), now + chrono::TimeDelta::seconds(15));
    s.music_event(&Event::Duration(3000.));
    s.music_event(&Event::Position(10.));
    assert!(s.schedule.due(now + chrono::TimeDelta::hours(5)).is_none());
    let out = s.music_event(&Event::Ended(End::Finished));
    assert!(
        !out.iter().any(|o| matches!(o, Out::Music(_))),
        "the episode it was placed before waits for it"
    );
    assert_eq!(logs(&out), ["between_tracks"]);
    assert_eq!(s.schedule.after_track().len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The static outs: "start", "stop", volumes as numbers, sweeps as "~x".
fn statics(out: &[Out]) -> Vec<String> {
    out.iter()
        .filter_map(|o| match o {
            Out::StaticStart => Some("start".into()),
            Out::StaticStop => Some("stop".into()),
            Out::StaticVolume(v) => Some(format!("{v}")),
            Out::StaticSweep(v) => Some(format!("~{v}")),
            _ => None,
        })
        .collect()
}

fn static_volumes(out: &[Out]) -> Vec<f64> {
    out.iter()
        .filter_map(|o| match o {
            Out::StaticVolume(v) => Some(*v),
            _ => None,
        })
        .collect()
}

/// Ticks every 30 ms from `from` to `to` (ms after t0), collecting outs.
fn run(s: &mut Station, t0: Instant, from: u64, to: u64) -> Vec<Out> {
    let mut all = vec![];
    let mut t = from;
    while t <= to {
        all.extend(s.tick(ms(t0, t), at(NOW)));
        t += 30;
    }
    all
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.3
}

#[test]
fn the_break_in_static_then_duck_then_voice_then_tail_then_music() {
    let Rig { mut s, t0, dir } = rig_with("break-in", &["fx-003-station-id"]);
    assert!(s.settings.transition.on, "on by default");
    let peak = 80. * factor(0.5);
    let ducked = 80. * duck_factor(0.15);
    // Static in: it starts silent and rises; the music stays.
    let out = s.tick(t0, at(NOW));
    assert_eq!(logs(&out), ["duck"]);
    let duck = out.iter().find_map(|o| match o {
        Out::Log(v) if v["event"] == "duck" => Some(v.clone()),
        _ => None,
    });
    let duck = duck.unwrap();
    assert_eq!(duck["style"], "break_in");
    assert_eq!(duck["voice_in"], 2.0);
    assert_eq!(statics(&out)[..2], ["start", "0"]);
    let out = run(&mut s, t0, 30, 1200);
    assert!(
        volumes(&out).is_empty(),
        "the music stays up: {:?}",
        volumes(&out)
    );
    assert!(close(s.static_volume(ms(t0, 600)), peak / 2.));
    assert!(close(s.static_volume(ms(t0, 1200)), peak));
    // Cross: the music ducks under the peaked static.
    let out = run(&mut s, t0, 1230, 1980);
    assert!(close(s.music_volume(ms(t0, 1600)), (80. + ducked) / 2.));
    assert!(static_volumes(&out).iter().all(|v| close(*v, peak)));
    assert!(
        !out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })),
        "not yet"
    );
    // Voice: it starts at 2.0 s, the music is down, the static settles.
    let out = s.tick(ms(t0, 2010), at(NOW));
    assert!(out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })));
    assert_eq!(logs(&out), ["on_air"]);
    assert!(close(s.music_volume(ms(t0, 2010)), ducked));
    let out = run(&mut s, t0, 2040, 4000);
    assert_eq!(static_volumes(&out).last(), Some(&0.), "under the voice: 0");
    // Out: the static tail, the music still down, then it returns.
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 5000));
    assert_eq!(logs(&out), ["aired", "unduck"]);
    let out = run(&mut s, t0, 5030, 5600);
    assert!(close(*static_volumes(&out).last().unwrap(), peak));
    assert!(close(s.music_volume(ms(t0, 5590)), ducked));
    let out = run(&mut s, t0, 5630, 7200);
    assert!(
        logs(&out).contains(&"music_back".to_string()),
        "{:?}",
        logs(&out)
    );
    assert_eq!(s.music_volume(ms(t0, 7200)), 80.);
    assert_eq!(*volumes(&out).last().unwrap(), 80.);
    assert_eq!(static_volumes(&out).last(), Some(&0.));
    let st = statics(&out);
    assert_eq!(st.last().map(String::as_str), Some("stop"), "{st:?}");
    // Quiet afterwards: no static outs at all.
    assert!(statics(&run(&mut s, t0, 7230, 9000)).is_empty());
    assert!(dir.join("aired/fx-003-station-id.aired.json").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pause_during_the_break_in_leaves_no_static_and_no_duck() {
    let Rig { mut s, t0, dir } = rig_with("break-pause", &[]);
    let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), false, t0);
    assert_eq!(statics(&out)[0], "start");
    run(&mut s, t0, 30, 1500);
    assert!(s.static_volume(ms(t0, 1500)) > 50.);
    assert!(s.music_volume(ms(t0, 1500)) < 80.);
    // Space mid-cross: the break is off, music and static go back.
    s.key(Key::PlayPause, None, 10, ms(t0, 1500));
    assert_eq!(s.air, Air::Idle);
    let out = run(&mut s, t0, 1530, 3000);
    assert!(!out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })));
    assert!(out.contains(&Out::Music(Command::SetPaused(true))));
    assert_eq!(statics(&out).last().map(String::as_str), Some("stop"));
    s.music_event(&Event::Paused(true));
    s.key(Key::PlayPause, None, 10, ms(t0, 4000));
    s.music_event(&Event::Paused(false));
    run(&mut s, t0, 4030, 5000);
    assert_eq!(s.music_volume(ms(t0, 5000)), 80., "not stuck ducked");
    assert_eq!(s.static_volume(ms(t0, 5000)), 0.);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_jingle_on_air_has_a_headline_a_position_and_seeks() {
    let Rig { mut s, t0, dir } = rig_with("jingle-now", &[]);
    assert_eq!(s.jingle_now(), None);
    assert_eq!(s.segment_seek(3.), vec![], "nothing on air");
    s.preview("voice", fixtures().join("fx-003-station-id.m4a"), true, t0);
    run(&mut s, t0, 30, 2600);
    let j = s.jingle_now().expect("on air");
    // A preview has no segment: its own title is the headline.
    assert_eq!(j.headline, "voice preview");
    s.segment_event(&Event::Duration(9.5), ms(t0, 2700));
    s.segment_event(&Event::Position(4.), ms(t0, 2800));
    let j = s.jingle_now().unwrap();
    assert_eq!((j.position, j.duration), (4., 9.5));
    // A seek back moves the position, not the furthest point played.
    assert_eq!(s.segment_seek(1.), vec![Out::SegmentSeek(1.)]);
    assert_eq!(s.jingle_now().unwrap().position, 1.);
    // Past the end: to the end (mpv ends it: a skip).
    assert_eq!(s.segment_seek(99.), vec![Out::SegmentSeek(9.5)]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merge_titles_lose_the_repeated_merge_wording() {
    assert_eq!(
        tidy_title(
            "Merge track/writer into master (7 commits): Merge track/writer: T3c merge news (verified)"
        ),
        "writer: T3c merge news (verified)"
    );
    assert_eq!(
        tidy_title("Merge track/voice: V2d stings"),
        "voice: V2d stings"
    );
    assert_eq!(
        tidy_title("Writer desk learns to rank"),
        "Writer desk learns to rank"
    );
    assert_eq!(
        tidy_title("Merge pull request #12: fix"),
        "pull request #12: fix"
    );
}

#[test]
fn headlines_fall_back_from_the_segment_title_to_the_first_words() {
    let item = |title: &str, id: &str, text: &str| OnAir {
        id: id.into(),
        kind: "news".into(),
        transcript: text.into(),
        audio: "x.wav".into(),
        effect: true,
        ready: None,
        title: title.into(),
        entry: None,
        how: How::AirNow,
        asap: false,
    };
    assert_eq!(
        headline(&item("  Weather   now ", "id", "t")),
        "Weather now"
    );
    // A bare id is no headline: the first words of the text.
    let long =
        "Good evening, ladies and gentlemen, this is Samurai Radio with the news of the hour";
    let h = headline(&item("id-1", "id-1", long));
    assert_eq!(
        h,
        "Good evening, ladies and gentlemen, this is Samurai Radio…"
    );
    assert_eq!(first_words_within("Добрый вечер", 60), "Добрый вечер");
    assert_eq!(first_words_within("Supercalifragilistic", 5), "Super…");
}

#[test]
fn pause_and_seek_on_air_then_the_music_comes_all_the_way_back() {
    let Rig { mut s, t0, dir } = rig_with("break-seek", &[]);
    s.settings.transition.static_under_voice = 0.1;
    s.preview("voice", fixtures().join("fx-003-station-id.m4a"), true, t0);
    run(&mut s, t0, 30, 2600);
    assert!(matches!(s.air, Air::Airing { .. }));
    let under = 80. * factor(0.1);
    assert!(close(s.static_volume(ms(t0, 2600)), under));
    // Pause on air: the static fades with the music.
    let out = s.key(Key::PlayPause, None, 10, ms(t0, 2600));
    assert!(out.contains(&Out::SegmentPause(true)));
    run(&mut s, t0, 2630, 3400);
    assert_eq!(s.static_volume(ms(t0, 3400)), 0.);
    s.music_event(&Event::Paused(true));
    s.key(Key::PlayPause, None, 10, ms(t0, 4000));
    s.music_event(&Event::Paused(false));
    run(&mut s, t0, 4030, 4800);
    assert!(
        close(s.static_volume(ms(t0, 4800)), under),
        "the bed is back"
    );
    // Seek and skip on air: the music moves, the break goes on.
    let out = s.key(Key::Forward, Some(100.), 10, ms(t0, 4800));
    assert!(matches!(out[..], [Out::Music(Command::SeekTo(_))]));
    let out = s.key(Key::Next, None, 10, ms(t0, 4900));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Music(Command::Play { .. })))
    );
    assert!(matches!(s.air, Air::Airing { .. }));
    s.segment_event(&Event::Ended(End::Finished), ms(t0, 6000));
    let out = run(&mut s, t0, 6030, 8500);
    assert!(logs(&out).contains(&"music_back".to_string()));
    assert_eq!(s.music_volume(ms(t0, 8500)), 80.);
    assert_eq!(statics(&out).last().map(String::as_str), Some("stop"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn between_episodes_static_in_voice_static_out_next_episode() {
    let Rig { mut s, t0, dir } = manual_rig("break-between");
    s.settings.transition.on = true;
    s.settings.transition.tuning_sweep = true;
    let now = at(NOW);
    s.schedule.add(
        library(),
        "station id",
        "station_id",
        crate::schedule::When::AfterTrack,
        "after this track",
        now,
    );
    s.music_event(&Event::Duration(3847.));
    s.music_event(&Event::Position(3600.));
    s.music_event(&Event::Ended(End::Finished));
    let out = s.tick(ms(t0, 100), now);
    assert_eq!(logs(&out), ["duck"]);
    assert_eq!(statics(&out)[0], "start");
    let out = run(&mut s, t0, 130, 1330);
    assert!(volumes(&out).is_empty(), "no music to duck");
    assert!(
        logs(&out).contains(&"on_air".to_string()),
        "voice 1.2 s after the break began"
    );
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 4000));
    assert_eq!(logs(&out), ["aired", "unduck"]);
    // The tail (with the whistle), then the next episode.
    let out = run(&mut s, t0, 4030, 4570);
    assert!(!out.iter().any(|o| matches!(o, Out::Music(_))), "not yet");
    assert!(
        statics(&out)
            .iter()
            .any(|x| x.starts_with("~0.9") || x == "~1"),
        "{:?}",
        statics(&out)
    );
    let out = run(&mut s, t0, 4600, 4700);
    assert_eq!(logs(&out), ["static_tail_done", "music_resumes"]);
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Music(Command::Play { .. })))
    );
    assert!(
        s.static_volume(ms(t0, 4700)) > 30.,
        "fading under the new episode"
    );
    let out = run(&mut s, t0, 4730, 6500);
    assert_eq!(statics(&out).last().map(String::as_str), Some("stop"));
    assert!(
        statics(&out).contains(&"~0".to_string()),
        "the whistle ends"
    );
    assert_eq!(s.music_volume(ms(t0, 6500)), 80.);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_break_in_off_is_the_old_duck() {
    let Rig { mut s, t0, dir } = rig_with("break-off", &[]);
    s.settings.transition.on = false;
    let out = s.preview("voice", fixtures().join("fx-003-station-id.m4a"), false, t0);
    assert_eq!(logs(&out), ["duck"]);
    let out = run(&mut s, t0, 30, 750);
    assert!(
        out.iter().any(|o| matches!(o, Out::SegmentPlay { .. })),
        "0.7 s"
    );
    s.segment_event(&Event::Ended(End::Finished), ms(t0, 3000));
    let out = run(&mut s, t0, 3030, 4000);
    assert!(statics(&out).is_empty());
    assert_eq!(s.music_volume(ms(t0, 4000)), 80.);
    std::fs::remove_dir_all(dir).unwrap();
}

/// fx-002 made a merge news segment (air_asap in the segment).
fn merge_news(dir: &std::path::Path, id: &str) {
    let mut seg: Value = serde_json::from_slice(
        &std::fs::read(fixtures().join("fx-002-roundup.segment.json")).unwrap(),
    )
    .unwrap();
    seg["id"] = json!(id);
    seg["script_id"] = json!(id);
    seg["priority"] = json!(95);
    seg["audio"] = json!(format!("{id}.m4a"));
    seg["air_asap"] = json!(true);
    std::fs::copy(
        fixtures().join("fx-002-roundup.m4a"),
        dir.join(format!("segments/{id}.m4a")),
    )
    .unwrap();
    std::fs::write(
        dir.join(format!("segments/{id}.segment.json")),
        seg.to_string(),
    )
    .unwrap();
}

/// AIR-1: a merge news cut short by the player quitting (a restart, a
/// SIGTERM) goes back on the schedule, due at once, and a restart
/// request waits while it is on air.
#[test]
fn merge_news_cut_short_by_a_quit_is_requeued() {
    let Rig { mut s, t0, dir } = manual_rig("asap-requeue");
    let now = at(NOW);
    merge_news(&dir, "git-merge-abc");
    assert_eq!(logs(&s.tick(ms(t0, 0), now)), ["scheduled"]);
    let due = now + chrono::TimeDelta::seconds(5);
    assert_eq!(logs(&s.tick(ms(t0, 1100), due)), ["duck"]);
    assert!(s.holds_restart(), "ducking holds a restart");
    assert_eq!(logs(&s.tick(ms(t0, 2200), due)), ["on_air"]);
    assert!(s.schedule.entries.is_empty(), "the row goes when it airs");
    assert!(s.holds_restart(), "on air holds a restart");
    let out = s.shutdown(ms(t0, 5000));
    assert!(logs(&out).contains(&"requeued".to_string()), "{out:?}");
    let e = &s.schedule.entries[0];
    assert_eq!(e.jingle, "seg:git-merge-abc");
    assert!(crate::asap::is_asap_entry(e), "still merge news");
    assert!(matches!(e.when, crate::schedule::When::At { at } if at <= Utc::now()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn manual_mode_airs_merge_news_5_s_after_it_appears_and_nothing_else() {
    let Rig { mut s, t0, dir } = manual_rig("asap");
    let now = at(NOW);
    assert!(
        logs(&s.tick(ms(t0, 0), now)).is_empty(),
        "fx-001 waits (manual)"
    );
    merge_news(&dir, "git-merge-abc");
    let out = s.tick(ms(t0, 1100), now);
    assert_eq!(logs(&out), ["scheduled"]);
    let e = s.schedule.entries[0].clone();
    assert_eq!(e.said, crate::asap::LABEL);
    assert_eq!(
        e.when,
        crate::schedule::When::At {
            at: now + chrono::TimeDelta::seconds(5)
        }
    );
    assert!(
        s.log_lines
            .iter()
            .any(|(_, t)| t.starts_with("news from the update: ")),
        "said in LOG"
    );
    let later = now + chrono::TimeDelta::seconds(2);
    assert!(logs(&s.tick(ms(t0, 2200), later)).is_empty(), "not yet");
    let due = now + chrono::TimeDelta::seconds(5);
    assert_eq!(logs(&s.tick(ms(t0, 3300), due)), ["duck"]);
    let out = s.tick(ms(t0, 4100), due);
    assert_eq!(logs(&out), ["on_air"]);
    assert_eq!(s.on_air().unwrap().id, "git-merge-abc");
    let out = s.segment_event(&Event::Ended(End::Finished), ms(t0, 20000));
    let aired = out
        .iter()
        .find_map(|o| match o {
            Out::Log(v) if v["event"] == "aired" => Some(v.clone()),
            _ => None,
        })
        .expect("aired");
    assert_eq!(aired["reason"], "asap");
    assert!(dir.join("aired/git-merge-abc.aired.json").exists());
    assert!(!dir.join("aired/fx-001-breaking.aired.json").exists());
    // Aired once; fx-001 (not air_asap) still waits for the user.
    for i in 0..6 {
        let out = s.tick(ms(t0, 21000 + i * 1100), due);
        assert!(
            !logs(&out).iter().any(|l| l == "duck" || l == "scheduled"),
            "{out:?}"
        );
    }
    assert!(s.schedule.entries.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merge_news_uses_the_break_in_and_a_moved_or_removed_row_is_respected() {
    let Rig { mut s, t0, dir } = manual_rig("asap-pfx");
    s.settings.transition.on = true;
    s.settings.asap_delay_seconds = 5.;
    let now = at(NOW);
    merge_news(&dir, "git-merge-one");
    merge_news(&dir, "git-merge-two");
    let out = s.tick(ms(t0, 0), now);
    assert_eq!(logs(&out), ["scheduled", "scheduled"]);
    let (a, b) = (s.schedule.entries[0].clone(), s.schedule.entries[1].clone());
    // The user removes the second row: it does not come back.
    s.schedule.remove(b.n);
    let out = s.tick(ms(t0, 1100), now);
    assert!(logs(&out).is_empty(), "{out:?}");
    let crate::schedule::When::At { at: when } = a.when else {
        panic!()
    };
    assert_eq!(
        when,
        now + chrono::TimeDelta::seconds(5),
        "the delay setting"
    );
    let out = s.tick(ms(t0, 2200), when);
    let duck = out
        .iter()
        .find_map(|o| match o {
            Out::Log(v) if v["event"] == "duck" => Some(v.clone()),
            _ => None,
        })
        .expect("break-in");
    assert_eq!(duck["style"], "break_in", "the normal PFX transition");
    assert!(out.contains(&Out::StaticStart));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_restart_fades_out_and_the_next_start_fades_in_with_a_banner() {
    let Rig { mut s, t0, dir } = manual_rig("restart");
    let out = s.fade_out_for_restart("abcdef0123", ms(t0, 0), Duration::from_secs(1));
    assert_eq!(logs(&out), ["restart"]);
    assert!(
        s.log_lines
            .back()
            .unwrap()
            .1
            .contains("update abcdef0 is ready")
    );
    assert_eq!(s.music_volume(ms(t0, 500)), 40.);
    assert_eq!(s.music_volume(ms(t0, 1000)), 0.);
    let mut next = Station::new(
        App::new(episodes(3), 0, String::new(), 80),
        PlayerSettings::default(),
        s.spool.clone(),
        t0,
    );
    let out = next.back_after_update(
        "back on air after update abcdef0".into(),
        t0,
        Duration::from_secs(1),
    );
    assert_eq!(logs(&out), ["resumed_after_update"]);
    let start = next.start(100., t0);
    assert_eq!(start[0], Out::MusicVolume(0.), "starts silent");
    assert_eq!(next.music_volume(ms(t0, 1000)), 80., "faded in");
    assert_eq!(
        next.banner(ms(t0, 9000)),
        Some("back on air after update abcdef0")
    );
    assert_eq!(next.banner(ms(t0, 10_000)), None, "for 10 s");
    std::fs::remove_dir_all(dir).unwrap();
}

// HOTFIX: a jingle placed at the current position that is still being
// written or voiced never stops, ducks or mutes the music; it airs
// with the normal break-in once its audio exists.

/// A text-only jingle (a script, no segment yet), as g/i/w leave it.
fn text_only(s: &Station) -> Jingle {
    let (id, _) = jingles::write_script(&s.dirs, "aside", "Still being voiced.", at(NOW)).unwrap();
    jingles::find(&s.dirs, &format!("script:{id}")).unwrap()
}

/// The voice finished `j`: its segment and audio appear (tmp + rename).
fn voice_done(s: &Station, j: &Jingle) {
    let seg_dir = &s.spool.segments;
    let mut seg: Value = serde_json::from_slice(
        &std::fs::read(fixtures().join("fx-003-station-id.segment.json")).unwrap(),
    )
    .unwrap();
    seg["id"] = json!(j.id);
    seg["script_id"] = json!(j.id);
    seg["audio"] = json!(format!("{}.m4a", j.id));
    std::fs::copy(
        fixtures().join("fx-003-station-id.m4a"),
        seg_dir.join(format!("{}.m4a", j.id)),
    )
    .unwrap();
    std::fs::write(
        seg_dir.join(format!("{}.segment.json", j.id)),
        seg.to_string(),
    )
    .unwrap();
}

/// Nothing touched the music: no static, no duck, no pause, no stop,
/// and its volume stayed at the listener's 80.
fn music_untouched(out: &[Out]) {
    assert!(statics(out).is_empty(), "no static: {:?}", statics(out));
    assert!(
        !logs(out).iter().any(|l| l == "duck" || l == "on_air"),
        "{:?}",
        logs(out)
    );
    assert!(volumes(out).iter().all(|v| *v == 80.), "{:?}", volumes(out));
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Music(Command::SetPaused(true) | Command::Quit))),
        "{out:?}"
    );
}

#[test]
fn hotfix_a_timed_jingle_still_voicing_keeps_the_music_then_airs_when_voiced() {
    let Rig { mut s, t0, dir } = manual_rig("hotfix-timed");
    s.settings.transition.on = true;
    let j = text_only(&s);
    // Scheduled at the current position (due now), not voiced yet.
    s.schedule.add(
        &j.key,
        &j.title,
        &j.kind,
        crate::schedule::When::At { at: at(NOW) },
        "now",
        at(NOW),
    );
    // The fake voice takes 10 s: the music plays on at full level.
    let out = run(&mut s, t0, 0, 10_000);
    music_untouched(&out);
    assert_eq!(s.air, Air::Idle);
    assert_eq!(s.music_volume(ms(t0, 10_000)), 80.);
    assert!(!s.user_paused());
    assert!(
        s.hold
            .as_deref()
            .is_some_and(|h| h.contains("waiting for") && h.contains("to be voiced")),
        "{:?}",
        s.hold
    );
    assert_eq!(s.schedule.entries.len(), 1, "it still waits");
    // Voiced: the normal break-in airs it at once.
    voice_done(&s, &j);
    let out = run(&mut s, t0, 10_030, 13_000);
    let l = logs(&out);
    assert!(l.contains(&"duck".to_string()), "{l:?}");
    assert!(l.contains(&"on_air".to_string()), "{l:?}");
    assert!(out.contains(&Out::StaticStart));
    assert_eq!(s.on_air().unwrap().id, j.id);
    assert!(s.hold.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hotfix_after_this_track_still_voicing_starts_the_next_track_then_airs_at_the_next_end() {
    let Rig { mut s, t0, dir } = manual_rig("hotfix-between");
    s.settings.transition.on = true;
    let j = text_only(&s);
    s.schedule.add(
        &j.key,
        &j.title,
        &j.kind,
        crate::schedule::When::AfterTrack,
        "after this track",
        at(NOW),
    );
    s.music_event(&Event::Duration(3847.));
    s.music_event(&Event::Position(3846.));
    let mut out = s.music_event(&Event::Ended(End::Finished));
    out.extend(s.tick(ms(t0, 30), at(NOW)));
    // The next track starts at once: no silent wait, no static.
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Music(Command::Play { url, .. }) if url.ends_with("/2.mp3"))),
        "{out:?}"
    );
    assert!(statics(&out).is_empty(), "{:?}", statics(&out));
    assert!(!s.between_tracks());
    s.music_event(&Event::Playing);
    let out = run(&mut s, t0, 60, 10_000);
    music_untouched(&out);
    assert_eq!(s.schedule.entries.len(), 1, "it waits for the next end");
    // Voiced during the next track: it does not cut in, it airs at
    // that track's end.
    voice_done(&s, &j);
    let out = run(&mut s, t0, 10_030, 13_000);
    music_untouched(&out);
    s.music_event(&Event::Duration(3000.));
    s.music_event(&Event::Position(2999.));
    let out = s.music_event(&Event::Ended(End::Finished));
    assert!(
        !out.iter().any(|o| matches!(o, Out::Music(_))),
        "the next one waits"
    );
    let out = run(&mut s, t0, 13_030, 15_000);
    assert!(
        logs(&out).contains(&"on_air".to_string()),
        "{:?}",
        logs(&out)
    );
    assert_eq!(s.on_air().unwrap().id, j.id);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hotfix_air_now_on_a_jingle_still_voicing_keeps_the_music() {
    let Rig { mut s, t0, dir } = manual_rig("hotfix-air-now");
    s.settings.transition.on = true;
    let j = text_only(&s);
    let mut out = s.air_now(&j, ms(t0, 0), at(NOW));
    assert_eq!(logs(&out), ["air_now"]);
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Log(v) if v.get("refused").is_some())),
        "not refused: it waits for its voice"
    );
    // Enter again: still one row.
    out.extend(s.air_now(&j, ms(t0, 10), at(NOW)));
    assert_eq!(s.schedule.entries.len(), 1);
    assert_eq!(s.schedule.entries[0].jingle, j.key);
    out.extend(run(&mut s, t0, 30, 10_000));
    music_untouched(&out);
    assert_eq!(s.air, Air::Idle);
    assert_eq!(s.music_volume(ms(t0, 10_000)), 80.);
    assert_eq!(
        s.hold.as_deref(),
        Some(format!("waiting for {} to be voiced (v)", j.title).as_str())
    );
    // Voiced: the break-in airs it, and the row is gone.
    voice_done(&s, &j);
    let out = run(&mut s, t0, 10_030, 13_000);
    assert!(
        logs(&out).contains(&"on_air".to_string()),
        "{:?}",
        logs(&out)
    );
    assert!(out.contains(&Out::StaticStart));
    assert_eq!(s.on_air().unwrap().id, j.id);
    assert!(s.schedule.entries.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hotfix_auto_mode_airs_a_waiting_timed_jingle_once_when_voiced() {
    let Rig { mut s, t0, dir } = rig_with("hotfix-auto", &[]);
    assert_eq!(s.settings.air_mode, AirMode::Auto);
    let j = text_only(&s);
    s.schedule.add(
        &j.key,
        &j.title,
        &j.kind,
        crate::schedule::When::At { at: at(NOW) },
        "now",
        at(NOW),
    );
    let out = run(&mut s, t0, 0, 10_000);
    music_untouched(&out);
    voice_done(&s, &j);
    let out = run(&mut s, t0, 10_030, 13_000);
    assert!(
        logs(&out).contains(&"on_air".to_string()),
        "{:?}",
        logs(&out)
    );
    assert!(s.schedule.entries.is_empty(), "aired as the scheduled row");
    s.segment_event(&Event::Ended(End::Finished), ms(t0, 20_000));
    let out = run(&mut s, t0, 20_030, 40_000);
    assert!(
        !logs(&out).contains(&"on_air".to_string()),
        "aired once: {:?}",
        logs(&out)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The whole path through the studio, in real time: the fake voice
/// (demo/fake-bin) takes 10 s; Enter (air now) on the jingle while it
/// voices. The music is not touched until the audio exists, then the
/// normal break-in airs it.
#[test]
fn hotfix_air_now_while_the_fake_voice_renders_for_10_s() {
    use crate::jobs::{JobKind, Jobs, render_args};
    use crate::studio::{Action, Studio};
    let Rig { mut s, dir, .. } = manual_rig("hotfix-e2e");
    s.settings.transition.on = true;
    let fake =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo/fake-bin/radio-voice");
    let voice = dir.join("radio-voice");
    std::fs::write(
        &voice,
        format!(
            "#!/bin/sh\nFAKE_VOICE_SLEEP=10 exec '{}' \"$@\"\n",
            fake.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&voice, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut studio = Studio::new(
        s.dirs.clone(),
        Jobs::new(dir.join("logs"), s.dirs.scripts.clone()),
        None,
    );
    let j = text_only(&s);
    studio.refresh();
    let script = j.script.clone().unwrap();
    studio
        .jobs
        .start_bin(
            JobKind::Render(j.id.clone()),
            voice,
            render_args(&script, &s.spool.segments),
        )
        .unwrap();
    let t0 = Instant::now();
    let (outs, log) = studio.act(
        Action::AirNow { key: j.key.clone() },
        &mut s,
        Instant::now(),
        Utc::now(),
    );
    assert_eq!(log["ok"], true, "{log}");
    assert!(
        log["message"].as_str().unwrap().starts_with("waiting for"),
        "{log}"
    );
    let mut before = outs;
    let mut aired_after = None;
    while t0.elapsed() < Duration::from_secs(25) {
        studio.tick(&mut s, Instant::now());
        let out = s.tick(Instant::now(), Utc::now());
        if out.contains(&Out::StaticStart) || logs(&out).contains(&"duck".to_string()) {
            aired_after = Some(t0.elapsed());
            break;
        }
        before.extend(out);
        std::thread::sleep(Duration::from_millis(30));
    }
    let aired_after = aired_after.expect("it aired once voiced");
    println!(
        "break-in {:.1} s after Enter (the fake voice takes 10 s)",
        aired_after.as_secs_f64()
    );
    assert!(aired_after >= Duration::from_secs(9), "{aired_after:?}");
    music_untouched(&before);
    assert!(jingles::find(&s.dirs, &j.key).is_some_and(|x| x.voiced()));
    std::fs::remove_dir_all(dir).unwrap();
}

// An old player-history.json.
/// A player-history.json as older builds wrote it: every item type, a
/// jingle with no `how` (before it existed) and one per `how`.
const OLD: &str = r#"[{"type":"music","number":3,"label":"Episode 03: Artist 3","from":0.0,"to":3847.0,"started":"2026-12-18T13:00:00+01:00"},{"type":"jingle","at":"2026-12-18T13:01:00+01:00","id":"fx-001-breaking","kind":"breaking","title":"fx-001-breaking","seconds":10.7,"completed":true},{"type":"jingle","at":"2026-12-18T13:02:00+01:00","id":"a","kind":"news","title":"A","seconds":3.5,"completed":true,"how":"air now"},{"type":"jingle","at":"2026-12-18T13:03:00+01:00","id":"b","kind":"news","title":"B","seconds":2.0,"completed":false,"how":"scheduled"},{"type":"jingle","at":"2026-12-18T13:04:00+01:00","id":"c","kind":"station_id","title":"C","seconds":2.95,"completed":true,"how":"after track"},{"type":"jingle","at":"2026-12-18T13:05:00+01:00","id":"d","kind":"breaking","title":"D","seconds":9.0,"completed":true,"how":"auto"},{"type":"pause","at":"2026-12-18T13:06:00+01:00","seconds":12.5}]"#;

#[test]
fn an_old_history_file_loads_and_is_written_back_the_same() {
    let dir = crate::settings::tests::temp_dir("old-history");
    let path = dir.join("player-history.json");
    std::fs::write(&path, OLD).unwrap();
    let t0 = Instant::now();
    let s = Station::new(
        App::new(crate::app::tests::episodes(1), 0, String::new(), 80),
        PlayerSettings::default(),
        Spool {
            segments: dir.join("segments"),
            aired: dir.join("aired"),
        },
        t0,
    )
    .with_history(path.clone());
    assert_eq!(s.history.len(), 7, "{:?}", s.history);
    let hows: Vec<Option<String>> = s
        .history
        .iter()
        .filter_map(|p| match p {
            Past::Jingle { how, .. } => Some(
                serde_json::to_value(how)
                    .unwrap()
                    .as_str()
                    .map(str::to_string),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(
        hows,
        [
            None,
            Some("air now".into()),
            Some("scheduled".into()),
            Some("after track".into()),
            Some("auto".into())
        ]
    );
    // Written back: the same JSON (a missing how stays null-free on
    // read, and the rest round-trips).
    let back: Value = serde_json::to_value(&s.history).unwrap();
    let mut old: Value = serde_json::from_str(OLD).unwrap();
    old[1]["how"] = Value::Null;
    // Times are written in local time: compare them as instants (CI is UTC).
    let utc = |v: &Value| super::trace::utc_stamps(&v.to_string());
    assert_eq!(utc(&back), utc(&old));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_history_how_this_build_does_not_know_still_loads() {
    let text = r#"[{"type":"jingle","at":"2026-12-18T13:01:00+01:00","id":"x","kind":"news","title":"X","seconds":1.0,"completed":true,"how":"by carrier pigeon"},{"type":"jingle","at":"2026-12-18T13:02:00+01:00","id":"y","kind":"news","title":"Y","seconds":1.0,"completed":true,"how":null}]"#;
    let items: Vec<Past> = serde_json::from_str(text).unwrap();
    assert!(
        items
            .iter()
            .all(|p| matches!(p, Past::Jingle { how: None, .. })),
        "{items:?}"
    );
}

#[test]
fn muted_the_static_is_silent_too() {
    let Rig { mut s, t0, dir } = rig_with("break-in", &["fx-003-station-id"]);
    s.tick(t0, at(NOW));
    run(&mut s, t0, 30, 600);
    assert!(s.static_volume(ms(t0, 600)) > 1., "the static rises");
    // Muted mid-static: the static goes to 0 at once, and stays there.
    let out = s.toggle_mute(ms(t0, 630));
    assert_eq!(static_volumes(&out), [0.], "{out:?}");
    let out = run(&mut s, t0, 660, 7200);
    assert!(
        static_volumes(&out).iter().all(|v| *v == 0.),
        "{:?}",
        static_volumes(&out)
    );
    assert_eq!(s.music_volume(ms(t0, 7200)), 0.);
    assert_eq!(s.jingle_volume(), 0.);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_preview_cancels_at_once_and_the_music_comes_back() {
    let Rig { mut s, t0, dir } = rig_with("preview-cancel", &[]);
    let audio = fixtures().join("fx-003-station-id.m4a");
    let other = fixtures().join("fx-001-breaking.m4a");
    let full = s.music_volume(t0);
    // While the static rises (not on yet): the duck and the static go.
    s.preview("voice", audio.clone(), false, t0);
    assert!(s.playing(&audio).unwrap().coming);
    assert!(s.playing(&other).is_none());
    let out = s.cancel_preview(&audio, "listen of voice cancelled", ms(t0, 300));
    assert_eq!(logs(&out), ["preview_cancelled"]);
    assert_eq!(s.air, Air::Idle);
    run(&mut s, t0, 330, 2000);
    assert_eq!(s.music_volume(ms(t0, 2000)), full);
    assert_eq!(s.static_volume(ms(t0, 2000)), 0.);
    // On air: stopped at once, the static tail, the music back.
    s.preview("voice", audio.clone(), false, ms(t0, 3000));
    run(&mut s, t0, 3030, 7000);
    let p = s.playing(&audio).unwrap();
    assert!(!p.coming && p.break_in && p.how == How::Preview);
    // Another file's cancel: left alone.
    assert!(s.cancel_preview(&other, "x", ms(t0, 7000)).is_empty());
    let out = s.cancel_preview(&audio, "x", ms(t0, 7000));
    assert!(out.contains(&Out::SegmentStop));
    assert_eq!(logs(&out), ["preview_cancelled", "unduck"]);
    run(&mut s, t0, 7030, 12000);
    assert_eq!(s.air, Air::Idle);
    assert_eq!(s.music_volume(ms(t0, 12000)), full);
    assert!(!dir.join("aired").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
