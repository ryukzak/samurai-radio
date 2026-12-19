use super::*;
use crate::app::tests::episodes;
use crate::jingles::Origin;
use crate::mpv::Event;
use crate::schedule::in_minutes;
use chrono::Utc;

#[test]
fn written_is_relative_under_four_hours() {
    use chrono::TimeZone;
    // A Friday.
    let now = Local.with_ymd_and_hms(2026, 12, 18, 15, 0, 0).unwrap();
    let ago = |s: i64, h: f64| written((now - TimeDelta::seconds(s)).with_timezone(&Utc), now, h);
    println!("jingle written (now Fri 15:00):");
    for (s, want) in [
        (-20, "just now"),
        (-2 * 86400, "just now"),
        (0, "just now"),
        (59, "just now"),
        (5 * 60, "5 min ago"),
        (12 * 60 + 30, "12 min ago"),
        (3600 + 5 * 60, "1 h 05 min ago"),
        (3600 + 20 * 60, "1 h 20 min ago"),
        (4 * 3600 - 60, "3 h 59 min ago"),
        (4 * 3600, "11:00"),
        (15 * 3600, "00:00"),
        (16 * 3600, "yesterday 23:00"),
        (20 * 3600 + 30 * 60, "yesterday 18:30"),
        (3 * 86400 + 5 * 3600 + 50 * 60, "Tue 09:10"),
        (10 * 86400, "Dec 8 15:00"),
    ] {
        println!("  {s:>7} s before: {}", ago(s, 4.));
        assert_eq!(ago(s, 4.), want, "{s} s");
    }
    // The setting moves the switch to the clock.
    assert_eq!(ago(5 * 3600, 6.), "5 h 00 min ago");
    assert_eq!(ago(5 * 60, 0.), "14:55");
    assert_eq!(ago(30, 0.), "just now");
}

#[test]
fn a_guessed_time_is_marked() {
    let now = Local::now();
    let mut j = jingle("seg:old", "news", "old", "Old news.");
    assert_eq!(written_label(&j, now, 4.), None);
    j.created = Some(now.with_timezone(&Utc) - TimeDelta::minutes(25));
    assert_eq!(written_label(&j, now, 4.).unwrap(), "25 min ago");
    j.created_guessed = true;
    assert_eq!(written_label(&j, now, 4.).unwrap(), "~25 min ago");
    j.voiced_at = Some(now.with_timezone(&Utc) - TimeDelta::minutes(3));
    j.voiced_guessed = true;
    assert_eq!(voiced_label(&j, now, 4.).unwrap(), "~3 min ago");
}

fn texts(p: &Plan) -> Vec<String> {
    p.rows
        .iter()
        .map(|r| {
            format!(
                "{} {}",
                r.time
                    .map(|t| t.format("%H:%M").to_string())
                    .unwrap_or_default(),
                r.plain()
            )
        })
        .collect()
}

fn jingle(key: &str, kind: &str, title: &str, text: &str) -> Jingle {
    let (origin, id) = key.split_once(':').unwrap();
    Jingle {
        key: key.into(),
        origin: if origin == "lib" {
            Origin::Library
        } else {
            Origin::Script
        },
        id: id.into(),
        kind: kind.into(),
        info: KindInfo::of(kind),
        hand: false,
        sources: vec![],
        title: title.into(),
        text: text.into(),
        created: None,
        priority: 0,
        expires: None,
        created_guessed: false,
        voiced_at: None,
        voiced_guessed: false,
        script: None,
        segment_json: None,
        ready: None,
        speakers: vec![],
        lines: vec![],
    }
}

#[test]
fn a_jingle_at_a_track_boundary_keeps_its_place_and_the_pick_its_row() {
    // Estimated track starts wobble by about a second between redraws
    // (the music's position is sampled). A jingle placed "before #78"
    // stays before it, and a pick (▸) stays on the same row.
    let now_utc = Utc::now();
    let now = now_utc.with_timezone(&Local);
    let jingles = vec![jingle(
        "script:b",
        "news",
        "boundary",
        "Hello there, folks.",
    )];
    let progress = Progress::default();
    let plan_at = |schedule: &Schedule, position: f64, now: DateTime<Local>| {
        let mut app = App::new(episodes(80), 0, String::new(), 100);
        app.start(0.);
        app.apply(&Event::Playing);
        app.apply(&Event::Duration(3600.));
        app.apply(&Event::Position(position));
        plan(&Input {
            now,
            history: &[],
            aired: &[],
            app: &app,
            on_air: None,
            between: false,
            schedule,
            jingles: &jingles,
            progress: &progress,
            pending: &[],
            episodes_ahead: 3,
            age_hours: crate::player_settings::AGE_RELATIVE_HOURS,
        })
    };
    let plan_with = |schedule: &Schedule, position: f64| plan_at(schedule, position, now);
    // Where #78 starts, and its slot ("add a jingle here").
    let base = plan_with(&Schedule::default(), 1800.);
    let ep78 = base
        .rows
        .iter()
        .find(|r| r.text.starts_with("#78 "))
        .unwrap();
    // The slot is the boundary itself, not an estimated time.
    assert_eq!(
        ep78.slot,
        Some(When::BeforeEpisode {
            url: "https://example.invalid/78.mp3".into(),
            label: "#78 Artist 78".into()
        })
    );
    let t78 = ep78.time.unwrap().with_timezone(&Utc);
    let mut schedule = Schedule::default();
    let b = schedule.add(
        "script:b",
        "boundary",
        "news",
        ep78.slot.clone().unwrap(),
        "at",
        now_utc,
    );
    // One more, in the middle of #79: the music continues after it.
    let mid = schedule.add(
        "script:b",
        "mid",
        "news",
        When::At {
            at: t78 - TimeDelta::minutes(30),
        },
        "at",
        now_utc,
    );
    let first = plan_with(&schedule, 1800.);
    let id_of =
        |p: &Plan, f: &dyn Fn(&Row) -> bool| p.rows.iter().find(|r| f(r)).unwrap().id.clone();
    let pick_b = id_of(&first, &|r| r.entry == Some(b.n));
    let pick_ep = id_of(&first, &|r| r.text.starts_with("#78 "));
    let pick_cont = id_of(&first, &|r| r.text.starts_with("#79 continues"));
    println!("picks: {pick_b:?} {pick_ep:?} {pick_cont:?}");
    assert_eq!(pick_cont, format!("cont:entry:{}", mid.n));
    let mut seen = HashSet::new();
    for i in 0..50 {
        // -1.0 ..= +1.0 s, in tenths, in a scrambled order.
        let jitter = ((i * 37) % 21) as f64 / 10. - 1.;
        let p = plan_with(&schedule, 1800. + jitter);
        let at = |id: &str| p.rows.iter().position(|r| r.id == id).expect(id);
        let (ib, iep, icont) = (at(&pick_b), at(&pick_ep), at(&pick_cont));
        assert_eq!(
            ib + 1,
            iep,
            "jitter {jitter}: the jingle stays before #78: {:?}",
            texts(&p)
        );
        assert_eq!(p.rows[ib].entry, Some(b.n));
        assert!(p.rows[iep].text.starts_with("#78 "));
        assert!(p.rows[icont].text.starts_with("#79 continues"));
        // Times are whole seconds.
        assert_eq!(p.rows[iep].time.unwrap().timestamp_subsec_millis(), 0);
        seen.insert(p.rows[iep].time.unwrap().timestamp());
    }
    println!(
        "50 redraws with ±1 s jitter: #78 estimated at {} different seconds; the jingle stayed before it, every pick on its row",
        seen.len()
    );
    assert!(seen.len() > 1, "the jitter moved the estimate");
    // A 15 s pause (now moves on, the position does not), a seek back
    // of 10 min, a seek forward, and both: the jingle stays right
    // before #78, never inside #79.
    for (pause, position) in [(15, 1800.), (0, 1200.), (15, 1200.), (300, 2400.)] {
        let p = plan_at(&schedule, position, now + TimeDelta::seconds(pause));
        let at = |id: &str| p.rows.iter().position(|r| r.id == id).expect(id);
        println!(
            "pause {pause} s, position {position}: {:?}",
            texts(&p)[p.current..].to_vec()
        );
        assert_eq!(at(&pick_b) + 1, at(&pick_ep), "{:?}", texts(&p));
        assert!(
            !p.rows[at(&pick_b) - 1].text.contains("#78 continues")
                && !p.rows[at(&pick_b)].time.is_none(),
            "{:?}",
            texts(&p)
        );
    }
}

#[test]
fn plans_jingles_between_and_inside_episodes() {
    let mut app = App::new(episodes(80), 0, String::new(), 100);
    app.start(0.);
    app.apply(&Event::Playing);
    app.apply(&Event::Duration(3600.));
    app.apply(&Event::Position(1800.));
    let now_utc = Utc::now();
    let now = now_utc.with_timezone(&Local);
    let mut schedule = Schedule::default();
    schedule.add(
        "lib:lib-weather-B",
        "weather",
        "station_id",
        When::AfterTrack,
        "after this track",
        now_utc,
    );
    // Stored "in 10 min" a while ago: the row shows the clock only.
    schedule.add(
        "script:x",
        "hand",
        "aside",
        in_minutes(10, now_utc),
        "in 10 min",
        now_utc - TimeDelta::minutes(3),
    );
    let history = vec![Past::Pause {
        at: now - TimeDelta::minutes(5),
        seconds: 180.,
    }];
    let jingles = vec![
        jingle(
            "lib:lib-weather-B",
            "station_id",
            "weather",
            "And now the weather.",
        ),
        jingle(
            "script:x",
            "aside",
            "hand",
            "Добрый вечер, ¡amigos!\nsecond line",
        ),
    ];
    let progress = Progress::default();
    let input = Input {
        now,
        history: &history,
        aired: &[],
        app: &app,
        on_air: None,
        between: false,
        schedule: &schedule,
        jingles: &jingles,
        progress: &progress,
        pending: &[],
        episodes_ahead: 2,
        age_hours: crate::player_settings::AGE_RELATIVE_HOURS,
    };
    let p = plan(&input);
    let t = texts(&p);
    assert_eq!(p.current, 1);
    assert!(t[0].ends_with("paused 3 min"), "{t:?}");
    assert!(
        t[1].contains("#80 Artist 80 · PLAYING 30:00 / 1:00:00"),
        "{t:?}"
    );
    assert!(
        t[2].ends_with("NEWS hand · text only - press v"),
        "aside = news, no stale 'in 10 min': {t:?}"
    );
    assert!(!t.iter().any(|r| r.contains("in 10 min")), "{t:?}");
    assert_eq!(p.rows[2].detail.as_deref(), Some("Добрый вечер, ¡amigos!"));
    // 10 min in + about 3 s of jingle: 40:03 into the episode.
    assert!(
        t[3].contains("#80 continues from 40:03, 19:57 left"),
        "{t:?}"
    );
    assert!(
        t[4].ends_with("ROUTINE·station id weather · text only - press v"),
        "{t:?}"
    );
    assert!(t[5].contains("#79 Artist 79 (1:01:19)"), "{t:?}");
    assert!(t[6].contains("#78 Artist 78 (1:01:18)"), "{t:?}");
    assert_eq!(t.len(), 7);
    let (at, badge, title) = p.next_jingle.unwrap();
    assert_eq!((badge.as_str(), title.as_str()), ("NEWS", "hand"));
    assert_eq!((at - now).num_minutes(), 10);
    assert_eq!(crate::timefmt::relative(at, now), "in 10 min");
    let (ep_at, ep) = p.next_episode.unwrap();
    assert_eq!(ep, "#79 Artist 79");
    // The episode starts after the jingle: 30 min left + 3 s (the
    // estimate is rounded to a whole second).
    let d = (p.rows[5].time.unwrap() - now).num_milliseconds();
    assert!((1_802_500..=1_803_500).contains(&d), "{d}");
    assert_eq!(ep_at, p.rows[5].time.unwrap());
    // Places to add a jingle: now, the music after a jingle, the next
    // episode (= after this track), not the past.
    assert_eq!(p.rows[0].slot, None);
    assert!(matches!(p.rows[1].slot, Some(When::At { .. })));
    assert_eq!(p.rows[4].slot, Some(When::AfterTrack));
    assert_eq!(p.rows[5].slot, Some(When::AfterTrack));
    // A later boundary is tied to its episode, not to a time.
    assert!(matches!(
        p.rows[6].slot,
        Some(When::BeforeEpisode { ref label, .. }) if label == "#78 Artist 78"
    ));
}

#[test]
fn aired_rows_show_badge_words_and_how() {
    let app = App::new(episodes(3), 0, String::new(), 100);
    let now_utc = Utc::now();
    let now = now_utc.with_timezone(&Local);
    let at1 = now_utc - TimeDelta::minutes(20);
    let at2 = now_utc - TimeDelta::minutes(10);
    let aired = vec![
        AiredRec {
            id: "fx-006-routine-intro-seg".into(),
            script_id: "fx-006-routine-intro".into(),
            kind: "station_id".into(),
            aired_at: at1,
            played: 14.2,
            completed: true,
            transcript: "Good morning, ladies and gentlemen! Доброе утро, друзья!".into(),
        },
        AiredRec {
            id: "fx-007-news-seg".into(),
            script_id: "fx-007-news".into(),
            kind: "roundup".into(),
            aired_at: at2,
            played: 7.4,
            completed: false,
            transcript: "From the wire: the player team merged".into(),
        },
    ];
    let history = vec![Past::Jingle {
        at: at1.with_timezone(&Local),
        id: "fx-006-routine-intro-seg".into(),
        kind: "routine".into(),
        title: "intro".into(),
        seconds: 14.2,
        completed: true,
        how: Some(crate::station::How::AfterTrack),
    }];
    let mut intro = jingle("script:fx-006-routine-intro", "routine", "intro", "x");
    intro.info.routine = Some("intro".into());
    let jingles = vec![intro];
    let schedule = Schedule::default();
    let progress = Progress::default();
    let p = plan(&Input {
        now,
        history: &history,
        aired: &aired,
        app: &app,
        on_air: None,
        between: false,
        schedule: &schedule,
        jingles: &jingles,
        progress: &progress,
        pending: &[],
        episodes_ahead: 0,
        age_hours: crate::player_settings::AGE_RELATIVE_HOURS,
    });
    let t = texts(&p);
    assert!(
        t[0].ends_with("ROUTINE·intro “Good morning, ladies and…” · after track"),
        "{t:?}"
    );
    assert!(
        t[1].ends_with("NEWS “From the wire: the…” · skipped at 0:07"),
        "the legacy aired kind reads as news: {t:?}"
    );
    assert_eq!(
        p.rows[0].jingle.as_deref(),
        Some("script:fx-006-routine-intro")
    );
    assert_eq!(p.rows[0].tone, Tone::Past);
    let (head, text) = p.rows[1].aired.clone().unwrap();
    assert!(head.starts_with("NEWS · aired "), "{head}");
    assert_eq!(text, "From the wire: the player team merged");
    assert_eq!(p.current, 2);
}

#[test]
fn merge_news_placeholders_come_right_after_now() {
    let a = App::new(episodes(3), 0, String::new(), 100);
    let schedule = Schedule::default();
    let progress = Progress {
        voice: Queue {
            worker: true,
            ..Queue::default()
        },
        ..Default::default()
    };
    let mut p = plan(&Input {
        now: Local::now(),
        history: &[],
        aired: &[],
        app: &a,
        on_air: None,
        between: false,
        schedule: &schedule,
        jingles: &[],
        progress: &progress,
        pending: &[],
        episodes_ahead: 1,
        age_hours: crate::player_settings::AGE_RELATIVE_HOURS,
    });
    let n = p.rows.len();
    add_placeholders(
        &mut p,
        &[
            "merge news: writing…".into(),
            "merge news: voicing… x".into(),
        ],
    );
    assert_eq!(p.rows.len(), n + 2);
    assert_eq!(p.rows[p.current].tone, Tone::Now);
    assert_eq!(p.rows[p.current + 1].text, "♪ merge news: writing…");
    assert_eq!(p.rows[p.current + 2].text, "♪ merge news: voicing… x");
    assert_eq!(p.rows[p.current + 2].tone, Tone::Jingle);
}
