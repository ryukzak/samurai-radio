//! Cast on the rundown (docs/cast-design.md sections 4 and 6): who reads each slot, when a
//! jingle may pass the microphone, the take, and the rundown block of the prompt.
//!
//! - [`assign`]: the assignment pass over a day file (every `plan` run, no LLM): `speaker`
//!   (and `cohost` for duets) on every talk slot whose speaker is not final. Modes `one`,
//!   `alternate`, `by_daypart`, `random` ([`drawn`]) from the day file's `program` (resolved by [`resolve_program`]),
//!   else the station's `[station] hosts`.
//! - [`handoff`]: the six rules of 6.1 for "slot A ends by passing to slot B".
//! - [`take_from`]: B opens by thanking A (6.2).
//! - [`context`]: the RUNDOWN block of the prompt (4.3).

use super::day::{self, DayFile, Slot};
use super::program::Running;
use crate::cast::{Speaker, Station};
use chrono::{DateTime, Duration, TimeZone, Utc};

/// Will it air talk: not skipped (held by a block is skipped) and not missed.
pub fn is_talk(s: &Slot) -> bool {
    !matches!(s.state.as_str(), day::SKIPPED | day::MISSED)
}

/// Its script is written (or being written), or it aired.
pub fn written(s: &Slot) -> bool {
    matches!(
        s.state.as_str(),
        day::WRITING | day::VOICING | day::READY | day::AIRED
    )
}

/// The speaker no longer changes by itself: written, aired, pinned, or named by a written
/// hand-off.
pub fn is_final(d: &DayFile, s: &Slot) -> bool {
    written(s)
        || s.speaker_pinned == Some(true)
        || d.slots
            .iter()
            .any(|a| a.handoff_to.as_deref() == Some(&s.id) && written(a))
}

/// The duet occasion of a slot, if any (`roundup`: the caller knows the news style).
pub fn occasion(s: &Slot, roundup: bool) -> Option<&'static str> {
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("sign_on")) => Some("sign_on"),
        ("routine", Some("sign_off")) => Some("sign_off"),
        ("retro", _) => Some("retro"),
        ("news", _) if roundup && s.source_ids.len() >= 3 => Some("roundup"),
        _ => None,
    }
}

/// The day file's `program` gets the resolved `hosts` / `host` and each daypart's `hosts`
/// (`host_override`, the user's host for this run: hosts = one with it).
pub fn resolve_program(d: &mut DayFile, r: &Running) {
    let Some(p) = d.program.as_mut() else { return };
    if p.name != r.prog.name {
        return;
    }
    p.hosts = Some(r.prog.hosts.clone());
    p.host = r.prog.base.host.clone();
    for dp in p.dayparts.iter_mut() {
        if let Some(rp) = r.parts.iter().find(|x| x.name.as_deref() == Some(&dp.name)) {
            dp.host = rp.s.host.clone();
            dp.hosts = if r.prog.hosts == "by_daypart" {
                rp.s.hosts.clone()
            } else {
                None
            };
        }
    }
    // The user's host for the rest of the run (the player's picker): one host, theirs; or
    // `random`: the run's random draw (the host stays the program's).
    match p.host_override.clone() {
        Some(h) if h == RANDOM => p.hosts = Some(RANDOM.into()),
        Some(h) => {
            p.hosts = Some("one".into());
            p.host = Some(h);
        }
        None => {}
    }
}

/// The hosts mode (and `host_override` value) of the random draw.
pub const RANDOM: &str = "random";

/// hosts = random: the speaker of slot `id` in the run `run` (program name + started_at, and
/// the daypart): a hash, so the same run always draws the same sequence and a re-plan never
/// reshuffles it, while another run draws anew. Any order: one host may read many in a row.
pub fn drawn<'a>(st: &'a Station, run: &str, id: &str) -> &'a Speaker {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(format!("random-host:{run}:{id}").as_bytes());
    let n = u64::from_be_bytes(h[..8].try_into().expect("8 bytes"));
    &st.speakers[(n % st.speakers.len() as u64) as usize]
}

/// (hosts mode, host id, the run key: a new key resets the turns and seeds the random draw).
fn mode_at(d: &DayFile, st: &Station, s: &Slot) -> (String, String, String) {
    let known = |h: &Option<String>| {
        h.as_deref()
            .and_then(|h| st.speaker(h))
            .map(|s| s.id.clone())
    };
    let at = s.at_utc();
    if let (Some(p), Some(at), Some(_)) = (&d.program, at, &s.program)
        && p.started().is_some_and(|x| x <= at)
        && p.effective_end().is_some_and(|e| at <= e)
    {
        let ph = known(&p.host).unwrap_or_else(|| st.host().id.clone());
        // The run: a restarted program draws its random hosts anew.
        let run = format!("program:{}@{}", p.name, p.started_at);
        return match p.hosts.as_deref().unwrap_or("one") {
            "by_daypart" => {
                let dp = p.dayparts.iter().find(|x| {
                    day::parse(&x.from).is_some_and(|f| f <= at)
                        && day::parse(&x.to).is_some_and(|t| at < t)
                });
                match dp {
                    Some(x) if known(&x.host).is_some() => (
                        x.hosts.clone().unwrap_or_else(|| "one".into()),
                        known(&x.host).unwrap_or_default(),
                        format!("{run}:{}", x.name),
                    ),
                    Some(x) => ("one".into(), ph, format!("{run}:{}", x.name)),
                    None => ("one".into(), ph, run),
                }
            }
            m @ ("alternate" | RANDOM) => (m.into(), ph, run),
            _ => ("one".into(), ph, run),
        };
    }
    (st.hosts.clone(), st.host().id.clone(), "station".into())
}

/// Old default ids in a day file (`buster`, `viola`: [`crate::cast::LEGACY_IDS`]) become the
/// cast's ids (`kenta`, `kaede`): slot `speaker` / `cohost`, the program's and its dayparts'
/// `host`. Ids the cast does not know stay as they are. Returns whether anything changed.
pub fn canon_ids(d: &mut DayFile, st: &Station) -> bool {
    let mut changed = false;
    let mut fix = |x: &mut Option<String>| {
        if let Some(id) = x.as_mut() {
            let c = st.canon(id);
            if c != *id {
                *id = c;
                changed = true;
            }
        }
    };
    for s in d.slots.iter_mut() {
        fix(&mut s.speaker);
        fix(&mut s.cohost);
    }
    if let Some(p) = d.program.as_mut() {
        fix(&mut p.host);
        for dp in p.dayparts.iter_mut() {
            fix(&mut dp.host);
        }
    }
    changed
}

/// The assignment pass (design 4.2). `roundup(s)`: the slot is a news slot of a roundup
/// part. Returns whether anything changed.
pub fn assign(d: &mut DayFile, st: &Station, roundup: &dyn Fn(&Slot) -> bool) -> bool {
    d.sort();
    let renamed = canon_ids(d, st);
    let before = d.slots.clone();
    let mut prev: Option<String> = None;
    let mut key: Option<String> = None;
    for i in 0..d.slots.len() {
        let s = &d.slots[i];
        if !is_talk(s) {
            continue;
        }
        let (hosts, host, k) = mode_at(d, st, s);
        if key.as_deref() != Some(&k) {
            prev = None;
            key = Some(k);
        }
        if is_final(d, s) {
            if let Some(sp) = &s.speaker {
                prev = Some(sp.clone());
            }
            continue;
        }
        let sp = match (hosts.as_str(), &prev) {
            ("alternate", Some(p)) => st.next_after(p).id.clone(),
            (RANDOM, _) => drawn(st, key.as_deref().unwrap_or_default(), &s.id)
                .id
                .clone(),
            _ => host,
        };
        let duet = occasion(s, roundup(s)).is_some_and(|o| st.duet_on(o));
        let co = duet.then(|| st.next_after(&sp).id.clone());
        let s = &mut d.slots[i];
        s.speaker = Some(sp.clone());
        s.cohost = co;
        prev = Some(sp);
    }
    renamed || d.slots != before
}

/// Who reads a jingle that airs at `at` without a slot of its own yet (breaking news, a
/// reminder, the watch's and the desk's scripts): the speaker the pass would give a talk slot
/// there; no day file: the station host.
pub fn speaker_at(home: &std::path::Path, st: &Station, at: DateTime<Utc>) -> Speaker {
    let date = at.with_timezone(&chrono::Local).date_naive();
    let Ok(Some(mut d)) = day::read(home, date) else {
        return st.host().clone();
    };
    let mut probe = Slot::new("~probe".into(), at, "news", "breaking");
    probe.policy = Some("always".into());
    if d.program.as_ref().is_some_and(|p| p.on_air(at)) {
        probe.program = d.program.as_ref().map(|p| p.name.clone());
    }
    d.slots.push(probe);
    assign(&mut d, st, &|_| false);
    d.slot("~probe")
        .and_then(|s| s.speaker.as_deref())
        .and_then(|id| st.speaker(id))
        .unwrap_or(st.host())
        .clone()
}

/// `[writer] cast_emit` of the home a scripts dir belongs to, and its cast.
pub fn station_of_scripts_dir(dir: &std::path::Path) -> Option<(std::path::PathBuf, Station)> {
    if dir.file_name()? != "scripts" {
        return None;
    }
    let home = dir.parent()?.to_path_buf();
    super::plan::read_cfg(&home)
        .settings
        .cast_emit
        .then(|| (home.clone(), Station::load_or_default(&home)))
}

/// A script about to be written to `dir`, with `speaker` / `voice` added when the cast is on
/// and it has none (`None`: write it as it is).
pub fn stamp<T: serde::Serialize + ?Sized>(
    dir: &std::path::Path,
    s: &T,
) -> Option<serde_json::Value> {
    let (home, st) = station_of_scripts_dir(dir)?;
    let mut v = serde_json::to_value(s).ok()?;
    if v.get("speaker").is_some() || v.get("text").is_none() {
        return None;
    }
    let at = v["air_hint"]["at"]
        .as_str()
        .or(v["created_at"].as_str())
        .and_then(day::parse)
        .unwrap_or_else(Utc::now);
    let sp = speaker_at(&home, &st, at);
    v["speaker"] = serde_json::json!(sp.id);
    v["voice"] = serde_json::json!(sp.voice);
    Some(v)
}

/// The next talk slot after `a` (time order), if any.
pub fn next_talk<'a>(d: &'a DayFile, a: &Slot) -> Option<&'a Slot> {
    let at = a.at_utc()?;
    d.slots
        .iter()
        .filter(|s| s.id != a.id && is_talk(s))
        .filter(|s| {
            s.at_utc()
                .is_some_and(|x| x > at || (x == at && s.id > a.id))
        })
        .min_by(|x, y| x.at_utc().cmp(&y.at_utc()).then(x.id.cmp(&y.id)))
}

/// The talk slot before `b`, if any.
pub fn prev_talk<'a>(d: &'a DayFile, b: &Slot) -> Option<&'a Slot> {
    let at = b.at_utc()?;
    d.slots
        .iter()
        .filter(|s| s.id != b.id && is_talk(s))
        .filter(|s| {
            s.at_utc()
                .is_some_and(|x| x < at || (x == at && s.id < b.id))
        })
        .max_by(|x, y| x.at_utc().cmp(&y.at_utc()).then(x.id.cmp(&y.id)))
}

/// Why slot A may not end with a hand-off (each rule of 6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoHandoff {
    Off,
    NoSpeaker,
    NoNextTalk,
    SameSpeaker,
    TooFar,
    BlockBetween,
    MayNotAir,
    Source,
    HourFull,
}

impl NoHandoff {
    pub fn why(self) -> &'static str {
        match self {
            NoHandoff::Off => "hand-offs are off",
            NoHandoff::NoSpeaker => "no speaker",
            NoHandoff::NoNextTalk => "no talk slot after this one",
            NoHandoff::SameSpeaker => "the next talk is yours too",
            NoHandoff::TooFar => "the next talk is not soon",
            NoHandoff::BlockBetween => "a meeting or quiet block comes first",
            NoHandoff::MayNotAir => "the next talk may not air",
            NoHandoff::Source => "this jingle does not pass the microphone",
            NoHandoff::HourFull => "enough hand-offs this hour",
        }
    }
}

/// Design 6.1: the slot A may pass the microphone to (B's id), or why not. `hour_of` truncates
/// to the local clock hour.
pub fn handoff(
    d: &DayFile,
    st: &Station,
    a: &Slot,
    hour_of: &dyn Fn(DateTime<Utc>) -> DateTime<Utc>,
) -> Result<String, NoHandoff> {
    // 1.
    if !st.handoff || st.speakers.len() < 2 {
        return Err(NoHandoff::Off);
    }
    let a_sp = a.speaker.as_deref().ok_or(NoHandoff::NoSpeaker)?;
    let a_at = a.at_utc().ok_or(NoHandoff::NoSpeaker)?;
    // 5.
    let src_bad = matches!(
        a.routine.as_deref(),
        Some("sign_off" | "meeting_before" | "reminder")
    ) || a.kind == "breaking"
        || a.origin == "breaking"
        || a.cohost.is_some();
    if src_bad {
        return Err(NoHandoff::Source);
    }
    // 2.
    let b = next_talk(d, a).ok_or(NoHandoff::NoNextTalk)?;
    let b_sp = b.speaker.as_deref().ok_or(NoHandoff::NoSpeaker)?;
    if b_sp == a_sp {
        return Err(NoHandoff::SameSpeaker);
    }
    // 3.
    let b_at = b.at_utc().ok_or(NoHandoff::NoNextTalk)?;
    if b_at <= a_at {
        // Same minute (a news and a welcome back): no passing within one break.
        return Err(NoHandoff::NoNextTalk);
    }
    if b_at - a_at > Duration::minutes(st.handoff_max_gap_minutes as i64) {
        return Err(NoHandoff::TooFar);
    }
    if d.blocks
        .iter()
        .any(|x| x.state != "cancelled" && x.start().is_some_and(|bs| bs > a_at && bs <= b_at))
    {
        return Err(NoHandoff::BlockBetween);
    }
    // 4.
    let likely = b.policy() == "always"
        || b.hardness == "hard"
        || matches!(b.routine.as_deref(), Some("reminder" | "meeting_before"))
        || written(b)
        || (b.state == day::PLANNED && !b.source_ids.is_empty());
    if !likely {
        return Err(NoHandoff::MayNotAir);
    }
    // 6.
    let h = hour_of(a_at);
    let n = d
        .slots
        .iter()
        .filter(|x| x.id != a.id && x.handoff_to.is_some() && is_talk(x))
        .filter(|x| x.at_utc().is_some_and(|t| hour_of(t) == h))
        .count();
    if n >= st.handoff_max_per_hour as usize {
        return Err(NoHandoff::HourFull);
    }
    Ok(b.id.clone())
}

/// Design 6.2: the slot that passed the microphone to `b` (its speaker id), when `b` may open
/// by thanking them: A is written, not skipped, by another speaker, and aired within the gap
/// or still ahead of B.
pub fn take_from(d: &DayFile, st: &Station, b: &Slot) -> Option<String> {
    let b_at = b.at_utc()?;
    let a = d
        .slots
        .iter()
        .find(|a| a.handoff_to.as_deref() == Some(&b.id) && is_talk(a) && written(a))?;
    let sp = a.speaker.clone()?;
    if Some(&sp) == b.speaker.as_ref() {
        return None;
    }
    let gap = Duration::minutes(st.handoff_max_gap_minutes as i64);
    let when = a.aired_utc().or(a.at_utc())?;
    (b_at - when <= gap).then_some(sp)
}

/// D6: the host names themself at sign-on, station ids, and otherwise when they have not read
/// a jingle in the hour before.
pub fn names_self(d: &DayFile, s: &Slot) -> bool {
    if matches!(
        s.routine.as_deref(),
        Some("sign_on" | "station_id" | "time_check" | "intro")
    ) {
        return true;
    }
    let Some(at) = s.at_utc() else { return true };
    !d.slots.iter().any(|x| {
        x.id != s.id
            && written(x)
            && is_talk(x)
            && x.speaker == s.speaker
            && x.at_utc()
                .is_some_and(|t| t < at && at - t <= Duration::minutes(60))
    })
}

fn who(st: &Station, id: Option<&str>) -> String {
    match id {
        Some(i) => st
            .speaker(i)
            .map(|s| s.spoken())
            .unwrap_or_else(|| i.to_string()),
        None => "-".into(),
    }
}

fn hm<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> String {
    t.with_timezone(tz)
        .naive_local()
        .format("%H:%M")
        .to_string()
}

/// What the cast does in one slot's words.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub speaker: Speaker,
    pub cohost: Option<Speaker>,
    /// The hand-off target slot and its speaker.
    pub handoff: Option<(String, Speaker)>,
    /// The speaker who passed the microphone to this slot.
    pub take: Option<Speaker>,
    pub names_self: bool,
    /// Why there is no hand-off out (for the prompt).
    pub no_handoff: Option<NoHandoff>,
    /// No hand-off, but the next talk is another host's news, time or weather ([`next_reader`]).
    pub next_reader: Option<NextReader>,
}

/// Design 6.1a: who reads the next talk, for "my colleague Gogo-san brings you the news at
/// half past three" (a fact the jingle may mention; nothing is recorded).
#[derive(Debug, Clone, PartialEq)]
pub struct NextReader {
    pub slot: String,
    pub at: DateTime<Utc>,
    /// "the news", "the time", "the repo weather".
    pub what: &'static str,
    pub speaker: Speaker,
}

/// How far ahead the next reader may be named.
const NEXT_READER_MAX: i64 = 120;

/// Design 6.1a: when A gets no hand-off only because B is not due soon or the hour has its
/// hand-offs (`why`), B is another host's news, time check or weather within two hours that
/// will likely air, with no meeting or quiet block first: B's reader, to name.
pub fn next_reader(d: &DayFile, st: &Station, a: &Slot, why: NoHandoff) -> Option<NextReader> {
    if !matches!(why, NoHandoff::TooFar | NoHandoff::HourFull) {
        return None;
    }
    let a_sp = a.speaker.as_deref()?;
    let a_at = a.at_utc()?;
    let b = next_talk(d, a)?;
    let b_sp = st.speaker(b.speaker.as_deref()?)?;
    let b_at = b.at_utc()?;
    if b_sp.id == a_sp || b_at <= a_at || b_at - a_at > Duration::minutes(NEXT_READER_MAX) {
        return None;
    }
    let what = match (b.kind.as_str(), b.routine.as_deref()) {
        ("news", _) | ("routine", Some("time_check" | "weather")) => {
            crate::cast::handoff_what(&b.kind, b.routine.as_deref())?
        }
        _ => return None,
    };
    let likely = b.policy() == "always"
        || b.hardness == "hard"
        || written(b)
        || (b.state == day::PLANNED && !b.source_ids.is_empty());
    let block = d
        .blocks
        .iter()
        .any(|x| x.state != "cancelled" && x.start().is_some_and(|bs| bs > a_at && bs <= b_at));
    (likely && !block).then(|| NextReader {
        slot: b.id.clone(),
        at: b_at,
        what,
        speaker: b_sp.clone(),
    })
}

/// The next-reader sentence ("My colleague Gogo-san brings you the news at half past three.",
/// before a time check "My colleague Hanzō will be with you at four o'clock."),
/// English on air; `when` is the spoken local time. The honorific as in a hand-off to that slot.
pub fn next_reader_en(nr: &NextReader, when: &str) -> String {
    let who = crate::cast::address(&nr.speaker, &nr.slot);
    match nr.what {
        "the time" => format!("My colleague {who} will be with you at {when}."),
        w => format!("My colleague {who} brings you {w} at {when}."),
    }
}

/// A template names the next reader for about one slot in two (fixed per slot id).
pub fn names_next_reader(id: &str) -> bool {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("next-reader:{id}").as_bytes())[0] % 2 == 0
}

/// The spoken local time of `at` ("half past three").
pub fn spoken_at<Tz: TimeZone>(tz: &Tz, at: DateTime<Utc>) -> String {
    use chrono::Timelike;
    let l = at.with_timezone(tz).naive_local();
    crate::routine::spoken_time(l.hour(), l.minute())
}

/// The cast's plan for slot `s` of `d`: speaker, duet partner, hand-off out, take in. `None`
/// when the slot has no known speaker.
pub fn turn(
    d: &DayFile,
    st: &Station,
    s: &Slot,
    hour_of: &dyn Fn(DateTime<Utc>) -> DateTime<Utc>,
) -> Option<Turn> {
    let speaker = st.speaker(s.speaker.as_deref()?)?.clone();
    let cohost = s
        .cohost
        .as_deref()
        .and_then(|c| st.speaker(c))
        .filter(|c| c.id != speaker.id)
        .cloned();
    let out = handoff(d, st, s, hour_of);
    let no_handoff = out.as_ref().err().copied();
    let handoff = out.ok().and_then(|b| {
        let sp = d.slot(&b)?.speaker.as_deref().and_then(|x| st.speaker(x))?;
        Some((b, sp.clone()))
    });
    let take = take_from(d, st, s).and_then(|a| st.speaker(&a).cloned());
    let next_reader = no_handoff.and_then(|why| next_reader(d, st, s, why));
    Some(Turn {
        speaker,
        cohost,
        handoff,
        take,
        names_self: names_self(d, s),
        no_handoff,
        next_reader,
    })
}

/// The RUNDOWN block of the prompt (design 4.3): the previous and next talk slots and the
/// blocks between, who reads them, and the hand-off in and out.
pub fn context<Tz: TimeZone>(d: &DayFile, st: &Station, s: &Slot, t: &Turn, tz: &Tz) -> String {
    let at = s.at_utc().unwrap_or_default();
    let mut rows: Vec<(DateTime<Utc>, String)> = vec![];
    let row = |x: &Slot, mark: &str, state: &str, tail: &str| -> String {
        format!(
            "{mark} {}  {:<18}{:<16}{:<9}{tail}",
            hm(tz, x.at_utc().unwrap_or_default()),
            super::view::what(x),
            who(st, x.speaker.as_deref()),
            state
        )
    };
    let prev = prev_talk(d, s);
    if let Some(p) = prev {
        let tail = p
            .headline
            .as_ref()
            .map(|h| format!("\"{}\"  ", crate::util::truncate(h, 60)))
            .unwrap_or_default();
        rows.push((
            p.at_utc().unwrap_or_default(),
            row(p, " ", &p.state, &format!("{tail}<- previous talk")),
        ));
    }
    let win = s.at_utc().map(|a| a + s.window()).unwrap_or(at);
    let me = if s.window() > Duration::zero() {
        format!("{}, airs {}-{}", s.hardness, hm(tz, at), hm(tz, win))
    } else {
        format!("{}, airs at {}", s.hardness, hm(tz, at))
    };
    let mut me_row = row(s, ">", "(you)", &me);
    if let Some(c) = &t.cohost {
        me_row.push_str(&format!(" · with {}", c.spoken()));
    }
    rows.push((at, me_row));
    let next = next_talk(d, s);
    let until = next
        .and_then(|n| n.at_utc())
        .unwrap_or(at + Duration::minutes(60));
    if let Some(n) = next {
        let na = n.at_utc().unwrap_or_default();
        let mins = (na - at).num_minutes();
        rows.push((
            na,
            row(n, " ", &n.state, &format!("<- next talk, in {mins} min")),
        ));
    }
    let from = prev.and_then(|p| p.at_utc()).unwrap_or(at);
    for b in &d.blocks {
        let (Some(bs), Some(be)) = (b.start(), b.end()) else {
            continue;
        };
        if b.state == "cancelled" || bs < from || bs > until {
            continue;
        }
        let what = match (b.kind.as_str(), &b.title) {
            ("meeting", Some(tt)) => format!("MEETING {tt} (silence until {})", hm(tz, be)),
            ("meeting", None) => format!("MEETING (silence until {})", hm(tz, be)),
            (_, _) => format!(
                "QUIET {} (music only until {})",
                b.label.clone().unwrap_or_default(),
                hm(tz, be)
            ),
        };
        rows.push((bs, format!("  {}  {}", hm(tz, bs), what.replace("  ", " "))));
    }
    rows.sort_by_key(|r| r.0);
    let mut o = String::from("RUNDOWN (local times):\n");
    for (_, r) in rows {
        o.push_str(r.trim_end());
        o.push('\n');
    }
    let me = &t.speaker;
    match &t.take {
        Some(a) => o.push_str(&format!(
            "HAND-OFF IN: {} passed the microphone to you. You may open by thanking {} in a few \
             words (\"Thank you, {}!\").\n",
            a.spoken(),
            a.gender.pick("him", "her"),
            a.spoken_call()
        )),
        None => o.push_str("HAND-OFF IN: none. Do not thank anyone for the microphone.\n"),
    }
    match &t.handoff {
        Some((b, sp)) => {
            let mins = d
                .slot(b)
                .and_then(|x| x.at_utc())
                .map(|x| (x - at).num_minutes())
                .unwrap_or(0);
            o.push_str(&format!(
                "HAND-OFF OUT: allowed: the next talk is {} in {mins} min. End with one short \
                 sentence passing the microphone to \"{}\".\n",
                sp.spoken(),
                sp.spoken_call()
            ));
        }
        None => {
            let why = t.no_handoff.map(|e| e.why()).unwrap_or("not this time");
            o.push_str(&format!(
                "HAND-OFF OUT: none ({why}). Do not pass the microphone.\n"
            ));
        }
    }
    if let Some(nr) = &t.next_reader {
        o.push_str(&format!(
            "NEXT READER: {} at {} is read by your colleague {}. If it fits, you may add one short \
             sentence near the end saying so (\"{}\"); often leave it out. It is not a hand-off: \
             do not pass the microphone.\n",
            crate::speak::capital(nr.what),
            hm(tz, nr.at),
            nr.speaker.spoken(),
            next_reader_en(nr, &spoken_at(tz, nr.at))
        ));
    }
    if t.names_self {
        o.push_str(&format!(
            "NAMING: say your name once (\"This is {}\").\n",
            me.spoken()
        ));
    } else {
        o.push_str("NAMING: you spoke within the hour; no need to say your name.\n");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> DayFile {
        serde_json::from_str(include_str!(
            "../../../contracts/fixtures/pending/state/slots-2027-01-11.json"
        ))
        .unwrap()
    }

    fn sp(d: &DayFile, id: &str) -> (Option<String>, Option<String>) {
        let s = d.slot(id).unwrap();
        (s.speaker.clone(), s.cohost.clone())
    }

    fn hour(t: DateTime<Utc>) -> DateTime<Utc> {
        super::super::rundown::hour_of(&chrono::FixedOffset::east_opt(3600).unwrap(), t)
    }

    fn o(s: &str) -> Option<String> {
        Some(s.into())
    }

    /// The fixture day: by_daypart with an alternate Morning show; the pass keeps it as is.
    #[test]
    fn fixture_speakers_are_what_the_pass_gives() {
        let st = Station::default();
        let mut d = fixture();
        let mut blank = d.clone();
        for s in blank.slots.iter_mut() {
            if !is_final(&d, s) {
                s.speaker = None;
                s.cohost = None;
            }
        }
        assert!(assign(&mut blank, &st, &|_| false));
        assert_eq!(blank.slots, {
            d.sort();
            d.slots.clone()
        });
        // A second pass changes nothing.
        assert!(!assign(&mut d, &st, &|_| false));
        assert_eq!(sp(&d, "20270111-1015-news"), (o("kenta"), None));
        assert_eq!(sp(&d, "20270111-1330-news"), (o("kaede"), None));
        assert_eq!(sp(&d, "20270111-1730-retro"), (o("kenta"), o("kaede")));
        assert_eq!(
            sp(&d, "20270111-1800-routine-sign_off"),
            (o("kenta"), o("kaede"))
        );
    }

    fn morning(n: usize) -> DayFile {
        // Clock slots every 15 min from 09:00 local, program alternate.
        let mut d = fixture();
        d.slots.clear();
        d.program.as_mut().unwrap().hosts = o("alternate");
        let base = day::parse("2027-01-11T08:00:00Z").unwrap();
        for i in 0..n {
            let at = base + Duration::minutes(15 * i as i64);
            let mut s = Slot::new(format!("s{i:02}"), at, "news", "clock");
            s.program = o("Workday");
            s.policy = o("always");
            d.slots.push(s);
        }
        d
    }

    fn speakers(d: &DayFile) -> Vec<String> {
        d.slots
            .iter()
            .map(|s| s.speaker.clone().unwrap_or("-".into()))
            .collect()
    }

    #[test]
    fn alternate_one_and_skips() {
        let st = Station::default();
        let mut d = morning(5);
        assign(&mut d, &st, &|_| false);
        assert_eq!(speakers(&d), ["kenta", "kaede", "kenta", "kaede", "kenta"]);
        // A skipped slot does not count: the turns stay even.
        let mut d = morning(5);
        d.slots[1].state = day::SKIPPED.into();
        assign(&mut d, &st, &|_| false);
        assert_eq!(speakers(&d), ["kenta", "-", "kaede", "kenta", "kaede"]);
        // one: the program host reads everything.
        let mut d = morning(3);
        d.program.as_mut().unwrap().hosts = o("one");
        d.program.as_mut().unwrap().host = o("kaede");
        assign(&mut d, &st, &|_| false);
        assert_eq!(speakers(&d), ["kaede", "kaede", "kaede"]);
        // Final and pinned slots never change; the turns go on from them.
        let mut d = morning(4);
        d.slots[1].speaker = o("kenta");
        d.slots[1].speaker_pinned = Some(true);
        d.slots[2].state = day::AIRED.into();
        d.slots[2].speaker = o("kenta");
        assign(&mut d, &st, &|_| false);
        assert_eq!(speakers(&d), ["kenta", "kenta", "kenta", "kaede"]);
    }

    #[test]
    fn by_daypart_resets_at_the_daypart_start() {
        let st = Station::default();
        let mut d = fixture();
        d.slots
            .retain(|s| s.id.contains("1730") || s.id.contains("1800"));
        for s in d.slots.iter_mut() {
            s.speaker = None;
            s.cohost = None;
        }
        // Two news in the Wrap-up, alternate from Hanzō, after an Afternoon of Gogo.
        for (id, at, dp) in [
            ("a", "2027-01-11T15:45:00Z", "Afternoon"),
            ("b", "2027-01-11T16:00:00Z", "Wrap-up"),
            ("c", "2027-01-11T16:15:00Z", "Wrap-up"),
        ] {
            let mut s = Slot::new(id.into(), day::parse(at).unwrap(), "news", "clock");
            s.program = o("Workday");
            s.daypart = o(dp);
            d.slots.push(s);
        }
        assign(&mut d, &st, &|_| false);
        assert_eq!(sp(&d, "a").0, o("kaede"));
        assert_eq!(sp(&d, "b").0, o("kenta"));
        assert_eq!(sp(&d, "c").0, o("kaede"));
        // The retro restarts nothing (same daypart): Hanzō after Gogo, Gogo co-host.
        assert_eq!(sp(&d, "20270111-1730-retro"), (o("kenta"), o("kaede")));
    }

    #[test]
    fn station_mode_and_duets_off() {
        let mut st = Station::default();
        let mut d = morning(3);
        for s in d.slots.iter_mut() {
            s.program = None;
        }
        d.slots[0].kind = "routine".into();
        d.slots[0].routine = o("sign_on");
        assign(&mut d, &st, &|_| false);
        assert_eq!(speakers(&d), ["kenta", "kaede", "kenta"]);
        assert_eq!(d.slots[0].cohost, o("kaede"));
        st.duets.clear();
        assign(&mut d, &st, &|_| false);
        assert_eq!(d.slots[0].cohost, None);
        // A removed speaker: non-final slots are reassigned, final ones keep the id.
        let mut d = morning(3);
        d.slots[0].state = day::AIRED.into();
        d.slots[0].speaker = o("gone");
        d.slots[1].speaker = o("gone");
        assign(&mut d, &st, &|_| false);
        assert_eq!(speakers(&d), ["gone", "kenta", "kaede"]);
    }

    /// Each rule of 6.1 broken alone.
    #[test]
    fn handoff_rules() {
        let st = Station::default();
        let base = || {
            let mut d = morning(3);
            assign(&mut d, &st, &|_| false);
            d
        };
        let d = base();
        let a = d.slots[0].clone();
        assert_eq!(handoff(&d, &st, &a, &hour), Ok("s01".into()));
        // 1. off
        let mut off = st.clone();
        off.handoff = false;
        assert_eq!(handoff(&d, &off, &a, &hour), Err(NoHandoff::Off));
        // 2. same speaker
        let mut d2 = base();
        d2.slots[1].speaker = o("kenta");
        assert_eq!(handoff(&d2, &st, &a, &hour), Err(NoHandoff::SameSpeaker));
        // 3. gap 21 min
        let mut d3 = base();
        d3.slots[1].at = "2027-01-11T08:21:00Z".into();
        assert_eq!(handoff(&d3, &st, &a, &hour), Err(NoHandoff::TooFar));
        let mut d3 = base();
        d3.slots[1].at = "2027-01-11T08:20:00Z".into();
        assert!(handoff(&d3, &st, &a, &hour).is_ok());
        // 3. a block between
        let mut d4 = base();
        d4.blocks.push(day::Block {
            id: "m".into(),
            kind: "meeting".into(),
            starts_at: "2027-01-11T08:10:00Z".into(),
            ends_at: "2027-01-11T08:12:00Z".into(),
            action: "silence".into(),
            state: "upcoming".into(),
            locked: false,
            title: None,
            title_hidden: None,
            label: None,
            event_uid: None,
            daypart: None,
            updated_at: None,
            extra: Default::default(),
        });
        assert_eq!(handoff(&d4, &st, &a, &hour), Err(NoHandoff::BlockBetween));
        // 4. if_news with nothing planned
        let mut d5 = base();
        d5.slots[1].policy = o("if_news");
        assert_eq!(handoff(&d5, &st, &a, &hour), Err(NoHandoff::MayNotAir));
        d5.slots[1].state = day::PLANNED.into();
        d5.slots[1].source_ids = vec!["x".into()];
        assert!(handoff(&d5, &st, &a, &hour).is_ok());
        // 5. sign_off, breaking, duet
        let mut d6 = base();
        d6.slots[0].routine = o("sign_off");
        d6.slots[0].kind = "routine".into();
        assert_eq!(
            handoff(&d6, &st, &d6.slots[0].clone(), &hour),
            Err(NoHandoff::Source)
        );
        let mut d6 = base();
        d6.slots[0].kind = "breaking".into();
        assert_eq!(
            handoff(&d6, &st, &d6.slots[0].clone(), &hour),
            Err(NoHandoff::Source)
        );
        let mut d6 = base();
        d6.slots[0].cohost = o("kaede");
        assert_eq!(
            handoff(&d6, &st, &d6.slots[0].clone(), &hour),
            Err(NoHandoff::Source)
        );
        // 6. the hour is full (2 already)
        let mut d7 = morning(4);
        assign(&mut d7, &st, &|_| false);
        d7.slots[1].handoff_to = o("s02");
        d7.slots[2].handoff_to = o("s03");
        let a7 = d7.slots[0].clone();
        assert_eq!(handoff(&d7, &st, &a7, &hour), Err(NoHandoff::HourFull));
        // A skipped next slot: the one after it is the next talk.
        let mut d8 = morning(3);
        d8.slots[1].state = day::SKIPPED.into();
        assign(&mut d8, &st, &|_| false);
        let a8 = d8.slots[0].clone();
        assert_eq!(handoff(&d8, &st, &a8, &hour), Err(NoHandoff::TooFar));
        let mut wide = st.clone();
        wide.handoff_max_gap_minutes = 30;
        assert_eq!(handoff(&d8, &wide, &a8, &hour), Ok("s02".into()));
    }

    /// A day file written before the rename (buster / viola everywhere): one pass turns every
    /// id into kenta / kaede, final and pinned slots included, and the result is the same as
    /// the fixture with the new ids.
    #[test]
    fn legacy_ids_in_a_day_file_become_the_new_ids() {
        let st = Station::default();
        let new = fixture();
        let text = serde_json::to_string(&new)
            .unwrap()
            .replace("\"kenta\"", "\"buster\"")
            .replace("\"kaede\"", "\"viola\"");
        let mut old: DayFile = serde_json::from_str(&text).unwrap();
        assert_eq!(sp(&old, "20270111-1730-retro"), (o("buster"), o("viola")));
        assert!(assign(&mut old, &st, &|_| false));
        let json = serde_json::to_string(&old).unwrap();
        assert!(
            !json.contains("buster") && !json.contains("viola"),
            "{json}"
        );
        let mut want = new.clone();
        assign(&mut want, &st, &|_| false);
        assert_eq!(old.slots, want.slots);
        assert_eq!(
            old.program.as_ref().unwrap().host,
            want.program.as_ref().unwrap().host
        );
        // Nothing left to rename: a second pass changes nothing.
        assert!(!assign(&mut old, &st, &|_| false));
        // A cast that defines buster itself keeps the id.
        let own = Station::parse(
            "[[station.speakers]]\nid = \"buster\"\nname = \"Buster Hale\"\nvoice = \"C\"\ngender = \"male\"\n\
             [[station.speakers]]\nid = \"viola\"\nname = \"Viola Brandt\"\nvoice = \"G\"\ngender = \"female\"\n",
        )
        .unwrap();
        let mut theirs: DayFile = serde_json::from_str(&text).unwrap();
        assert!(!canon_ids(&mut theirs, &own));
        assert_eq!(
            sp(&theirs, "20270111-1730-retro"),
            (o("buster"), o("viola"))
        );
    }

    #[test]
    fn take_only_with_a_written_handoff() {
        let st = Station::default();
        let mut d = morning(2);
        assign(&mut d, &st, &|_| false);
        let b = d.slots[1].clone();
        assert_eq!(take_from(&d, &st, &b), None);
        d.slots[0].handoff_to = o("s01");
        assert_eq!(take_from(&d, &st, &b), None, "A not written yet");
        d.slots[0].state = day::VOICING.into();
        assert_eq!(take_from(&d, &st, &b), o("kenta"));
        d.slots[0].state = day::SKIPPED.into();
        assert_eq!(take_from(&d, &st, &b), None, "A skipped: nobody heard it");
    }

    /// The fixture's 10:00 time check: Hanzō passed to Gogo at 09:45.
    #[test]
    fn context_block_for_the_fixture_10_00() {
        let st = Station::default();
        let d = fixture();
        let s = d.slot("20270111-1000-routine-time_check").unwrap().clone();
        let mut d2 = d.clone();
        // As the writer sees it while writing: the 10:00 is being written.
        d2.slot_mut(&s.id).unwrap().state = day::WRITING.into();
        let t = turn(&d2, &st, &s, &hour).unwrap();
        assert_eq!(t.speaker.id, "kaede");
        assert_eq!(t.take.as_ref().map(|x| x.id.as_str()), Some("kenta"));
        let tz = chrono::FixedOffset::east_opt(3600).unwrap();
        let c = context(&d2, &st, &s, &t, &tz);
        let want = "RUNDOWN (local times):
  09:45  news              Hattori Hanzo   ready    \"codegen 0.9 released; sansara build green\"  <- previous talk
> 10:00  station id + time Gogo Yubari     (you)    soft, airs 10:00-10:10
  10:15  news              Hattori Hanzo   empty    <- next talk, in 15 min
HAND-OFF IN: Hattori Hanzo passed the microphone to you. You may open by thanking him in a few words (\"Thank you, Hanzo!\").
HAND-OFF OUT: none (the next talk may not air). Do not pass the microphone.
NAMING: say your name once (\"This is Gogo Yubari\").
";
        assert_eq!(c, want, "\n{c}");
    }

    /// hosts = random over an 8 h run of 15-min slots: both hosts, repeats allowed, the same
    /// draw on every pass, another for a restarted run.
    #[test]
    fn random_draws_per_run() {
        let st = Station::default();
        let mut d = morning(32);
        d.program.as_mut().unwrap().hosts = o(RANDOM);
        assign(&mut d, &st, &|_| false);
        let a = speakers(&d);
        assert!(a.contains(&o("kenta").unwrap()) && a.contains(&o("kaede").unwrap()));
        assert!(
            !assign(&mut d, &st, &|_| false),
            "a second pass changes nothing"
        );
        let mut again = morning(32);
        again.program.as_mut().unwrap().hosts = o(RANDOM);
        assign(&mut again, &st, &|_| false);
        assert_eq!(speakers(&again), a);
        let mut other = morning(32);
        other.program.as_mut().unwrap().hosts = o(RANDOM);
        other.program.as_mut().unwrap().started_at = "2027-01-11T07:59:00Z".into();
        assign(&mut other, &st, &|_| false);
        assert_ne!(speakers(&other), a, "another run, another draw");
    }

    /// Design 6.1a: no hand-off (the next talk is 30 min away), another host's news next: the
    /// RUNDOWN names the next reader; the same host or a retro next: no line.
    #[test]
    fn the_next_reader_line() {
        let st = Station::default();
        let tz = chrono::FixedOffset::east_opt(3600).unwrap();
        let mut d = morning(3);
        d.slots.remove(1);
        d.slots[0].speaker = o("kenta");
        d.slots[1].speaker = o("kaede");
        d.slots[1].speaker_pinned = Some(true);
        let s = d.slots[0].clone();
        let t = turn(&d, &st, &s, &hour).unwrap();
        assert_eq!(t.handoff, None);
        let nr = t.next_reader.clone().expect("a next reader");
        assert_eq!((nr.slot.as_str(), nr.what), ("s02", "the news"));
        let c = context(&d, &st, &s, &t, &tz);
        let line = c.lines().find(|l| l.starts_with("NEXT READER")).unwrap();
        assert!(
            line.starts_with(
                "NEXT READER: The news at 09:30 is read by your colleague Gogo Yubari."
            ),
            "{line}"
        );
        assert!(
            line.contains("brings you the news at half past nine.") && line.contains("may"),
            "{line}"
        );
        // The same host next: nothing to say.
        d.slots[1].speaker = o("kenta");
        let t = turn(&d, &st, &s, &hour).unwrap();
        assert_eq!(t.next_reader, None);
        assert!(!context(&d, &st, &s, &t, &tz).contains("NEXT READER"));
        // A retro next: not news, time or weather.
        d.slots[1].speaker = o("kaede");
        d.slots[1].kind = "retro".into();
        let t = turn(&d, &st, &s, &hour).unwrap();
        assert_eq!(t.next_reader, None);
        // Soon enough for a hand-off: the hand-off says it, no next-reader line.
        let mut d = morning(2);
        d.slots[0].speaker = o("kenta");
        d.slots[1].speaker = o("kaede");
        let s = d.slots[0].clone();
        let t = turn(&d, &st, &s, &hour).unwrap();
        assert!(t.handoff.is_some() && t.next_reader.is_none());
    }
}
