//! Choosing the music in the day view: `[`/`]` move a minute in the song,
//! the music row's DETAIL lists the playlist and every episode, `a` adds
//! one to the playlist, `n` plays the next, the playlist is kept on disk.

use std::time::Duration;

use super::program_tests::{Rig, rig, t};
use super::*;
use crate::app::Command;
use crate::mpv::{End, Event};
use crate::station::music::read_playlist;

fn seeks(outs: &[Out]) -> Vec<f64> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Music(Command::SeekTo(t)) => Some(*t),
            _ => None,
        })
        .collect()
}

fn plays(outs: &[Out]) -> Vec<String> {
    outs.iter()
        .filter_map(|o| match o {
            Out::Music(Command::Play { url, .. }) => Some(url.clone()),
            _ => None,
        })
        .collect()
}

fn url(r: &Rig, i: usize) -> String {
    r.ui.station.app.episodes[i].url.clone()
}

fn logged(r: &Rig, text: &str) -> bool {
    r.ui.station.log_lines.iter().any(|(_, l)| l.contains(text))
}

/// The rig, its playlist kept in state/playlist.json.
fn music_rig(name: &str) -> (Rig, std::path::PathBuf) {
    let mut r = rig(name, t(14, 12), |_| {});
    let path = r.ui.station.dirs.state.join("playlist.json");
    r.ui.station.keep_playlist_in(path.clone());
    r.screen(170, 50);
    (r, path)
}

#[test]
fn brackets_move_a_minute_in_the_song_within_it_and_live_only() {
    let (mut r, _) = music_rig("music-seek");
    // At 23:10 of 1:04:07.
    assert_eq!(seeks(&r.key(KeyCode::Char(']'))), vec![1390. + 60.]);
    assert_eq!(seeks(&r.key(KeyCode::Char('['))), vec![1390.]);
    assert!(logged(&r, "music: a minute back"));
    // Never before the start, never past the end.
    r.ui.station.app.position = 20.;
    assert_eq!(seeks(&r.key(KeyCode::Char('['))), vec![0.]);
    r.ui.station.app.position = 3840.;
    let end = seeks(&r.key(KeyCode::Char(']')));
    assert!(end[0] <= 3847.2 && end[0] >= 3840., "{end:?}");
    // Time-shifted: refused.
    r.key(KeyCode::Left);
    assert!(r.ui.station.replay.is_some());
    assert!(r.key(KeyCode::Char(']')).is_empty());
    assert!(logged(&r, "live only (l)"));
    // The key bar and ? list name them.
    let s = r.screen(170, 50);
    assert!(s.contains("[/] ±1 min") && s.contains("n next song"), "{s}");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn the_music_row_lists_the_songs_and_a_adds_to_the_kept_playlist() {
    let (mut r, path) = music_rig("music-list");
    let s = r.screen(170, 50);
    assert!(s.contains("MUSIC · on air now") && s.contains("⏎ choose a song"));
    assert!(s.contains("UP NEXT (playlist)") && s.contains("ALL EPISODES (80, newest first)"));
    // ⏎ goes in on the song on now (#78, index 2); ↓ to #77, a adds it.
    r.key(KeyCode::Enter);
    assert_eq!(r.ui.studio.music_cursor, Some(2));
    r.key(KeyCode::Down);
    r.key(KeyCode::Down);
    r.key(KeyCode::Char('a'));
    assert_eq!(r.ui.station.app.up_next, vec![url(&r, 4)]);
    assert_eq!(read_playlist(&path), vec![url(&r, 4)]);
    // The cursor stays on the episode (the playlist grew above it).
    assert_eq!(r.ui.studio.music_cursor, Some(1 + 4));
    r.key(KeyCode::Char('a'));
    assert_eq!(r.ui.station.app.up_next.len(), 1, "once");
    let s = r.screen(170, 50);
    assert!(s.contains("1. #76 Artist 76"), "{s}");
    assert!(s.contains("⏎ play now") && s.contains("a add to playlist"));
    // The rundown's music rows are time intervals, not songs.
    let rows = crate::day_view::rows(&r.ui.station, &r.ui.studio, t(14, 12)).0;
    assert!(
        rows.iter()
            .all(|row| !row.key.as_deref().unwrap_or("").starts_with("next:"))
    );
    // d on the entry takes it off; esc leaves the list.
    r.key(KeyCode::Home);
    r.key(KeyCode::Char('d'));
    assert!(r.ui.station.app.up_next.is_empty());
    assert!(read_playlist(&path).is_empty());
    r.key(KeyCode::Esc);
    assert_eq!(r.ui.studio.music_cursor, None);
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn n_and_an_ended_song_play_the_playlist_first_then_the_feed() {
    let (mut r, path) = music_rig("music-next");
    r.ui.station.queue_add(10);
    r.ui.station.queue_add(20);
    // n: the playlist's first, taken off it.
    assert_eq!(plays(&r.key(KeyCode::Char('n'))), vec![url(&r, 10)]);
    assert_eq!(read_playlist(&path), vec![url(&r, 20)]);
    // The song ends: the next entry.
    r.ui.station.music_event(&Event::Playing);
    let outs = r.ui.station.music_event(&Event::Ended(End::Finished));
    assert_eq!(r.ui.station.app.current, 20, "{outs:?}");
    assert!(read_playlist(&path).is_empty());
    // Empty: the feed's next older episode, as before.
    assert_eq!(plays(&r.key(KeyCode::Char('n'))), vec![url(&r, 21)]);
    // A new run reads the playlist back.
    r.ui.station.queue_add(5);
    let mut again = rig("music-next-2", t(14, 12), |_| {});
    again.ui.station.keep_playlist_in(path.clone());
    assert_eq!(again.ui.station.app.up_next, vec![url(&r, 5)]);
    std::fs::remove_dir_all(again.home).unwrap();
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn enter_in_the_list_plays_the_song_and_a_click_picks_or_plays() {
    let (mut r, _) = music_rig("music-play");
    r.key(KeyCode::Enter);
    r.key(KeyCode::Up);
    assert_eq!(plays(&r.key(KeyCode::Enter)), vec![url(&r, 1)]);
    assert_eq!(r.ui.station.app.current, 1);
    // A click puts the cursor on a song; a double-click plays it.
    r.screen(170, 50);
    let rect = r.ui.hits.find(&mouse::Target::MusicSong(6)).unwrap();
    let click = |r: &mut Rig, at: Instant| {
        r.ui.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x + 2,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            },
            None,
            at,
        )
    };
    let now = Instant::now();
    assert!(plays(&click(&mut r, now)).is_empty());
    assert_eq!(r.ui.studio.music_cursor, Some(6));
    assert_eq!(
        plays(&click(&mut r, now + Duration::from_millis(100))),
        vec![url(&r, 6)]
    );
    // The bar: a click in its middle seeks to about half the song.
    r.ui.station.music_event(&Event::Playing);
    r.ui.station.music_event(&Event::Duration(3600.));
    r.screen(170, 50);
    let bar =
        r.ui.hits
            .find_by(|t| matches!(t, mouse::Target::MusicBar { .. }))
            .unwrap()
            .0;
    let outs = r.ui.mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: bar.x + bar.width / 2,
            row: bar.y,
            modifiers: KeyModifiers::NONE,
        },
        None,
        now + Duration::from_secs(5),
    );
    let to = seeks(&outs);
    assert!((to[0] - 1800.).abs() < 120., "{to:?}");
    std::fs::remove_dir_all(r.home).unwrap();
}

#[test]
fn music_in_the_rundown_is_an_interval_between_jingles() {
    let r = rig("music-intervals", t(14, 12), |_| {});
    let (rows, _) = crate::day_view::rows(&r.ui.station, &r.ui.studio, t(14, 12));
    let music: Vec<&crate::day_view::Row> = rows
        .iter()
        .filter(|x| x.key.as_deref().is_some_and(|k| k.starts_with("music:")))
        .collect();
    // Each music row starts at a jingle or a meeting's end and ends at the next one.
    for m in &music {
        let crate::day_view::What::Music { until } = m.what else {
            panic!("a music row")
        };
        if let Some(u) = until {
            assert!(u > m.at);
        }
    }
    let s = {
        let mut r = r;
        let s = r.screen(170, 60);
        std::fs::remove_dir_all(&r.home).unwrap();
        s
    };
    assert!(!s.contains("next:"), "{s}");
}

#[test]
fn the_header_bar_spans_the_program_and_music_rows_say_how_long() {
    let mut r = rig("program-bar", t(14, 12), |_| {});
    let utc = t(14, 12);
    if let Some((a, b)) = crate::day_bar::program_span(&r.ui.station, utc) {
        assert_eq!(crate::day_bar::range(&r.ui.station, utc), (a, b));
        assert!(a <= utc && utc <= b);
        // A click at the far right is the end, but replay stops at now.
        assert!(crate::day_bar::time_at(&r.ui.station, utc, 99, 100) <= utc);
    }
    let s = r.screen(170, 60);
    let rows: Vec<&str> = s
        .lines()
        .filter(|l| l.contains("♪ music") || l.contains("▶ music"))
        .collect();
    for l in &rows {
        if l.contains("until") {
            assert!(l.contains(" min"), "{l}");
        }
    }
    std::fs::remove_dir_all(r.home).unwrap();
}
