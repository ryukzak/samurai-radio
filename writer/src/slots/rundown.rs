//! The rundown of a day with a program on air (docs/rundown-design.md P5, P6): the one pass
//! that keeps a day file in step with its program, the calendar and the talk cap. Every step is
//! idempotent; the past never changes; `locked` slots and blocks are never touched.
//!
//! 1. Auto start ([`auto_start`]): the `auto = true` program at its start on its days.
//! 2. Meeting blocks from the calendar (`meetings = "silence"`): new, moved (`cancelled` + new),
//!    gone (`cancelled`); only `upcoming`, unlocked blocks change. Quiet blocks from `quiet`
//!    spans and quiet dayparts.
//! 3. Clock slots: the program's (P6.3), plus the [schedule] clock outside the program
//!    (README "Expansion" rules for slots that left the plan).
//! 4. meeting_before / meeting_after slots of each meeting (joined meetings share one
//!    silence; a meeting at the start moves the sign-on; a meeting over the end folds the
//!    sign-off into its reminder).
//! 5. Holds: clock slots whose window ends inside a live block are `skipped` (`meeting` /
//!    `quiet`, `block_id`); back to `empty` when the block goes. Hard one-offs inside a
//!    meeting get the "held: meeting until HH:MM" note.
//! 6. Talk cap (P6.4): an hour over its cap drops its lowest-priority talk (`talk_cap`); a
//!    `talk_cap` skip comes back when the hour has room again.

use super::clock::Schedule;
use super::day::{self, Block, DayFile, Slot};
use super::program::{Program, Programs, Running, trunc_minute};
use crate::calendar::CalendarCfg;
use crate::calendar::plan::Place;
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Timelike, Utc};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// One calendar event as the rundown needs it (the title only as it may be read).
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingEv {
    pub uid: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub title_on_air: Option<String>,
    pub title_hidden: Option<&'static str>,
    pub place: Place,
    /// Not accepted (with `maybe = "mention"`): named as "maybe", no silence.
    pub maybe: bool,
}

/// The events of the matched calendars overlapping `from..to` that are meetings (not
/// all-day, free, declined or cancelled, per `[writer.calendar]`). `None`: the calendar could
/// not be read (blocks then stay as they are: a lost account is not a free day).
pub fn read_meetings(
    cfg: &CalendarCfg,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Option<Vec<MeetingEv>> {
    if !cfg.enabled {
        return Some(vec![]);
    }
    let src = crate::calendar::open_source();
    if src.access() != crate::calendar::Access::Granted {
        return None;
    }
    let (_, ev) = crate::calendar::read_events(src.as_ref(), &cfg.matches, from, to).ok()?;
    Some(meetings_of(&ev, cfg))
}

pub fn meetings_of(ev: &[crate::calendar::CalEvent], cfg: &CalendarCfg) -> Vec<MeetingEv> {
    use crate::calendar::Availability;
    ev.iter()
        .filter(|e| {
            !e.cancelled
                && !(cfg.skip_all_day && e.all_day)
                && !(cfg.skip_free && e.availability == Availability::Free)
                && !(cfg.skip_declined && e.declined)
                && !(cfg.maybe == "skip" && e.maybe())
                && e.ends_at > e.starts_at
        })
        .map(|e| MeetingEv {
            uid: e.uid.clone(),
            starts_at: e.starts_at,
            ends_at: e.ends_at,
            title_on_air: crate::calendar::plan::event_title(e, cfg),
            title_hidden: crate::calendar::plan::event_title_hidden(e, cfg),
            place: Place::of(e.location.as_deref(), e.url.as_deref()),
            maybe: cfg.maybe == "mention" && e.maybe(),
        })
        .collect()
}

/// The 8-hex key of an event occurrence: the same as its calendar reminder slot's
/// ([`super::oneoff`]): sha256(uid NUL start).
pub fn key8(uid: &str, start: DateTime<Utc>) -> String {
    Sha256::digest(format!("{uid}\0{}", day::ts(start)).as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn lid<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> String {
    t.with_timezone(tz)
        .naive_local()
        .format("%Y%m%d-%H%M")
        .to_string()
}

fn ldate<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> NaiveDate {
    t.with_timezone(tz).date_naive()
}

fn hm<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> String {
    t.with_timezone(tz)
        .naive_local()
        .format("%H:%M")
        .to_string()
}

/// The 8-hex key at the end of a meeting block id.
pub fn block_key(id: &str) -> Option<&str> {
    id.rsplit_once("-meeting-").map(|(_, k)| k)
}

pub fn before_id<Tz: TimeZone>(tz: &Tz, at: DateTime<Utc>, key: &str) -> String {
    format!("{}-reminder-{key}", lid(tz, at))
}

pub fn after_id<Tz: TimeZone>(tz: &Tz, at: DateTime<Utc>, key: &str) -> String {
    format!("{}-reminder-{key}-after", lid(tz, at))
}

const DONE: [&str; 3] = [day::AIRED, day::SKIPPED, day::MISSED];

// ---------------------------------------------------------------- talk cap

/// Talk estimate in seconds (P6.4), until the segment's real duration is known.
pub fn estimate(s: &Slot, news_style: &str) -> f64 {
    if let Some(x) = s.seconds {
        return x;
    }
    if s.origin == "merge" {
        return 20.0;
    }
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("time_check" | "station_id")) => 8.0,
        ("routine", Some("weather")) => 20.0,
        ("routine", Some("tease")) => 15.0,
        ("routine", Some("sign_on")) => 30.0,
        ("routine", Some("sign_off")) => 20.0,
        ("routine", Some("meeting_before" | "reminder")) => 12.0,
        ("routine", Some("meeting_after")) => 10.0,
        ("routine", _) => 15.0,
        ("retro", _) if s.label.as_deref() == Some("end of week") => 90.0,
        ("retro", _) => 60.0,
        ("breaking", _) => 18.0,
        _ if news_style == "roundup" => 45.0,
        _ => 15.0,
    }
}

/// Priority, 1 (never dropped) to 7 (dropped first).
pub fn priority(s: &Slot) -> u8 {
    if s.locked
        || matches!(
            s.origin.as_str(),
            "merge" | "user" | "breaking" | "reminder"
        )
        || s.kind == "breaking"
    {
        return 1;
    }
    match (s.kind.as_str(), s.routine.as_deref()) {
        ("routine", Some("meeting_before" | "meeting_after" | "reminder")) => 1,
        ("routine", Some("sign_on" | "sign_off")) => 2,
        ("retro", _) => 3,
        ("news", _) => 4,
        ("routine", Some("weather")) => 6,
        ("routine", Some("tease")) => 7,
        _ => 5,
    }
}

/// States whose talk counts in the hour.
const COUNTED: [&str; 5] = [
    day::PLANNED,
    day::WRITING,
    day::VOICING,
    day::READY,
    day::AIRED,
];

/// The local clock hour of `t` (its start, UTC).
pub fn hour_of<Tz: TimeZone>(tz: &Tz, t: DateTime<Utc>) -> DateTime<Utc> {
    let l = t.with_timezone(tz);
    trunc_minute(t) - Duration::minutes(l.minute() as i64)
}

fn style_at(r: &Running, s: &Slot) -> String {
    s.at_utc()
        .filter(|a| r.inside(*a))
        .map(|a| r.settings_at(a).news_style.clone())
        .unwrap_or_else(|| "brief".into())
}

/// Talk counted in the hour starting at `h`.
pub fn hour_talk<Tz: TimeZone>(day: &DayFile, r: &Running, tz: &Tz, h: DateTime<Utc>) -> f64 {
    day.slots
        .iter()
        .filter(|s| COUNTED.contains(&s.state.as_str()))
        .filter(|s| s.at_utc().is_some_and(|a| hour_of(tz, a) == h))
        .map(|s| estimate(s, &style_at(r, s)))
        .sum()
}

fn mmss(x: f64) -> String {
    let x = x.round() as i64;
    format!("{}:{:02}", x / 60, x % 60)
}

/// Fit the hour of `h` under its cap (P6.4): drop, among the hour's voicing / ready slots that
/// are not locked, not priority 1 and whose window is still open at `now` (plus `adding`, the slot about to be planned, with its
/// estimate), the lowest priority, the latest at equal priority, until it fits. The others are
/// set `skipped` (`talk_cap`) in `day`. Returns true when `adding` itself was dropped (also at
/// once, dropping nothing else, when even every lower-priority slot gone would not make room).
pub fn fit_hour<Tz: TimeZone>(
    day: &mut DayFile,
    r: &Running,
    tz: &Tz,
    h: DateTime<Utc>,
    now: DateTime<Utc>,
    adding: Option<&Slot>,
) -> bool {
    // Only talk that can still be dropped: not aired, its window still open.
    let open = |s: &Slot| s.at_utc().is_some_and(|a| a + s.window() > now);
    if !r.inside(h) && !r.inside(h + Duration::minutes(59)) {
        return false;
    }
    let cap = r.talk_cap_seconds(h.max(r.started_at));
    let mut total = hour_talk(day, r, tz, h);
    if let Some(a) = adding {
        total += estimate(a, &style_at(r, a));
    }
    if total <= cap + 0.01 {
        return false;
    }
    let before = total;
    // Dropping every lower-priority slot would not make room: the new one is dropped alone.
    if let Some(a) = adding
        && priority(a) > 1
    {
        let lower: f64 = day
            .slots
            .iter()
            .filter(|s| matches!(s.state.as_str(), day::VOICING | day::READY))
            .filter(|s| !s.locked && priority(s) > priority(a) && s.id != a.id && open(s))
            .filter(|s| s.at_utc().is_some_and(|x| hour_of(tz, x) == h))
            .map(|s| estimate(s, &style_at(r, s)))
            .sum();
        if total - lower > cap + 0.01 {
            return true;
        }
    }
    loop {
        if total <= cap + 0.01 {
            return false;
        }
        let mut cands: Vec<(u8, Option<DateTime<Utc>>, String, f64)> = day
            .slots
            .iter()
            .filter(|s| matches!(s.state.as_str(), day::VOICING | day::READY))
            .filter(|s| !s.locked && priority(s) > 1 && open(s))
            .filter(|s| s.at_utc().is_some_and(|a| hour_of(tz, a) == h))
            .filter(|s| adding.is_none_or(|a| a.id != s.id))
            .map(|s| {
                (
                    priority(s),
                    s.at_utc(),
                    s.id.clone(),
                    estimate(s, &style_at(r, s)),
                )
            })
            .collect();
        if let Some(a) = adding
            && priority(a) > 1
        {
            cands.push((
                priority(a),
                a.at_utc(),
                a.id.clone(),
                estimate(a, &style_at(r, a)),
            ));
        }
        cands.sort_by(|x, y| y.0.cmp(&x.0).then(y.1.cmp(&x.1)).then(y.2.cmp(&x.2)));
        let Some((_, _, id, est)) = cands.into_iter().next() else {
            return false; // only protected talk left: over the cap, it airs
        };
        total -= est;
        let note = format!("the hour had {} of {} talk", mmss(before), mmss(cap));
        if adding.is_some_and(|a| a.id == id) {
            return true;
        }
        if let Some(s) = day.slot_mut(&id) {
            s.state = day::SKIPPED.into();
            s.reason = Some("talk_cap".into());
            s.note = Some(note);
        }
    }
}

// ---------------------------------------------------------------- auto start

/// The auto program starts now: the day has no program on air, and not this one today
/// already (a user stop is respected); nor does the day before (`prev`) have one still on air
/// (a program across midnight: no second sign-on after midnight). Returns the running program.
pub fn auto_start<Tz: TimeZone>(
    day: &DayFile,
    prev: Option<&DayFile>,
    programs: &Programs,
    now: DateTime<Utc>,
    tz: &Tz,
) -> Option<Running> {
    let p = programs.auto()?;
    if let Some(dp) = &day.program
        && (dp.on_air(now) || dp.name.eq_ignore_ascii_case(&p.name))
    {
        return None;
    }
    if prev
        .and_then(|d| d.program.as_ref())
        .is_some_and(|dp| dp.on_air(now))
    {
        return None;
    }
    let (s, e) = p.auto_span(now, tz)?;
    // Seen late (the writer was not running): from now, so the sign-on still airs.
    let s = if now - s > Duration::minutes(10) {
        trunc_minute(now)
    } else {
        s
    };
    let date = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok()?;
    if ldate(tz, s) != date {
        return None;
    }
    Some(Running::new(p, s, e, None, tz))
}

/// The program part of opening `day` at `now`: a program of the day before (`prev`) still on
/// air comes over (one started before this fix wrote only its first date), else the auto
/// program starts ([`auto_start`]). Returns the program it auto-started, whose other dates the
/// caller writes too.
pub fn auto_open<Tz: TimeZone>(
    day: &mut DayFile,
    prev: Option<&DayFile>,
    programs: &Programs,
    now: DateTime<Utc>,
    tz: &Tz,
) -> Option<Running> {
    if day.program.is_none()
        && let Some(dp) = prev
            .and_then(|d| d.program.as_ref())
            .filter(|dp| dp.on_air(now))
    {
        day.program = Some(dp.clone());
        return None;
    }
    let r = auto_start(day, prev, programs, now, tz)?;
    day.program = Some(r.day_program("auto"));
    Some(r)
}

// ---------------------------------------------------------------- the pass

/// What the pass needs besides the day file.
pub struct Ctx<'a, Tz: TimeZone> {
    pub sched: &'a Schedule,
    pub programs: &'a Programs,
    pub tz: &'a Tz,
    pub now: DateTime<Utc>,
    /// The calendar's meetings; `None` = unknown (blocks stay as they are).
    pub events: Option<&'a [MeetingEv]>,
}

/// The running program of a day file (`None`: no program, or its name is not configured any
/// more: the day then keeps what it has).
pub fn running_of<Tz: TimeZone>(day: &DayFile, programs: &Programs, tz: &Tz) -> Option<Running> {
    let dp = day.program.as_ref()?;
    let p = programs.find(&dp.name)?;
    Running::from_day(p, dp, tz)
}

/// Bring the day file in step (module docs). Returns whether anything changed.
pub fn refresh<Tz: TimeZone>(day: &mut DayFile, ctx: &Ctx<Tz>) -> bool {
    let before = day.clone();
    let Some(date) = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok() else {
        return false;
    };
    if day.program.is_none() {
        ctx.sched.reexpand(day, ctx.tz, ctx.now);
        return *day != before;
    }
    let Some(r) = running_of(day, ctx.programs, ctx.tz) else {
        return false;
    };
    let tz = ctx.tz;
    let now = ctx.now;
    if let Some(dp) = day.program.as_mut() {
        let h = r.prog.hash(r.started_at);
        if dp.hash != h {
            dp.hash = h;
            let fresh = r.day_program(&dp.started_by);
            dp.dayparts = fresh.dayparts;
            dp.mode = fresh.mode;
            dp.preset = fresh.preset;
        }
    }
    meeting_blocks(day, &r, ctx, date);
    quiet_blocks(day, &r, tz, now, date);
    let groups = groups(day, &r.prog);
    // A meeting at the program start: the sign-on airs when it ends.
    let sign_on_at = groups
        .iter()
        .find(|g| g.start <= r.started_at && r.started_at < g.end)
        .map(|g| g.end.min(r.ends_at));
    clock_slots(day, &r, ctx, date, sign_on_at);
    meeting_slots(day, &r, tz, now, &groups);
    hold_pass(day, &r, tz, now);
    talk_cap(day, &r, tz, now);
    day.sort();
    *day != before
}

/// A run of live meeting blocks that share one silence.
#[derive(Debug, Clone)]
struct Group {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    /// Block ids in start order.
    ids: Vec<String>,
    /// The block whose end is the group's end (its welcome back airs).
    last: String,
}

fn groups(day: &DayFile, p: &Program) -> Vec<Group> {
    let gap = Duration::minutes(p.meeting_join_gap_minutes as i64);
    let mut v: Vec<(DateTime<Utc>, DateTime<Utc>, String)> = day
        .blocks
        .iter()
        .filter(|b| b.kind == "meeting" && b.live())
        .filter_map(|b| Some((b.start()?, b.end()?, b.id.clone())))
        .collect();
    v.sort();
    let mut out: Vec<Group> = vec![];
    for (s, e, id) in v {
        if let Some(g) = out.last_mut()
            && s < g.end + gap
        {
            g.ids.push(id.clone());
            if e >= g.end {
                g.end = e;
                g.last = id;
            }
            continue;
        }
        out.push(Group {
            start: s,
            end: e,
            ids: vec![id.clone()],
            last: id,
        });
    }
    out
}

fn meeting_blocks<Tz: TimeZone>(day: &mut DayFile, r: &Running, ctx: &Ctx<Tz>, date: NaiveDate) {
    let (tz, now) = (ctx.tz, ctx.now);
    let end = r.end();
    let silence = r.prog.meetings == "silence";
    // Past the program's end (stopped): upcoming meeting blocks are cancelled.
    for b in day.blocks.iter_mut() {
        if b.kind == "meeting"
            && b.state == "upcoming"
            && !b.locked
            && b.start().is_some_and(|s| s > now && (s >= end || !silence))
        {
            b.state = "cancelled".into();
        }
    }
    let Some(events) = ctx.events else { return };
    if !silence {
        return;
    }
    let mut want: BTreeMap<String, Block> = BTreeMap::new();
    // Only agreed meetings get a silence ("maybe" ones are only mentioned).
    for e in events.iter().filter(|e| !e.maybe) {
        // A meeting that starts in the program keeps its real end (one running past the
        // program's end is still a meeting: its silence and the rundown say until when).
        let (s, en) = (e.starts_at.max(r.started_at), e.ends_at);
        if en <= s || s >= end || ldate(tz, s) != date {
            continue;
        }
        let id = format!("{}-meeting-{}", lid(tz, s), key8(&e.uid, e.starts_at));
        want.insert(
            id.clone(),
            Block {
                id,
                kind: "meeting".into(),
                starts_at: day::ts(s),
                ends_at: day::ts(en),
                action: "silence".into(),
                state: "upcoming".into(),
                locked: false,
                title: e
                    .title_on_air
                    .as_ref()
                    .map(|t| crate::util::truncate(t, 120)),
                title_hidden: e.title_hidden.map(String::from),
                label: None,
                event_uid: Some(e.uid.clone()),
                daypart: r.daypart_at(s),
                updated_at: None,
                extra: Default::default(),
            },
        );
    }
    // The same occurrence (uid and start) under another id (made by the player, or an older
    // key): the existing block stands for it.
    let same = |b: &Block, w: &Block| b.event_uid == w.event_uid && b.starts_at == w.starts_at;
    let alias: BTreeMap<String, String> = day
        .blocks
        .iter()
        .filter(|b| b.kind == "meeting" && b.state != "cancelled" && !want.contains_key(&b.id))
        .filter_map(|b| {
            want.values()
                .find(|w| same(b, w))
                .map(|w| (w.id.clone(), b.id.clone()))
        })
        .collect();
    for (wid, bid) in &alias {
        if let Some(w) = want.remove(wid) {
            want.insert(
                bid.clone(),
                Block {
                    id: bid.clone(),
                    ..w
                },
            );
        }
    }
    for b in day.blocks.iter_mut().filter(|b| b.kind == "meeting") {
        if b.locked || b.start().is_none_or(|s| s <= now) {
            continue;
        }
        match want.get(&b.id) {
            Some(w) if b.state == "upcoming" || b.state == "cancelled" => {
                b.state = "upcoming".into();
                b.ends_at = w.ends_at.clone();
                b.title = w.title.clone();
                b.title_hidden = w.title_hidden.clone();
                b.daypart = w.daypart.clone();
            }
            Some(_) => {}
            None if b.state == "upcoming" => b.state = "cancelled".into(),
            None => {}
        }
    }
    for (id, w) in want {
        if day.block(&id).is_none() && w.end().is_some_and(|e| e > now) {
            day.blocks.push(w);
        }
    }
}

fn quiet_blocks<Tz: TimeZone>(
    day: &mut DayFile,
    r: &Running,
    tz: &Tz,
    now: DateTime<Utc>,
    date: NaiveDate,
) {
    let want = r.quiet_blocks(date, tz);
    for b in day.blocks.iter_mut().filter(|b| b.kind == "quiet") {
        if b.locked || b.start().is_none_or(|s| s <= now) {
            continue;
        }
        let w = want.iter().find(|w| w.id == b.id);
        match w {
            Some(w) if b.state == "upcoming" || b.state == "cancelled" => {
                b.state = "upcoming".into();
                b.ends_at = w.ends_at.clone();
                b.label = w.label.clone();
                b.daypart = w.daypart.clone();
            }
            Some(_) => {}
            None if b.state == "upcoming" => b.state = "cancelled".into(),
            None => {}
        }
    }
    for w in want {
        if day.block(&w.id).is_none() && w.end().is_some_and(|e| e > now) {
            day.blocks.push(w);
        }
    }
}

fn clock_slots<Tz: TimeZone>(
    day: &mut DayFile,
    r: &Running,
    ctx: &Ctx<Tz>,
    date: NaiveDate,
    sign_on_at: Option<DateTime<Utc>>,
) {
    let (tz, now) = (ctx.tz, ctx.now);
    // The [schedule] clock makes nothing from the program's start: while it is on air and,
    // after its end, for the rest of that day (`after_end`: the music plays on); a stop gives
    // the clock back from the stop.
    let excl_end = match r.stopped_at {
        Some(s) => s,
        None => {
            let d = ldate(tz, r.ends_at).succ_opt().unwrap_or(date);
            tz.from_local_datetime(&d.and_hms_opt(0, 0, 0).expect("midnight"))
                .earliest()
                .map(|x| x.with_timezone(&Utc))
                .unwrap_or(r.ends_at)
        }
    };
    let mut fresh: Vec<Slot> = ctx
        .sched
        .expand(date, tz)
        .into_iter()
        .filter(|s| {
            s.at_utc()
                .is_some_and(|a| a < r.started_at || a >= excl_end)
        })
        .collect();
    let mine = r.slots(date, tz, sign_on_at);
    fresh.retain(|f| !mine.iter().any(|m| m.id == f.id));
    fresh.extend(mine);
    let ids: std::collections::BTreeSet<&str> = fresh.iter().map(|s| s.id.as_str()).collect();
    day.slots.retain(|s| {
        !(s.origin == "clock"
            && !ids.contains(s.id.as_str())
            && s.at_utc().is_some_and(|a| a + s.window() > now)
            && s.state == day::EMPTY
            && !s.locked)
    });
    for s in day.slots.iter_mut() {
        if s.origin == "clock"
            && !ids.contains(s.id.as_str())
            && s.at_utc().is_some_and(|a| a > now)
            && !s.locked
            && matches!(s.state.as_str(), day::PLANNED | day::WRITING | day::VOICING)
        {
            s.state = day::SKIPPED.into();
            s.reason = Some("superseded".into());
            s.note = Some("the program changed".into());
        }
    }
    for f in fresh {
        match day.slot_mut(&f.id) {
            Some(s) => {
                if s.origin == "clock" && !s.locked && s.state == day::EMPTY {
                    s.window_minutes = f.window_minutes;
                    s.policy = f.policy;
                    s.label = f.label;
                    s.routine = f.routine;
                    s.program = f.program;
                    s.daypart = f.daypart;
                }
            }
            None => {
                if f.at_utc().is_some_and(|a| a + f.window() > now) {
                    day.slots.push(f);
                }
            }
        }
    }
    day.clock_hash = Some(ctx.sched.hash());
}

fn meeting_slots<Tz: TimeZone>(
    day: &mut DayFile,
    r: &Running,
    tz: &Tz,
    now: DateTime<Utc>,
    groups: &[Group],
) {
    let p = &r.prog;
    let silence = p.meetings == "silence";
    // id -> (slot as wanted, joined: skipped `meeting`)
    let mut want: BTreeMap<String, (Slot, bool)> = BTreeMap::new();
    if silence {
        for g in groups {
            for (i, bid) in g.ids.iter().enumerate() {
                let Some(b) = day.block(bid) else { continue };
                if b.locked || b.state != "upcoming" {
                    continue; // the player owns it now; its slots stay as they are
                }
                let (Some(bs), Some(be), Some(key), Some(uid)) =
                    (b.start(), b.end(), block_key(bid), b.event_uid.clone())
                else {
                    continue;
                };
                let mk = |id: String, at: DateTime<Utc>, routine: &str, label: &str| {
                    let mut s = Slot::new(id, at, "routine", "reminder");
                    s.routine = Some(routine.into());
                    s.hardness = "hard".into();
                    s.label = Some(label.into());
                    s.event_uid = Some(uid.clone());
                    s.block_id = Some(bid.clone());
                    s.program = Some(p.name.clone());
                    s.daypart = r.daypart_at(at.clamp(r.started_at, r.ends_at));
                    s
                };
                let at_start = g.start <= r.started_at;
                if bs > r.started_at && bs > now && p.meeting_before_minutes > 0 && !at_start {
                    let at =
                        (bs - Duration::minutes(p.meeting_before_minutes as i64)).max(r.started_at);
                    // The id keeps the planned time (stable across runs); a reminder first
                    // planned after that time is due now (short notice: it still airs).
                    let id = before_id(tz, at, key);
                    let due = if at < now { now } else { at };
                    want.insert(
                        id.clone(),
                        (mk(id, due, "meeting_before", "meeting reminder"), i > 0),
                    );
                }
                if p.meeting_after && !at_start && g.end < r.ends_at {
                    let id = after_id(tz, be, key);
                    want.insert(
                        id.clone(),
                        (mk(id, be, "meeting_after", "welcome back"), g.last != *bid),
                    );
                }
            }
        }
    }
    let live_uids: Vec<String> = day
        .blocks
        .iter()
        .filter(|b| b.kind == "meeting" && b.live())
        .filter_map(|b| b.event_uid.clone())
        .collect();
    let stopped = r.stopped_at.is_some_and(|s| s <= now);
    let blocks = day.blocks.clone();
    let mut remove = vec![];
    for s in day.slots.iter_mut() {
        if s.origin != "reminder" || s.locked || DONE.contains(&s.state.as_str()) {
            if let Some((w, joined)) = want.get(&s.id)
                && !s.locked
                && s.state == day::SKIPPED
                && matches!(s.reason.as_deref(), Some("meeting") | Some("superseded"))
                && !*joined
                && s.at_utc().is_some_and(|a| a > now)
            {
                // Un-joined, or the meeting came back: it airs again.
                s.clear();
                s.block_id = w.block_id.clone();
            }
            continue;
        }
        match want.get(&s.id) {
            Some((w, joined)) => {
                s.routine = w.routine.clone();
                s.block_id = w.block_id.clone();
                s.event_uid = w.event_uid.clone();
                s.program = w.program.clone();
                s.daypart = w.daypart.clone();
                if s.label.is_none() {
                    s.label = w.label.clone();
                }
                if *joined {
                    s.clear();
                    s.state = day::SKIPPED.into();
                    s.reason = Some("meeting".into());
                    s.note = Some("one silence with the meeting before".into());
                }
            }
            None => match s.routine.as_deref() {
                Some("meeting_before") if stopped && s.state == day::EMPTY => {
                    remove.push(s.id.clone());
                }
                Some("meeting_before") if stopped => {
                    // Back to a plain calendar reminder (no program: Part B).
                    s.routine = Some("reminder".into());
                    s.block_id = None;
                    s.program = None;
                    s.daypart = None;
                }
                // The player owns its block now (active, done, locked): its slots stay.
                _ if s
                    .block_id
                    .as_deref()
                    .and_then(|b| blocks.iter().find(|x| x.id == b))
                    .is_some_and(|b| b.locked || matches!(b.state.as_str(), "active" | "done")) => {
                }
                Some("meeting_before" | "meeting_after") if s.at_utc().is_some_and(|a| a > now) => {
                    s.state = day::SKIPPED.into();
                    s.reason = Some("superseded".into());
                    s.note = Some("the meeting moved or was cancelled".into());
                }
                Some("reminder")
                    if silence
                        && !stopped
                        && s.event_uid.as_ref().is_some_and(|u| live_uids.contains(u)) =>
                {
                    s.state = day::SKIPPED.into();
                    s.reason = Some("superseded".into());
                    s.note = Some("the program's meeting reminder airs instead".into());
                }
                _ => {}
            },
        }
    }
    day.slots.retain(|s| !remove.contains(&s.id));
    for (id, (w, joined)) in want {
        if day.slot(&id).is_some() || w.at_utc().is_none_or(|a| a + Duration::minutes(10) <= now) {
            continue;
        }
        let mut w = w;
        if joined {
            w.state = day::SKIPPED.into();
            w.reason = Some("meeting".into());
            w.note = Some("one silence with the meeting before".into());
        }
        day.slots.push(w);
    }
}

/// The block holds this clock slot: its window ends inside the block (the sign-off: its time
/// is inside, so it folds into the meeting's reminder).
fn holds(b: &Block, s: &Slot) -> bool {
    let (Some(bs), Some(be), Some(at)) = (b.start(), b.end(), s.at_utc()) else {
        return false;
    };
    if s.routine.as_deref() == Some("sign_off") {
        return b.kind == "meeting" && bs < at && at <= be;
    }
    let we = at + s.window();
    bs < we && we <= be
}

fn hold_pass<Tz: TimeZone>(day: &mut DayFile, _r: &Running, tz: &Tz, now: DateTime<Utc>) {
    let blocks = day.blocks.clone();
    let live = |kind: &str| -> Vec<&Block> {
        blocks
            .iter()
            .filter(|b| b.kind == kind && b.live())
            .collect()
    };
    let (meet, quiet) = (live("meeting"), live("quiet"));
    for s in day.slots.iter_mut() {
        if s.origin != "clock" || s.locked {
            continue;
        }
        let open = s.at_utc().is_some_and(|a| a + s.window() > now);
        // Un-hold: the block went, or no longer covers it.
        if s.state == day::SKIPPED
            && matches!(s.reason.as_deref(), Some("meeting") | Some("quiet"))
            && open
        {
            let ok = s
                .block_id
                .as_deref()
                .and_then(|id| blocks.iter().find(|b| b.id == id))
                .is_some_and(|b| b.live() && holds(b, s));
            if !ok {
                s.clear();
                s.block_id = None;
            }
        }
        if !open || !matches!(s.state.as_str(), day::EMPTY | day::VOICING | day::READY) {
            continue;
        }
        let by = meet
            .iter()
            .find(|b| holds(b, s))
            .map(|b| (*b, "meeting"))
            .or_else(|| quiet.iter().find(|b| holds(b, s)).map(|b| (*b, "quiet")));
        if let Some((b, why)) = by {
            s.clear();
            s.state = day::SKIPPED.into();
            s.reason = Some(why.into());
            s.block_id = Some(b.id.clone());
            if s.routine.as_deref() == Some("sign_off") {
                s.note = Some("said in the meeting reminder".into());
            }
        }
    }
    // Hard one-offs inside a meeting or a quiet block wait for its end (the player airs them
    // after the welcome back, or when the quiet ends); the note says so.
    for s in day.slots.iter_mut() {
        if s.hardness != "hard"
            || s.origin == "reminder"
            || s.origin == "clock"
            || s.locked
            || s.block_id.is_some()
            || DONE.contains(&s.state.as_str())
        {
            continue;
        }
        let Some(at) = s.at_utc() else { continue };
        let inside =
            |b: &&&Block| b.start().is_some_and(|x| x <= at) && b.end().is_some_and(|x| at < x);
        let by = meet
            .iter()
            .find(inside)
            .map(|b| (*b, "meeting"))
            .or_else(|| quiet.iter().find(inside).map(|b| (*b, "quiet")));
        if let Some((b, why)) = by {
            s.block_id = Some(b.id.clone());
            s.note = Some(format!(
                "held: {why} until {}",
                hm(tz, b.end().unwrap_or(at))
            ));
        }
    }
}

fn talk_cap<Tz: TimeZone>(day: &mut DayFile, r: &Running, tz: &Tz, now: DateTime<Utc>) {
    // Hours of the program from now on.
    let mut h = hour_of(tz, now.max(r.started_at));
    while h < r.end() {
        fit_hour(day, r, tz, h, now, None);
        // Room again: talk_cap skips come back (highest priority first).
        let cap = r.talk_cap_seconds(h.max(r.started_at));
        let mut total = hour_talk(day, r, tz, h);
        let mut back: Vec<(u8, Option<DateTime<Utc>>, String)> = day
            .slots
            .iter()
            .filter(|s| s.state == day::SKIPPED && s.reason.as_deref() == Some("talk_cap"))
            .filter(|s| !s.locked)
            .filter(|s| {
                s.at_utc()
                    .is_some_and(|a| hour_of(tz, a) == h && a + s.window() > now)
            })
            .map(|s| (priority(s), s.at_utc(), s.id.clone()))
            .collect();
        back.sort();
        for (_, _, id) in back {
            let est = day
                .slot(&id)
                .map(|s| estimate(s, &style_at(r, s)))
                .unwrap_or(0.0);
            if total + est <= cap + 0.01
                && let Some(s) = day.slot_mut(&id)
            {
                s.clear();
                total += est;
            }
        }
        h += Duration::hours(1);
    }
}

// ---------------------------------------------------------------- start / stop

/// Write `r` as the day's program (`started_by`), replacing one on air (a switch: the old
/// one's future slots leave the plan), and refresh. Every date the span touches.
pub fn start_program<Tz: TimeZone>(
    home: &Path,
    r: &Running,
    started_by: &str,
    ctx: &Ctx<Tz>,
) -> anyhow::Result<Vec<DayFile>> {
    let mut out = vec![];
    for date in r.dates(ctx.tz) {
        let (d, _) = day::update(
            home,
            date,
            ctx.now,
            || ctx.sched.new_day(date, ctx.tz),
            |d| {
                d.program = Some(r.day_program(started_by));
                refresh(d, ctx);
            },
        )?;
        out.push(d);
    }
    Ok(out)
}

/// Stop the program on air: `stopped_at` = now (rounded down to the minute) in today's and
/// tomorrow's files, then refresh. Returns the name, or `None` when nothing was on air.
pub fn stop_program<Tz: TimeZone>(home: &Path, ctx: &Ctx<Tz>) -> anyhow::Result<Option<String>> {
    let now = ctx.now;
    let today = ldate(ctx.tz, now);
    let mut name = None;
    for date in [today, today.succ_opt().unwrap_or(today)] {
        let Some(cur) = day::read(home, date)? else {
            continue;
        };
        let Some(dp) = &cur.program else { continue };
        if !(dp.on_air(now) || dp.started().is_some_and(|s| s > now) && dp.stopped().is_none()) {
            continue;
        }
        day::update(
            home,
            date,
            now,
            || ctx.sched.new_day(date, ctx.tz),
            |d| {
                if let Some(p) = d.program.as_mut() {
                    let st = trunc_minute(now).max(p.started().unwrap_or(now));
                    p.stopped_at = Some(day::ts(st));
                    name = Some(p.name.clone());
                }
                refresh(d, ctx);
            },
        )?;
    }
    Ok(name)
}

/// A live meeting block covers this event (the program's meeting_before is its reminder: the
/// calendar poller writes none).
pub fn covered_by_program(home: &Path, uid: &str, start: DateTime<Utc>) -> bool {
    let date = start.with_timezone(&chrono::Local).date_naive();
    let Ok(Some(d)) = day::read(home, date) else {
        return false;
    };
    d.program.is_some()
        && d.blocks.iter().any(|b| {
            b.kind == "meeting" && b.state != "cancelled" && b.event_uid.as_deref() == Some(uid)
        })
}

#[cfg(test)]
#[path = "rundown_tests.rs"]
mod tests;
