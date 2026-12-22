//! The header's day scrubber: today from its first sound to now, one column
//! per slice of time: music, jingles, the listener's pauses, and the gaps when
//! the station was off (not running). The playhead is where the listener is
//! (live: the right end).

use chrono::{DateTime, Local, TimeDelta, Utc};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use crate::station::{Past, Station};
use crate::style::dim;

/// What a slice of the day was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// The station was not running (or nothing was logged).
    Offline,
    Paused,
    Music,
    Jingle,
}

/// Today's logged spans: (from, to, kind), in time order.
pub fn spans(station: &Station, utc: DateTime<Utc>) -> Vec<(DateTime<Utc>, DateTime<Utc>, Kind)> {
    let day_start = day_start(utc);
    let mut out = vec![];
    for p in &station.history {
        let (from, secs, kind) = match p {
            Past::Music {
                started, from, to, ..
            } => (
                started.with_timezone(&Utc),
                (to - from).max(0.),
                Kind::Music,
            ),
            Past::Jingle { at, seconds, .. } => (at.with_timezone(&Utc), *seconds, Kind::Jingle),
            Past::Pause { at, seconds } => (at.with_timezone(&Utc), *seconds, Kind::Paused),
        };
        let to = from + TimeDelta::milliseconds((secs * 1000.) as i64);
        if to < day_start {
            continue;
        }
        out.push((from.max(day_start), to, kind));
    }
    // Now: what plays since the last logged span (logged when it ends).
    let last = out.iter().map(|x| x.1).max().unwrap_or(utc);
    let live = if station.on_air().is_some() {
        Kind::Jingle
    } else if station.app.paused {
        Kind::Paused
    } else {
        Kind::Music
    };
    let since = station.started_at().map(|t| t.max(last)).unwrap_or(last);
    if since < utc {
        out.push((since, utc, live));
    }
    out.sort_by_key(|x| x.0);
    out
}

/// Local midnight of `utc`'s day.
pub fn day_start(utc: DateTime<Utc>) -> DateTime<Utc> {
    let local = utc.with_timezone(&Local);
    local
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(Local).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(utc)
}

/// The program on air: its start and end (the scrubber spans it).
pub fn program_span(
    station: &Station,
    utc: DateTime<Utc>,
) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let p = station.slots.as_ref()?.program_on_air(utc)?;
    Some((p.started_at.min(utc), p.ends_at.max(utc)))
}

/// The scrubber's span: the program on air, start to end; else today's
/// first sound to now.
pub fn range(station: &Station, utc: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>) {
    program_span(station, utc).unwrap_or_else(|| (first_sound_hour(station, utc), utc))
}

/// Where the scrubber starts ([`range`]).
pub fn bar_start(station: &Station, utc: DateTime<Utc>) -> DateTime<Utc> {
    range(station, utc).0
}

/// The hour of today's first logged sound (else an hour ago).
fn first_sound_hour(station: &Station, utc: DateTime<Utc>) -> DateTime<Utc> {
    let first = spans(station, utc)
        .first()
        .map(|x| x.0)
        .unwrap_or(utc - TimeDelta::hours(1));
    let local = first.with_timezone(&Local);
    local
        .date_naive()
        .and_hms_opt(local.format("%H").to_string().parse().unwrap_or(0), 0, 0)
        .and_then(|t| t.and_local_timezone(Local).earliest())
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or(first)
        .min(utc - TimeDelta::minutes(30))
}

fn glyph(k: Kind) -> (&'static str, Style) {
    match k {
        Kind::Offline => ("·", dim()),
        Kind::Paused => ("┄", Style::default().fg(Color::DarkGray)),
        Kind::Music => ("━", Style::default().fg(Color::Green)),
        Kind::Jingle => ("▮", Style::default().fg(Color::Red)),
    }
}

/// The scrubber, `width` columns: each column the most notable kind in its
/// slice (a jingle wins over music); the playhead at `at` (None: live).
pub fn bar(
    station: &Station,
    utc: DateTime<Utc>,
    width: usize,
    at: Option<DateTime<Utc>>,
) -> Vec<Span<'static>> {
    let (start, end) = range(station, utc);
    let total = (end - start).num_milliseconds().max(1) as f64;
    let spans = spans(station, utc);
    let planned = planned(station, utc);
    let col_time =
        |i: usize| start + TimeDelta::milliseconds((total * i as f64 / width as f64) as i64);
    let col_of =
        |t: DateTime<Utc>| ((t - start).num_milliseconds() as f64 / total * width as f64) as usize;
    let now_col = col_of(utc).min(width.saturating_sub(1));
    let head = at.map_or(now_col, col_of).min(now_col);
    let mut out: Vec<Span<'static>> = vec![];
    for i in 0..width {
        let (a, b) = (col_time(i), col_time(i + 1));
        if i > now_col {
            // Still to come: the planned jingles and meetings, the music between.
            let kind = planned
                .iter()
                .filter(|(f, t, _)| *f < b && *t >= a)
                .map(|x| x.2)
                .max();
            out.push(match kind {
                Some(Kind::Jingle) => Span::styled(
                    "▮",
                    Style::default().fg(Color::Red).add_modifier(Modifier::DIM),
                ),
                Some(_) => Span::styled(
                    "┄",
                    Style::default().fg(Color::Red).add_modifier(Modifier::DIM),
                ),
                None => Span::styled("─", dim()),
            });
            continue;
        }
        let kind = spans
            .iter()
            .filter(|(f, t, _)| *f < b && *t > a)
            .map(|x| x.2)
            .max()
            .unwrap_or(Kind::Offline);
        let (g, style) = glyph(kind);
        if i == head {
            out.push(Span::styled(
                "●",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if i > head {
            // Behind live: what is still ahead of the listener is dimmer.
            out.push(Span::styled(g, style.add_modifier(Modifier::DIM)));
        } else {
            out.push(Span::styled(g, style));
        }
    }
    out
}

/// What is planned after `utc`: open jingle slots (Jingle) and meeting
/// silences (Paused).
fn planned(station: &Station, utc: DateTime<Utc>) -> Vec<(DateTime<Utc>, DateTime<Utc>, Kind)> {
    let mut out = vec![];
    let Some(desk) = &station.slots else {
        return out;
    };
    for s in desk.slots() {
        if s.at > utc && !s.state.closed() {
            out.push((s.at, s.at, Kind::Jingle));
        }
    }
    for b in desk.day.iter().flat_map(|d| &d.blocks) {
        if b.silence() && b.ends_at > utc {
            out.push((b.starts_at.max(utc), b.ends_at, Kind::Paused));
        }
    }
    out
}

/// The time a column of the scrubber stands for (clicks, drags).
pub fn time_at(
    station: &Station,
    utc: DateTime<Utc>,
    column: usize,
    width: usize,
) -> DateTime<Utc> {
    let (start, end) = range(station, utc);
    let total = (end - start).num_milliseconds().max(1) as f64;
    (start + TimeDelta::milliseconds((total * column as f64 / width.max(1) as f64) as i64)).min(utc)
}
