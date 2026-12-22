//! The STATION · LOG panel on the pinned day of [`super::slot_tests`]: its
//! border buttons switch what it shows, the station lines are plain words,
//! and the log names slots as the rundown does.

use chrono::Local;

use super::slot_tests::{rig, t};
use super::*;
use crate::studio::LogView;
use crate::studio_view::{View, station_lines};

#[test]
fn the_border_buttons_switch_log_station_and_both() {
    let mut r = rig("logview");
    r.ui.station
        .say("voiced slot-20261218-1415-news; 20261218-1425-reminder-a1b2c3d4 waits");
    let s = r.screen(170, 60);
    assert_eq!(r.ui.studio.log_view, LogView::Both, "BOTH by default");
    for part in [
        " LOG ",
        " STATION ",
        " BOTH ",
        "station  on air since",
        "player   ",
    ] {
        assert!(s.contains(part), "missing {part:?} in\n{s}");
    }
    assert!(
        s.contains("voiced 14:15 NEWS; 14:25 REMIND waits"),
        "ids named in the log:\n{s}"
    );
    r.click(&Target::LogView(LogView::Log), false);
    assert_eq!(r.ui.studio.log_view, LogView::Log);
    assert_eq!(r.ui.studio.focus, Focus::Log);
    let s = r.screen(170, 60);
    assert!(!s.contains("on air since"), "LOG only:\n{s}");
    assert!(s.contains("voiced 14:15 NEWS"));
    r.click(&Target::LogView(LogView::Station), false);
    assert_eq!(r.ui.studio.log_view, LogView::Station);
    let s = r.screen(170, 60);
    assert!(s.contains("on air since"), "STATION only:\n{s}");
    assert!(!s.contains("voiced 14:15 NEWS"));
    r.click(&Target::LogView(LogView::Both), false);
    let s = r.screen(170, 60);
    assert!(s.contains("on air since") && s.contains("voiced 14:15 NEWS"));
    std::fs::remove_dir_all(&r.home).unwrap();
}

#[test]
fn page_keys_scroll_the_log_once_the_panel_is_clicked() {
    let mut r = rig("logscroll");
    for i in 0..40 {
        r.ui.station.say(format!("line {i}"));
    }
    // Not focused: PgUp is the rundown's.
    r.key(KeyCode::PageUp);
    assert_eq!(r.ui.studio.log_scroll, 0);
    r.click(&Target::LogView(LogView::Log), false);
    r.key(KeyCode::PageUp);
    assert_eq!(r.ui.studio.log_scroll, 6);
    assert!(r.screen(170, 60).contains(" 6 newer below "));
    r.key(KeyCode::PageDown);
    assert_eq!(r.ui.studio.log_scroll, 0);
    r.key(KeyCode::Home);
    assert_eq!(r.ui.studio.log_scroll, r.ui.station.log_lines.len() - 1);
    r.click(&Target::LogNewest, false);
    assert_eq!(r.ui.studio.log_scroll, 0);
    // Any other key gives the keys back to the rundown.
    r.ui.studio.log_scroll = 3;
    r.key(KeyCode::Down);
    assert_eq!(r.ui.studio.focus, Focus::Timeline);
    r.key(KeyCode::PageUp);
    assert_eq!(r.ui.studio.log_scroll, 3, "PgUp moved the rundown");
    std::fs::remove_dir_all(&r.home).unwrap();
}

#[test]
fn station_lines_are_plain_words_without_ids() {
    let mut r = rig("station-lines");
    r.screen(170, 60);
    let view = View {
        form: &r.ui.form,
        now: Instant::now(),
        local: t(14, 11).with_timezone(&Local),
        status: &r.ui.status,
    };
    let lines = station_lines(&r.ui.station, &r.ui.studio, &view);
    let labels: Vec<&str> = lines.iter().map(|l| l.0).collect();
    assert_eq!(labels, ["station", "writer", "voice", "player"]);
    for (label, text, ok) in &lines {
        println!("  {label:8} {text}");
        assert!(ok, "{label}: {text}");
        for bad in [
            "auto",
            "scheduled",
            "on demand",
            "20261218",
            "watching master",
        ] {
            assert!(!text.contains(bad), "{label}: {text:?} has {bad:?}");
        }
    }
    assert!(lines[0].1.starts_with("on air since "), "{:?}", lines[0]);
    // The fixture's 14:30 weather is being written; the 14:25 reminder waits
    // for its voice.
    assert_eq!(lines[1].1, "writing 14:30 WEATHER");
    assert!(lines[2].1.starts_with("idle · "), "{:?}", lines[2]);
    assert!(lines[2].1.ends_with(" waiting"), "{:?}", lines[2]);
    assert!(
        lines[3].1.starts_with("music · next 14:15 NEWS (ready)"),
        "{:?}",
        lines[3]
    );
    // Nothing written now: the last one written.
    for s in
        r.ui.station
            .slots
            .as_mut()
            .unwrap()
            .day
            .as_mut()
            .unwrap()
            .slots
            .iter_mut()
    {
        if s.state == crate::slots::SlotState::Writing {
            s.state = crate::slots::SlotState::Planned;
        }
        if s.id == "20261218-1415-news" {
            s.script_id = Some("slot-20261218-1415-news".into());
            s.updated_at = Some(t(14, 2));
        }
    }
    let lines = station_lines(&r.ui.station, &r.ui.studio, &view);
    assert_eq!(lines[1].1, "idle · last: 14:15 NEWS written 14:02");
    // Muted says so.
    r.ui.station.muted = true;
    let lines = station_lines(&r.ui.station, &r.ui.studio, &view);
    assert_eq!(lines[3].1, "muted");
    std::fs::remove_dir_all(&r.home).unwrap();
}
