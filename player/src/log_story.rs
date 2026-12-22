//! The LOG as one story, in time order: the player's own lines (the
//! noisiest rewritten, pure noise left out; the file keeps them whole),
//! the writer's (its `plan --json-progress` events, as they arrive) and
//! the voice's ([`crate::voice_tail`]). Script and slot ids stay raw here;
//! the panel names them as the rundown does.

use chrono::{DateTime, Local};
use serde_json::Value;

use crate::cast::Cast;
use crate::slots::Slot;
use crate::station::Station;
use crate::station_log::Source;

/// What the panel's border buttons let through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Only(Source),
}

impl Filter {
    pub const ALL: [Filter; 4] = [
        Filter::All,
        Filter::Only(Source::Player),
        Filter::Only(Source::Writer),
        Filter::Only(Source::Voice),
    ];

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::Only(s) => s.as_str(),
        }
    }

    pub fn lets(self, s: Source) -> bool {
        self == Filter::All || self == Filter::Only(s)
    }
}

/// One line of the story.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub at: DateTime<Local>,
    pub source: Source,
    pub text: String,
}

/// The story's lines through `filter`, newest first.
pub fn rows_rev(station: &Station, filter: Filter) -> impl Iterator<Item = Row> + '_ {
    let slots = station.slots.as_ref().map(|d| d.slots()).unwrap_or(&[]);
    let cast = station.cast();
    let mut player = station
        .log_lines
        .iter()
        .rev()
        .filter(move |_| filter.lets(Source::Player))
        .filter_map(move |(at, t)| {
            Some(Row {
                at: *at,
                source: Source::Player,
                text: player_story(t, slots, cast)?,
            })
        })
        .peekable();
    let mut other = station
        .track_lines
        .iter()
        .rev()
        .filter(move |(_, s, _)| filter.lets(*s))
        .map(|(at, s, t)| Row {
            at: *at,
            source: *s,
            text: t.clone(),
        })
        .peekable();
    std::iter::from_fn(move || match (player.peek(), other.peek()) {
        (Some(p), Some(o)) if o.at > p.at => other.next(),
        (Some(_), _) => player.next(),
        (None, _) => other.next(),
    })
}

/// How many lines the story has through `filter`.
pub fn count(station: &Station, filter: Filter) -> usize {
    rows_rev(station, filter).count()
}

/// "0:40": seconds as minutes and seconds.
fn m_ss(s: f64) -> String {
    let s = s.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// A slot by its time and badge ("12:55", "ROUTINE·meeting_before").
fn slot_at<'a>(slots: &'a [Slot], hm: &str, badge: &str) -> Option<&'a Slot> {
    slots
        .iter()
        .find(|s| crate::timefmt::hm(s.at) == hm && s.badge() == badge)
}

/// A slot by its id or its script's ("slot-<id>", "slot-<id>-r2").
fn slot_of<'a>(slots: &'a [Slot], id: &str) -> Option<&'a Slot> {
    slots.iter().find(|s| {
        s.id == id
            || s.script_id.as_deref() == Some(id)
            || id.strip_prefix("slot-") == Some(s.id.as_str())
    })
}

/// "12:55 BREAKING" for "12:55" + its badge (the rundown's name when the
/// slot is today's).
fn name_at(slots: &[Slot], hm: &str, badge: &str) -> String {
    match slot_at(slots, hm, badge) {
        Some(s) => crate::studio_view::slot_name(s),
        None => format!("{hm} {}", badge.split('·').next().unwrap_or(badge)),
    }
}

/// A player line as the story tells it: None for noise (and for what the
/// writer's or the voice's own lines tell better).
pub fn player_story(text: &str, slots: &[Slot], cast: &Cast) -> Option<String> {
    const NOISE: [&str; 2] = ["break-in for ", "static tail"];
    if NOISE.iter().any(|n| text.starts_with(n)) {
        return None;
    }
    // The writer's job as the player saw it start and end: the writer's
    // lines tell it (its failures stay).
    if let Some(rest) = text.strip_prefix("fill ") {
        let (_, what) = rest.split_once(": ").unwrap_or(("", rest));
        let what = what
            .strip_prefix("fill ")
            .map_or(what, |w| w.split_once(": ").map_or(w, |(_, x)| x));
        if what == "the writer is on it"
            || what.starts_with("wrote ")
            || what.starts_with("no new script")
        {
            return None;
        }
    }
    if let Some(rest) = text.strip_prefix("ON AIR: ") {
        let id = rest.split_once(' ').map_or(rest, |(_, id)| id);
        let Some(s) = slot_of(slots, id) else {
            return Some(format!("▶ {id} on air"));
        };
        let mut out = format!("▶ {} on air", crate::studio_view::slot_name(s));
        if let Some(sp) = &s.speaker {
            out.push_str(&format!(" · {}", cast.call(sp)));
            if let Some(co) = &s.cohost {
                out.push_str(&format!(" & {}", cast.call(co)));
            }
        }
        if let Some(secs) = s.seconds.filter(|x| *x > 0.) {
            out.push_str(&format!(" · {}", m_ss(secs)));
        }
        return Some(out);
    }
    if let Some(id) = text.strip_prefix("aired ")
        && !id.contains(' ')
    {
        return Some(format!("{id} aired"));
    }
    // "slot 12:55 BREAKING: writing · …" and "slot 12:55 NEWS armed: slot 12:55".
    if let Some(rest) = text.strip_prefix("slot ")
        && rest.len() > 6
        && rest.as_bytes()[2] == b':'
        && rest.as_bytes()[5] == b' '
        && rest[..5].bytes().filter(u8::is_ascii_digit).count() == 4
    {
        let (hm, rest) = rest.split_at(5);
        let rest = &rest[1..];
        if let Some((badge, said)) = rest.split_once(" armed: ") {
            let name = name_at(slots, hm, badge);
            let when = match said.strip_prefix("slot: ") {
                Some(w) => w.trim_start_matches("at ").to_string(),
                None => format!("at {}", said.trim_start_matches("slot ")),
            };
            let when = if when.starts_with("at ")
                || when.starts_with("after ")
                || when.starts_with("before ")
            {
                when
            } else {
                format!("at {when}")
            };
            return Some(format!("{name} ready, airs {when}"));
        }
        if let Some((badge, summary)) = rest.split_once(": ") {
            let word = summary.split([' ', ':']).next().unwrap_or("");
            // The writer and the voice tell these; "aired" has its own line.
            if matches!(word, "planned" | "writing" | "voicing" | "ready" | "aired") {
                return None;
            }
            return Some(format!("{} {summary}", name_at(slots, hm, badge)));
        }
    }
    Some(text.to_string())
}

/// The first line of `s`, at most `n` characters.
fn short(s: &str, n: usize) -> String {
    let first = s.lines().next().unwrap_or("").trim();
    if first.chars().count() > n {
        let mut t: String = first.chars().take(n - 1).collect();
        t.push('…');
        t
    } else {
        first.to_string()
    }
}

/// One writer progress event (`radio-writer plan --json-progress`) as a
/// story line, or None (start, done: the player's job line tells those).
pub fn writer_story(v: &Value) -> Option<String> {
    let s = |k: &str| v[k].as_str().filter(|x| !x.is_empty());
    match v["event"].as_str()? {
        "slot" => {
            let id = s("id")?;
            if let Some(why) = s("wait") {
                return Some(format!("{id}: waits · {}", short(why, 80)));
            }
            let mut out = match s("state") {
                Some("planned") => format!("{id}: planned"),
                Some("writing") => format!("{id}: writing"),
                Some("voicing") => {
                    let mut t = format!("{id}: written");
                    match s("words") {
                        Some("local") => t.push_str(" (local model)"),
                        Some("claude") => t.push_str(" (Claude)"),
                        Some("template") => t.push_str(" (template)"),
                        _ => {}
                    }
                    if let Some(h) = s("headline") {
                        t.push_str(&format!(" · \"{}\"", short(h, 60)));
                    }
                    if let Some(f) = s("fallback_reason") {
                        t.push_str(&format!(" · {}", short(f, 60)));
                    }
                    t
                }
                Some("skipped") => {
                    let mut t = format!("{id}: skipped");
                    if let Some(r) = s("reason") {
                        t.push_str(&format!(" · {}", r.replace('_', " ")));
                    }
                    t
                }
                Some(other) => format!("{id}: {other}"),
                None => format!("{id}:"),
            };
            if let Some(n) = s("note") {
                out.push_str(&format!(" · {}", short(n, 80)));
            }
            Some(out)
        }
        "error" => Some(format!(
            "error · {}",
            short(s("message").unwrap_or("no reason given"), 100)
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writer_events_are_story_lines() {
        let id = "20261222-1255-user-9";
        let got: Vec<Option<String>> = [
            json!({"v":1,"event":"start","date":"2026-12-22","slots":3}),
            json!({"v":1,"event":"slot","id":id,"state":"planned","headline":"breaking news: …"}),
            json!({"v":1,"event":"slot","id":id,"state":"writing","headline":"x"}),
            json!({"v":1,"event":"slot","id":id,"state":"voicing","script_id":"slot-x","headline":"Radio player now unified","words":"local","fallback_reason":null,"note":null}),
            json!({"v":1,"event":"slot","id":id,"state":"skipped","reason":"talk_cap","note":"cancelled"}),
            json!({"v":1,"event":"slot","id":id,"state":"planned","wait":"sources not ready"}),
            json!({"v":1,"event":"error","code":"busy","message":"already planning"}),
            json!({"v":1,"event":"done","filled":1}),
        ]
        .iter()
        .map(writer_story)
        .collect();
        let want = [
            None,
            Some(format!("{id}: planned")),
            Some(format!("{id}: writing")),
            Some(format!(
                "{id}: written (local model) · \"Radio player now unified\""
            )),
            Some(format!("{id}: skipped · talk cap · cancelled")),
            Some(format!("{id}: waits · sources not ready")),
            Some("error · already planning".into()),
            None,
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn noisy_player_lines_are_rewritten_or_left_out() {
        let cast = Cast::builtin();
        let story = |t: &str| player_story(t, &[], &cast);
        assert_eq!(story("break-in for slot-20261222-1255-user-9"), None);
        assert_eq!(story("static tail, music coming back"), None);
        assert_eq!(
            story("fill 20261222-1255-user-9: the writer is on it"),
            None
        );
        assert_eq!(
            story("fill 20261222-1255-user-9: fill 20261222-1255-user-9: wrote slot-x (11 s)"),
            None
        );
        assert_eq!(
            story("fill 20261222-1255-user-9: writer: cannot run").as_deref(),
            Some("fill 20261222-1255-user-9: writer: cannot run"),
            "failures stay"
        );
        assert_eq!(
            story("slot 12:55 BREAKING: writing · breaking news: …"),
            None
        );
        assert_eq!(
            story("slot 12:55 ROUTINE·meeting_before armed: slot 12:55").as_deref(),
            Some("12:55 ROUTINE ready, airs at 12:55")
        );
        assert_eq!(
            story("slot 12:40 NEWS armed: slot: after this track").as_deref(),
            Some("12:40 NEWS ready, airs after this track")
        );
        assert_eq!(
            story("slot 12:40 NEWS: missed: late").as_deref(),
            Some("12:40 NEWS missed: late")
        );
        assert_eq!(
            story("ON AIR: breaking slot-20261222-1255-user-9").as_deref(),
            Some("▶ slot-20261222-1255-user-9 on air")
        );
        assert_eq!(
            story("aired slot-20261222-1255-user-9").as_deref(),
            Some("slot-20261222-1255-user-9 aired")
        );
        assert_eq!(story("music back").as_deref(), Some("music back"));
    }
}
