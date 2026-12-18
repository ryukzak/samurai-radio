//! The programme as one chronological list: what played (dimmed), what is
//! on now, and the plan, computed from durations. A timed jingle
//! interrupts the music at its time (the music goes on under it); an
//! "after this track" jingle airs between this episode and the next. A
//! pause or a seek changes `now` and the position, so every planned time
//! below moves with it.

use std::collections::HashMap;

use chrono::{DateTime, Local, TimeDelta};

use crate::app::App;
use crate::jingles::{self, Jingle, Origin};
use crate::playlist;
use crate::schedule::{Entry, Schedule, When};
use crate::station::{OnAir, Past};
use crate::tui::clock;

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
    pub text: String,
    /// A second line (a jingle's first line of text).
    pub detail: Option<String>,
    /// The schedule entry this row plans, if any.
    pub entry: Option<u64>,
    /// The jingle (its key) this row airs or aired, if known.
    pub jingle: Option<String>,
    /// The episode (its index in the list) this row plays or played.
    pub episode: Option<usize>,
}

impl Row {
    fn new(time: Option<DateTime<Local>>, tone: Tone, text: impl Into<String>) -> Self {
        Self {
            time,
            tone,
            text: text.into(),
            detail: None,
            entry: None,
            jingle: None,
            episode: None,
        }
    }

    fn of_episode(mut self, index: Option<usize>) -> Self {
        self.episode = index;
        self
    }
}

pub struct Input<'a> {
    pub now: DateTime<Local>,
    pub history: &'a [Past],
    pub app: &'a App,
    pub on_air: Option<&'a OnAir>,
    /// "After this track" jingles are airing (the episode has ended).
    pub between: bool,
    pub schedule: &'a Schedule,
    pub jingles: &'a [Jingle],
    /// Script ids being voiced, with seconds so far.
    pub voicing: &'a HashMap<String, u64>,
    /// The automatic voice worker is running: text-only jingles are queued, not waiting for v.
    pub auto_voice: bool,
    /// How many episodes after this one to plan.
    pub episodes_ahead: usize,
}

/// The rows, and the index of the row that is on now.
pub struct Plan {
    pub rows: Vec<Row>,
    pub current: usize,
    /// When the next planned jingle airs, and its title.
    pub next_jingle: Option<(DateTime<Local>, String)>,
}

fn secs(d: f64) -> TimeDelta {
    TimeDelta::milliseconds((d.max(0.) * 1000.) as i64)
}

/// "voiced 0:11", "voicing 12 s", "in voice queue", "text only - press v".
pub fn voice_state(j: Option<&Jingle>, voicing: &HashMap<String, u64>, auto: bool) -> String {
    let Some(j) = j else {
        return "missing".into();
    };
    if let Some(d) = j.duration() {
        let lib = if j.origin == Origin::Library {
            " (library)"
        } else {
            ""
        };
        return format!("voiced {}{lib}", clock(d));
    }
    match voicing.get(&j.id) {
        Some(s) => format!("voicing {s} s"),
        None if auto => "in voice queue".into(),
        None => "text only - press v".into(),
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

fn jingle_row(at: DateTime<Local>, e: &Entry, input: &Input) -> Row {
    let j = input.jingles.iter().find(|j| j.key == e.jingle);
    let mut row = Row::new(
        Some(at),
        Tone::Jingle,
        format!(
            "♪ {} · {} · {} · {}",
            e.kind,
            e.title,
            e.said,
            voice_state(j, input.voicing, input.auto_voice)
        ),
    );
    row.detail = j
        .map(|j| j.first_line().to_string())
        .filter(|l| !l.is_empty());
    row.entry = Some(e.n);
    row.jingle = Some(e.jingle.clone());
    row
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
        rows.push(match p {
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
                let index = (*number > 0)
                    .then(|| app.episodes.iter().position(|e| e.number == *number))
                    .flatten();
                Row::new(
                    Some(*started),
                    Tone::Past,
                    format!("{num}{title} · played {}–{}", clock(*from), clock(*to)),
                )
                .of_episode(index)
            }
            Past::Jingle {
                at,
                id,
                kind,
                title,
                seconds,
                completed,
            } => {
                let mut r = Row::new(
                    Some(*at),
                    Tone::Past,
                    format!(
                        "♪ aired {kind} · {title} · {}{}",
                        clock(*seconds),
                        if *completed { "" } else { " (cut short)" }
                    ),
                );
                r.jingle = input
                    .jingles
                    .iter()
                    .find(|j| j.id == *id)
                    .map(|j| j.key.clone());
                r
            }
            Past::Pause { at, seconds } => Row::new(
                Some(*at),
                Tone::Past,
                format!("paused {}", minutes_text(*seconds)),
            ),
        });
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
    if input.between {
        let mut r = Row::new(Some(now), Tone::Now, "between tracks".to_string());
        if let Some(item) = input.on_air {
            r.text = format!("ON AIR ♪ {} · {}", item.kind, item.title);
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
            text.push_str(&format!("  ON AIR ♪ {} · {}", item.kind, item.title));
        }
        rows.push(Row::new(Some(now), Tone::Now, text).of_episode(Some(app.current)));
    }
    if let (Some(item), Some(row)) = (input.on_air, rows.last_mut()) {
        row.jingle = input
            .jingles
            .iter()
            .find(|j| j.id == item.id)
            .map(|j| j.key.clone());
    }

    // The plan.
    let mut timed: Vec<&Entry> = input.schedule.timed();
    let mut next_jingle: Option<(DateTime<Local>, String)> = None;
    let mut note_next = |at: DateTime<Local>, title: &str| {
        if next_jingle.as_ref().is_none_or(|(t, _)| at < *t) {
            next_jingle = Some((at, title.to_string()));
        }
    };
    let ep_end = if input.between { now } else { now + secs(left) };
    // Timed jingles inside this episode: the music goes on under them.
    let mut cursor = now;
    let in_episode = |rows: &mut Vec<Row>,
                      timed: &mut Vec<&Entry>,
                      start: DateTime<Local>,
                      start_pos: f64,
                      end: DateTime<Local>,
                      ep_number: u32,
                      ep_index: usize,
                      ep_length: f64,
                      cursor: &mut DateTime<Local>,
                      note: &mut dyn FnMut(DateTime<Local>, &str)| {
        while let Some(e) = timed.first().copied() {
            let When::At { at } = e.when else { break };
            let at = at.with_timezone(&Local).max(*cursor);
            if at >= end {
                break;
            }
            timed.remove(0);
            note(at, &e.title);
            rows.push(jingle_row(at, e, input));
            let j = input.jingles.iter().find(|j| j.key == e.jingle);
            let back = at + secs(length_of(j));
            *cursor = back;
            if back < end {
                let pos = start_pos + (back - start).num_milliseconds() as f64 / 1000.;
                rows.push(
                    Row::new(
                        Some(back),
                        Tone::Music,
                        format!(
                            "{}continues from {}, {} left",
                            number(ep_number),
                            clock(pos),
                            clock((ep_length - pos).max(0.))
                        ),
                    )
                    .of_episode(Some(ep_index)),
                );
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
    for e in input.schedule.after_track() {
        let j = input.jingles.iter().find(|j| j.key == e.jingle);
        note_next(cursor, &e.title);
        rows.push(jingle_row(cursor, e, input));
        cursor += secs(length_of(j));
    }
    // The next episodes.
    if !app.single_url {
        let mut index = app.current;
        for _ in 0..input.episodes_ahead {
            index = playlist::next_index(index, app.episodes.len());
            let e = &app.episodes[index];
            let length = e.duration_seconds.map(|d| d as f64);
            let start = cursor;
            rows.push(
                Row::new(
                    Some(start),
                    Tone::Episode,
                    format!(
                        "{}{}{}",
                        number(e.number),
                        e.title,
                        length
                            .map(|l| format!(" ({})", clock(l)))
                            .unwrap_or_default()
                    ),
                )
                .of_episode(Some(index)),
            );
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
    // Timed jingles past the plan.
    for e in timed {
        if let When::At { at } = e.when {
            let at = at.with_timezone(&Local).max(now);
            note_next(at, &e.title);
            rows.push(jingle_row(at, e, input));
        }
    }
    Plan {
        rows,
        current,
        next_jingle,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::episodes;
    use crate::mpv::Event;
    use crate::schedule::in_minutes;
    use chrono::Utc;

    fn texts(p: &Plan) -> Vec<String> {
        p.rows
            .iter()
            .map(|r| {
                format!(
                    "{} {}",
                    r.time
                        .map(|t| t.format("%H:%M").to_string())
                        .unwrap_or_default(),
                    r.text
                )
            })
            .collect()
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
        schedule.add(
            "script:x",
            "hand",
            "aside",
            in_minutes(10, now_utc),
            "in 10 min",
            now_utc,
        );
        let lib = Jingle {
            key: "lib:lib-weather-B".into(),
            origin: Origin::Library,
            id: "lib-weather-B".into(),
            kind: "station_id".into(),
            title: "weather".into(),
            text: "And now the weather.".into(),
            created: None,
            script: None,
            segment_json: None,
            ready: None,
        };
        let text_only = Jingle {
            key: "script:x".into(),
            origin: Origin::Script,
            id: "x".into(),
            title: "hand".into(),
            text: "Добрый вечер, ¡amigos!\nsecond line".into(),
            ..lib.clone()
        };
        let history = vec![Past::Pause {
            at: now - TimeDelta::minutes(5),
            seconds: 180.,
        }];
        let jingles = vec![lib, text_only];
        let voicing = HashMap::new();
        let input = Input {
            now,
            history: &history,
            app: &app,
            on_air: None,
            between: false,
            schedule: &schedule,
            jingles: &jingles,
            voicing: &voicing,
            auto_voice: false,
            episodes_ahead: 2,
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
            t[2].contains("♪ aside · hand · in 10 min · text only - press v"),
            "{t:?}"
        );
        assert_eq!(p.rows[2].detail.as_deref(), Some("Добрый вечер, ¡amigos!"));
        // 10 min in + about 3 s of jingle: 40:03 into the episode.
        assert!(
            t[3].contains("#80 continues from 40:03, 19:57 left"),
            "{t:?}"
        );
        assert!(
            t[4].contains("♪ station_id · weather · after this track · text only"),
            "{t:?}"
        );
        assert!(t[5].contains("#79 Artist 79 (1:01:19)"), "{t:?}");
        assert!(t[6].contains("#78 Artist 78 (1:01:18)"), "{t:?}");
        assert_eq!(t.len(), 7);
        let (at, title) = p.next_jingle.unwrap();
        assert_eq!(title, "hand");
        assert_eq!((at - now).num_minutes(), 10);
        // The episode starts after the jingle: 30 min left + 3 s.
        assert_eq!((p.rows[5].time.unwrap() - now).num_seconds(), 1803);
    }

    #[test]
    fn merge_news_placeholders_come_right_after_now() {
        let a = App::new(episodes(3), 0, String::new(), 100);
        let schedule = Schedule::default();
        let voicing = HashMap::new();
        let mut p = plan(&Input {
            now: Local::now(),
            history: &[],
            app: &a,
            on_air: None,
            between: false,
            schedule: &schedule,
            jingles: &[],
            voicing: &voicing,
            auto_voice: true,
            episodes_ahead: 1,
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
