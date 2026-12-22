//! The LOG panel on the pinned day of [`super::slot_tests`]: one STATION
//! line, then one list merged in time order from the player, the writer
//! and the voice, newest at the bottom; the border buttons filter it.

use chrono::Local;

use super::slot_tests::{rig, t};
use super::*;
use crate::log_story::Filter;
use crate::station_log::Source;
use crate::studio_view::{View, station_line_parts};

/// The screen's rows holding `text`, top first.
fn rows_of(s: &str, text: &str) -> Vec<usize> {
    s.lines()
        .enumerate()
        .filter(|(_, l)| l.contains(text))
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn one_list_merges_the_three_parts_in_time_order_and_filters() {
    let mut r = rig("logmerge");
    // The player's lines are at 14:11 on screen (the rig pins them).
    r.ui.station.say("slot 14:15 NEWS armed: slot 14:15");
    r.ui.station.say("break-in for slot-20261218-1415-news");
    let at = |m| t(14, m).with_timezone(&Local);
    r.ui.station.note_from(
        Source::Writer,
        at(10),
        "20261218-1415-news: written (local model) · \"Portal green\"",
    );
    r.ui.station.note_from(
        Source::Voice,
        at(12),
        "slot-20261218-1415-news: done · 0:18 (took 40 s)",
    );
    let s = r.screen(170, 60);
    assert_eq!(r.ui.studio.log_filter, Filter::All, "all by default");
    for part in [" all ", " player ", " writer ", " voice "] {
        assert!(s.contains(part), "missing button {part:?} in\n{s}");
    }
    let writer = rows_of(&s, "writer  14:15 NEWS: written (local model)");
    let player = rows_of(&s, "player  14:15 NEWS ready, airs at 14:15");
    let voice = rows_of(&s, "voice   14:15 NEWS: done · 0:18");
    assert!(
        writer.len() == 1 && player.len() == 1 && voice.len() == 1,
        "one line each:\n{s}"
    );
    assert!(
        writer[0] < player[0] && player[0] < voice[0],
        "time order:\n{s}"
    );
    assert!(!s.contains("break-in for"), "noise left out:\n{s}");
    // Newest at the bottom: right above the panel's bottom border.
    let below = s.lines().nth(voice[0] + 1).unwrap_or("");
    assert!(
        below.contains('╰') || below.contains('┗'),
        "the newest line is not at the bottom:\n{s}"
    );
    // Filters.
    r.click(&Target::LogFilter(Filter::Only(Source::Voice)), false);
    assert_eq!(r.ui.studio.focus, Focus::Log);
    let s = r.screen(170, 60);
    assert!(s.contains("14:15 NEWS: done"), "{s}");
    assert!(!s.contains("written (local model)") && !s.contains("ready, airs"));
    r.click(&Target::LogFilter(Filter::Only(Source::Writer)), false);
    let s = r.screen(170, 60);
    assert!(s.contains("written (local model)") && !s.contains("NEWS: done"));
    r.click(&Target::LogFilter(Filter::Only(Source::Player)), false);
    let s = r.screen(170, 60);
    assert!(s.contains("ready, airs") && !s.contains("written (local"));
    r.click(&Target::LogFilter(Filter::All), false);
    let s = r.screen(170, 60);
    assert!(s.contains("ready, airs") && s.contains("written (local") && s.contains("NEWS: done"));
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
    r.click(&Target::LogFilter(Filter::All), false);
    r.key(KeyCode::PageUp);
    assert_eq!(r.ui.studio.log_scroll, 6);
    let s = r.screen(170, 60);
    assert!(s.contains(" 6 newer below "), "{s}");
    assert!(s.contains("[↓ newest]"));
    // Scrolled back: the newest is not shown, the one 6 back is last.
    assert!(!s.contains("line 39") && s.contains("line 33"), "{s}");
    r.key(KeyCode::PageDown);
    assert_eq!(r.ui.studio.log_scroll, 0);
    r.key(KeyCode::Home);
    assert_eq!(
        r.ui.studio.log_scroll,
        crate::log_story::count(&r.ui.station, Filter::All) - 1
    );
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
fn the_station_line_is_one_line_of_plain_words() {
    let mut r = rig("station-line");
    let s = r.screen(170, 60);
    let view = View {
        form: &r.ui.form,
        now: Instant::now(),
        local: t(14, 11).with_timezone(&Local),
        status: &r.ui.status,
    };
    let parts = station_line_parts(&r.ui.station, &r.ui.studio, &view);
    let line: String = parts
        .iter()
        .map(|p| p.0.as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    println!("  {line}");
    for (text, ok) in &parts {
        assert!(ok, "{text}");
    }
    for bad in [
        "auto",
        "scheduled",
        "on demand",
        "20261218",
        "watching master",
        "on air since",
    ] {
        assert!(!line.contains(bad), "{line:?} has {bad:?}");
    }
    // The fixture's 14:30 weather is being written; the 14:25 reminder
    // waits for its voice.
    assert!(
        line.starts_with("writer: writing 14:30 WEATHER · voice: idle · "),
        "{line}"
    );
    assert!(
        line.contains(" waiting · player: music · next 14:15 NEWS (ready)"),
        "{line}"
    );
    // On screen: one row, its start right under the panel's top border.
    let first = &line[..40];
    assert_eq!(rows_of(&s, first).len(), 1, "{s}");
    assert!(!s.contains("STATION "), "no STATION/LOG/BOTH buttons:\n{s}");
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
    let parts = station_line_parts(&r.ui.station, &r.ui.studio, &view);
    assert_eq!(parts[0].0, "writer: idle · last: 14:15 NEWS written 14:02");
    // Muted says so.
    r.ui.station.muted = true;
    let parts = station_line_parts(&r.ui.station, &r.ui.studio, &view);
    assert_eq!(parts[2].0, "player: muted");
    std::fs::remove_dir_all(&r.home).unwrap();
}
