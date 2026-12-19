# Writer track: checkpoint P2 "programs: the writer plans the rundown"

Branch `track/prog-writer`. It merges `track/prog-contract` (P1: the programs contract and
`docs/rundown-design.md`), then adds commits that change only `writer/`. Nothing is pushed or
merged. (S2's checkpoint: `git show cc8412a:writer/CHECKPOINT.md`.)

## Try it

```
cd writer && make demo-programs-writer     # same as make demo-prog-plan; ~15 s with the build, silent
```

It uses a fake clock (Friday 8 Jan 2027, Europe/Amsterdam), a fake calendar, template words
(no claude, no gh) and a throwaway RADIO_HOME.

## What was built

- **`src/slots/program.rs`**: programs.
  - `[[program]]` tables of config.toml, every key of docs/rundown-design.md P3, checked like the
    schema (unknown key, ranges, enums, length and end, time specs, dayparts in order, unique
    names, at most one `auto`, `auto` needs an HH:MM start).
  - The four presets are built in (`src/slots/presets.toml`, a copy of
    `contracts/fixtures/config/programs.toml`; a unit test keeps them equal).
  - A user program with `preset = "<id>"` takes the preset's keys and overrides them (lists
    replace). A user program with a preset's name replaces that preset in the list.
  - Resolving gives every setting a value; dayparts get the program's settings plus their own.
  - The span: start now (rounded down to the minute) or `--at HH:MM`; `length` from the start,
    or `end` (a Workday picked at 10:40 still ends at 18:00). Auto start: `start` on `days`.
  - Time specs: "HH:MM" local, "+H:MM" from the start, "-H:MM" before the end. Times outside the
    span are dropped; a span across midnight resolves on the right day.
  - `Running` is a program on its span. It splits the span into parts (dayparts clipped, gaps
    with the program's settings) and expands P6.3 for one date: sign-on, station id at every
    whole hour, news by `news_every` / `news_at`, weather by `weather_every` / `weather_at`,
    tease, retro (`week_retro_fri`: "end of week" on Fridays), sign-off. It also makes the quiet
    blocks, the day file's `program` object (resolved dayparts, hash) and the dates the span
    touches.
  - `program show --toml` / `program list --toml` print a program as a commented
    `[[program]]` table: every key, resolved, with a one-line meaning. A test parses that output
    back to the same programs.
- **`src/slots/rundown.rs`** is the pass that keeps a day file in step. `plan` runs it every
  time it opens a day (the watch: every minute). Each step is idempotent, the past never
  changes, and locked slots and blocks are never touched.
  - Auto start: the `auto` program at its start on its days. It does not replace a program on
    air, and it does not restart one the user stopped today.
  - Meeting blocks from the calendar (`meetings = "silence"`). Events that are all-day, free,
    declined or cancelled are skipped, per `[writer.calendar]`.
    - The title is stored only when it may be read; otherwise `title_hidden`. The location is
      never stored.
    - A moved, deleted or declined event cancels its block. A moved one gets a new block.
    - Only upcoming, unlocked blocks change.
    - An occurrence already in the file under another id (made by the player, or an older key)
      is matched by uid and start, so there is never a second silence.
    - When the calendar cannot be read, blocks stay as they are.
  - Quiet blocks come from `quiet` spans and quiet dayparts.
  - Clock slots: the program's, plus the `[schedule]` clock outside it (rules below). Slots
    that leave the plan follow the README "Expansion" rules.
  - meeting_before / meeting_after (hard, `origin: reminder`, `block_id`, `event_uid`):
    - Ids: `…-reminder-<key8>` (the calendar reminder slot's id, so a plain reminder becomes
      the meeting_before) and `…-reminder-<key8>-after`.
    - Meetings less than 10 minutes apart share one silence: the inner after and before are
      `skipped` (`meeting`), and come back if the meetings drift apart.
    - A meeting at the program start moves the sign-on to its end; it gets no reminder and no
      welcome back.
    - A meeting past the end folds the sign-off into its reminder: the sign-off is held, and the
      reminder's words close the program.
    - A plain calendar reminder of the same meeting under another id is `superseded`.
    - On stop, an empty meeting_before is removed; a written one turns back into
      `routine: reminder`.
    - The slots of a block the player owns (active, done, locked) stay as they are.
  - Holds:
    - Clock slots whose window ends inside a live block are `skipped` (`meeting` / `quiet`,
      `block_id`). They go back to `empty` when the block goes.
    - Hard one-offs inside a block get `block_id` and the note "held: meeting until 14:45" (or
      quiet).
  - Talk cap (P6.4):
    - Estimates as in the design; a slot's `seconds` wins (the writer sets its estimate when it
      plans a program slot).
    - It drops the lowest priority, the latest first. Never dropped: meeting jingles, merge,
      breaking, user and locked slots.
    - Only talk whose window is still open can be dropped.
    - A `talk_cap` skip comes back when the hour has room.
  - `start_program` / `stop_program` (all dates of the span) and `covered_by_program` (for
    the watch).
- **`src/progwords.rs`**: the words of the five new routines.
  - Each has a template with several original wordings, picked by slot id, and a claude prompt
    whose times and titles must survive verbatim.
  - Sign-on: "Good morning, this is Samurai Radio, and the Workday is on the air. Two meetings
    on the books: Sprint review at two o'clock, and one more at half past four."
  - Sign-off: "...see you Monday" on Fridays.
  - Tease: meetings, weather and retro in the next 3 h.
  - Meeting reminder: "...The music takes a rest; see you after the meeting!", or the closing
    when the sign-off is folded in.
  - Welcome back (five wordings): "And we're back! Nice to see you again, folks." It adds what
    waited ("One merge came in while you were away") and the next news. It never names the
    meeting.
  - A hidden title is "a meeting" / "one more" in templates, prompts and scripts.
- **`src/slots/plan.rs`**:
  - Runs the rundown pass.
  - Applies the talk cap before it fills a program slot.
  - News: brief takes 2 stories (~15 s), roundup 5 (~45 s).
  - A program's first weather always fills.
  - The welcome back and the tease are decided late.
  - Writes the five routines (script v1 `routine`, `event` for the meeting pair, `air_hint at`).
  - The retro is a week retro on "end of week".
- **`src/slots/day.rs`** reads and keeps `program`, `blocks` and the new slot fields. Unknown
  fields at every level are kept through a flattened map (P9: the next additive change needs no
  writer release). The contract fixture round-trips exactly.
- **`radio-writer program list|show|start|stop|rundown`** (`src/cmd/program.rs`) and
  **`src/slots/view.rs`** (the rundown as text: header, ribbon, daypart rules, meeting brackets,
  held rows).
- **watch**: the calendar poller writes no reminder for a meeting that is in a live block (the
  program's meeting_before is that reminder).

## How it was tested (real output)

- `make test` (all writer tests + contracts/validate.py on every test home): exit 0. That
  includes 23 new unit tests in `slots::` and 8 new integration tests in `tests/programs.rs`:
  - A Monday Workday makes exactly the 27 slots of P4 (exact ids), 3 of them held by Lunch.
  - 2h focus at 14:07: sign-on 14:07, news 14:15 14:45 15:15 15:45, station id 15:00,
    sign-off 16:07.
  - 4h at 10:00: weather 10:05 12:05, retro 13:45. 6h: weather +0:05 +2:05 +4:05, tease +2:30.
  - The Friday week retro.
  - Golden rundowns of each preset (`tests/golden/programs/`).
  - Meetings:
    - The block, the before at start - 5, the after at the end, held slots.
    - Moved, deleted and declined events cancel the old block and make a new one.
    - Joined meetings; a meeting at the start; a meeting over the end.
    - The hidden title is in no day file, no script and no claude prompt (a logging stub
      claude).
  - Quiet: Lunch holds 12:45 / 13:00 / 13:15; a merge at 12:40 is "held: quiet until 13:30".
  - Talk cap: three long merges drop the tease, then the weather, then the station id, never
    the meeting reminder; freed room brings them back in order; cap 3 vs 5 changes the result.
  - Other cases:
    - Auto start on weekdays only, not again after a stop; a picked Saturday.
    - Stop: future blocks are cancelled and the `[schedule]` clock comes back.
    - Across midnight: both day files.
    - Idempotent: a second plan run leaves the file byte-identical.
    - The contract fixture day at 14:12 keeps its active meeting and its past.
  - `cargo clippy --all-targets`: clean. `cargo fmt`: applied.
- `make demo-programs-writer` (excerpt of the real run):

```
    RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 · talk cap 4 min/h · MANUAL
    ON AIR: Workday · Morning show · until 12:30
      ▲─────────────────────────────────────────░░░░░░░░░░░░──────█████████─────────────────────████──────────────
      09          10          11          12          13          14          15          16          17
== 4. 10:00: the Sprint review moves to 15:30-16:00; plan
      13:55  meeting reminder     skipped: superseded     the meeting moved or was cancelled
    ✕ 14:00–14:45 MEETING Sprint review · cancelled
      14:00  station id + time    empty
      15:25  meeting reminder     empty
    ┌ 15:30–16:00 MEETING Sprint review · silence · upcoming
    │ 15:30  news                 held: meeting
    └ 16:00  welcome back         empty
      16:25  meeting reminder     empty
    ┌ 16:30–16:50 MEETING a meeting · silence · upcoming
    │ 16:30  news                 held: meeting
    └ 16:50  welcome back         empty
== 6. talk cap
      17:15  news                 skipped: talk_cap       the hour had 4:03 of 4:00 talk
== the words
    1525-reminder  Attention, Samurai Radio listeners! Sprint review begins in five minutes, at half past three, in the Kyoto room. Samurai Radio goes quiet for the duration. Good luck in there!
    1600-…-after   Welcome back, friends! Good to have you with us again. The next news is at a quarter past five.
    1625-reminder  Attention, Samurai Radio listeners! Your next meeting begins in five minutes, at half past four. The music takes a rest; see you after the meeting!
    1650-…-after   And we're back! Nice to see you again, folks. The next news is at a quarter past five.
    1800-sign_off  That's the Workday on Samurai Radio. The music plays on; see you Monday, folks!
   the hidden title in the day file or a script: 0 file(s)
== 7. contracts/validate.py on state/ and scripts/
    13 files checked, 0 errors
```

## Decisions needed (beyond the design's P12)

1. **No station id within 10 minutes of the sign-on or sign-off.** P11's 2h focus list has no
   16:00 station id before the 16:07 sign-off, but the P6.3 rule only excludes the start and
   end minutes. I followed P11. Should the P6.3 wording change to match?
2. **After a program ends, `[schedule]` makes no jingles for the rest of that day.** This is how
   I read `after_end = "music"` ("the music plays on with no clock jingles"). A stop gives the
   clock back from the stop. Alternative: the clock resumes at `ends_at`.
3. **`meetings = "remind"` uses the plain calendar reminder.** The schema requires `block_id` on
   a meeting_before, and remind mode has no block. So in remind mode the plain `[writer.calendar]`
   reminder airs (`routine: reminder`, the calendar's `lead_minutes`), and
   `meeting_before_minutes` is unused. Contract option: allow meeting_before without `block_id`.
4. **An auto start seen more than 10 minutes late starts from now**, so the sign-on still airs.
   The player's auto start (P3) should do the same, so both give the same result. An auto
   program across midnight is written only into its first day's file.
5. **The talk cap drops only talk whose window is still open.** This goes beyond P6.4's wording.
   Also, a new slot that would not fit even with every lower-priority slot dropped is dropped
   alone, with no cascade.
6. **`program start --at HH:MM` schedules a start today.** It writes the program with a future
   `started_at` into today's file and does not touch config.toml. The picker's S (auto start in
   config) belongs to the player's P3.
7. **Switching programs keeps `ready` slots of the old program** (P6.2). Its planned, writing or
   voicing future slots are `superseded`.

## Not in P2 (other tracks or later)

- Voice: the five new routines still parse as unknown (P9), so the voice leaves `routine` out of
  the segment. That is a small follow-up.
- Player (P3/P4): fade, pause and resume; `after_end = "stop"`; `merge_news = false`; the
  `mode`; E / > / C; reading `program` and `blocks`.
- `hosts` / `host` are stored in the dayparts and not used yet (the cast step).
