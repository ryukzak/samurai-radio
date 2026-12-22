use super::*;
use crate::jingles::tests::{seed, voice};
use crate::jobs::Jobs;
use crate::schedule::{Schedule, in_minutes};
use crate::studio::Studio;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::path::Path;

pub(crate) fn render(
    station: &mut Station,
    studio: &Studio,
    home: &Path,
    w: u16,
    h: u16,
) -> String {
    let status = Status::read(home, Utc::now());
    let form = Form::new(vec![]);
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal
        .draw(|f| {
            let view = View {
                form: &form,
                now: Instant::now(),
                local: Local::now(),
                status: &status,
            };
            if w >= WIDE_FROM {
                draw_wide(f, station, studio, &view);
            } else {
                crate::compact_view::draw(f, station, Instant::now());
                draw_dialogs(f, station, studio, &view);
            }
        })
        .unwrap();
    let buf = terminal.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..h {
        let mut skip = 0;
        for x in 0..w {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            skip = sym.width().saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    out
}

pub(crate) fn rig(name: &str) -> (std::path::PathBuf, Station, Studio) {
    rig_at(name, Utc::now())
}

/// [`rig`] with the clock at `now`: the script is written, the entries
/// scheduled and "ready" said then.
pub(crate) fn rig_at(name: &str, now: DateTime<Utc>) -> (std::path::PathBuf, Station, Studio) {
    let (home, dirs) = seed(name);
    let (id, _) = crate::jingles::write_script(
        &dirs,
        "aside",
        "¡Buenas noches, señoras y señores! ¿Listos para la música?\nДобрый вечер, дамы и господа. Это Самурай Радио, и сейчас прозвучит новая песня для программистов.",
        now,
    )
    .unwrap();
    let mut station = crate::compact_view::tests::station_of(crate::compact_view::tests::app());
    station.dirs = dirs.clone();
    station.schedule = Schedule::default();
    station.schedule.add(
        "lib:lib-station-id-B",
        "station-id",
        "station_id",
        When::AfterTrack,
        "after this track",
        now,
    );
    station.schedule.add(
        &format!("script:{id}"),
        "written by hand",
        "aside",
        in_minutes(12, now),
        "in 12 min",
        now,
    );
    station.say("ready");
    if let Some(line) = station.log_lines.back_mut() {
        line.0 = now.with_timezone(&Local);
    }
    let studio = Studio::new(
        dirs.clone(),
        Jobs::new(home.join("logs"), dirs.scripts.clone()),
        None,
    );
    let _ = voice;
    (home, station, studio)
}

#[test]
fn the_wide_screen_at_170_by_60() {
    let (home, mut station, mut studio) = rig("wide");
    studio.focus = Focus::Studio;
    let s = render(&mut station, &studio, &home, 170, 60);
    for part in [
        "SAMURAI RADIO",
        // No program on air: the header's lamp says so.
        "off air",
        "next: written by hand at ",
        "NOW",
        "PLAYING",
        "next jingle in 12 min",
        "TIMELINE",
        "♪  NEWS  written by hand · text only - press v · ✎ just now",
        "“¡Buenas noches, señoras y señores! ¿Listos para la música?”",
        "#78 continues from 35:",
        "♪  ROUTINE·station id  station-id · voiced 0:02 (library)",
        "next episode in ",
        "[+]",
        "at ",
        "(in 12 min)",
        "JINGLES (2/2)",
        "f all kinds",
        "[R regen]",
        "#77 Artist 77 (1:01:17)",
        "JINGLE STUDIO",
        "RUNDOWN (2)",
        "station-id (library)",
        // When a not-yet-aired jingle was written (relative under 4 h).
        "✎ just now",
        "(just now)",
        "text only - press v",
        "Добрый вечер, дамы и господа.",
        // One merged LOG panel: the station's status line on top.
        " LOG ",
        "writer: idle · voice: idle",
        "ready",
        "p playlist",
    ] {
        assert!(s.contains(part), "missing {part:?} in\n{s}");
    }
    for l in s
        .lines()
        .filter(|l| l.contains('✎') || l.contains("· written"))
    {
        println!("{}", l.split('┃').nth(1).unwrap_or(l).trim_end());
    }
    // Every row is exactly 170 columns wide (wide characters counted).
    for line in s.lines() {
        assert_eq!(line.width(), 170, "{line}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

/// Puts a voiced jingle on air at `position` of `duration` seconds.
/// It "started" in the future so the headline sits at its start
/// (elapsed 0) however slow the test runs.
pub(crate) fn put_on_air(
    station: &mut Station,
    kind: &str,
    title: Option<&str>,
    transcript: &str,
    position: f64,
    duration: f64,
) {
    use crate::segments::{Ready, Segment};
    use crate::station::{Air, OnAir};
    let segment = Segment {
        v: 1,
        id: "seg-roll".into(),
        script_id: "seg-roll".into(),
        kind: kind.into(),
        priority: 50,
        expires_at: "2099-01-01T00:00:00Z".into(),
        audio: "seg-roll.wav".into(),
        duration_seconds: duration,
        loudness_lufs: -16.,
        transcript: transcript.into(),
        effect: None,
        title: title.map(str::to_string),
        routine: None,
        covers: None,
        event: None,
        created_at: None,
        voiced_at: None,
        speaker: None,
        voice: None,
        lines: vec![],
    };
    station.air = Air::Airing {
        item: OnAir {
            id: "seg-roll".into(),
            kind: kind.into(),
            transcript: transcript.into(),
            audio: "seg-roll.wav".into(),
            effect: true,
            ready: Some(Ready {
                segment,
                audio_path: "seg-roll.wav".into(),
                expires: Utc::now() + chrono::TimeDelta::hours(1),
            }),
            title: "seg-roll".into(),
            entry: None,
            how: crate::station::How::AirNow,
            asap: false,
        },
        aired_at: Utc::now(),
        played: position,
        position,
        length: None,
        started: Instant::now() + std::time::Duration::from_secs(3600),
        skip: None,
        sound: None,
        row: None,
    };
}

/// The row without the header's volume slider (vol ▕███░░▏ 70),
/// which is not a position bar.
fn no_vol(l: &str) -> String {
    match (l.find("vol ▕"), l.find('▏')) {
        (Some(a), Some(b)) if b > a => format!("{}{}", &l[..a], &l[b..]),
        _ => l.to_string(),
    }
}

/// The rows of NOW's position line and headline: the row holding
/// `marker`, and the one under it.
fn now_rows<'a>(s: &'a str, marker: &str) -> (&'a str, &'a str) {
    let lines: Vec<&str> = s.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.contains(marker))
        .unwrap_or_else(|| panic!("no {marker:?} in\n{s}"));
    (lines[i], lines[i + 1])
}

#[test]
fn the_position_line_lives_in_now_and_rolls_the_jingle_headline() {
    let headline = "Merged: the timeline shows asap news five seconds after voicing, oldest first";
    for (w, h) in [(170u16, 60u16), (80, 30)] {
        let (home, mut station, studio) = rig(&format!("roll-{w}"));
        station.app.position = 600.;
        station.app.duration = Some(1200.);
        let s = render(&mut station, &studio, &home, w, h);
        println!("music mode at {w}x{h}:\n{s}");
        // No bar in the header (its first rows).
        let header: Vec<&str> = s.lines().take(3).collect();
        for l in &header {
            let l = no_vol(l);
            assert!(!l.contains('█') && !l.contains('░'), "{l}");
            assert!(!l.contains("10:00 / 20:00"), "{l}");
        }
        // The NOW line: ▶, the title, a half-full bar, the time.
        let (line, _) = now_rows(&s, "10:00 / 20:00");
        assert!(line.contains("▶ "), "{line}");
        assert!(
            line.contains("Episode 78") || line.contains("#78"),
            "{line}"
        );
        let full = line.matches('█').count();
        let empty = line.matches('░').count();
        assert!(full >= 4 && full.abs_diff(empty) <= 1, "{line}");
        // One bar on the whole screen (the timeline's "now" row shows
        // the time too, without a bar).
        assert_eq!(
            s.lines().filter(|l| no_vol(l).contains('█')).count(),
            1,
            "one bar"
        );
        assert!(!s.contains("JINGLE ·"), "{s}");

        // A jingle airs: the line is the jingle's.
        put_on_air(
            &mut station,
            "news",
            Some(headline),
            "Text read on air.",
            7.,
            18.,
        );
        let s = render(&mut station, &studio, &home, w, h);
        println!("jingle mode at {w}x{h}:\n{s}");
        let (line, under) = now_rows(&s, "JINGLE · NEWS · 0:07 / 0:18");
        assert!(line.contains('█') && line.contains('░'), "{line}");
        assert!(!line.contains("10:00 / 20:00"), "the music line is gone");
        assert_eq!(
            s.lines().filter(|l| no_vol(l).contains('█')).count(),
            1,
            "one bar"
        );
        // The headline window: its start, cut to the row.
        assert!(under.contains("Merged: the timeline"), "{under}");
        assert!(!under.contains("oldest first"), "too long to fit: {under}");
        for l in s.lines() {
            assert_eq!(l.width(), w as usize, "{l}");
        }
        // No segment title: the first words of the text; a short one
        // does not scroll.
        put_on_air(
            &mut station,
            "breaking",
            None,
            "Экстренный выпуск 📻 today",
            0.,
            9.,
        );
        let s = render(&mut station, &studio, &home, w, h);
        let (_, under) = now_rows(&s, "JINGLE · BREAKING · 0:00 / 0:09");
        assert!(under.contains("Экстренный выпуск 📻 today"), "{under}");
        for l in s.lines() {
            assert_eq!(l.width(), w as usize, "{l}");
        }
        // It ends: back to the music line.
        station.air = crate::station::Air::Idle;
        let s = render(&mut station, &studio, &home, w, h);
        assert!(
            s.contains("10:00 / 20:00") && !s.contains("JINGLE ·"),
            "{s}"
        );
        std::fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn jingle_ages_at_170_by_60() {
    let (home, mut station, mut studio) = rig("ages");
    let dirs = station.dirs.clone();
    // Written 25 min ago, voiced by an older voice (no voiced_at: the
    // file's mtime, "~"); and one written 5 h ago, text only.
    let now = Utc::now();
    let (id, _) = crate::jingles::write_script(
        &dirs,
        "aside",
        "Twenty-five minutes old.",
        now - chrono::TimeDelta::minutes(25),
    )
    .unwrap();
    voice(&dirs, &id);
    let (old, _) = crate::jingles::write_script(
        &dirs,
        "aside",
        "Five hours old.",
        now - chrono::TimeDelta::hours(5),
    )
    .unwrap();
    station.schedule.add(
        &format!("script:{old}"),
        "five hours old",
        "aside",
        in_minutes(30, now),
        "in 30 min",
        now,
    );
    studio.refresh();
    studio.focus = Focus::Studio;
    let five_h = timefmt::clock_time(now - chrono::TimeDelta::hours(5), Local::now());
    let s = render(&mut station, &studio, &home, 170, 60);
    for part in [
        // The studio list: voiced, else written.
        "♪ ~just now",
        "✎ just now",
        &format!("✎ {five_h}"),
        // The timeline: when it was written (its first word: between 00:00 and 05:00
        // it is "yesterday 20:50", which the 170-column timeline cuts after "yesterday").
        &format!(
            "five hours old · text only - press v · ✎ {}",
            five_h.split(' ').next().unwrap_or_default()
        ),
    ] {
        assert!(s.contains(part), "missing {part:?} in\n{s}");
    }
    for l in s.lines().filter(|l| l.contains('✎') || l.contains("♪ ~")) {
        println!("{}", l.split('┃').nth(1).unwrap_or(l).trim_end());
    }
    // The text pane of the voiced one: clock times and ages.
    studio.select(crate::studio::Sel::Jingle(format!("script:{id}")));
    let s = render(&mut station, &studio, &home, 170, 60);
    let head = s
        .lines()
        .find(|l| l.contains("written ") && l.contains(" · voiced "))
        .unwrap_or_else(|| panic!("no text-pane header in\n{s}"));
    println!("{}", head.trim_end());
    assert!(head.contains("(25 min ago) · voiced ~"), "{head}");
    assert!(head.contains("(just now)"), "{head}");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn compact_screen_with_the_studio_overlay_and_the_write_dialog() {
    use crate::studio::{Dialog, Editor};
    let (home, mut station, mut studio) = rig("compact");
    let s = render(&mut station, &studio, &home, 100, 34);
    assert!(!s.contains("MANUAL") && s.contains("j studio"), "{s}");
    assert!(!s.contains("JINGLE STUDIO"), "{s}");
    studio.dialog = Some(Dialog::Overlay);
    let s = render(&mut station, &studio, &home, 100, 34);
    for part in [
        "JINGLE STUDIO",
        "station-id (library)",
        "¿Listos para la música?",
    ] {
        assert!(s.contains(part), "missing {part:?} in\n{s}");
    }
    studio.dialog = Some(Dialog::Write(Editor::new(
        None,
        "WRITE A JINGLE".into(),
        0,
        "Экстренный выпуск! ¡Atención, por favor! ".repeat(4),
    )));
    let s = render(&mut station, &studio, &home, 170, 60);
    for part in [
        "WRITE A JINGLE",
        "‹ news ›",
        "Экстренный выпуск! ¡Atención",
        "ctrl+s save",
    ] {
        assert!(s.contains(part), "missing {part:?} in\n{s}");
    }
    for line in s.lines() {
        assert_eq!(line.width(), 170, "{line}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

fn picker(studio: &mut Studio, choice: usize) {
    studio.dialog = Some(Dialog::Schedule(crate::studio::Picker {
        key: "lib:lib-station-id-B".into(),
        title: "station-id".into(),
        kind: "station_id".into(),
        choice,
        minutes: 5,
        clock: String::new(),
        error: None,
        minutes_typed: false,
    }));
}

fn typed(studio: &mut Studio, keys: &str) -> Option<crate::studio::Action> {
    use ratatui::crossterm::event::KeyCode;
    let mut act = None;
    for c in keys.chars() {
        let code = if c == '\n' {
            KeyCode::Enter
        } else {
            KeyCode::Char(c)
        };
        if let crate::studio::Handled::Act(a) = studio.picker_key(code, Utc::now()) {
            act = Some(a);
        }
    }
    act
}

#[test]
fn at_hh_mm_takes_the_colon_typed_or_not() {
    let (home, _station, mut studio) = rig("picker-clock");
    for keys in ["13:41", "1341", "9:05"] {
        picker(&mut studio, 2);
        let Some(crate::studio::Action::Schedule { said, .. }) =
            typed(&mut studio, &format!("{keys}\n"))
        else {
            panic!("{keys}: not scheduled: {:?}", studio.dialog);
        };
        let want = if keys == "1341" { "13:41" } else { keys };
        assert_eq!(said, format!("at {want}"), "{keys}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn typed_minutes_replace_the_preset() {
    let (home, _station, mut studio) = rig("picker-minutes");
    for (keys, want) in [("1", "in 1 min"), ("12", "in 12 min"), ("", "in 5 min")] {
        picker(&mut studio, 1);
        let Some(crate::studio::Action::Schedule { said, .. }) =
            typed(&mut studio, &format!("{keys}\n"))
        else {
            panic!("not scheduled");
        };
        assert_eq!(said, want, "{keys}");
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn the_write_dialog_moves_its_cursor() {
    use crate::studio::{Editor, Handled};
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    let (home, _station, mut studio) = rig("editor");
    studio.dialog = Some(Dialog::Write(Editor::new(
        None,
        "W".into(),
        2,
        String::new(),
    )));
    let none = KeyModifiers::NONE;
    let mut key = |code| studio.editor_key(code, none);
    for c in "Добрый вечер".chars() {
        key(KeyCode::Char(c));
    }
    key(KeyCode::Enter);
    for c in "¿qué?".chars() {
        key(KeyCode::Char(c));
    }
    // Up to the first line, its start, and a word in front.
    key(KeyCode::Up);
    key(KeyCode::Home);
    for c in "¡Hola! ".chars() {
        key(KeyCode::Char(c));
    }
    // To the end of the second line, delete back one.
    key(KeyCode::Down);
    key(KeyCode::End);
    key(KeyCode::Backspace);
    key(KeyCode::Left);
    key(KeyCode::Delete);
    // Tab to the kind, pick by first letter.
    key(KeyCode::Tab);
    key(KeyCode::Char('b'));
    let Handled::Act(crate::studio::Action::Write { kind, text, .. }) =
        studio.editor_key(KeyCode::Char('s'), KeyModifiers::CONTROL)
    else {
        panic!("not saved");
    };
    assert_eq!(kind, "breaking");
    assert_eq!(text, "¡Hola! Добрый вечер\n¿qu");
    std::fs::remove_dir_all(home).unwrap();
}
