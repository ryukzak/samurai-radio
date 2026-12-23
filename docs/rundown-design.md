# Rundown: programs, the program clock and slots

> **Historical design doc.** Written for the P1 rundown milestone and kept as the record of that design.
> Some of it no longer describes the station: manual mode (`air_mode = "manual"`, slots waiting as
> suggestions) was removed on 2026-12-22 (the day view; the station prepares and airs each slot itself).
> For what is true now, read contracts/README.md and the player's CHECKPOINT.md.

Status: design for review (P1, branch `track/prog-contract`). Contract: `contracts/slots.v1.schema.json`
(additive, still v1) and contracts/README.md "Programs (rundown, v1 additive)". This file was
`docs/slots-design.md`; the view SCHEDULE is now called RUNDOWN.

User's asks (2026-12-19): "RUNDOWN - nice for me. Let's design presets (2, 4, 6 hour programs, and working
day program). What I want to configure in it: start time, how freq news, your ideas?", then: "1. yes
[Workday 09:00-18:00, lunch quiet]. 2. No [do not simply mute for meetings]. But announce 5 minutes before
will be nice. 3. maybe 3-5 [talk cap min/hour]. Also -- add something about meeting from the calendar. For
example -- plan it as a silence in the middle (and show it), and add announce before and 'nice to see you
again' like message after."

How to read it: **Part A** (sections P1 to P12) is new: programs, presets, dayparts, meeting and quiet
blocks, the talk cap. **Part B** (sections 1 to 11) is the slot machinery from the slots milestone, unchanged
except for the name RUNDOWN; code comments that cite "docs/slots-design.md section N" mean Part B section N.

# Part A. Programs

## P1. In one paragraph

A **program** is a named plan for a stretch of the day: "2h focus", "4h half day", "6h", "Workday", or the
user's own `[[program]]` in `config.toml`. One program is on air at a time; it starts now (Programs picker,
`P`) or by itself at a set time on set days. When it starts, it is expanded into the day file's slots like
the old clock, but from its own settings: sign-on, the top-of-hour station id, news every 15/30/60 minutes
(skipped when nothing is new), weather, a "what's on later" tease, a day or week retro, sign-off. Dayparts
split it into parts with their own settings ("Morning show", "Lunch" quiet, "Afternoon", "Wrap-up"). The
calendar adds **meeting blocks**: planned silence in the middle of the program, shown in the RUNDOWN, with a
reminder five minutes before and a "welcome back, nice to see you again" jingle right after. **Quiet blocks**
(lunch) keep the music and hold the talk. A **talk cap** (3 to 5 minutes of talk per hour, default 4) drops
the lowest-priority talk first. The writer fills, the voice voices, the player airs: Part B, unchanged.

## P2. Terms

| Term | Meaning |
|---|---|
| program | A `[[program]]` table (or a built-in preset): start, length or end, days, settings, dayparts, quiet blocks. Generates the rundown. |
| preset | One of four built-in programs (`focus-2h`, `half-day-4h`, `long-6h`, `workday`), written out in `contracts/fixtures/config/programs.toml`. A user program copies one with `preset = "<id>"` and overrides keys. |
| active program | The one on air: the day file's `program` object (name, `started_at`, `ends_at`, dayparts). Absent: no program, the `[schedule]` clock (Part B) as before. |
| daypart | A named part of a program with its own settings (`[[program.daypart]]`). The RUNDOWN header shows the current one: "ON AIR: Workday · Afternoon · until 17:00". |
| time spec | `"HH:MM"` local time; `"+H:MM"` after the program start; `"-H:MM"` before the program end. Presets that start "now" use relative times. |
| block | A span of the rundown that is not a jingle: day file `blocks[]`. |
| meeting block | A calendar event inside the program (`meetings = "silence"`): planned silence. The music fades out at its start and resumes at its end; no jingle airs inside it. |
| quiet block | Music only (lunch): every jingle is held except hard calendar reminders. A `quiet` list entry or a `quiet = true` daypart. |
| held | A jingle that would air inside a block waits for the block to end (hard one-offs) or is skipped with reason `meeting` / `quiet` (clock slots whose window ends inside the block). The RUNDOWN shows both as "held". |
| talk | Seconds of jingles in a clock hour (local `HH:00` to `HH:59`): aired, plus ready/voicing/planned estimates. |
| talk cap | `talk_cap_min_per_hour`: the most talk in a clock hour. Over it, the lowest-priority talk is dropped (`talk_cap`). |

## P3. Config: `[[program]]`

All keys but `name` are optional; missing keys come from `preset`, then from these defaults. The schema is
`$defs/program` (`$defs/daypart`, `$defs/span`, `$defs/time_spec`); TOML maps 1:1.

| Key | Values (default) | Meaning |
|---|---|---|
| `name` | text | Unique; shown in the picker and the header. |
| `preset` | focus-2h, half-day-4h, long-6h, workday | Start from this preset; keys here override it (lists replace, not merge). |
| `auto` | bool (false) | Starts by itself at `start` on `days` (start must be HH:MM). At most one program. |
| `start` | "now" or "HH:MM" ("now") | When it starts. "now" = when picked. |
| `length` / `end` | "2h", "4h30m" / "HH:MM" | How long, or until when. Exactly one. |
| `days` | mon..sun (all) | Days it may run; auto start only on these; the picker warns outside them. |
| `mode` | manual, auto (absent: keep) | Air mode it sets when it starts (the picker's default for a new program is manual). `A` still toggles. |
| `sign_on` / `sign_off` | bool (true) | Opening at the start (names today's meetings from the calendar), closing at the end. |
| `news_every` | 0, 15, 30, 60 (30) | 30 = :15 :45; 60 = :30; 15 = :15 :30 :45 (the :00 is the station id); 0 = no clock news. Policy if_news: skipped when nothing is new. |
| `news_at` | ["MM", ...] | Explicit news minutes; overrides `news_every`. |
| `news_style` | brief, roundup (brief) | brief: 1-2 stories, ~15 s. roundup: up to 5, ~45 s. |
| `top_of_hour` | bool (true) | Station id + time check at every whole hour inside the program. |
| `weather_every` | 0..12 hours (0) | Repo & CI weather (if_due) at start + 0:05, then every N hours. |
| `weather_at` | [time spec] | Explicit weather times; overrides `weather_every`. |
| `tease_at` | [time spec] | "What's on later": the next meetings and the rest of the rundown; skipped when nothing is later. |
| `end_with` | none, day_retro, week_retro_fri (none) | A retro before the sign-off; week_retro_fri = day retro Mon-Thu, week retro on Friday. |
| `end_with_at` | time spec ("-0:30") | When that retro airs (a daypart's `retro_at` wins). |
| `after_end` | music, stop (music) | After the sign-off: the music plays on with no clock jingles, or the player pauses. |
| `talk_cap_min_per_hour` | 1..10 (4) | Talk cap. The TUI offers 3, 3.5, 4, 4.5, 5. |
| `merge_news` | bool (true) | Merge news airs by itself (hard), as today. false: merge scripts only go to the studio. |
| `meetings` | silence, remind, ignore (silence) | silence: meeting blocks (P6.6). remind: only the reminder before; the music plays on. ignore: nothing. |
| `meeting_before_minutes` | 0..30 (5) | The reminder airs this long before the start. 0: no reminder. |
| `meeting_after` | bool (true) | The "welcome back" jingle at the end of a meeting block. |
| `meeting_fade_seconds` | 0..30 (6) | Music fade out at the start, fade in after the welcome back. |
| `meeting_join_gap_minutes` | 0..60 (10) | Meetings closer than this share one silence (no welcome back between them, no second reminder). |
| `hosts` | one, alternate, by_daypart (one) | Who announces. Stored now; acts in the cast step (later). |
| `host` | text | The host for the program or a daypart (by_daypart). |
| `quiet` | [{from, to, label}] | Quiet blocks (music only). |
| `[[program.daypart]]` | name, from, to, quiet, retro_at, + any setting above from `news_every` to `host` | Dayparts, in time order, no overlap. Time outside every daypart uses the program's settings. |

Example (`contracts/fixtures/config/programs.user.toml`):

```toml
[[program]]
name = "My workday"
preset = "workday"
auto = true                  # starts by itself at 09:00 on Mon-Fri
talk_cap_min_per_hour = 3
quiet = [{ from = "16:00", to = "16:20", label = "Tea" }]

[[program]]
name = "Deep work"
preset = "focus-2h"
length = "1h30m"
news_every = 0               # no clock news; merge news still airs
meetings = "remind"          # only the 5-minute reminder, the music plays on
```

`[schedule]` (Part B) stays: it is the clock when no program is on air. While a program is on air, the
`[schedule]` clock makes no slots inside the program's span.

## P4. The four presets

Written out in `contracts/fixtures/config/programs.toml` (and `programs.json`). Both tracks ship them
built in; a preset is never on air until the user picks it (or copies it with `auto = true`).

| Preset (id) | Span | Talk plan | Cap |
|---|---|---|---|
| 2h focus (`focus-2h`) | now + 2h | sign-on; news :15 :45 only if new (brief); station id at :00; sign-off | 3 |
| 4h half day (`half-day-4h`) | now + 4h | sign-on; news :15 :45; weather at +0:05 and +2:05; day retro at -0:15; sign-off | 4 |
| 6h (`long-6h`) | now + 6h | the 4h plan + weather every 2h (+0:05, +2:05, +4:05) + a "what's on later" tease at +2:30 (calendar) | 4 |
| Workday (`workday`) | 09:00-18:00 Mon-Fri | the dayparts below | 4 |

Workday dayparts:

| Daypart | Time | Settings |
|---|---|---|
| Morning show | 09:00-12:30 | 09:00 sign-on naming today's meetings; news :15 :45; station id at :00 |
| Lunch | 12:30-13:30 | quiet: music only |
| Afternoon | 13:30-17:00 | news hourly at :30; weather at 15:00; station id at :00 |
| Wrap-up | 17:00-18:00 | news :15 :45; 17:30 day retro (week retro on Friday); 18:00 sign-off, then music |

Meetings in all four: `silence`, reminder 5 min before, welcome back after. Every preset's mode: manual.
(The approved plan said "Morning show 9-12"; 12:00-12:30 would then belong to no daypart, so the Morning
show runs to 12:30, where Lunch starts. Decision P12.6.)

A Workday with no meetings makes 27 clock slots: 24 that can air (sign-on; station ids at 10, 11, 12, 14,
15, 16 and 17; news at 09:15 to 12:15 every 30 min = 7; news at 13:30, 14:30, 15:30, 16:30; weather 15:00;
news 17:15 and 17:45; retro 17:30; sign-off 18:00) and 3 held by Lunch (12:45 news, 13:00 station id, 13:15
news; shown as held so the user can un-skip one). The P11 tests pin this list.

## P5. Day file additions (contract summary)

All optional; a day file without them is a Part B day file. Fixture: `contracts/fixtures/state/slots-2027-01-08.json`
(a Friday Workday at 14:12, inside the Sprint review).

- `program` (`$defs/day_program`): `{name, preset?, started_at, ends_at, stopped_at?, started_by: auto|user,
  mode?, hash, dayparts: [{name, from, to, quiet?, host?}]}` (UTC instants). A program across midnight is
  written into both day files with the same `started_at`.
- `blocks[]` (`$defs/block`), sorted by `starts_at`, then id: `{id, type: meeting|quiet, starts_at, ends_at,
  action: silence|music_only, state: upcoming|active|done|cancelled, locked?, title?, title_hidden?, label?,
  event_uid?, daypart?, updated_at?}`. Ids `YYYYMMDD-HHMM-meeting-<key8>` (the 8-hex key of the event's
  reminder slot) and `YYYYMMDD-HHMM-quiet-<slug>`. A meeting block always has `event_uid` and `action:
  silence`; its `title` is present only when `[writer.calendar] read_titles` is on and no deny word matches
  (else `title_hidden`: read_titles_off | deny_word | no_title, shown and read as "a meeting"). The location
  is never stored in a block.
- Slot fields: `program`, `daypart` (the settings it was made with), `block_id` (meeting_before /
  meeting_after: their meeting; held slots: the block that holds them), `seconds` (talk length: the writer's
  estimate, then the segment's real duration from the player).
- New routines (also in script v1 and segment v1): `sign_on`, `sign_off`, `tease`, `meeting_before`,
  `meeting_after`. A meeting_before / meeting_after slot has `origin: reminder`, `hardness: hard`, `event_uid`
  and `block_id`; ids `YYYYMMDD-HHMM-reminder-<key8>` (the same id the calendar reminder slot has today, so the
  reminder simply becomes the meeting_before) and `YYYYMMDD-HHMM-reminder-<key8>-after`.
- New reasons: `meeting`, `quiet` (held by a block), `talk_cap`.

Who writes what (adds to the Part B table):

| | writer | player |
|---|---|---|
| `program` | expands an `auto` program at its start (same expansion as the player) | the Programs picker: start now, stop, switch; auto start too (whoever is first) |
| clock slots of a program, quiet blocks | expansion (same input, same ids) | expansion |
| meeting blocks | create / update / cancel from the calendar (only `upcoming`, unlocked blocks) | `upcoming → active → done`; user: end now, extend, cancel the silence (sets `locked`) |
| meeting_before / meeting_after | create, fill (like today's reminder slots) | air; skip (user) |
| `seconds` | estimate when it plans / writes | the segment's duration when the slot is ready |
| `reason: meeting / quiet` | at expansion and when blocks change; un-skips when a block is cancelled | when the user ends or extends a meeting |
| `reason: talk_cap` | at plan time (P6.4) | at airing time (P7.3) |

## P6. Generation rules

### P6.1 Resolving a program

1. Take the preset (if any), then the user's keys over it (lists replace). Then the defaults (P3).
2. Span: `start` ("now" = the moment it is picked, rounded down to the minute) to `start + length` or `end`
   (an `end` earlier than `start` means the next day). Time specs: "HH:MM" is local wall time on the span's
   dates; "+H:MM" from `started_at`; "-H:MM" from `ends_at`. Times outside the span are dropped (a "+5:00"
   weather in a 4h program makes nothing).
3. Dayparts are clipped to the span. Every instant in the span takes the settings of its daypart, else the
   program's.
4. `hash` = hash of the resolved settings + `started_at`. A different hash (config edited) re-expands the
   future exactly like `clock_hash` (Part B, README "Expansion"): new future slots are added, future clock
   slots that left the plan are removed if `empty`, else skipped `superseded`; the past never changes.

### P6.2 Start, stop, switch, auto start

- **Start now** (picker Enter): lock the day file, write `program` (`started_by: user`), expand, unlock. A
  program with `start = "HH:MM"` started early or late keeps its `end` ("Workday" picked at 10:40 runs to
  18:00 and skips the sign-on time that passed: its sign-on airs now); a program with `length` runs from now.
- **Auto start**: the one `auto = true` program starts at `start` on `days`, written by whoever (writer or
  player) sees the time first, same result. It does not replace a program that is already on air (the user's
  pick wins; the picker says "Workday would start at 09:00; on air: 2h focus until 10:15").
- **Stop** (picker `x`): `stopped_at` = now; future clock slots of the program: `empty` ones removed, others
  skipped `superseded`; future meeting blocks cancelled with their meeting_after slots (`superseded`); a
  future meeting_before turns back into a plain calendar reminder (`routine: reminder`, same id), because
  with no program the `[writer.calendar]` reminders work as before (Part B).
- **Switch**: stop + start in one locked write. A slot already `ready` from the old program stays (the user
  may still air it), unless the new program has a slot at the same time and kind.
- **End**: at `ends_at` the program is over: no new clock slots; `after_end` decides the music.

### P6.3 The clock of a daypart

For every daypart (or the whole program when it has none), in its own time range:

| Slot | Made when | Kind / routine | Policy | Window | Rules |
|---|---|---|---|---|---|
| sign-on | `sign_on`, at `started_at` | routine sign_on | always | 10 | Replaces the station id of that minute. Names today's meetings in the span (titles per privacy rules; hidden ones as "one more meeting"). |
| station id | `top_of_hour`, every `HH:00` inside the span | routine time_check | always | 10 | Not at `started_at` (sign-on) nor at `ends_at` (sign-off). |
| news | `news_every` / `news_at` minutes of every hour | news | if_news | 15 | `news_style` sets the length. The Part B news rules (gap 10, max 3/h) still hold. |
| weather | `weather_at`, else `weather_every` from `started_at` + 0:05 | routine weather | if_due | 15 | First weather of the program always fills. |
| tease | `tease_at` | routine tease | if_news ("nothing later" = nothing_new) | 10 | Calendar events in the next 3 h + notable slots (retro, weather) in the rundown. |
| retro | `end_with`, at the daypart's `retro_at`, else `end_with_at` | retro | always | 30 | week_retro_fri: on Friday it covers Monday 00:00 to now, label "end of week"; else today since `started_at`, "end of day". |
| sign-off | `sign_off`, at `ends_at` | routine sign_off | always | 5 | Then `after_end`. |

Several slots in one minute (15:00 station id + 15:00 weather) air one after the other, in this order:
hard first, then sign-on, station id, news, weather, tease, retro, sign-off (Part B collisions, 3 s apart).

### P6.4 The talk cap

Talk in a clock hour = `seconds` of every slot in that hour that is aired, ready, voicing, writing or planned
(estimates until voiced: station id 8 s, news brief 15 s / roundup 45 s, weather 20 s, tease 15 s, sign-on
30 s, sign-off 20 s, day retro 60 s, week retro 90 s, meeting_before 12 s, meeting_after 10 s, merge news
20 s). Priority, highest first:

1. never dropped (count, but are not dropped): meeting_before, meeting_after, breaking, merge news, user
   slots, locked slots, "air now"
2. sign-on, sign-off
3. retro
4. news
5. station id
6. weather
7. tease (dropped first)

When the writer plans a slot (Part B section 4, step 3), it adds the slot's estimate to the hour's talk; if
that goes over the cap it drops, among the hour's slots that have not aired, are not locked and are below
priority 1, the lowest-priority one (the latest one at equal priority) and repeats until the hour fits. A
dropped slot is `skipped` (`talk_cap`, note "the hour had 3:52 of 4:00"). Dropped news items go back to the
pool (the fold). A `talk_cap` skip is undone (back to `empty`) by the next plan run if the hour has room again
(a planned slot was skipped as nothing_new, a block was cancelled), while the slot can still air. The player
checks again at airing time with real durations (P7.3).

### P6.5 Quiet blocks

Made from `quiet` spans and `quiet = true` dayparts (`action: music_only`). Clock slots whose window ends
inside a quiet block are made `skipped` (`quiet`, `block_id`): shown as held, the user may un-skip one (X).
Hard one-offs (merge news, breaking, user hard slots) wait for the block's end and air then (hard first, by
`at`). Only meeting_before (and a meeting_after whose meeting ends inside the quiet block) airs inside.

### P6.6 Meetings from the calendar

The writer's calendar reader (`[writer.calendar]`: the work calendar, all-day / free / declined events skipped)
lists the events that overlap the program's span, every poll (60 s). For each, with `meetings = "silence"`:

1. **Block**: `type: meeting`, `action: silence`, `starts_at` / `ends_at` = the event's (clipped to the
   program span), `title` or `title_hidden` by the privacy rules, `state: upcoming`.
2. **Before**: a hard slot, `routine: meeting_before`, `origin: reminder`, at `starts_at -
   meeting_before_minutes` (default 5), `event_uid`, `block_id`. This IS the calendar reminder of Part B
   (same id): no second reminder is made. The writer writes it as today (the configured LLM, local by default, then claude, then the template fallback), with the
   title only when it may be read: "Attention, Samurai Radio listeners! The Sprint review begins in five
   minutes, at two o'clock. The music takes a rest; see you after the meeting!"
3. **During**: clock slots whose window ends inside the block are made `skipped` (`meeting`, `block_id`);
   their news items fold into the next news slot (Part B fold). Hard one-offs that come up during the meeting
   (merge news, breaking, a user's hard slot) wait: they stay `ready` with the note "held: meeting until 14:45"
   and air right after the welcome back.
4. **After**: a hard slot, `routine: meeting_after`, `origin: reminder`, at `ends_at`, `block_id`: "And we're
   back! Nice to see you again, folks." It may say what waited ("one merge came in while you were away") and
   when the next news is; it never reads the meeting's title again.
5. **Joined meetings**: if the next meeting starts less than `meeting_join_gap_minutes` (10) after one ends,
   the silence continues through the gap: the first meeting's meeting_after and the second's meeting_before
   are `skipped` (`meeting`). Overlapping meetings: the same (one silence over their union). Each meeting keeps
   its own block row.
6. **Edges**: a meeting that starts before the program (or before its sign-on) has no reminder, and the
   sign-on moves to the meeting's end, replacing its welcome back (one jingle). A meeting over the program's
   end: the sign-off airs as part of the reminder ("...that's the Workday on Samurai Radio; enjoy your
   meeting"), no welcome back, then `after_end`. A meeting inside a quiet block: the meeting wins (silence).
7. **Changes**: a moved event cancels its block (`state: cancelled`) and its before/after slots (`skipped`,
   `superseded`) and makes new ones (new ids: the key includes the start); a deleted or declined event cancels
   them. Slots the cancelled block held go back to `empty` while they can still air. The writer changes only
   `upcoming`, unlocked blocks; a block the user changed (`locked`) or one already `active` stays as it is.
8. `meetings = "remind"`: only step 2 (routine meeting_before, no block, the music plays on). `"ignore"`: no
   block, no welcome back; the plain `[writer.calendar]` reminder works as it does with no program (switch it
   off there to have nothing).

### P6.7 What the writer says (new routines)

| Routine | Words (template; the LLM may vary, the facts survive verbatim) | Sources |
|---|---|---|
| sign_on | "Good morning, this is Samurai Radio and the Workday is on the air. Two meetings today: the Sprint review at two, and one more at half past four." | program, calendar (span) |
| sign_off | "That's the Workday on Samurai Radio. The music plays on; see you tomorrow, folks!" | program |
| tease | "Coming up later on Samurai Radio: your Sprint review at two, the weather at three, and the end-of-week retro at half past five." | calendar (next 3 h), the rundown |
| meeting_before | P6.6 step 2 | calendar event |
| meeting_after | P6.6 step 4 | block, held slots, next news slot |

## P7. Player

### P7.1 Meeting silence

- At `starts_at - meeting_fade_seconds`: fade the music out (ending at `starts_at`), pause it (position kept),
  set the block `active`. A jingle on air at that moment finishes first, then the fade.
- While active: no jingle airs (soft slots in their window wait; hard ones wait); the NOW panel shows "SILENCE"
  with the meeting and a progress bar; Enter on a slot still airs it (the user asked).
- At `ends_at`: block `done`; the meeting_after airs over the silence (if ready; not ready within 2 min: it is
  `missed` `late` and the music resumes), then the music fades in from where it paused, then the held hard
  slots (3 s apart). A soft slot whose window is still open airs at its turn.
- Both modes: the meeting silence, meeting_before and meeting_after act by themselves in MANUAL too (like merge
  news; the user set them up in the program). Decision P12.2.
- User: `E` (on the block or in NOW) ends the meeting now (`ends_at` = now, `locked`; the welcome back airs at
  once); `>` extends by 5 min (`ends_at`, `locked`; the welcome back moves with it); `C` cancels the silence
  (`cancelled`, `locked`; the music plays on; held slots go back to their normal rules). Space during the
  silence plays the music anyway (the block stays active for jingles).
- Restart during a meeting: the block is `active`, so the player starts paused and resumes at `ends_at`.

### P7.2 Quiet blocks

The music plays. Soft slots inside are already skipped (`quiet`); hard ones wait until the block ends (the
reminder of a meeting inside the quiet block airs). Nothing fades.

### P7.3 Talk cap at airing time

Before a soft clock slot airs, the player adds its segment's real duration to the hour's aired talk; over the
cap, it skips the slot (`talk_cap`) when its priority (P6.4) is 3 or lower, otherwise it airs (sign-on, sign-off
and priority 1 always air). The header shows the hour's talk: "talk 0:28 / 4:00 this hour".

### P7.4 Header and RUNDOWN

- Header: "ON AIR: Workday · Afternoon · until 17:00" (program · daypart · daypart end); during a meeting
  "■ MEETING Sprint review · silent until 14:45"; with no program "ON AIR · #78 Nicolas Tilly" as today.
- RUNDOWN title: "RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 · talk cap 4 min/h".
- A day ribbon at the top of the RUNDOWN: one line from the program's start to its end, `─` music, `░` quiet,
  `█` meeting, `▲` now, with hour ticks and the daypart names under it.
- Daypart rule lines (`── Afternoon 13:30–17:00 · news :30 · weather 15:00 ──`) where a daypart starts.
- A meeting block is a bracket around the rows it holds: `┌ 14:00–14:45 MEETING Sprint review · silence ┐`,
  the held rows inside (`–` "held: meeting"), and its `└` row is the meeting_after. Its meeting_before is the
  row just above the bracket. A quiet block is one row `░ QUIET Lunch · music only`.
- Held rows say "held: meeting" / "held: quiet"; a news row after a meeting says "+ stories from 14:30".

## P8. TUI

### P8.1 RUNDOWN during a meeting (170 x 60)

Fri 8 Jan 2027, 14:12, Workday on air, inside the Sprint review (the fixture day file). Left column (72):
NOW, RUNDOWN (heavy border: focused), STATION, LOG. Right (98): JINGLE STUDIO with the selected block's card.

```
╔════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╗
║ ▶ ON AIR: Workday · Afternoon · until 17:00   ■ MEETING Sprint review · silent until 14:45   [MANUAL|auto]   talk 0:28 / 4:00 this hour   14:12:07                     ║
╚════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╝
┌─ NOW ────────────────────────────────────────────────────────────────┐┌─ JINGLE STUDIO ────────────────────────────────────────────────────────────────────────────────┐
│ ■ SILENCE · meeting Sprint review 14:00–14:45 (Kyoto room)           ││ [w] write  [i] routine  [r] retro  [g] git news  [p] playlist  [f] kind filter                 │
│ music paused at 41:12 of #78 Nicolas Tilly · faded out 14:00:00      ││                                                                                                │
│ ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━──── 12 / 45 min││ SELECTED · MEETING 14:00–14:45 · Sprint review · from the work calendar                        │
│ held: merge news (14:07) · airs after the welcome back               ││   state active · silence (music paused, every jingle held) · title read on air                 │
│ 14:45 welcome back (ready) → music fades in → merge news             ││   before  13:55 ✓ ROUTINE·meeting_before  aired 13:55 · 12 s                                   │
│ [E] end meeting now   [>] 5 more min   [C] cancel the silence        ││           "Attention, Samurai Radio listeners! The Sprint review begins in five                │
└──────────────────────────────────────────────────────────────────────┘│            minutes, at two o'clock, in the Kyoto room. Grab your coffee, folks!"               │
┏━ RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 · talk cap 4 min/h ━━━━━━━┓│   during  14:00 time check, 14:30 news: held · 14:07 merge news: waits                         │
┃ 09 ────────────────────────░░░░░░░───█▲███────────────██───────── 18 ┃│   after   14:45 ● ROUTINE·meeting_after  ready · 10 s                                          │
┃    09    10     11     12     13     14     15     16     17         ┃│           "And we're back! Nice to see you again, folks. One merge came in while               │
┃    Morning 09–12:30 · ░ Lunch · Afternoon 13:30–17 · Wrap-up 17–18   ┃│            you were away: that's next, right after the music."                                 │
┃    █ meeting (silence)   ░ quiet (music only)   ▲ now                ┃│                                                                                                │
┃  ▲ 13 earlier (09:00 sign-on … 12:15 news)            [h] hide past  ┃│   [End now]  [+5 min]  [+15 min]  [Cancel silence]  [Regenerate welcome back]                  │
┃ ── Lunch 12:30–13:30 · quiet, music only ─────────────────────────── ┃│                                                                                                │
┃ 12:30 ░ QUIET  Lunch · music only                          done      ┃│ THIS HOUR · 14:00–15:00 · talk 0:28 of 4:00                                                    │
┃ 13:00 – ROUTINE·time_check  held: quiet (lunch)                      ┃│   ▮▮▮▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯▯  merge 18 s · welcome back 10 s (both still to air)                 │
┃ ── Afternoon 13:30–17:00 · news :30 · weather 15:00 ──────────────── ┃│   dropped first when over: tease < weather < time check < news                                 │
┃ 13:30 ✓ NEWS   two PRs merged in samurai-radio        aired 13:31    ┃│                                                                                                │
┃ 13:55 ✓ ROUTINE·meeting_before HARD  Sprint review at 14:00  aired   ┃│ TODAY · Workday                                                                                │
┃ ┌ 14:00–14:45 MEETING Sprint review · silence · active ─────────── ┐ ┃│   09:00 sign-on: "Good morning! Two meetings today: the Sprint review at two,                  │
┃ │ 14:00 – ROUTINE·time_check  held: meeting                        │ ┃│         and one more at half past four."                          aired 09:02                  │
┃ │ 14:07 ● NEWS HARD merge  Merged: program presets · waits         │ ┃│   11:00 MEETING 1:1 with Kostya · cancelled in the calendar 10:12                              │
┃ │ ── now 14:12 · silence · music paused at 41:12 ──────────────    │ ┃│   11:45 NEWS skipped: talk cap (3:52 of 4:00, three merge news)                                │
┃ │ 14:30 – NEWS                held: meeting → stories to 15:30     │ ┃│   12:30 QUIET Lunch · music only · done                                                        │
┃▸└ 14:45 ● ROUTINE·meeting_after HARD  welcome back · ready         ┘ ┃│   16:30 MEETING a meeting (title hidden: deny word) · upcoming                                 │
┃         hard · airs at 14:45 over silence, then the music fades in   ┃│   17:30 RETRO end of week · 18:00 sign-off                                                     │
┃ 15:00 · ROUTINE·time_check  empty  · then 15:00 weather (if due)     ┃│                                                                                                │
┃       ♪ #78 Nicolas Tilly resumes at 41:12 · ~14:45–15:08            ┃│                                                                                                │
┃ 15:30 · NEWS                empty · + stories from 14:30             ┃│                                                                                                │
┃       ♪ #79 Sarah Davachi · mix                    ~15:08–16:05      ┃│                                                                                                │
┃ 16:25 · ROUTINE·meeting_before HARD  a meeting at 16:30   empty      ┃│                                                                                                │
┃ ┌ 16:30–16:50 MEETING a meeting (hidden title) · upcoming ──────── ┐ ┃│                                                                                                │
┃ │ 16:30 – NEWS                held: meeting                        │ ┃│                                                                                                │
┃ └ 16:50 · ROUTINE·meeting_after HARD  welcome back · empty         ┘ ┃│                                                                                                │
┃ ── Wrap-up 17:00–18:00 · news :15 :45 ────────────────────────────── ┃│                                                                                                │
┃ 17:00 · ROUTINE·time_check  empty                                    ┃│                                                                                                │
┃ 17:15 · NEWS                empty                                    ┃│                                                                                                │
┃ 17:30 · RETRO  end of week (Friday)                empty             ┃│                                                                                                │
┃ 17:45 · NEWS                empty                                    ┃│                                                                                                │
┃ 18:00 · ROUTINE·sign_off    empty · then music (after_end)           ┃│                                                                                                │
┃                                                                      ┃│                                                                                                │
┃ ✓aired ●ready ◐writing/voicing ○planned ·empty –skipped/held ✗missed ┃│                                                                                                │
┃ Enter air  F fill  R regen  e edit  L lock  X skip  m move  a add    ┃│                                                                                                │
┃ on a MEETING: E end now  > extend  C cancel silence   P programs     ┃│                                                                                                │
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛│                                                                                                │
┌─ STATION ────────────────────────────────────────────────────────────┐│                                                                                                │
│ writer  plan · 15:00 weather next · calendar synced 14:11   ok       ││                                                                                                │
│ voice   idle (0 queued)                                     ok       ││                                                                                                │
│ program Workday (started 09:00) · 2 meetings · 1 cancelled           ││                                                                                                │
└──────────────────────────────────────────────────────────────────────┘│                                                                                                │
┌─ LOG ────────────────────────────────────────────────────────────────┐│                                                                                                │
│ 14:07:20 player: merge news ready · held (meeting until 14:45)       ││                                                                                                │
│ 14:00:00 player: MEETING Sprint review · music faded out             ││                                                                                                │
│ 13:55:00 aired meeting reminder: Sprint review at 14:00              ││                                                                                                │
└──────────────────────────────────────────────────────────────────────┘└────────────────────────────────────────────────────────────────────────────────────────────────┘
 q quit  space pause  n next  Tab focus  s settings  A auto on/off  P programs  ? help                                                                                    
```

### P8.2 Programs picker (`P`, global)

An overlay over the right column. Presets first, then the user's `[[program]]` tables; the selected one's
rundown for today (with today's meetings from the calendar) at the bottom.

```
┏━ PROGRAMS ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                                                                              ┃
┃  ON AIR  Workday · started 09:00 (picked here) · ends 18:00 · now: Afternoon until 17:00                     ┃
┃                                                                                                              ┃
┃  PRESETS                            length      news           weather         talk cap  meetings            ┃
┃    2h focus                         2h          :15 :45 if new  –               3 min/h   silence            ┃
┃    4h half day                      4h          :15 :45         start, +2h      4 min/h   silence            ┃
┃    6h                               6h          :15 :45         every 2h        4 min/h   silence            ┃
┃  ▸ Workday                          09:00–18:00 :15 :45 / :30   15:00           4 min/h   silence            ┃
┃                                                                                                              ┃
┃  YOURS (config.toml [[program]])                                                                             ┃
┃    My workday     (workday)          09:00–18:00 :15 :45 / :30   15:00           3 min/h   silence           ┃
┃    Deep work      (focus-2h)         1h30m       –               –               3 min/h   remind            ┃
┃                                                                                                              ┃
┃  Workday · Mon–Fri · 09:00–18:00                                                                             ┃
┃    09:00 sign-on (today's meetings) · Morning show 09:00–12:30 · news :15 :45 · ID at :00                    ┃
┃    12:30 Lunch 12:30–13:30 · quiet, music only                                                               ┃
┃    13:30 Afternoon 13:30–17:00 · news :30 · weather 15:00                                                    ┃
┃    14:00 MEETING Sprint review 14:00–14:45 · silence · reminder 13:55 · welcome back 14:45                   ┃
┃    16:30 MEETING a meeting 16:30–16:50 · silence · reminder 16:25 · welcome back 16:50                       ┃
┃    17:00 Wrap-up 17:00–18:00 · 17:30 week retro (Friday) · 18:00 sign-off, then music                        ┃
┃                                                                                                              ┃
┃  Enter start now (ends 18:00)   S start at 09:00 on Mon–Fri (auto)   x stop the program   Esc close          ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

### P8.3 Keys

| Key | Where | Action |
|---|---|---|
| P | global | open the Programs picker |
| Enter | picker | start the selected program now (asks "stop Workday?" when one is on air) |
| S | picker | start it at its `start` on its `days`: writes `auto = true` on that `[[program]]` (for a preset: a new `[[program]]` with `preset = "<id>"`), clears `auto` elsewhere |
| x | picker | stop the program on air |
| E | RUNDOWN on a meeting, NOW | end the meeting now (welcome back airs, music resumes) |
| > | RUNDOWN on a meeting, NOW | extend the meeting by 5 min |
| C | RUNDOWN on a meeting | cancel the silence (the music plays on, held slots go back to normal) |
| X | RUNDOWN on a held row | un-skip it: it airs at its time despite the block (the user asked) |
| (Part B keys) | RUNDOWN | unchanged (Part B 7.2) |

No clash with today's keys: `+` / `-` stay volume, `c` stays "current". `P`, `E`, `>`, `C` are free.

Mouse: a click on the header's program opens the picker; a click on the day ribbon scrolls the RUNDOWN to that
time; the card's buttons as in Part B.

## P9. Compatibility and rollout

- Additive in v1: an old day file (no `program`, no `blocks`) means "no program" and works as before.
- **Strict readers.** Today's player reads day files with `deny_unknown_fields` and strict enums (`Reason`), and
  today's writer drops unknown fields on its read-modify-write. So both tracks must accept and keep the new
  fields (P2 and P3 below) before anything writes them. Nothing writes them until a program is started: no
  preset is on air by default and no fixture config has `auto = true` outside `programs.user.toml`. Both
  tracks should also keep fields they do not know (serde `flatten` into a map) from now on, so the next
  additive change does not need this dance.
- Script v1 / segment v1 `routine` gains five values. The voice parses unknown routines as `Unknown` and does not
  copy them into the segment; it still voices the script, and the player airs from the slot. A voice follow-up
  copies the five values through (one enum, small).
- `[schedule]` keeps working when no program is on air. A user who never opens the picker sees no change.
- The old calendar reminder (Part B) and meeting_before share the id: switching programs on and off never
  makes two reminders for one meeting.

## P10. Milestones

| Step | Track | What | Demo |
|---|---|---|---|
| P1 | contracts | this design, schema additions, fixtures, validator | `python3 contracts/validate.py` |
| P2 | writer | resolve programs (presets, overrides, time specs, dayparts), expansion with program slots and quiet blocks, meeting blocks + before/after from the calendar (fake calendar), talk cap at plan time, the five new routines' words, keep unknown fields | `make demo-prog-plan` (fake clock + fake calendar, `--no-llm`: a Workday Friday with two meetings printed as a rundown before/after) |
| P3 | player | read `program` / `blocks`, header, ribbon, daypart rules, meeting bracket rows, Programs picker (start now / scheduled / stop), keep unknown fields | `make demo-prog-view` (headless 170x60 dump of the fixture day) |
| P4 | player | meeting silence (fade, pause, hold, welcome back, resume), quiet holds, talk cap at airing time, E / > / C | `make demo-prog-air` (`--ao=null`, fake clock x60, a 2h focus with a meeting in the middle) |
| P5 | all | end-to-end Workday with the stub voice and a fake calendar | `make demo-prog-day` |

## P11. Test plan

Contract (P1, done): the fixtures validate (37 files with a TOML reader, 34 without); 26 broken copies fail
(`python3 contracts/selftest.py`): meeting_after without `block_id`, meeting_before with origin clock, a
`block_id` or daypart or program name that does not exist, a meeting block without `event_uid` or with
`music_only`, a quiet block with a title, a block ending before it starts, unsorted or duplicate blocks, an
unknown reason, a program without `hash` or with an unknown key, overlapping dayparts; in config: length and
end together, news_every 20, talk cap 12, a bad time spec, an unknown preset, two auto programs, auto with
start "now", a duplicate name, overlapping dayparts, neither length nor end, an unknown key.

Writer (P2), fake clock + fake calendar + `--no-llm`:
- Each preset resolves to the documented plan: Workday on a Monday = the 27 slots of P4 (exact ids), on a
  Saturday = nothing (auto) or the plan with a warning (picked); 2h focus started at 14:07 = sign-on 14:07,
  news 14:15 14:45 15:15 15:45, station id 15:00, sign-off 16:07; 4h at 10:00 = weather 10:05 and 12:05, retro
  13:45; 6h = weather +0:05 +2:05 +4:05, tease +2:30.
- Overrides: a user program with `preset` and two keys differs from the preset only there; lists replace.
- Time specs: "+H:MM" / "-H:MM" / "HH:MM"; outside the span dropped; across midnight two day files.
- Meetings: block + before (start - 5) + after (end); held slots `meeting`; joined meetings (gap < 10); a
  meeting at the program start moves the sign-on; a meeting over the end folds the sign-off into the reminder;
  moved / deleted / declined events cancel and remake; a hidden title never reaches the day file, a script or
  the LLM prompt (deny word, read_titles off).
- Quiet: Lunch holds the 12:45 / 13:00 / 13:15 slots; a merge news at 12:40 waits until 13:30.
- Talk cap: a fixture hour with three merge news drops the tease, then the weather, then the station id, never
  a meeting_before; freed room un-skips; cap 3 vs 5 changes the result.
- Idempotent (byte-identical second run), flock with a fake player, every written file validates.

Player (P3, P4), fixtures + fake clock + mpv `--ao=null`:
- Render: the fixture day at 14:12 matches a golden 170x60 dump (header, ribbon, brackets, held rows).
- Silence: the music fades out at the start (volume ramp sampled), is paused (mpv position unchanged for the
  block), the merge news held, the welcome back at the end, the music resumes at the paused position, the merge
  news 3 s after the welcome back; MANUAL and AUTO the same.
- E ends now, > moves the end and the welcome back, C cancels; restart inside a meeting resumes paused.
- Quiet: music plays, soft slots skipped, a reminder airs inside.
- Talk cap at airing: a long real segment skips the next weather (`talk_cap`).
- Picker: start now / S / x change the day file and config.toml as documented (headless key scripts).

End-to-end (P5): a Workday Friday with two fake meetings, the stub voice, x60 clock: every slot ends aired,
skipped or missed with a reason; the music is silent exactly during the meetings; `aired/` and the day file
agree.

## P12. Decisions for the user

1. **Meeting silence** is the default for every preset (`meetings = "silence"`); `remind` (only the 5-min
   reminder) and `ignore` are per program. OK?
2. **MANUAL and meetings.** In MANUAL, normally nothing airs by itself except merge news. Proposed: the meeting
   reminder, the silence and the welcome back act by themselves in MANUAL too (they are useless if they wait for
   Enter). Alternative: they blink like other hard slots.
3. **Overrunning meetings.** The welcome back airs at the calendar end time even if the meeting runs long. `+`
   extends by 5 min. Alternative: wait for a key press after the end (the music stays off until you come back).
4. **Breaking news during a meeting** waits until the welcome back, like everything else. Alternative: breaking
   breaks the silence.
5. **2h focus talk cap**: the plan said "2-3"; the TUI offers 3 to 5 and the preset uses 3 (the schema allows 1
   to 10, so 2 is possible by hand). OK?
6. **Workday Morning show** runs 09:00-12:30 (not 12:00), so Lunch follows directly. OK?
7. **Held rows are shown**: slots inside meetings and quiet blocks stay as "held" rows (un-skippable with X)
   instead of not being made at all. OK, or hide them?
8. **news_every = 15** gives :15 :30 :45 (the :00 is the station id), so at most three news an hour, which is
   also the news cap. OK?

# Part B. Slots: the program clock under the rundown

Unchanged from the slots milestone except the name (SCHEDULE is now RUNDOWN). With a program on air, the
program (Part A) makes the clock slots instead of `[schedule]`; everything below still holds.

## 1. In one paragraph

The station gets a program clock, like a real station's hour wheel: every hour at :00 a station id with
the time, :15 news, :30 repo and CI weather, :45 news, and every day at 17:30 the end-of-day retro. The clock
lives in `config.toml` [schedule]; each day it is expanded into slots in `state/slots-YYYY-MM-DD.json`. The
writer fills the slots 30 to 60 minutes ahead (`radio-writer plan`), skipping a news slot when there is
nothing new; the voice voices the scripts as it does today; the player airs ready slots (AUTO) or shows
them as suggestions (MANUAL). Calendar reminders, breaking news and merge news become one-off HARD slots
in the same file. In the TUI, the RUNDOWN panel takes the TIMELINE's place and job.

## 2. Terms

| Term | Meaning |
|---|---|
| clock | The template: `[[schedule.clock]]` entries, `at = "MM"` (hourly, inside `hours`) or `"HH:MM"` (daily). A daily entry replaces an hourly entry at the same minute (17:30 retro replaces the 17:30 weather). |
| slot | One planned airing: id, time, kind, state, the script/segment that fills it. |
| soft slot | All clock slots. Airs inside `[at, at + window_minutes]`, preferring an episode boundary, never cutting off a mix. Window passed without airing: `missed` (`late`). |
| hard slot | Reminders, breaking news, merge news (and user slots marked hard). Airs at `at` exactly with the radio break-in, over the music (ducked), as today's timed rows do. |
| one-off slot | A slot not from the clock: `origin` reminder, breaking, merge, user, migrated. |
| lead | How far ahead the writer fills (`lead_minutes`, default 45). |
| MANUAL / AUTO | The existing `[player] air_mode`. MANUAL: slots fill and wait as suggestions; only merge news airs by itself. AUTO: ready slots air by themselves. |
| news rules | `news_min_gap_minutes` (10) and `news_max_per_hour` (3), over news airings (kind news, any origin except breaking). Breaking and "air now" are exempt but still count for later news. |

Slot states and who moves them:

```
              writer plan                  writer             voice (implicit)      player            player
  empty ──▶ planned ──▶ writing ──▶ voicing ──────────────▶ ready ──────────▶ aired
    │          │           │          (script_id set)        (segment_id set)   (aired_at, aired/ record)
    │          └───────────┴──▶ skipped  (writer: nothing_new | nothing_changed | news_gap | news_cap | off_hours)
    ├──▶ skipped (user: X)  ◀──▶ empty (user: X again, un-skip; only while the slot can still air)
    └──▶ missed  (player: late, window/time passed not aired; expired: segment expired before airing)
```

The voice writes nothing new: the player derives `ready` from the segment whose `script_id` equals the
slot's `script_id`. A slot whose script the voice failed stays `voicing` until its time passes, then
`missed` (`late`, `note` = the voice's `last_failure.reason`).

## 3. Files (summary of the contract)

- `config.toml` [schedule]: `enabled`, `hours` ("09:00-18:00"), `days` (mon..fri), `lead_minutes` (45),
  `news_min_gap_minutes` (10), `news_max_per_hour` (3), `[[schedule.clock]]` entries (`at`, `kind`,
  `routine?`, `hardness` soft, `window_minutes` 15, `policy` always | if_news | if_due, `label?`, `days?`).
  Built-in default = `contracts/fixtures/config/schedule.toml`. `air_mode` stays in [player].
- `state/slots-YYYY-MM-DD.json`: `{v, date, tz, rev, clock_hash, slots[]}`. Slot ids are stable
  (`20261218-1415-news`, `20261218-1400-routine-time_check`, `20261218-1425-reminder-a1b2c3d4`,
  `20261218-1312-merge-4ddebbf`, `20261218-1440-user-1`); moving a slot changes `at`, not `id`.
- Every write: `flock` on `slots-YYYY-MM-DD.json.lock`, re-read, change own fields, bump `rev`, tmp + rename,
  unlock. Never hold the lock across an LLM call or rendering. Field ownership: README table.
- Scripts written for a slot: `scripts/slot-<slot id>.script.json` (`-r2`, `-r3` on regenerate, with
  `replaces`). No new script or segment fields.

## 4. Writer: `radio-writer plan`

```
radio-writer plan [--until HH:MM | --ahead MIN] [--slot ID]... [--regenerate] [--date YYYY-MM-DD]
                  [--dry-run] [--json-progress] [--json] [--no-llm]
```

| Flag | Meaning |
|---|---|
| (none) | Fill every fillable slot due from now up to now + `lead_minutes`. |
| `--until HH:MM` | Up to this local time today (a time earlier than now means tomorrow; then both day files are touched). |
| `--ahead MIN` | Up to now + MIN minutes (overrides `lead_minutes`). |
| `--slot ID` | Only these slots, whatever their time (the TUI's "fill now"). Repeatable. Ignores `--until`. |
| `--regenerate` | With `--slot`: write a new version even if the slot is voicing/ready (`slot-<id>-rN`, `replaces` the old script; the old segment stays ready until the new one is voiced). Works on a locked slot (the user asked) and keeps it locked. Without `--slot`: an error. |
| `--date` | Plan another day's file (tests, catch-up). Default: today. |
| `--dry-run` | Read only: print what would happen per slot (fill with which sources, skip with which reason, wait), write nothing (no day file, no scripts, no ledger). |
| `--json-progress` | JSON lines on stdout while working (below), for the TUI. Human log goes to stderr. |
| `--json` | With `--dry-run`: the plan as one JSON document instead of a table. |
| `--no-llm` | Template words only (tests, demos, offline: no model). |

Exit codes: 0 done (also when nothing was to do), 1 error, 3 another `plan` holds `state/writer/plan.lock`
(single instance; the TUI shows "already planning").

`--json-progress` lines (one object per line, `"v":1`):

```json
{"v":1,"event":"start","date":"2026-12-18","until":"2026-12-18T13:56:00Z","slots":4}
{"v":1,"event":"slot","id":"20261218-1430-routine-weather","state":"writing","headline":"sansara: 2 red runs"}
{"v":1,"event":"slot","id":"20261218-1430-routine-weather","state":"voicing","script_id":"slot-20261218-1430-routine-weather"}
{"v":1,"event":"slot","id":"20261218-1515-news","state":"empty","wait":"decides at 15:10: nothing new yet"}
{"v":1,"event":"slot","id":"20261218-1315-news","state":"skipped","reason":"nothing_new"}
{"v":1,"event":"done","filled":1,"skipped":1,"waiting":1,"unchanged":1,"errors":0}
```

What it does, per slot, soonest first:

1. Open (or create, from the clock) the day file. If `clock_hash` differs from the current [schedule], re-expand
   (README "Expansion").
2. Pick candidates: `at` within `[now - window, until]` (or `--slot`), state `empty`, or `planned`/`writing`
   left over by a dead run (no live `plan.lock` holder), not `locked`, origin not `merge` (merge news has its
   own path: `git-news --air-asap`). Locked, voicing, ready, aired, skipped, missed: unchanged.
3. Policy check:
   - `always` (routines, retro, user slots with a `brief`): fill.
   - `if_news` (news): the pool = inbox items not archived, not aired, and not in `source_ids` of any slot of the
     day in planned..aired. Items of a `missed` or writer-`skipped` slot return to the pool (that is the fold:
     the next news slot covers them, its headline says so). Empty pool: leave the slot `empty` until
     `at - 5 min` (more news may come), then `skipped` (`nothing_new`).
   - `if_due` (weather): the repo/CI state changed since the last aired weather slot today (first weather of
     the day always fills); otherwise `skipped` (`nothing_changed`).
   - News rules: if a news airing (aired, ready or hard news) leaves no point in `[at, at + window]` that is
     `news_min_gap_minutes` from it, or the hour already holds `news_max_per_hour`: `skipped` (`news_gap` /
     `news_cap`); its items stay in the pool.
4. Lock, re-read, set `planned` + `source_ids` + `headline`, unlock. Lock, set `writing`, unlock.
5. Write the script (existing generators: `routine`, `retro`, the news composer with the picked items; the
   slot's `brief` is passed as the instruction; the local model by default, then claude, then the template
   fallback) to `scripts/slot-<id>.script.json` (`air_hint {mode: at, at}`).
6. Lock, re-read: if the slot is still `writing` and not `locked`, set `voicing` + `script_id`; otherwise
   (the user skipped, locked or edited it meanwhile) delete the script and leave the slot as it is.

Idempotent: a second run with nothing new changes nothing and writes no file (no `rev` bump). Ids are
stable, so a crashed run is resumed by the next one. `locked` is always respected (except `--regenerate`
on that slot).

Where it runs: `radio-writer watch` (already running under `make station`) calls the same code every minute,
so no new process is needed. Other writer paths that make slots:

- Calendar (`calendar` poller / `reminder`): for each reminder it writes, it adds a one-off `hard` slot
  (`origin: reminder`, at = event start - lead, `event_uid`, id `...-reminder-<hash8 of uid+start>`), state
  `voicing` with the script. Moved or cancelled event: the slot is `skipped` (`superseded`) and a new one made.
- Breaking (`watch`): a breaking script gets a one-off `hard` slot (`origin: breaking`, at = now), `voicing`.

## 5. Voice

No change. It voices every script in `scripts/` as today, slot scripts included.

## 6. Player

### 6.1 Reading the day

Every second (with the spool scan), re-read today's day file when its `rev`/mtime changed; create it from
the clock if missing (same expansion as the writer). At local midnight switch files (yesterday's slots that
are still `ready` with a window past midnight stay airable). Derive `ready`: a `voicing` slot whose
`script_id` has a segment in `segments/` becomes `ready` (lock + write, `segment_id` set).

### 6.2 When a slot airs

- **Hard slot**: at `at`, with the break-in (sting, duck), as today's timed row. In MANUAL only `merge`
  slots air by themselves; a reminder or breaking slot in MANUAL blinks in RUNDOWN and NOW ("ready, Enter
  to air"); the user decides. Not ready at `at`: it airs as soon as it is ready while still useful (reminder:
  before the event starts; breaking: within 30 min); otherwise `missed` (`late`).
- **Soft slot** (AUTO): the first moment in `[at, at + window]` when it is ready and the news rules allow:
  1. an episode boundary inside the window (between mixes: the old "after this track"), else
  2. over the music (ducked, no flash sting), at `at` or as soon as it becomes ready inside the window.
  Rule 2 exists because the music is Music For Programming: one mix is 60 to 90 minutes, so a 15-minute window
  rarely contains a track end. Never cuts a mix off. Window passed: `missed` (`late`).
- **Collisions**: two slots due together air one after the other (3 s apart, like merge news today),
  hard first, then by `at`; a soft slot never interrupts a jingle on air; it waits (inside its window).
- **News rules** are checked at airing time too (the writer's check can be stale): a news slot that would
  break the gap waits until the gap is over if that is inside its window; otherwise `skipped` (`news_gap` /
  `news_cap`). Breaking and air-now are exempt.
- **Expiry**: a ready slot whose segment has passed `expires_at` is `missed` (`expired`); it never airs
  (fx-004 rule).
- **Aired**: the player writes the `aired/` record as today, then the slot: `aired`, `aired_at`.
- **Restart**: state is in the day file, so a restart (merge, crash) resumes it. A soft slot whose window
  passed while the player was down is `missed` (`late`); a hard slot whose time passed less than 2 minutes ago
  still airs.

### 6.3 MANUAL vs AUTO

| | MANUAL (default) | AUTO |
|---|---|---|
| clock slots | filled by the writer, shown as suggestions (`ready` = "waits for you") | air by themselves (6.2) |
| reminder / breaking (hard) | blink; Enter airs | air at `at` |
| merge news (hard) | air by themselves (approved exception) | same |
| user slots | air by themselves if the user added them with a time (the user asked) | same |
| Enter on a slot | air now (exempt from news rules) | same |

`A` (and a click on `[MANUAL|auto]` in the header) toggles `[player] air_mode` in config.toml. The old
AUTO behaviour ("any ready segment in segments/ airs within the gap and cap") is replaced: in AUTO only slots
air; a jingle that is not in a slot airs when the user puts it in one (`t`) or plays it (Enter in the studio).

## 7. TUI

### 7.1 Layout (170 x 60)

Left column (72): NOW, RUNDOWN (was TIMELINE, same place and size), STATION, LOG. Right: JINGLE STUDIO
(unchanged, plus a "selected slot" card). Focused panel has a heavy border.

```
╔════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╗
║ ▶ ON AIR · #78 Nicolas Tilly   [MANUAL|auto]  slots: 2 ready, 1 voicing, 1 writing    voice: 1 queued    vol ▮▮▮▮▮▮▯▯  14:11:07                                        ║
╚════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╝
┌─ NOW ────────────────────────────────────────────────────────────────┐┌─ JINGLE STUDIO  (unchanged: drafts, inbox, library, editor) ───────────────────────────────────┐
│ ▶ #78 Nicolas Tilly                       mix · 64 min               ││ [w] write  [i] routine  [r] retro  [g] git news  [p] playlist  [f] kind filter                 │
│ ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━──────────────── 41:12 / 64:00││                                                                                                │
│ next slot 14:15 NEWS · ready · waits for you (MANUAL)                ││ READY · 4                                                          generated                   │
│ then  14:18 ROUTINE·station_id · ready · locked                      ││   NEWS     codegen 0.9 released; sansara CI back to green     slot 14:15  3 min ago            │
│ mix ends ~14:34 · next #79 Sarah Davachi                             ││   ROUTINE  Station id                                         slot 14:18  2 h ago              │
│ air mode MANUAL: ready slots wait; merge news airs by itself         ││   NEWS     merge: p-lane airing state machine        aired 13:12  58 min ago                   │
└──────────────────────────────────────────────────────────────────────┘│   ROUTINE  time check 14:00                           aired 14:04  11 min ago                  │
┏━ RUNDOWN · Fri 18 Dec · clock 09-18 · lead 45 min ━━━━━━━━━━━━━━━━━━━┓│                                                                                                │
┃  ▲ 9 earlier (09:00 intro … 12:45)                     [h] hide past ┃│ WRITING / VOICING · 3                                                                          │
┃ 13:00 ✓ ROUTINE·time_check  station id + time         aired 13:03    ┃│   ROUTINE  reminder: Daily stand-up 14:30            slot 14:25  voicing                       │
┃ 13:12 ✓ NEWS  HARD merge    Merged: p-lane airing state     aired    ┃│   ROUTINE  weather                                   slot 14:30  writing                       │
┃ 13:15 – NEWS                skipped: news gap (merge at 13:12)       ┃│   NEWS     codegen docs site (edited by you)         slot 14:45  voicing                       │
┃ 13:30 – ROUTINE·weather     skipped: nothing changed                 ┃│                                                                                                │
┃ 13:45 ✗ NEWS                missed (late) → stories go to 14:15      ┃│ INBOX · 6 new                                                                                  │
┃ 14:00 ✓ ROUTINE·time_check  station id + time         aired 14:04    ┃│   gh   atomic-ehr/codegen #512 docs site                    → slot 14:45                       │
┃ ── now 14:11 ─────────────────────────────────────────────────────   ┃│   ci   HealthSamurai/sansara run 8815 failed                → slot 14:30                       │
┃       ♪ #78 Nicolas Tilly · mix, plays on under the jingles ~14:34   ┃│   ci   HealthSamurai/sansara run 8816 failed                → slot 14:30                       │
┃▸14:15 ● NEWS                ready · codegen 0.9 released; sansar…    ┃│   blog Health Samurai: FHIR in 2027                         free → 14:45 / 15:15               │
┃         soft · window to 14:30 · airs over the mix (no track end)    ┃│   gh   ryukzak/samurai-radio #61 slots contract             free                               │
┃ 14:18 ● ROUTINE·station_id  ready · Station id (moved)     locked    ┃│   cal  Daily stand-up 14:30 Kyoto room                      → slot 14:25 (reminder)            │
┃ 14:25 ◐ ROUTINE·reminder    HARD voicing · Daily stand-up 14:30      ┃│                                                                                                │
┃ 14:30 ◐ ROUTINE·weather     writing · sansara: 2 red runs            ┃│ SELECTED SLOT · 14:15 NEWS · soft, window 14:15–14:30 · clock · policy if_news                 │
┃       ♪ #79 Sarah Davachi · mix                    ~14:34–15:31      ┃│   state ready · script slot-20261218-1415-news · segment ready 14:09 · 21 s                    │
┃ 14:40 ○ NEWS  user          planned · Birthday shout-out             ┃│   sources: gh:atomic-ehr/codegen:release:v0.9.0, ci:HealthSamurai/sansara:run:8812             │
┃ 14:45 ◐ NEWS                voicing · codegen docs site   locked     ┃│   (from 13:45, missed: stories folded in)                                                      │
┃ 15:00 · ROUTINE·time_check  empty · fills from 14:15                 ┃│                                                                                                │
┃ 15:15 · NEWS                empty · fills from 14:30                 ┃│   "Flash! Codegen version nought point nine is out the door, folks, and over on                │
┃ 15:30 · ROUTINE·weather     empty · fills from 14:45                 ┃│    Sansara the build lights are back to green. Samurai Radio, keeping you posted!"             │
┃       ♪ #80 Ryan Teague · mix                      ~15:31–16:40      ┃│                                                                                                │
┃ 15:45 · NEWS                empty · fills from 15:00                 ┃│   [Air now]  [Regenerate]  [Edit]  [Lock]  [Skip]  [Move]                                      │
┃ 16:00 · ROUTINE·time_check  empty                                    ┃│                                                                                                │
┃ 16:15 · NEWS                empty                                    ┃│                                                                                                │
┃ 16:30 · ROUTINE·weather     empty                                    ┃│                                                                                                │
┃ 16:45 · NEWS                empty                                    ┃│                                                                                                │
┃  ▼ 4 later (17:00 … 17:45 · 17:30 RETRO end of day)                  ┃│                                                                                                │
┃                                                                      ┃│                                                                                                │
┃ ✓aired ●ready ◐writing/voicing ○planned ·empty –skipped ✗missed      ┃│                                                                                                │
┃ Enter air now  F fill  R regen  e edit  L lock  X skip  m move  a add┃│                                                                                                │
┃                                                                      ┃│                                                                                                │
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛│                                                                                                │
┌─ STATION ────────────────────────────────────────────────────────────┐│                                                                                                │
│ writer  plan · filled 14:30 weather · next run 14:12      ok         ││                                                                                                │
│ voice   voicing reminder-fixture-standup-1430 (1 queued)  ok         ││                                                                                                │
│ station master 00a6164 · merge news aired 13:12                      ││                                                                                                │
└──────────────────────────────────────────────────────────────────────┘│                                                                                                │
┌─ LOG ────────────────────────────────────────────────────────────────┐│                                                                                                │
│ 14:11:02 writer: 14:30 weather → writing (2 CI items)                ││                                                                                                │
│ 14:10:00 writer: 14:15 news → voicing (slot-20261218-1415-news)      ││                                                                                                │
│ 14:09:40 player: 14:15 news ready (MANUAL: waits for you)            ││                                                                                                │
│ 14:04:09 aired 14:00 time check                                      ││                                                                                                │
│ 14:00:05 player: 13:45 news missed (late, not voiced in time)        ││                                                                                                │
│ 13:16:02 player: 13:15 news skipped (news gap: merge at 13:12)       ││                                                                                                │
│ 13:12:25 aired merge news: p-lane airing state machine               ││                                                                                                │
│ 13:11:00 user: added slot 14:40 "Birthday shout-out"                 ││                                                                                                │
└──────────────────────────────────────────────────────────────────────┘└────────────────────────────────────────────────────────────────────────────────────────────────┘
 q quit  space pause  n next  Tab focus  s settings  A auto on/off  ? help                                                                                                
```

Row anatomy (RUNDOWN): `HH:MM` (the slot's `at`; aired rows: the slot time, the airing time at the right),
state glyph (`✓` aired, `●` ready, `◐` writing/voicing, `○` planned, `·` empty, `–` skipped, `✗` missed), kind
badge in the kind colour (`ROUTINE·time_check`, `NEWS`, `RETRO`, `BREAKING`), `HARD` and origin (`merge`,
`user`, `reminder`) when not a plain clock slot, then the state word and the headline (or the skip/miss
reason), `locked` at the right. The selected row gets a second line: hardness, window, how it will air
("airs over the mix", "airs at the 14:34 mix change", "waits for you (MANUAL)"). Music between slots is one
dim line per mix (`♪ #79 Sarah Davachi · mix ~14:34-15:31`), not one row per minute. A `── now 14:11 ──` rule
separates past from future; the list opens scrolled so "now" is in the upper third.

### 7.2 Keys (RUNDOWN focused) and mouse

| Key | Action | Mouse |
|---|---|---|
| Up/Down, PgUp/PgDn | select slot | click a row; wheel scrolls |
| Enter | air now (exempt from news rules; a not-ready slot: fill now, then air when voiced) | double-click |
| F | fill now: `radio-writer plan --slot ID --json-progress` (empty/skipped/missed slots) | `[Fill]` in the card |
| R | regenerate: `plan --slot ID --regenerate` (asks once when it already aired) | `[Regenerate]` |
| e | edit: opens the studio editor on the slot's script (via its draft); publish sets `script_id`, `locked` | `[Edit]` |
| L | lock / unlock (writer never replaces a locked slot) | `[Lock]` |
| X | skip / un-skip (`reason: user`); on a user or migrated slot: delete (asks) | `[Skip]` |
| m | move: then Up/Down = -/+5 min, Shift = 1 min, Enter = done, Esc = cancel; a soft slot moved past its window keeps its window length | drag the row |
| a | add one-off slot at the selected place: kind, soft/hard, time, then a brief (writer fills) or a jingle from the studio (`ready`, `locked`) | right-click a row or a mix line: "add slot here" |
| t (studio focused) | put the selected jingle into a slot: the picker lists the next slots plus "new slot at..." (replaces today's after-track / in-N-min / at-clock picker) | drag a studio jingle onto a slot row |
| h | hide / show past rows | `[h] hide past` |
| A (global) | toggle MANUAL / AUTO | click `[MANUAL\|auto]` |

Studio letters (g i r o R h f w e v t x p) keep their meaning when the STUDIO has focus; with RUNDOWN focused,
R e h act on the slot.

### 7.3 What replaces the timeline's features

| Timeline today | Rundown |
|---|---|
| Played history rows (music from player history, jingles from `aired/`) | Past slots with `✓ aired` and the airing time; mixes as one dim line each; aired jingles that had no slot (manual Enter in the studio) appear as `user` slots made at airing time (`state: aired`), so the day file is the full log of the day |
| Aired marks, transcript on an aired row | Same on aired slot rows: Enter on an aired slot opens the transcript (the airing header + text), `R` asks before re-airing |
| Planned rows computed from durations | Slots at clock times; the selected row says how it will air (boundary or over the mix) |
| Drag / move a row | `m` / drag a slot (changes `at`, keeps `id`) |
| Add at a slot (Add here, after this track, before episode N) | `a` / right-click "add slot here"; on a mix line: an `anchor` slot (after_track / before_episode) |
| Pending rows "writing..." | Slot states `planned`/`writing`/`voicing` from the day file + `--json-progress` |
| Merge news placeholder ("merge news: writing / voicing") | Same placeholder row until the merge segment appears, then a `merge` hard slot |
| `t` schedule picker (after this track / in N min / at HH:MM) | Slot picker (7.2) |
| Double-click a row to play | Double-click a slot: air now |

## 8. Compatibility and migration

- S1 (this branch) changes no program. Old players ignore day files.
- The writer milestone (S2) only adds `plan` and writes day files + scripts; on today's player those scripts
  appear in the studio as ready jingles and air only when picked (MANUAL), so S2 can merge first.
- The player milestone that reads slots migrates `state/player-schedule.json` once into `migrated` slots
  (README "Compatibility"), renames it `.migrated`, and from then on writes only the day file.
  `player-asap.json` stays as the merge-news ledger.
- `air_mode = "auto"` changes meaning (only slots air). Documented in the player settings help text.

## 9. Milestones

| Step | Track | What | Demo |
|---|---|---|---|
| S1 | contracts | slots v1 schema, fixtures, validator, this doc | `python3 contracts/validate.py` |
| S2 | writer | clock expansion, day file I/O with flock, `plan` (all flags), policies, news rules, fold, watch calls plan, reminder/breaking one-offs | `make demo-slots-plan` (fake clock, fixture inbox, `--no-llm`, prints the day before/after) |
| S3 | player | read the day file, RUNDOWN panel replaces TIMELINE (read-only), ready derivation, migration | `make demo-slots-view` (headless dump at 170x60) |
| S4 | player | airing (soft/hard, MANUAL/AUTO, rules, missed/expired), keys and mouse, `plan` spawn | `make demo-slots-air` (`--ao=null`, fake clock at x60 speed) |
| S5 | all | end-to-end: station runs a day with fake clock, stub voice; polish | `make demo-slots-day` |

## 10. Test plan

Contract (S1, done): fixtures validate; broken copies fail (duplicate id, wrong date, unsorted, skipped
without reason, ready without segment, routine on a news slot, bad clock `at`, unknown key) - checked by hand
with `validate.py` on mutated copies.

Writer (S2), unit + fixture tests with a fake clock and `--no-llm`:
- Expansion: default clock on a weekday 09-18 = 36 slots (35 hourly + the 17:30 retro, which replaces the 17:30 weather), no
  slots on Saturday, ids stable across runs; a changed clock adds/removes/supersedes only future slots.
- Same input twice = byte-identical file, no `rev` bump on the second run (idempotent).
- Policies: `if_news` with an empty pool waits until at-5 then `nothing_new`; `if_due` weather skips when CI
  did not change; items never in two slots; items of a missed slot fold into the next news slot.
- News rules: a merge news at 13:12 skips 13:15 (`news_gap`) but not 13:45; a fourth news in an hour is `news_cap`.
- Locked slots untouched; `--regenerate` writes `-r2` with `replaces`; a slot skipped by the user during
  writing keeps `skipped` and the script is deleted.
- Concurrency: two `plan` processes (exit 3 for the second); a writer and a fake player updating the file in
  a loop for 10 s keep every change (flock), and every written file validates.
- `--dry-run` writes nothing (directory snapshot before/after); `--json-progress` lines parse and end with `done`.
- Every written day file and script passes `contracts/validate.py`.

Player (S3, S4), with fixtures, a fake clock and mpv `--ao=null`:
- Ready derivation from `segments/`; migration of a fixture `player-schedule.json` (three `When` kinds).
- Soft: airs at a mix boundary in the window; over the music when no boundary; `missed` after the window;
  never cuts a mix. Hard: airs at `at` with the break-in; a late hard slot airs within 2 min of a restart.
- MANUAL: nothing airs except merge; AUTO: ready slots air; Enter airs in both and ignores news rules.
- News rules at airing time; expired segment never airs (fx-004).
- Keys and mouse: each key in 7.2 changes the day file as documented (headless key scripts), drag = move.
- Render: headless dump at 170x60 matches a golden file (RUNDOWN rows, glyphs, the now rule, one line per mix).
- Day rollover at 23:59:59 -> 00:00 switches files.

End-to-end (S5): `make station` with the stub voice and a fake clock running an hour in a minute: every clock
slot ends `aired`, `skipped` or `missed` with a reason; merge news still airs in MANUAL; `aired/` and the day
file agree.

## 11. Decisions for the user

1. **Mixes are long.** Music For Programming mixes run 60-90 min, so "air at the next track end" rarely
   happens inside a 15-min window. Proposed: a soft slot prefers a mix boundary in its window, else airs
   ducked over the music (no flash sting). Alternative: pause the mix for soft slots, or widen windows.
2. **:00 station id + time check** is one slot, `routine: time_check` (the time check names the station).
   Alternative: two slots (`station_id` at :00, `time_check` at :01).
3. **17:30** is one `retro` slot ("end of day"); the retro ends with the sign-off. Alternative: add a
   `closing` routine at 17:59.
4. **AUTO changes meaning**: only slots air; ready jingles outside slots wait. OK?
5. **Station hours** default 09:00-18:00, Mon-Fri (no clock slots at night or on weekends).
