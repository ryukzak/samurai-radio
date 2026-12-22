//! The README's screenshots (docs/screenshots/*.svg): the player's own
//! screen, drawn on a 170 x 60 test buffer from an invented, lively Friday
//! (Workday 09:00–18:00, 15:12, music on air) and written as SVG with its
//! colors. A dev tool, not a check: it runs only when asked,
//! `make screenshots` (or `SCREENSHOTS=1 cargo test --release --lib
//! screenshots -- --ignored`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, TimeZone, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

use super::program_tests::{Rig, rig, t};
use super::*;
use crate::feed::Episode;
use crate::slots::program::BlockState;
use crate::slots::{DayFile, Slot, SlotState};
use crate::station_log::Source;

const W: u16 = 170;
const H: u16 = 60;

#[test]
#[ignore]
fn screenshots() {
    if std::env::var_os("SCREENSHOTS").is_none() {
        eprintln!("SCREENSHOTS=1 writes docs/screenshots/*.svg");
        return;
    }
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/screenshots");
    std::fs::create_dir_all(&out).unwrap();

    // The day view: the 14:07 merge news picked, its story in DETAIL.
    let mut r = lively("day");
    pick(&mut r, "slot:20270108-1407-merge-7aa01c2");
    shot(&mut r, &out, "day-view", "Samurai Radio · the day view");

    // The PROGRAM row's form: one hour more, pending, with its preview.
    r.ui.studio.row_pick = None;
    r.ui.studio.slot_pick = None;
    r.key(KeyCode::Char('p'));
    r.key(KeyCode::Right);
    shot(
        &mut r,
        &out,
        "program-editor",
        "Samurai Radio · the program editor",
    );
    r.key(KeyCode::Esc);

    // The music row: the song on air, UP NEXT, every episode.
    pick(&mut r, &format!("music:{}", t(15, 12).timestamp()));
    shot(&mut r, &out, "music", "Samurai Radio · music");

    // ? : the keys.
    r.ui.help = true;
    shot(&mut r, &out, "help", "Samurai Radio · keys");
    r.ui.help = false;

    std::fs::remove_dir_all(&r.home).unwrap();
}

fn pick(r: &mut Rig, key: &str) {
    r.ui.studio.focus = crate::studio::Focus::Timeline;
    r.ui.studio.row_pick = Some(key.to_string());
    r.ui.studio.slot_pick = key.strip_prefix("slot:").map(str::to_string);
    r.ui.studio.timeline_follow = true;
}

fn shot(r: &mut Rig, dir: &Path, name: &str, title: &str) {
    r.ui.size = (W, H);
    let mut terminal = Terminal::new(TestBackend::new(W, H)).unwrap();
    terminal.draw(|f| r.ui.draw(f)).unwrap();
    let svg = svg(terminal.backend().buffer(), title);
    let path: PathBuf = dir.join(format!("{name}.svg"));
    std::fs::write(&path, &svg).unwrap();
    println!("docs/screenshots/{name}.svg ({} KB)", svg.len() / 1024);
}

// ---------------------------------------------------------------- the day

/// Invented episodes: "Episode 78: Velvet Static" and so on.
fn episodes() -> Vec<Episode> {
    const A: [&str; 10] = [
        "Velvet", "Paper", "Quiet", "Neon", "Amber", "Hollow", "Tidal", "Lunar", "Copper", "Slow",
    ];
    const B: [&str; 9] = [
        "Static", "Lanterns", "Harbor", "Orchard", "Circuit", "Garden", "Signal", "Weather",
        "Arcade",
    ];
    (1..=80u32)
        .rev()
        .map(|n| Episode {
            number: n,
            title: format!(
                "{} {}",
                A[(n as usize * 7) % A.len()],
                B[(n as usize * 5) % B.len()]
            ),
            url: format!("https://example.invalid/{n}.mp3"),
            length_bytes: 0,
            duration_seconds: Some(3300 + u64::from(n * 397 % 1500)),
        })
        .collect()
}

/// `h:m` and `s` seconds.
fn ts(h: u32, m: u32, s: i64) -> DateTime<Utc> {
    t(h, m) + chrono::TimeDelta::seconds(s)
}

fn utc(t: DateTime<Utc>) -> String {
    crate::slots::utc_secs::text(&t)
}

fn local(t: DateTime<Utc>) -> DateTime<Local> {
    Local.from_utc_datetime(&t.naive_utc())
}

fn slot<'a>(d: &'a mut DayFile, id: &str) -> &'a mut Slot {
    d.slots
        .iter_mut()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no slot {id}"))
}

fn aired(s: &mut Slot, at: DateTime<Utc>, headline: &str, seconds: f64) {
    s.state = SlotState::Aired;
    s.aired_at = Some(at);
    s.updated_at = Some(at);
    s.headline = Some(headline.into());
    s.seconds = Some(seconds);
    s.reason = None;
    s.note = None;
}

/// The contract fixture's Friday at 15:12, after the Sprint review: the
/// merge news and the welcome back aired, the 15:30 news being voiced,
/// music on air; all names invented.
fn lively(name: &str) -> Rig {
    let mut r = rig(&format!("shot-{name}"), t(15, 12), |d| {
        for b in &mut d.blocks {
            match b.id.as_str() {
                "20270108-1100-meeting-0b7a44c1" => b.title = Some("Roadmap chat".into()),
                "20270108-1400-meeting-5e1f0a2b" => b.state = BlockState::Done,
                "20270108-1630-meeting-9c3d7e10" => {
                    b.title = Some("Design sync".into());
                    b.title_hidden = None;
                }
                _ => {}
            }
        }
        let s = slot(d, "20270108-0915-news");
        s.headline = Some("tidewater 0.9 released: streaming exports".into());
        s.source_ids = vec!["gh:example-co/tidewater:release:v0.9.0".into()];
        let s = slot(d, "20270108-1215-news");
        s.headline = Some("tidewater CI back to green; 3 flaky tests quarantined".into());
        s.source_ids = vec!["ci:example-co/tidewater:run:8812".into()];
        let s = slot(d, "20270108-1330-news");
        s.headline = Some("two PRs merged in tidewater over lunch".into());
        s.source_ids = vec![
            "gh:example-co/tidewater:pr:64".into(),
            "gh:example-co/tidewater:pr:65".into(),
        ];
        let s = slot(d, "20270108-1407-merge-7aa01c2");
        aired(s, ts(14, 46, 12), "Merged: the new export pipeline", 18.4);
        let s = slot(d, "20270108-1445-reminder-5e1f0a2b-after");
        aired(
            s,
            t(14, 45),
            "Welcome back from the Sprint review; merge news next",
            9.6,
        );
        let s = slot(d, "20270108-1500-routine-time_check");
        aired(s, t(15, 0), "Three o'clock on Samurai Radio", 5.2);
        let s = slot(d, "20270108-1500-routine-weather");
        aired(
            s,
            t(15, 1),
            "CI weather: clear on main, a light drizzle of flaky tests",
            14.8,
        );
        let s = slot(d, "20270108-1530-news");
        s.state = SlotState::Voicing;
        s.script_id = Some("slot-20270108-1530-news".into());
        s.headline = Some("tidewater v1.4 \"Night Shift\" tagged".into());
        s.updated_at = Some(t(15, 10));
        let s = slot(d, "20270108-1600-routine-time_check");
        s.state = SlotState::Ready;
        s.script_id = Some("slot-20270108-1600-routine-time_check".into());
        s.headline = Some("Four o'clock: station id and the time".into());
    });
    let episodes = episodes();
    let length = episodes[2].duration_seconds.unwrap() as f64;
    let mut app = crate::app::App::new(episodes, 2, "feed: fetched now".into(), 70);
    app.start(0.);
    app.apply(&crate::mpv::Event::Playing);
    app.apply(&crate::mpv::Event::Duration(length));
    // Back at 23:10 at 14:47, 25 minutes on, less the 15:00 jingles.
    app.apply(&crate::mpv::Event::Position(2870.));
    app.up_next = vec![
        "https://example.invalid/64.mp3".into(),
        "https://example.invalid/41.mp3".into(),
    ];
    r.ui.station.app = app;
    write_jingles(&r);
    write_log(&mut r);
    r.ui.studio.refresh();
    r
}

/// The 14:07 merge news written, voiced and aired; the 15:30 news written.
fn write_jingles(r: &Rig) {
    let dirs = &r.ui.station.dirs;
    let merge = serde_json::json!({
        "v": 1, "id": "git-merge-7aa01c2f", "kind": "news", "priority": 95,
        "collected_at": utc(ts(14, 3, 12)), "started_at": utc(ts(14, 4, 20)),
        "created_at": utc(ts(14, 5, 2)), "expires_at": utc(t(23, 0)),
        "target_seconds": 18.0,
        "text": "Flash from the engine room! The new export pipeline just landed on main in tidewater: streaming exports, half the memory, and not a single test skipped. Back to the music, folks!",
        "origin": "local", "model": "qwen3-4b-instruct-2507-q4_k_m", "speaker": "kenta",
        "title": "Merged: the new export pipeline",
        "sources": [
            {"type": "git", "title": "Merge branch export-v2 into main (7 commits)", "repo": "example-co/tidewater", "at": utc(t(14, 2))},
            {"type": "github", "title": "PR #212 streaming exports", "repo": "example-co/tidewater", "at": utc(t(14, 2))},
            {"type": "ci", "title": "main: all 1,284 tests passed in 6 min", "repo": "example-co/tidewater", "at": utc(t(14, 3))}
        ]
    });
    let merge_seg = serde_json::json!({
        "v": 1, "id": "git-merge-7aa01c2f", "script_id": "git-merge-7aa01c2f", "kind": "news",
        "priority": 95, "expires_at": utc(t(23, 0)),
        "started_at": utc(ts(14, 5, 10)), "created_at": utc(ts(14, 5, 58)), "voiced_at": utc(ts(14, 5, 58)),
        "audio": "git-merge-7aa01c2f.m4a", "duration_seconds": 18.4, "loudness_lufs": -16.1,
        "voice": "C", "speaker": "kenta",
        "transcript": merge["text"].clone()
    });
    let news = serde_json::json!({
        "v": 1, "id": "slot-20270108-1530-news", "kind": "news", "priority": 50,
        "collected_at": utc(ts(15, 8, 5)), "started_at": utc(ts(15, 8, 30)),
        "created_at": utc(ts(15, 9, 4)), "expires_at": utc(t(23, 0)),
        "target_seconds": 16.0,
        "text": "This just in: tidewater version one point four, Night Shift, is tagged and out the door. Release notes say faster imports and a brand new dark theme. Hats off, crew!",
        "origin": "local", "model": "qwen3-4b-instruct-2507-q4_k_m", "speaker": "kenta",
        "title": "tidewater v1.4 \"Night Shift\" tagged",
        "sources": [
            {"type": "github", "title": "Release v1.4.0 Night Shift", "repo": "example-co/tidewater", "at": utc(t(15, 6))}
        ]
    });
    let w = |dir: &Path, name: String, v: &serde_json::Value| {
        std::fs::write(dir.join(name), serde_json::to_string_pretty(v).unwrap()).unwrap();
    };
    w(
        &dirs.scripts,
        "git-merge-7aa01c2f.script.json".into(),
        &merge,
    );
    w(
        &dirs.segments,
        "git-merge-7aa01c2f.segment.json".into(),
        &merge_seg,
    );
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../contracts/fixtures/segments/fx-003-station-id.m4a"),
        dirs.segments.join("git-merge-7aa01c2f.m4a"),
    )
    .unwrap();
    w(
        &dirs.scripts,
        "slot-20270108-1530-news.script.json".into(),
        &news,
    );
}

/// The LOG: the player's, the writer's and the voice's lines since 14:44.
fn write_log(r: &mut Rig) {
    let st = &mut r.ui.station;
    st.log_lines.clear();
    st.track_lines.clear();
    let mut player = [
        (t(14, 44), "meeting over: Sprint review"),
        (
            t(14, 45),
            "ON AIR: meeting_after welcome-20270108T1345Z-5e1f0a2b",
        ),
        (t(14, 46), "ON AIR: news git-merge-7aa01c2f"),
        (
            t(15, 0),
            "ON AIR: time_check slot-20270108-1500-routine-time_check",
        ),
        (
            t(15, 1),
            "ON AIR: weather slot-20270108-1500-routine-weather",
        ),
        (t(14, 47), "music back: #78 at 23:10"),
    ];
    player.sort_by_key(|p| p.0);
    for (at, text) in player {
        st.log_lines.push_back((local(at), text.to_string()));
    }
    let tracks = [
        (
            t(14, 50),
            Source::Writer,
            "20270108-1500-routine-weather: written (local model) · \"CI weather: clear on main, a light drizzle of flaky tests\"",
        ),
        (
            t(14, 52),
            Source::Voice,
            "20270108-1500-routine-weather: voiced · 0:15 · Hanzō",
        ),
        (
            t(14, 55),
            Source::Writer,
            "20270108-1500-routine-time_check: written (template)",
        ),
        (
            t(14, 56),
            Source::Voice,
            "20270108-1500-routine-time_check: voiced · 0:05 · Hanzō",
        ),
        (
            t(15, 6),
            Source::Writer,
            "github: release v1.4.0 in example-co/tidewater · news for 15:30",
        ),
        (
            t(15, 9),
            Source::Writer,
            "20270108-1530-news: written (local model) · \"tidewater v1.4 Night Shift tagged\"",
        ),
        (
            t(15, 10),
            Source::Voice,
            "20270108-1530-news: queued for the voice · Hanzō · ~0:16",
        ),
        (
            t(15, 11),
            Source::Writer,
            "20270108-1600-routine-time_check: written (template) · voiced from the library",
        ),
    ];
    for (at, src, text) in tracks {
        st.track_lines.push_back((local(at), src, text.to_string()));
    }
}

// ---------------------------------------------------------------- the SVG

const CELL_W: f64 = 8.4;
const CELL_H: f64 = 17.0;
const FONT: f64 = 14.0;
const PAD: f64 = 14.0;
const BAR: f64 = 30.0;
const BG: &str = "#1e2229";
const FG: &str = "#d5d8de";

/// A terminal palette for the 16 named colors (One Dark-ish).
fn named(c: Color) -> Option<&'static str> {
    Some(match c {
        Color::Black => "#16191f",
        Color::Red => "#e06c75",
        Color::Green => "#98c379",
        Color::Yellow => "#e5c07b",
        Color::Blue => "#61afef",
        Color::Magenta => "#c678dd",
        Color::Cyan => "#56b6c2",
        Color::Gray => "#abb2bf",
        Color::DarkGray => "#6f7785",
        Color::LightRed => "#f09aa1",
        Color::LightGreen => "#b5e08f",
        Color::LightYellow => "#f2d49b",
        Color::LightBlue => "#8cc8ff",
        Color::LightMagenta => "#dc9cf0",
        Color::LightCyan => "#80d4de",
        Color::White => "#eef0f3",
        _ => return None,
    })
}

/// `c` as #rrggbb; None for the terminal's default.
fn hex(c: Color) -> Option<String> {
    match c {
        Color::Reset => None,
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        Color::Indexed(i) => Some(indexed(i)),
        c => named(c).map(str::to_string),
    }
}

fn indexed(i: u8) -> String {
    const BASE: [Color; 16] = [
        Color::Black,
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::Gray,
        Color::DarkGray,
        Color::LightRed,
        Color::LightGreen,
        Color::LightYellow,
        Color::LightBlue,
        Color::LightMagenta,
        Color::LightCyan,
        Color::White,
    ];
    match i {
        0..=15 => named(BASE[i as usize]).unwrap().to_string(),
        16..=231 => {
            let i = i - 16;
            let v = |x: u8| if x == 0 { 0 } else { 55 + 40 * x };
            format!("#{:02x}{:02x}{:02x}", v(i / 36), v(i / 6 % 6), v(i % 6))
        }
        _ => {
            let g = 8 + 10 * (i - 232);
            format!("#{g:02x}{g:02x}{g:02x}")
        }
    }
}

/// A run's text cut at gaps of two or more spaces (no renderer has to keep
/// them): each piece with its column.
fn pieces(x: u16, text: &str) -> Vec<(u16, String)> {
    let mut out: Vec<(u16, String)> = vec![];
    let mut col = x;
    let mut gap = 0;
    for c in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) as u16;
        if c == ' ' {
            gap += 1;
        } else {
            match out.last_mut() {
                Some(p) if gap < 2 => {
                    p.1.push_str(&" ".repeat(gap as usize));
                    p.1.push(c);
                }
                _ => out.push((col, c.to_string())),
            }
            gap = 0;
        }
        col += w;
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// One cell's look: fill, background, bold, dim, italic, underline.
#[derive(Clone, PartialEq)]
struct Look {
    fg: Option<String>,
    bg: Option<String>,
    bold: bool,
    dim: bool,
    italic: bool,
    under: bool,
}

/// The buffer as an SVG terminal window titled `title`: a rect per run of
/// one background, a `<text>` per run of one look (stretched to its
/// cells, so columns line up in any monospace font); the continuation
/// cells of wide characters are skipped.
fn svg(buf: &Buffer, title: &str) -> String {
    let (w, h) = (buf.area.width, buf.area.height);
    let width = PAD * 2. + f64::from(w) * CELL_W;
    let height = BAR + PAD + f64::from(h) * CELL_H + PAD;
    let mut rects = String::new();
    let mut texts = String::new();
    for y in 0..h {
        // (start column, cells, text, look)
        let mut runs: Vec<(u16, u16, String, Look)> = vec![];
        let mut skip = 0;
        for x in 0..w {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            let cw = sym.width().max(1) as u16;
            skip = cw - 1;
            let m = cell.modifier;
            let (mut fg, mut bg) = (hex(cell.fg), hex(cell.bg));
            if m.contains(Modifier::REVERSED) {
                (fg, bg) = (bg.or(Some(BG.into())), fg.or(Some(FG.into())));
            }
            let look = Look {
                fg,
                bg,
                bold: m.contains(Modifier::BOLD),
                dim: m.contains(Modifier::DIM),
                italic: m.contains(Modifier::ITALIC),
                under: m.contains(Modifier::UNDERLINED),
            };
            match runs.last_mut() {
                Some(r) if r.3 == look && r.0 + r.1 == x => {
                    r.1 += cw;
                    r.2.push_str(sym);
                }
                _ => runs.push((x, cw, sym.to_string(), look)),
            }
        }
        let top = BAR + PAD + f64::from(y) * CELL_H;
        let base = top + CELL_H * 0.76;
        // Backgrounds, merged across looks.
        let mut bgs: Vec<(u16, u16, String)> = vec![];
        for (x, n, _, look) in &runs {
            let Some(bg) = &look.bg else { continue };
            match bgs.last_mut() {
                Some(b) if &b.2 == bg && b.0 + b.1 == *x => b.1 += n,
                _ => bgs.push((*x, *n, bg.clone())),
            }
        }
        for (x, n, bg) in bgs {
            let _ = writeln!(
                rects,
                r#"<rect x="{:.1}" y="{top:.1}" width="{:.1}" height="{CELL_H}" fill="{bg}"/>"#,
                PAD + f64::from(x) * CELL_W,
                f64::from(n) * CELL_W + 0.4
            );
        }
        for (x, _, text, look) in runs {
            let mut attrs = String::new();
            if let Some(fg) = &look.fg {
                let _ = write!(attrs, r#" fill="{fg}""#);
            }
            if look.bold {
                attrs.push_str(r#" font-weight="700""#);
            }
            if look.dim {
                attrs.push_str(r#" opacity="0.6""#);
            }
            if look.italic {
                attrs.push_str(r#" font-style="italic""#);
            }
            if look.under {
                attrs.push_str(r#" text-decoration="underline""#);
            }
            for (col, body) in pieces(x, &text) {
                let _ = writeln!(
                    texts,
                    r#"<text x="{:.1}" y="{base:.1}" textLength="{:.1}"{attrs}>{}</text>"#,
                    PAD + f64::from(col) * CELL_W,
                    f64::from(body.width() as u16) * CELL_W,
                    esc(&body)
                );
            }
        }
    }
    let mut out = String::new();
    let _ = write!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}">
<title>{}</title>
<rect width="100%" height="100%" rx="10" fill="{BG}"/>
<rect width="100%" height="{BAR}" rx="10" fill="#2a2f38"/>
<rect y="{}" width="100%" height="10" fill="#2a2f38"/>
<circle cx="20" cy="15" r="6" fill="#ff5f57"/><circle cx="40" cy="15" r="6" fill="#febc2e"/><circle cx="60" cy="15" r="6" fill="#28c840"/>
<text x="{:.0}" y="19.5" fill="#9aa1ad" font-family="-apple-system, Segoe UI, Helvetica, Arial, sans-serif" font-size="13" text-anchor="middle">{}</text>
<g>
{rects}</g>
<g font-family="SF Mono, Menlo, Consolas, DejaVu Sans Mono, Liberation Mono, monospace" font-size="{FONT}" fill="{FG}" xml:space="preserve" style="white-space:pre">
{texts}</g>
</svg>
"##,
        esc(title),
        BAR - 10.,
        width / 2.,
        esc(title),
    );
    out
}
