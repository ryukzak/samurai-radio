//! The programme as one chronological list: what played (dimmed: the
//! music from the player's history, every jingle airing from `aired/`),
//! what is on now, and the plan, computed from durations. A timed jingle
//! interrupts the music at its time (the music goes on under it); an
//! "after this track" jingle airs between this episode and the next. A
//! pause or a seek changes `now` and the position, so every planned time
//! below moves with it. Rows show clock times only: a schedule stores an
//! absolute time, and "in N min" is computed live where it is shown.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, TimeDelta, Utc};

use crate::app::App;
use crate::jingles::{self, Jingle};
use crate::kind::{Kind, KindInfo};
use crate::playlist;
use crate::schedule::{Entry, Schedule, When};
use crate::segments::AiredRec;
use crate::station::{OnAir, Past};
use crate::tui::clock;
use crate::voicing::{Label, Queue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Done: dimmed.
    Past,
    /// On now: highlighted.
    Now,
    /// A planned jingle.
    Jingle,
    /// The music going on after a jingle.
    Music,
    /// A planned episode.
    Episode,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub time: Option<DateTime<Local>>,
    pub tone: Tone,
    /// The kind badge ("ROUTINE·intro") and its kind (for its colour).
    pub badge: Option<(String, Kind)>,
    pub text: String,
    /// A second line (a jingle's first line of text).
    pub detail: Option<String>,
    /// The schedule entry this row plans, if any.
    pub entry: Option<u64>,
    /// The jingle (its key) this row airs or aired, if known.
    pub jingle: Option<String>,
    /// The episode (its index in the list) this row plays or played.
    pub episode: Option<usize>,
    /// A jingle being written for this place (its job id, stable while
    /// other writes finish).
    pub pending: Option<u64>,
    /// Where a jingle added at this row lands (None: a past row).
    pub slot: Option<When>,
    /// An aired row: its full transcript and the airing's header.
    pub aired: Option<(String, String)>,
    /// What this row is, stable across redraws (a pick keeps it while
    /// estimated times move): `entry:7`, `pending:3` (a write's job id),
    /// `now`, `ep:#77 …`, `cont:entry:7`.
    pub id: String,
}

impl Row {
    fn new(time: Option<DateTime<Local>>, tone: Tone, text: impl Into<String>) -> Self {
        Self {
            time,
            tone,
            badge: None,
            text: text.into(),
            detail: None,
            entry: None,
            jingle: None,
            episode: None,
            pending: None,
            slot: None,
            aired: None,
            id: String::new(),
        }
    }

    /// The badge and the text, as one string (tests, headless).
    pub fn plain(&self) -> String {
        match &self.badge {
            Some((b, _)) => format!("{b} {}", self.text),
            None => self.text.clone(),
        }
    }
}

/// A jingle the writer is writing for a place in the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingRow {
    /// The write's id (the studio's [`crate::studio::Pending::id`]).
    pub id: u64,
    pub when: When,
    pub info: KindInfo,
    /// "writing 4 s", "failed: ..."
    pub state: String,
}

/// What runs for each script: being written again, voiced (or queued
/// for the voice), or failed.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// The voice's work: what is voiced, voicing, queued or failed.
    pub voice: Queue,
    /// Script ids being written again (regenerate).
    pub writing: HashSet<String>,
    /// Script ids whose last job failed, and why.
    pub failed: HashMap<String, String>,
}

pub struct Input<'a> {
    pub now: DateTime<Local>,
    pub history: &'a [Past],
    /// Every airing from `aired/` (this run and earlier ones).
    pub aired: &'a [AiredRec],
    pub app: &'a App,
    pub on_air: Option<&'a OnAir>,
    /// "After this track" jingles are airing (the episode has ended).
    pub between: bool,
    pub schedule: &'a Schedule,
    pub jingles: &'a [Jingle],
    pub progress: &'a Progress,
    /// Jingles being written for a place.
    pub pending: &'a [PendingRow],
    /// How many episodes after this one to plan.
    pub episodes_ahead: usize,
    /// Jingle ages are relative under this many hours (player setting).
    pub age_hours: f64,
}

/// The rows, and the index of the row that is on now.
pub struct Plan {
    pub rows: Vec<Row>,
    pub current: usize,
    /// When the next planned jingle airs, its badge and title.
    pub next_jingle: Option<(DateTime<Local>, String, String)>,
    /// When the next episode starts, and its label.
    pub next_episode: Option<(DateTime<Local>, String)>,
}

fn secs(d: f64) -> TimeDelta {
    TimeDelta::milliseconds((d.max(0.) * 1000.) as i64)
}

/// "voiced 0:11", "⠋ voicing 12 s (≈35 s)", "queued #2", "voice failed:
/// ...", "writing…", "failed (see LOG)", "text only - press v".
pub fn voice_state(j: Option<&Jingle>, progress: &Progress) -> String {
    let Some(j) = j else {
        return "missing".into();
    };
    if progress.writing.contains(&j.id) {
        return "writing…".into();
    }
    match progress.voice.label(j) {
        Label::TextOnly if progress.failed.contains_key(&j.id) => "failed (see LOG)".into(),
        label => label.text(),
    }
}

/// How long a jingle takes: its audio, else an estimate from its text.
fn length_of(j: Option<&Jingle>) -> f64 {
    match j {
        Some(j) => j
            .duration()
            .unwrap_or_else(|| jingles::target_seconds(&j.text)),
        None => 0.,
    }
}

/// The first `n` words of a text, with "…" when there are more.
pub fn first_n_words(text: &str, n: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut s = words.iter().take(n).copied().collect::<Vec<_>>().join(" ");
    if words.len() > n {
        s.push('…');
    }
    s
}

/// A planned item: a schedule entry or a jingle being written.
#[derive(Clone, Copy)]
enum Item<'a> {
    Entry(&'a Entry),
    Pending(&'a PendingRow),
}

impl Item<'_> {
    fn when(&self) -> &When {
        match self {
            Item::Entry(e) => &e.when,
            Item::Pending(p) => &p.when,
        }
    }
}

fn item_row(at: DateTime<Local>, item: Item, input: &Input) -> (Row, f64, String) {
    match item {
        Item::Entry(e) => {
            let j = input.jingles.iter().find(|j| j.key == e.jingle);
            let info = j
                .map(|j| j.info.clone())
                .unwrap_or_else(|| KindInfo::of(&e.kind));
            let mut text = format!("{} · {}", e.title, voice_state(j, input.progress));
            // When it was written (relative under the setting's hours).
            if let Some(w) = j.and_then(|j| written_label(j, input.now, input.age_hours)) {
                text.push_str(&format!(" · ✎ {w}"));
            }
            let mut row = Row::new(Some(at), Tone::Jingle, text);
            row.badge = Some((info.badge(), info.kind));
            row.detail = j
                .map(|j| j.first_line().to_string())
                .filter(|l| !l.is_empty());
            row.entry = Some(e.n);
            row.jingle = Some(e.jingle.clone());
            row.slot = Some(e.when.clone());
            (row, length_of(j), info.badge())
        }
        Item::Pending(p) => {
            let mut row = Row::new(Some(at), Tone::Jingle, p.state.clone());
            row.badge = Some((p.info.badge(), p.info.kind));
            row.pending = Some(p.id);
            row.slot = Some(p.when.clone());
            (row, 0., p.info.badge())
        }
    }
}

fn item_title(item: Item) -> String {
    match item {
        Item::Entry(e) => e.title.clone(),
        Item::Pending(p) => p.state.clone(),
    }
}

/// How an airing went: "skipped at 0:07", "air now", "scheduled",
/// "after track", "auto".
fn how_aired(a: &AiredRec, history: &[Past]) -> String {
    if !a.completed {
        return format!("skipped at {}", clock(a.played));
    }
    let how = history.iter().find_map(|p| match p {
        Past::Jingle { at, id, how, .. }
            if *id == a.id
                && (at.with_timezone(&chrono::Utc) - a.aired_at)
                    .num_milliseconds()
                    .abs()
                    < 2000 =>
        {
            how.clone()
        }
        _ => None,
    });
    how.unwrap_or_else(|| "aired".into())
}

/// Merge news the station asked for that is not voiced yet (G3): rows
/// right after the one on now ("♪ merge news: writing…").
pub fn add_placeholders(plan: &mut Plan, placeholders: &[String]) {
    for (i, text) in placeholders.iter().enumerate() {
        let row = Row::new(None, Tone::Jingle, format!("♪ {text}"));
        plan.rows.insert(plan.current + 1 + i, row);
    }
}

pub fn plan(input: &Input) -> Plan {
    let now = input.now;
    let app = input.app;
    let mut rows = vec![];
    for p in input.history {
        match p {
            Past::Music {
                number,
                label,
                from,
                to,
                started,
            } => {
                let num = if *number > 0 {
                    format!("#{number} ")
                } else {
                    String::new()
                };
                let title = label.split_once(": ").map_or(label.as_str(), |(_, t)| t);
                let mut r = Row::new(
                    Some(*started),
                    Tone::Past,
                    format!("{num}{title} · played {}–{}", clock(*from), clock(*to)),
                );
                r.episode = (*number > 0)
                    .then(|| app.episodes.iter().position(|e| e.number == *number))
                    .flatten();
                rows.push(r);
            }
            // Jingle airings come from aired/ (below): every airing, from
            // this run and earlier ones.
            Past::Jingle { .. } => {}
            Past::Pause { at, seconds } => rows.push(Row::new(
                Some(*at),
                Tone::Past,
                format!("paused {}", minutes_text(*seconds)),
            )),
        }
    }
    for a in input.aired {
        let j = input
            .jingles
            .iter()
            .find(|j| j.id == a.script_id || j.id == a.id);
        let info = j
            .map(|j| j.info.clone())
            .unwrap_or_else(|| KindInfo::of(&a.kind));
        let mut r = Row::new(
            Some(a.aired_at.with_timezone(&Local)),
            Tone::Past,
            format!(
                "“{}” · {}",
                first_n_words(&a.transcript, 4),
                how_aired(a, input.history),
            ),
        );
        r.badge = Some((info.badge(), info.kind));
        r.jingle = j.map(|j| j.key.clone());
        r.aired = Some((
            format!(
                "{} · aired {} · {}",
                info.badge(),
                a.aired_at.with_timezone(&Local).format("%H:%M:%S"),
                how_aired(a, input.history)
            ),
            a.transcript.clone(),
        ));
        rows.push(r);
    }

    // Oldest first (an episode is noted when it ends, after the jingles
    // that aired during it).
    rows.sort_by_key(|r| r.time);

    // On now.
    let position = app.position;
    let duration = app.duration.unwrap_or(position).max(position);
    let left = duration - position;
    let current = rows.len();
    let number = |n: u32| {
        if n > 0 {
            format!("#{n} ")
        } else {
            String::new()
        }
    };
    let ep = app.episode();
    let title = ep.title.clone();
    let on_air_badge = |item: &OnAir| {
        let info = item
            .ready
            .as_ref()
            .map(|r| r.segment.info())
            .unwrap_or_else(|| KindInfo::of(&item.kind));
        if item.ready.is_some() {
            info.badge()
        } else {
            "PREVIEW".into()
        }
    };
    if input.between {
        let mut r = Row::new(Some(now), Tone::Now, "between tracks".to_string());
        if let Some(item) = input.on_air {
            r.text = format!("ON AIR ♪ {} · {}", on_air_badge(item), item.title);
        }
        rows.push(r);
    } else {
        let state = match &app.state {
            crate::app::State::Error(_) => "ERROR".to_string(),
            s => s.label(),
        };
        let mut text = format!(
            "{}{} · {state} {} / {}",
            number(ep.number),
            title,
            clock(position),
            clock(duration)
        );
        if let Some(item) = input.on_air {
            text.push_str(&format!(
                "  ON AIR ♪ {} · {}",
                on_air_badge(item),
                item.title
            ));
        }
        let mut r = Row::new(Some(now), Tone::Now, text);
        r.episode = Some(app.current);
        r.slot = Some(When::At {
            at: (now + TimeDelta::minutes(1)).with_timezone(&chrono::Utc),
        });
        rows.push(r);
    }
    if let (Some(item), Some(row)) = (input.on_air, rows.last_mut()) {
        row.jingle = input
            .jingles
            .iter()
            .find(|j| {
                j.id == item.id
                    || item
                        .ready
                        .as_ref()
                        .is_some_and(|r| r.segment.script_id == j.id)
            })
            .map(|j| j.key.clone());
    }

    // The plan: schedule entries and jingles being written.
    let mut items: Vec<Item> = input.schedule.entries.iter().map(Item::Entry).collect();
    items.extend(input.pending.iter().map(Item::Pending));
    let mut timed: Vec<Item> = items
        .iter()
        .copied()
        .filter(|i| matches!(i.when(), When::At { .. }))
        .collect();
    // Same time: the older entry first, then jingles being written (a
    // fixed order, so equal times never swap places between redraws).
    timed.sort_by_key(|i| {
        let at = match i.when() {
            When::At { at } => *at,
            _ => chrono::DateTime::<chrono::Utc>::MAX_UTC,
        };
        let seq = match i {
            Item::Entry(e) => (0, e.n),
            Item::Pending(p) => (1, p.id),
        };
        (at, seq)
    });
    // Between this track and the next: "after this track", a slot before
    // the next episode, and one before this episode (skipped past: it
    // airs at this track's end, as the station does).
    let next_url = (!app.single_url && !app.episodes.is_empty()).then(|| {
        app.episodes[playlist::next_index(app.current, app.episodes.len())]
            .url
            .clone()
    });
    let this_url = ep.url.clone();
    let mut before_ep: Vec<Item> = items
        .iter()
        .copied()
        .filter(|i| matches!(i.when(), When::BeforeEpisode { .. }))
        .collect();
    let after: Vec<Item> = items
        .iter()
        .copied()
        .filter(|i| match i.when() {
            When::AfterTrack => true,
            When::BeforeEpisode { url, .. } => {
                *url == this_url || next_url.as_deref() == Some(url.as_str())
            }
            When::At { .. } => false,
        })
        .collect();
    before_ep.retain(|i| !matches!(i.when(), When::BeforeEpisode { url, .. } if *url == this_url || next_url.as_deref() == Some(url.as_str())));
    let mut next_jingle: Option<(DateTime<Local>, String, String)> = None;
    let mut note_next = |at: DateTime<Local>, badge: &str, title: &str| {
        if next_jingle.as_ref().is_none_or(|(t, _, _)| at < *t) {
            next_jingle = Some((at, badge.to_string(), title.to_string()));
        }
    };
    // Estimated times are whole seconds (the position wobbles by
    // milliseconds between redraws).
    let ep_end = if input.between {
        now
    } else {
        whole_second(now + secs(left))
    };
    // Timed jingles inside this episode: the music goes on under them.
    let mut cursor = now;
    let in_episode = |rows: &mut Vec<Row>,
                      timed: &mut Vec<Item>,
                      start: DateTime<Local>,
                      start_pos: f64,
                      end: DateTime<Local>,
                      ep_number: u32,
                      ep_index: usize,
                      ep_length: f64,
                      cursor: &mut DateTime<Local>,
                      note: &mut dyn FnMut(DateTime<Local>, &str, &str)| {
        while let Some(item) = timed.first().copied() {
            let When::At { at } = item.when() else { break };
            let at = at.with_timezone(&Local).max(*cursor);
            // A jingle at a track boundary stays before the next track:
            // the estimated boundary wobbles by a second or so between
            // redraws, and it must not swap places with the track's row.
            if at >= end + BOUNDARY_SLACK {
                break;
            }
            let at = at.min(end);
            timed.remove(0);
            let (row, length, badge) = item_row(at, item, input);
            note(at, &badge, &item_title(item));
            rows.push(row);
            let back = at + secs(length);
            *cursor = back;
            if back < end {
                let pos = start_pos + (back - start).num_milliseconds() as f64 / 1000.;
                let mut r = Row::new(
                    Some(whole_second(back)),
                    Tone::Music,
                    format!(
                        "{}continues from {}, {} left",
                        number(ep_number),
                        clock(pos),
                        clock((ep_length - pos).max(0.))
                    ),
                );
                r.slot = Some(When::At {
                    at: back.with_timezone(&chrono::Utc),
                });
                r.episode = Some(ep_index);
                rows.push(r);
            }
        }
    };
    if !input.between {
        in_episode(
            &mut rows,
            &mut timed,
            now,
            position,
            ep_end,
            ep.number,
            app.current,
            duration,
            &mut cursor,
            &mut note_next,
        );
    }
    // After this track.
    cursor = ep_end;
    for item in after {
        let (row, length, badge) = item_row(cursor, item, input);
        note_next(cursor, &badge, &item_title(item));
        rows.push(row);
        // Estimated times are whole seconds.
        cursor = whole_second(cursor + secs(length));
    }
    // The next episodes.
    let mut next_episode = None;
    if !app.single_url {
        let mut index = app.current;
        for k in 0..input.episodes_ahead {
            index = playlist::next_index(index, app.episodes.len());
            let e = &app.episodes[index];
            let length = e.duration_seconds.map(|d| d as f64);
            // Jingles placed before this episode: between the tracks,
            // whatever the estimated times (a pause or a seek moves them
            // all together).
            if k > 0 {
                for item in before_ep.extract_if(
                    ..,
                    |i| matches!(i.when(), When::BeforeEpisode { url, .. } if *url == e.url),
                ) {
                    let (row, length, badge) = item_row(cursor, item, input);
                    note_next(cursor, &badge, &item_title(item));
                    rows.push(row);
                    cursor = whole_second(cursor + secs(length));
                }
            }
            let start = cursor;
            let label = format!("{}{}", number(e.number), e.title);
            if k == 0 {
                next_episode = Some((start, label.clone()));
            }
            let mut r = Row::new(
                Some(start),
                Tone::Episode,
                format!(
                    "{label}{}",
                    length
                        .map(|l| format!(" ({})", clock(l)))
                        .unwrap_or_default()
                ),
            );
            r.slot = Some(if k == 0 {
                When::AfterTrack
            } else {
                crate::schedule::before_episode(e)
            });
            r.episode = Some(index);
            rows.push(r);
            let Some(length) = length else { break };
            let end = start + secs(length);
            let mut c = start;
            in_episode(
                &mut rows,
                &mut timed,
                start,
                0.,
                end,
                e.number,
                index,
                length,
                &mut c,
                &mut note_next,
            );
            cursor = end;
        }
    }
    // Jingles before an episode past the plan: last, untimed.
    for item in before_ep {
        let (mut row, _, _) = item_row(cursor, item, input);
        row.time = None;
        if let When::BeforeEpisode { label, .. } = item.when() {
            row.text.push_str(&format!(" · before {label}"));
        }
        rows.push(row);
    }
    // Timed jingles past the plan.
    for item in timed {
        if let When::At { at } = item.when() {
            let at = at.with_timezone(&Local).max(now);
            let (row, _, badge) = item_row(at, item, input);
            note_next(at, &badge, &item_title(item));
            rows.push(row);
        }
    }
    set_ids(&mut rows);
    Plan {
        rows,
        current,
        next_jingle,
        next_episode,
    }
}

/// How far after an estimated track boundary a timed jingle still counts
/// as "before the next track".
const BOUNDARY_SLACK: TimeDelta = TimeDelta::seconds(5);

/// `t` rounded to the nearest whole second.
fn whole_second(t: DateTime<Local>) -> DateTime<Local> {
    use chrono::DurationRound as _;
    t.duration_round(TimeDelta::seconds(1)).unwrap_or(t)
}

/// Gives every row its identity: what it is, not where it is or when it
/// is estimated (`entry:7`, `pending:3` (a write's job id), `now`, `ep:#77 Artist 77#0`,
/// `cont:entry:7` for the music going on after entry 7). A repeat gets
/// `#k`.
fn set_ids(rows: &mut [Row]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut prev = String::new();
    for r in rows.iter_mut() {
        let base = if let Some(n) = r.entry {
            format!("entry:{n}")
        } else if let Some(i) = r.pending {
            format!("pending:{i}")
        } else {
            match r.tone {
                Tone::Now => "now".into(),
                Tone::Music => format!("cont:{prev}"),
                Tone::Episode => {
                    // "#77 Artist 77 (1:01:17)": the label, without the length.
                    let label = r.text.rsplit_once(" (").map_or(r.text.as_str(), |(l, _)| l);
                    format!("ep:{label}")
                }
                Tone::Past | Tone::Jingle => format!(
                    "past:{}:{}",
                    r.time.map(|t| t.timestamp_millis()).unwrap_or_default(),
                    r.jingle.as_deref().unwrap_or(&r.text)
                ),
            }
        };
        let k = seen.entry(base.clone()).or_insert(0);
        r.id = if *k == 0 {
            base.clone()
        } else {
            format!("{base}#{k}")
        };
        *k += 1;
        prev = r.id.clone();
    }
}

/// "3 min", "40 s".
pub fn minutes_text(seconds: f64) -> String {
    if seconds >= 60. {
        format!("{} min", (seconds / 60.).round() as u64)
    } else {
        format!("{} s", seconds.round() as u64)
    }
}

/// "in 40 s", "in 12 min", "now": how far `at` is from `now` (live).
pub fn relative(at: DateTime<Local>, now: DateTime<Local>) -> String {
    let secs = (at - now).num_seconds();
    if secs <= 0 {
        "now".into()
    } else if secs < 60 {
        format!("in {secs} s")
    } else {
        format!("in {} min", (secs + 30) / 60)
    }
}

/// The default for the `jingle_age_relative_hours` player setting.
pub const AGE_RELATIVE_HOURS: f64 = 4.;

/// How long ago a jingle was written or voiced: relative while it is
/// fresh (under `relative_hours`: "just now", "12 min ago",
/// "2 h 05 min ago"; a time in the future is "just now"), then the clock
/// time ([`clock_time`]: "09:12", "yesterday 18:30", "Tue 09:10",
/// "Dec 8 09:10"). Computed at draw time, so it stays live.
pub fn written(at: DateTime<Utc>, now: DateTime<Local>, relative_hours: f64) -> String {
    let secs = (now.with_timezone(&Utc) - at).num_seconds().max(0);
    if secs < 60 {
        "just now".into()
    } else if (secs as f64) < relative_hours * 3600. && secs < 3600 {
        format!("{} min ago", secs / 60)
    } else if (secs as f64) < relative_hours * 3600. {
        format!("{} h {:02} min ago", secs / 3600, secs % 3600 / 60)
    } else {
        clock_time(at, now)
    }
}

/// The clock time of `at`: "09:12" today, "yesterday 18:30", "Tue 09:10"
/// within the week, "Dec 8 09:10" before that (or on a later day).
pub fn clock_time(at: DateTime<Utc>, now: DateTime<Local>) -> String {
    let at = at.with_timezone(&Local);
    match (now.date_naive() - at.date_naive()).num_days() {
        0 => at.format("%H:%M").to_string(),
        1 => at.format("yesterday %H:%M").to_string(),
        2..=6 => at.format("%a %H:%M").to_string(),
        _ => at.format("%b %-d %H:%M").to_string(),
    }
}

/// "~" when a time is only a guess (a segment file's mtime, for segments
/// written before `created_at` / `voiced_at`).
pub fn guess_mark(guessed: bool) -> &'static str {
    if guessed { "~" } else { "" }
}

/// A jingle's written age, "~" marking a guess ("~25 min ago").
pub fn written_label(j: &Jingle, now: DateTime<Local>, relative_hours: f64) -> Option<String> {
    j.created.map(|c| {
        format!(
            "{}{}",
            guess_mark(j.created_guessed),
            written(c, now, relative_hours)
        )
    })
}

/// A jingle's voiced age, "~" marking a guess.
pub fn voiced_label(j: &Jingle, now: DateTime<Local>, relative_hours: f64) -> Option<String> {
    j.voiced_at.map(|v| {
        format!(
            "{}{}",
            guess_mark(j.voiced_guessed),
            written(v, now, relative_hours)
        )
    })
}

#[cfg(test)]
mod tests {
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
        let ago =
            |s: i64, h: f64| written((now - TimeDelta::seconds(s)).with_timezone(&Utc), now, h);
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
                age_hours: AGE_RELATIVE_HOURS,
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
            age_hours: AGE_RELATIVE_HOURS,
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
        assert_eq!(relative(at, now), "in 10 min");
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
            how: Some("after track".into()),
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
            age_hours: AGE_RELATIVE_HOURS,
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
            age_hours: AGE_RELATIVE_HOURS,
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
}
