//! [`plan`]: the past, the row on now, then the plan from durations.

use super::*;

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
            let j = crate::jingles::find_in(input.jingles, &e.jingle);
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
            how.map(|h| h.as_str().to_string())
        }
        _ => None,
    });
    how.unwrap_or_else(|| "aired".into())
}

/// Plans the timeline: the past, the row on now, then the plan.
pub fn plan(input: &Input) -> Plan {
    let mut rows = past_rows(input);
    // Oldest first (an episode is noted when it ends, after the jingles
    // that aired during it).
    rows.sort_by_key(|r| r.time);
    let current = rows.len();
    rows.push(now_row(input));
    let (timed, after, mut before_ep) = split_items(input);
    let mut p = Planner {
        input,
        rows,
        timed,
        next_jingle: None,
    };
    let app = input.app;
    let now = input.now;
    let position = app.position;
    let duration = app.duration.unwrap_or(position).max(position);
    // Estimated times are whole seconds (the position wobbles by
    // milliseconds between redraws).
    let ep_end = if input.between {
        now
    } else {
        whole_second(now + secs(duration - position))
    };
    // Timed jingles inside this episode: the music goes on under them.
    if !input.between {
        p.in_episode(
            Stretch {
                start: now,
                start_pos: position,
                end: ep_end,
                number: app.episode().number,
                index: app.current,
                length: duration,
            },
            now,
        );
    }
    // After this track.
    let mut cursor = ep_end;
    for item in after {
        let length = p.push_item(cursor, item);
        // Estimated times are whole seconds.
        cursor = whole_second(cursor + secs(length));
    }
    let next_episode = p.next_episodes(&mut before_ep, &mut cursor);
    p.leftovers(before_ep, cursor);
    let Planner {
        mut rows,
        next_jingle,
        ..
    } = p;
    set_ids(&mut rows);
    Plan {
        rows,
        current,
        next_jingle,
        next_episode,
    }
}

/// "#78 " (nothing for an unnumbered episode).
fn ep_number(n: u32) -> String {
    if n > 0 {
        format!("#{n} ")
    } else {
        String::new()
    }
}

/// What played, dimmed: the music from the player's history and every
/// jingle airing from `aired/` (this run and earlier ones). Unsorted.
fn past_rows(input: &Input) -> Vec<Row> {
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
                let title = label.split_once(": ").map_or(label.as_str(), |(_, t)| t);
                let mut r = Row::new(
                    Some(*started),
                    Tone::Past,
                    format!(
                        "{}{title} · played {}–{}",
                        ep_number(*number),
                        clock(*from),
                        clock(*to)
                    ),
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
    rows.extend(input.aired.iter().map(|a| aired_row(a, input)));
    rows
}

/// A jingle airing: the first words of what was said, and how it aired.
fn aired_row(a: &AiredRec, input: &Input) -> Row {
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
            crate::timefmt::hms(a.aired_at),
            how_aired(a, input.history)
        ),
        a.transcript.clone(),
    ));
    r
}

/// The badge of what is on air: its kind, or PREVIEW before it is ready.
fn on_air_badge(item: &OnAir) -> String {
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
}

/// The row on now: the episode and its position (or "between tracks"),
/// with what is on air.
fn now_row(input: &Input) -> Row {
    let app = input.app;
    let now = input.now;
    let mut r = if input.between {
        let mut r = Row::new(Some(now), Tone::Now, "between tracks".to_string());
        if let Some(item) = input.on_air {
            r.text = format!("ON AIR ♪ {} · {}", on_air_badge(item), item.title);
        }
        r
    } else {
        let ep = app.episode();
        let position = app.position;
        let duration = app.duration.unwrap_or(position).max(position);
        let state = match &app.state {
            crate::app::State::Error(_) => "ERROR".to_string(),
            s => s.label(),
        };
        let mut text = format!(
            "{}{} · {state} {} / {}",
            ep_number(ep.number),
            ep.title,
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
        r
    };
    if let Some(item) = input.on_air {
        r.jingle = input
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
    r
}

/// The planned items (schedule entries and jingles being written), split:
/// timed ones in time order; those between this track and the next ("after
/// this track", a slot before the next episode, and one before this
/// episode: skipped past, it airs at this track's end, as the station
/// does); those before a later episode.
fn split_items<'a>(input: &Input<'a>) -> (Vec<Item<'a>>, Vec<Item<'a>>, Vec<Item<'a>>) {
    let app = input.app;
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
    let next_url = (!app.single_url && !app.episodes.is_empty()).then(|| {
        app.episodes[playlist::next_index(app.current, app.episodes.len())]
            .url
            .clone()
    });
    let this_url = app.episode().url.clone();
    let between = |url: &str| url == this_url || next_url.as_deref() == Some(url);
    let after: Vec<Item> = items
        .iter()
        .copied()
        .filter(|i| match i.when() {
            When::AfterTrack => true,
            When::BeforeEpisode { url, .. } => between(url),
            When::At { .. } => false,
        })
        .collect();
    let before_ep: Vec<Item> = items
        .iter()
        .copied()
        .filter(|i| matches!(i.when(), When::BeforeEpisode { url, .. } if !between(url)))
        .collect();
    (timed, after, before_ep)
}

/// A stretch of an episode on the plan, for the timed jingles inside it.
struct Stretch {
    start: DateTime<Local>,
    /// The position at `start`.
    start_pos: f64,
    end: DateTime<Local>,
    number: u32,
    /// The episode's index in the list.
    index: usize,
    length: f64,
}

/// The plan being built.
struct Planner<'a, 'i> {
    input: &'i Input<'a>,
    rows: Vec<Row>,
    /// Timed items not placed yet, in time order.
    timed: Vec<Item<'a>>,
    /// When the next planned jingle airs, its badge and title.
    next_jingle: Option<(DateTime<Local>, String, String)>,
}

impl<'a> Planner<'a, '_> {
    fn note_next(&mut self, at: DateTime<Local>, badge: &str, title: &str) {
        if self.next_jingle.as_ref().is_none_or(|(t, _, _)| at < *t) {
            self.next_jingle = Some((at, badge.to_string(), title.to_string()));
        }
    }

    /// Plans `item` at `at` (noted as the next jingle if it is the
    /// earliest). Returns how long it takes.
    fn push_item(&mut self, at: DateTime<Local>, item: Item<'a>) -> f64 {
        let (row, length, badge) = item_row(at, item, self.input);
        self.note_next(at, &badge, &item_title(item));
        self.rows.push(row);
        length
    }

    /// The timed jingles inside a stretch of an episode, from `cursor`
    /// on: the music goes on under them ("#78 continues from 12:00").
    fn in_episode(&mut self, s: Stretch, mut cursor: DateTime<Local>) {
        while let Some(item) = self.timed.first().copied() {
            let When::At { at } = item.when() else { break };
            let at = at.with_timezone(&Local).max(cursor);
            // A jingle at a track boundary stays before the next track:
            // the estimated boundary wobbles by a second or so between
            // redraws, and it must not swap places with the track's row.
            if at >= s.end + BOUNDARY_SLACK {
                break;
            }
            let at = at.min(s.end);
            self.timed.remove(0);
            let length = self.push_item(at, item);
            let back = at + secs(length);
            cursor = back;
            if back < s.end {
                let pos = s.start_pos + (back - s.start).num_milliseconds() as f64 / 1000.;
                let mut r = Row::new(
                    Some(whole_second(back)),
                    Tone::Music,
                    format!(
                        "{}continues from {}, {} left",
                        ep_number(s.number),
                        clock(pos),
                        clock((s.length - pos).max(0.))
                    ),
                );
                r.slot = Some(When::At {
                    at: back.with_timezone(&chrono::Utc),
                });
                r.episode = Some(s.index);
                self.rows.push(r);
            }
        }
    }

    /// The next episodes from `cursor`, each after the jingles placed
    /// before it (taken from `before_ep`), with the timed jingles inside
    /// it. Returns when the first one starts, and its label.
    fn next_episodes(
        &mut self,
        before_ep: &mut Vec<Item<'a>>,
        cursor: &mut DateTime<Local>,
    ) -> Option<(DateTime<Local>, String)> {
        let app = self.input.app;
        let mut next_episode = None;
        if app.single_url {
            return None;
        }
        let mut index = app.current;
        for k in 0..self.input.episodes_ahead {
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
                    let length = self.push_item(*cursor, item);
                    *cursor = whole_second(*cursor + secs(length));
                }
            }
            let start = *cursor;
            let label = format!("{}{}", ep_number(e.number), e.title);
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
            self.rows.push(r);
            let Some(length) = length else { break };
            let end = start + secs(length);
            self.in_episode(
                Stretch {
                    start,
                    start_pos: 0.,
                    end,
                    number: e.number,
                    index,
                    length,
                },
                start,
            );
            *cursor = end;
        }
        next_episode
    }

    /// What is left past the plan: jingles before a later episode (last,
    /// untimed), then the timed jingles.
    fn leftovers(&mut self, before_ep: Vec<Item<'a>>, cursor: DateTime<Local>) {
        for item in before_ep {
            let (mut row, _, _) = item_row(cursor, item, self.input);
            row.time = None;
            if let When::BeforeEpisode { label, .. } = item.when() {
                row.text.push_str(&format!(" · before {label}"));
            }
            self.rows.push(row);
        }
        let now = self.input.now;
        for item in std::mem::take(&mut self.timed) {
            if let When::At { at } = item.when() {
                let at = at.with_timezone(&Local).max(now);
                self.push_item(at, item);
            }
        }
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
