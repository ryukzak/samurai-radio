//! The rundown of a day file as text (`radio-writer program rundown`, `program start`, the
//! demo): a plain-text cousin of the player's RUNDOWN (docs/rundown-design.md P7.4): the header,
//! the day ribbon (`─` music, `░` quiet, `█` meeting, `▲` now), daypart rules, meeting
//! brackets (the reminder above, the held rows inside, the welcome back as the `└` row) and
//! quiet rows.

use super::day::{Block, DayFile, Slot};
use super::program::{RunPart, Running};
use chrono::{DateTime, Duration, TimeZone, Timelike, Utc};

fn hm<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> String {
    t.with_timezone(tz)
        .naive_local()
        .format("%H:%M")
        .to_string()
}

pub fn what(s: &Slot) -> String {
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("meeting_before")) => "meeting reminder".into(),
        ("routine", Some("meeting_after")) => "welcome back".into(),
        ("routine", Some("time_check")) => "station id + time".into(),
        ("routine", Some("weather")) => "weather".into(),
        ("routine", Some("tease")) => "what's on later".into(),
        ("routine", Some("sign_on")) => "sign-on".into(),
        ("routine", Some("sign_off")) => "sign-off".into(),
        ("routine", Some(r)) => r.replace('_', " "),
        ("retro", _) => format!("retro ({})", s.label.as_deref().unwrap_or("end of day")),
        (_, _) if s.origin == "merge" => "merge news".into(),
        (k, _) => k.into(),
    }
}

fn state(s: &Slot) -> String {
    match (s.state.as_str(), s.reason.as_deref()) {
        ("skipped", Some(r @ ("meeting" | "quiet"))) => format!("held: {r}"),
        ("skipped" | "missed", Some(r)) => format!("{}: {r}", s.state),
        (st, _) => st.into(),
    }
}

fn block_title(b: &Block) -> String {
    match (&b.title, b.kind.as_str()) {
        (Some(t), _) => t.clone(),
        (None, "meeting") => "a meeting".into(),
        (None, _) => b.label.clone().unwrap_or_else(|| "quiet".into()),
    }
}

/// "news :30 · weather 15:00": a daypart's plan in a few words.
fn part_summary<Tz: TimeZone>(r: &Running, i: usize, tz: &Tz) -> String {
    let p = &r.parts[i];
    if p.quiet {
        return "quiet: music only".into();
    }
    let mut v = vec![];
    if !p.s.news_minutes.is_empty() {
        let m: Vec<String> =
            p.s.news_minutes
                .iter()
                .map(|m| format!(":{m:02}"))
                .collect();
        v.push(format!("news {}", m.join(" ")));
    }
    let weather: Vec<String> = r
        .all_slots(tz, None)
        .iter()
        .filter(|s| s.routine.as_deref() == Some("weather"))
        .filter_map(|s| s.at_utc())
        .filter(|a| p.from <= *a && *a < p.to)
        .map(|a| hm(tz, a))
        .collect();
    if !weather.is_empty() {
        v.push(format!("weather {}", weather.join(" ")));
    }
    if let Some(x) = p.retro_at {
        v.push(format!("retro {}", hm(tz, x)));
    }
    v.join(" · ")
}

/// The header line: "ON AIR: Workday · Afternoon · until 17:00", or the meeting in progress.
pub fn header<Tz: TimeZone>(
    day: &DayFile,
    r: Option<&Running>,
    now: DateTime<Utc>,
    tz: &Tz,
) -> String {
    if let Some(b) = day.blocks.iter().find(|b| {
        b.kind == "meeting"
            && b.live()
            && b.start().is_some_and(|s| s <= now)
            && b.end().is_some_and(|e| now < e)
    }) {
        return format!(
            "■ MEETING {} · silent until {}",
            block_title(b),
            hm(tz, b.end().unwrap_or(now))
        );
    }
    match (r, &day.program) {
        (Some(r), Some(dp)) if dp.on_air(now) => match r.part_at(now) {
            Some(RunPart {
                name: Some(n), to, ..
            }) => format!("ON AIR: {} · {n} · until {}", r.prog.name, hm(tz, *to)),
            _ => format!("ON AIR: {} · until {}", r.prog.name, hm(tz, r.end())),
        },
        (_, Some(dp)) if dp.started().is_some_and(|s| now < s) => format!(
            "NEXT: {} at {}",
            dp.name,
            hm(tz, dp.started().unwrap_or(now))
        ),
        (_, Some(dp)) if dp.stopped().is_some() => format!(
            "OFF AIR: {} stopped at {}",
            dp.name,
            hm(tz, dp.stopped().unwrap_or(now))
        ),
        (_, Some(dp)) => format!("OFF AIR: {} is over", dp.name),
        _ => "ON AIR · the [schedule] clock (no program)".into(),
    }
}

/// The day ribbon, one character per 5 minutes from the program's start to its end, and a
/// line of hour ticks under it.
pub fn ribbon<Tz: TimeZone>(
    day: &DayFile,
    r: &Running,
    now: DateTime<Utc>,
    tz: &Tz,
) -> (String, String) {
    let (s, e) = (r.started_at, r.ends_at);
    let step = Duration::minutes(5);
    let mut line = String::new();
    let mut ticks = String::new();
    let mut t = s;
    let mut col = 0usize;
    while t < e {
        let mid = t + Duration::seconds(150);
        let inb = |kind: &str| {
            day.blocks.iter().any(|b| {
                b.kind == kind
                    && b.state != "cancelled"
                    && b.start().is_some_and(|x| x <= mid)
                    && b.end().is_some_and(|x| mid < x)
            })
        };
        let c = if now >= t && now < t + step {
            '▲'
        } else if inb("meeting") {
            '█'
        } else if inb("quiet") {
            '░'
        } else {
            '─'
        };
        line.push(c);
        let l = t.with_timezone(tz).naive_local();
        if l.minute() < 5 && ticks.chars().count() <= col {
            while ticks.chars().count() < col {
                ticks.push(' ');
            }
            ticks.push_str(&format!("{:02}", l.hour()));
        }
        col += 1;
        t += step;
    }
    (line, ticks)
}

/// The whole rundown.
pub fn render<Tz: TimeZone>(
    day: &DayFile,
    r: Option<&Running>,
    now: DateTime<Utc>,
    tz: &Tz,
) -> String {
    render_cast(day, r, now, tz, None)
}

/// Cast: the speaker column of a row (docs/cast-design.md 9.1): the call name, "Han+Gog" for
/// a duet, `•` pinned, `→` before a hand-off target and after its source, `·` no speaker.
pub fn speaker_col(day: &DayFile, s: &Slot, cast: Option<&crate::cast::Station>) -> String {
    let call = |id: &str| -> String {
        cast.and_then(|c| c.speaker(id))
            .map(|x| x.call.clone())
            .unwrap_or_else(|| {
                let mut c = id.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            })
    };
    let Some(sp) = s.speaker.as_deref() else {
        return "·".into();
    };
    let name = match s.cohost.as_deref() {
        Some(co) => {
            let short = |x: String| x.chars().take(3).collect::<String>();
            format!("{}+{}", short(call(sp)), short(call(co)))
        }
        None => call(sp),
    };
    let into = day
        .slots
        .iter()
        .any(|a| a.handoff_to.as_deref() == Some(&s.id));
    format!(
        "{}{}{}{}",
        if into { "→ " } else { "" },
        if s.speaker_pinned == Some(true) {
            "•"
        } else {
            ""
        },
        name,
        if s.handoff_to.is_some() { " →" } else { "" }
    )
}

/// [`render`] with the cast's names (a speaker column when the day has speakers).
pub fn render_cast<Tz: TimeZone>(
    day: &DayFile,
    r: Option<&Running>,
    now: DateTime<Utc>,
    tz: &Tz,
    cast: Option<&crate::cast::Station>,
) -> String {
    let with_cast = day.slots.iter().any(|s| s.speaker.is_some());
    let mut o = String::new();
    let date = chrono::NaiveDate::parse_from_str(&day.date, "%Y-%m-%d")
        .map(|d| d.format("%a %-d %b").to_string())
        .unwrap_or_else(|_| day.date.clone());
    match r {
        Some(r) => {
            let stop = r
                .stopped_at
                .map(|x| format!(" (stopped {})", hm(tz, x)))
                .unwrap_or_default();
            o.push_str(&format!(
                "RUNDOWN · {date} · {} {}–{}{stop} · talk cap {} min/h · {}\n",
                r.prog.name,
                hm(tz, r.started_at),
                hm(tz, r.ends_at),
                r.prog.base.talk_cap_min_per_hour,
                r.prog.mode.as_deref().unwrap_or("mode kept").to_uppercase()
            ));
        }
        None => o.push_str(&format!("RUNDOWN · {date} · [schedule] clock\n")),
    }
    o.push_str(&header(day, r, now, tz));
    o.push('\n');
    if let Some(r) = r {
        let (line, ticks) = ribbon(day, r, now, tz);
        o.push_str(&format!("  {line}\n  {ticks}\n"));
    }
    o.push('\n');
    // (time, order, id, text): order 0 = daypart rule, 1 = block header, 2 = row, 3 = footer.
    let mut rows: Vec<(DateTime<Utc>, u8, String, String)> = vec![];
    if let Some(r) = r {
        for (i, p) in r.parts.iter().enumerate() {
            if let Some(n) = &p.name {
                let sum = part_summary(r, i, tz);
                let sum = if sum.is_empty() {
                    String::new()
                } else {
                    format!(" · {sum}")
                };
                rows.push((
                    p.from,
                    0,
                    String::new(),
                    format!("── {n} {}–{}{sum} ──", hm(tz, p.from), hm(tz, p.to)),
                ));
            }
        }
    }
    let meeting = |id: &Option<String>| -> Option<&Block> {
        id.as_deref()
            .and_then(|i| day.block(i))
            .filter(|b| b.kind == "meeting")
    };
    for b in &day.blocks {
        let (Some(bs), Some(be)) = (b.start(), b.end()) else {
            continue;
        };
        let span = format!("{}–{}", hm(tz, bs), hm(tz, be));
        match (b.kind.as_str(), b.state.as_str()) {
            (_, "cancelled") => rows.push((
                bs,
                1,
                b.id.clone(),
                format!(
                    "✕ {span} {} {} · cancelled",
                    b.kind.to_uppercase(),
                    block_title(b)
                ),
            )),
            ("meeting", st) => {
                rows.push((
                    bs,
                    1,
                    b.id.clone(),
                    format!("┌ {span} MEETING {} · silence · {st}", block_title(b)),
                ));
                let has_after = day.slots.iter().any(|s| {
                    s.block_id.as_deref() == Some(&b.id)
                        && s.routine.as_deref() == Some("meeting_after")
                });
                if !has_after {
                    rows.push((
                        be,
                        3,
                        b.id.clone(),
                        format!("└ {} end of the silence", hm(tz, be)),
                    ));
                }
            }
            (_, st) => rows.push((
                bs,
                1,
                b.id.clone(),
                format!("░ {span} QUIET {} · music only · {st}", block_title(b)),
            )),
        }
    }
    for s in &day.slots {
        let Some(at) = s.at_utc() else { continue };
        let lead = match (meeting(&s.block_id), s.routine.as_deref()) {
            (Some(_), Some("meeting_after")) => "└ ",
            (Some(_), Some("meeting_before")) => "  ",
            (Some(b), _) if b.state != "cancelled" => "│ ",
            _ => "  ",
        };
        let extra = if s.state == "skipped" || s.state == "missed" {
            s.note.clone().or_else(|| s.headline.clone())
        } else {
            s.headline.clone().or_else(|| s.note.clone())
        };
        let extra = extra
            .map(|x| format!("  {}", crate::util::truncate(&x, 60)))
            .unwrap_or_default();
        let lock = if s.locked { " [locked]" } else { "" };
        let who = if with_cast {
            let c = speaker_col(day, s, cast);
            let pad = 13usize.saturating_sub(c.chars().count());
            format!("{c}{} ", " ".repeat(pad))
        } else {
            String::new()
        };
        rows.push((
            at,
            2,
            s.id.clone(),
            format!(
                "{lead}{}  {:<20} {who}{:<22}{extra}{lock}",
                hm(tz, at),
                what(s),
                state(s)
            ),
        ));
    }
    // Before the program: one line (the [schedule] clock's earlier slots).
    if let Some(r) = r {
        let n = rows
            .iter()
            .filter(|x| x.1 == 2 && x.0 < r.started_at)
            .count();
        if n > 0 {
            rows.retain(|x| !(x.1 == 2 && x.0 < r.started_at));
            rows.push((
                r.started_at - Duration::seconds(1),
                2,
                String::new(),
                format!("  … {n} earlier slot(s), before the program"),
            ));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    for (_, _, _, t) in rows {
        o.push_str(t.trim_end());
        o.push('\n');
    }
    o
}
