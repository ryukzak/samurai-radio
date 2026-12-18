# Writer track: checkpoint CAL "Calendar reminders"

Branch `track/writer-cal` (from master `d74dd3e`). Only `writer/` changed.

The user asked: "can we get events from the system calendar and generate reminder jingles?",
"In settings we need to setup calendar. For the start it should be only working calendar from
health-samurai".

## Try it

```
cd writer && make demo-cal                    # FAKE work calendar: offline, silent, deterministic
cd writer && make demo-cal REAL=1             # the REAL work calendar + one reminder, words by claude
cd writer && make demo-cal REAL=1 OFFLINE=1   # same, template words
```

Every run uses a throwaway `RADIO_HOME` in `$TMPDIR`. Nothing touches `~/.samurai-radio`.

## What was built

### Calendar source (`src/calendar/`)

- `CalendarSource` trait (`mod.rs`) with three implementations:
  - `eventkit.rs`: macOS EventKit through objc2, read-only. Same crates as the spike (objc2 0.6.5,
    block2 0.6.2, objc2-foundation 0.3.2, objc2-event-kit 0.3.2), with `default-features = false`
    and only the needed features. A store is created for each call (about 60 ms), so no handle is
    kept between polls.
  - `fake.rs`: a JSON file (`RADIO_WRITER_FAKE_CALENDAR=<file>`, or the hidden `--fake` flag).
    It is re-read on every call, so tests and the demo can move or cancel a meeting while the
    worker runs.
  - `Unavailable`: used on other OSes, with `--no-default-features`, or with
    `RADIO_WRITER_FAKE_CALENDAR=off`, which keeps the other tests away from the real calendar.
- Cargo feature `calendar`. It is on by default, and the deps sit under
  `[target.'cfg(target_os = "macos")']`, so the code is compiled out elsewhere. The writer's CI
  job runs on ubuntu-latest, where the feature compiles to the stub.
- `build.rs` embeds `Info.plist` (the calendar usage text) into `__TEXT,__info_plist`.
  `make build` then runs `codesign -s - -f`. `codesign -dv` shows
  `Identifier=dev.samurai-radio.writer`, `Info.plist entries=5`.
- Matching: only calendars whose **title** contains a `match` string (case-insensitive) are
  queried. The other calendars' events are never read. If nothing matches, that is an error, not
  an empty list, so an account that went away cannot look like "every meeting was cancelled".
- Permission:
  - It is asked once, after this line on stderr:
    `calendar: asking macOS for read access to your calendars (one prompt; the permission belongs to <terminal>)...`
  - `calendar` and `reminder` ask in the foreground. The watch worker asks on a side thread, so
    git news keeps flowing.
  - If access is denied, you get one line and the writer keeps working:
    `calendar: no permission (System Settings > Privacy & Security > Calendars > <terminal>)`.
    That line is the CLI's exit 3, or part of the worker's status line.

### `[writer.calendar]` settings (`src/calendar/config.rs`)

`enabled = true`, `match = ["health-samurai.io"]`, `lead_minutes = 5`, `lookahead_hours = 12`,
`skip_all_day = true`, `skip_free = true`, `skip_declined = true`, `read_titles = true`,
`deny_title_words = ["private", "personal", "doctor"]`, `poll_seconds = 60`.

- Self-documenting: `settings --schema` lists them as `calendar.<name>` (group "Calendar").
  - The player's settings form already writes dotted keys into a sub-table
    (`player/src/settings.rs`, `dotted_keys_live_in_tables`), so the TUI can set them up with no
    player change.
  - The lists are `text` (comma separated) in the form. The parser accepts a TOML list or a
    comma separated string.
- A new or migrated config.toml gets the documented `[writer.calendar]` table, with every key
  commented out at its default.
- An existing config.toml is never rewritten. T3b promises that, and a test checks it.
  `radio-writer calendar --print-config` prints the table for pasting. `radio-writer calendar`
  shows a hint while the table is missing, and `radio-writer config` prints one "calendar
  reminders on/off" line.
- A bad type or range makes the file bad (the last good settings stay). An unknown key gives a
  warning. Changes are live in the worker, like every other key.

### Commands

- `radio-writer calendar [--json] [--all] [--calendars] [--print-config] [--now T]`
  - Lists the upcoming matched events.
  - JSON for the desk inbox: `id` (the reminder id), `uid`, `title`, `title_on_air`,
    `starts_at`, `ends_at`, `calendar`, `location`, `place`, `will_remind_at`, `writes_at`,
    `skip`, and `state` (upcoming, written, voiced, aired or skipped).
  - `--all` adds the skipped events with the reason (all-day, free, declined, cancelled, started).
  - `--calendars` lists every calendar title, with the matched ones marked, so you can pick the
    `match` text.
  - Exit codes: 2 when no calendar matches, 3 when there is no permission.
- `radio-writer reminder --uid U | --next [--offline] [--force] [--out-dir D] [--now T]`
  - Writes one reminder now.
  - A meeting that is already written, voiced or aired is not written twice: it prints "not
    written again" and exits 0. `--force` rewrites it.
  - A skipped event exits 2 unless `--force` is given.

### The reminder script (`src/reminder.rs`), script v1 (fixture fx-009)

- `kind: routine`, `routine: reminder`, `priority: 70`, `target_seconds: 12`.
- `event {starts_at, ends_at, title?, location?, calendar, uid}`.
- `air_hint {mode: "at", at: starts_at - lead_minutes}`.
- `expires_at = starts_at`.
- `title: "Reminder: ..."` and `origin: claude|template`.
- Id: `reminder-<UTC start yyyymmddThhmmZ>-<8 hex of sha256(uid)>`. Each occurrence of a
  recurring meeting gets its own id, and a moved meeting gets a new one.
- Words:
  - Claude, with the same template fallback as git-news. The clock time and the title, when it
    may be read, must appear verbatim, or the template is used.
  - The template reads: "Attention, Samurai Radio listeners! Daily stand-up begins in five
    minutes, at twenty-five past four, in the Kyoto room. Wrap it up, ladies and gentlemen, the
    bell is about to ring!"
  - Place: "on the video line" (a link in the location, or a Meet/Zoom/Teams URL), "in the Kyoto
    room", or "at <first part of an address>".
  - A hidden title (`read_titles = false` or a deny word) becomes "Your next meeting" / "a
    meeting", and its room or address is dropped too. Only "on the video line" stays.
- All the arithmetic is on UTC instants, so midnight and DST do not shift anything. Only the
  spoken clock uses the local wall clock (tests use a hand-made Madrid zone over the 2027-03-28
  switch).

### The watch worker (`src/calendar/poller.rs`, hook in `src/watch.rs`)

- Every `poll_seconds` it reads `now .. now + lookahead_hours`.
- It writes each due reminder once, at `starts_at - lead - 10 min` (time for claude and the
  voice), or at once if that moment has already passed. Nothing is written after the start.
- Once per event is guaranteed by `state/writer/calendar.json` plus the spool itself (`scripts/`,
  `segments/`, `aired/`), across restarts and after a manual `reminder`.
- Moved, cancelled, declined or vanished meetings are retracted:
  - not voiced yet: the script is deleted;
  - voiced but not aired: the script's `expires_at` is set to now;
  - aired: nothing is done.
  - If the calendar read fails, or no calendar matches, nothing is retracted.
- A retracted reminder whose meeting is live and due again (moved and moved back, declined then
  accepted, a `skip_*` toggled off and on, a sync blip that hid the event) is written again with
  the same id, once; `retracted_at` is cleared. If it already aired, it is not written again.
- The same meeting (uid + start) in two matched calendars is written once.
- Reminders do not count against `max_per_hour` (they are not news).
- The status line gains `; calendar: N meeting(s) ahead, M reminder(s) written`, or the
  permission line.
- The worker never logs titles, only ids and times.

### Privacy

- Titles go to the local claude CLI only when `read_titles` is on and no deny word matches.
- Attendees: only "am I an attendee who declined" is read. Notes are never read.
- The URL is used only for its host (is it a video call), and it is never written into the
  script.
- No network besides claude. EventKit reads the local calendar store.

## How it was tested

- `make test`, green: 67 unit tests (1 ignored = the real calendar), plus the integration tests.
  New ones:
  - `plan.rs`: the match filter; all-day, free, declined, cancelled and started events skipped;
    deny words and `read_titles`; places; lead, write and expiry math; across midnight; across
    DST; stable ids; a moved meeting gets a new id.
  - `reminder.rs`: the words; a hidden title is never in the text, the prompt or the JSON; the
    script fields; clock words across midnight and DST.
  - `poller.rs`: written once (also after a restart); a moved meeting deletes its old script; a
    cancelled voiced one expires; no match or no permission is an error and retracts nothing;
    a meeting moved and moved back gets its reminder again (once, also after a restart), a
    declined-then-accepted voiced one is rewritten without the early expiry, an aired one is
    never rewritten; a duplicate in two matched calendars is written once.
  - `config.rs`: defaults, overrides, errors, warnings; the documented table parses back to the
    defaults.
  - `tests/cal.rs`, end to end through the binary with the fake calendar:
    - `calendar --json --all`: a non-matching calendar is never read, plus the skip reasons;
    - `reminder --next` twice gives one file; the deny-word meeting has no "Doctor" or "Valencia"
      anywhere; a declined meeting exits 2; denied access exits 3 with the hint line;
    - `watch`, polling every second, writes 2 reminders once each, then the meeting moves and
      the old script is deleted; it moves back and the same reminder is written again. The log
      has no titles.
  - `validate.py` checks `target/test-cal/{reminder,watch}/scripts`: 0 errors.
- `cargo test --lib real_calendar -- --ignored --nocapture` (the real calendar, from this
  terminal):
  ```
  access: granted
  10 calendars, 1 matched
    2026-12-18 16:00:00 UTC .. 2026-12-18 18:00:00 UTC all_day=false Busy declined=false
  ```
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the same with
  `--no-default-features`: clean. `cargo test --no-default-features`: green.

### Real output: `make demo-cal REAL=1` (this terminal has the permission; e-mail shortened)

```
== 1. radio-writer calendar --all (what is coming, and which meetings get a reminder)
calendar: a…@health-samurai.io (1 calendar), next 12 h, reminders 5 min before
  17:00-19:00      Xmas Hackathon, Demo  [reminder at 16:55, written at 16:45]

== 3. radio-writer reminder --next  (one script for the next meeting, written now)
reminder for Xmas Hackathon, Demo at 17:00 (a…@health-samurai.io): airs from 16:55, expires 17:00 (words by claude)
  --- reminder-20261218T1600Z-655d0d21.script.json
    { "v": 1, "id": "reminder-20261218T1600Z-655d0d21", "kind": "routine", "routine": "reminder",
      "priority": 70, "created_at": "2026-12-18T15:19:29Z", "expires_at": "2026-12-18T16:00:00Z",
      "target_seconds": 12.0,
      "text": "Ladies and gentlemen, a friendly word... Xmas Hackathon, Demo begins in five minutes, at five o'clock. So wrap up your work, straighten that tie, and get ready!",
      "sources": [{"type": "calendar", "title": "Xmas Hackathon, Demo"}],
      "event": {"starts_at": "2026-12-18T16:00:00Z", "ends_at": "2026-12-18T18:00:00Z",
                "title": "Xmas Hackathon, Demo", "calendar": "a…@health-samurai.io", "uid": "61dt…@google.com"},
      "air_hint": {"mode": "at", "at": "2026-12-18T15:55:00Z"},
      "title": "Reminder: Xmas Hackathon, Demo", "origin": "claude" }
== validate.py
1 files checked, 0 errors
```

### Real output: `make demo-cal` (fake calendar), abridged

```
== 1. radio-writer calendar --all
calendar: someone@health-samurai.io (1 calendar), next 12 h, reminders 5 min before
  all day          Day off  [no reminder: all-day]
  16:25-16:40      Daily stand-up in the Kyoto room  [reminder at 16:20, written at 16:18]
  16:30-17:00      (title hidden: deny word)  [reminder at 16:25, written at 16:18]
  16:55-17:25      Optional sync  [no reminder: declined]
  17:15-17:45      Focus time  [no reminder: free]
  17:45-19:45      Xmas Hackathon, Demo on the video line  [reminder at 17:40, written at 17:30]
== 3. reminder --next --offline, twice
  "text": "Attention, Samurai Radio listeners! Daily stand-up begins in five minutes, at twenty-five past four, in the Kyoto room. Wrap it up, ladies and gentlemen, the bell is about to ring!"
reminder reminder-20261218T1525Z-06d258f7 is already written (same meeting, same time): not written again (--force rewrites)
== 4. the watch worker
  16:18:57 wrote reminder-20261218T1530Z-c5a7b19c (calendar reminder for 16:30, airs from 16:25, template words)
  16:19:01 calendar: the meeting of reminder-20261218T1525Z-06d258f7 moved or was cancelled: reminder deleted (not voiced yet)
== 5. the spool: scripts/ now
  "text": "Attention, Samurai Radio listeners! Your next meeting begins in five minutes, at half past four. Straighten your tie, friends, and step right up!"
== validate.py
1 files checked, 0 errors
```

## How to grant the calendar permission

- macOS gives the permission to the **app the writer runs in** (the terminal), not to the binary.
  This terminal (agterm) already has it.
- Run `radio-writer calendar` once from the terminal you use for the station, and click Allow.
- If it was denied: System Settings > Privacy & Security > Calendars > turn on your terminal app,
  then restart the writer.
- If the writer is started from another terminal or from launchd, that host needs its own grant.
  For a launchd worker the reliable path is a tiny `.app` wrapper that owns the grant (not built).

## How the player should treat `air_hint: {mode: "at"}` (desk P3)

- Air the reminder at the first break at or after `air_hint.at` (= start - lead), with high
  priority (70). Never air it after `expires_at` (= the start).
- Until the desk P3 milestone reads `air_hint`, the reminder is an ordinary voiced segment. In
  manual mode it waits in the studio (manual-first) and the user airs it.
- It does not set `air_asap`. That stays reserved for the merge news.

## Decisions needed

1. **Retracting a voiced reminder (contract proposal).** When a meeting moves after its
   reminder was voiced, the writer sets the script's `expires_at` to now. But the voice already
   copied the old `expires_at` into the segment, and the player reads only `segments/`. So until
   the old start time the stale segment could still air (in manual mode only if the user picks
   it). Proposal, one of:
   - (a) the voice re-copies `expires_at` when a script it already rendered changes;
   - (b) a small `scripts/<id>.retract` marker (or the `replaces` field on the new reminder) that
     the voice turns into an expired segment.
   This needs your approval, since it changes the contract.
2. **CI on macOS for the writer.** The writer's CI job runs on ubuntu-latest, so the EventKit
   code is compiled but not tested there; it is tested only locally on macOS. Adding a
   `macos-latest` writer job would need a CI change, which is outside `writer/`. The tests never
   need a calendar permission: they use the fake source, and the real test is `#[ignore]`.
3. **Late airing.** If the reminder airs later than `air_hint.at`, it still says "in five
   minutes". Acceptable for now. A fix needs the player to skip reminders that are too late (for
   example after `at + 3 min`).
4. **`match` reads calendar titles only.** It does not read account names: the work calendar's
   title is the work e-mail, and the account is just "Google". "Health Samurai Team" (shared
   days off) is not matched.

## Merge notes (W1 runs in parallel on `track/writer`)

- master (5152cff, T3d + desk W1) now conflicts textually in `CHECKPOINT.md`, `Makefile`,
  `src/lib.rs`, `src/main.rs` and `src/settings.rs`; all are both-sides additions (union merge).
  After the merge, `SUBTABLES` must be `[&str; 4] = ["repos", "sources", "people", "calendar"]`.
  A trial merge resolved this way passed `cargo test` (verifier).

- New files: `src/calendar/*`, `src/reminder.rs`, `tests/cal.rs`, `demo_cal.sh`, `build.rs`,
  `Info.plist`.
- Small hooks:
  - `lib.rs`: 2 modules.
  - `main.rs`: 2 subcommands, and 1 line in `config`.
  - `settings.rs`: `SUBTABLES` gains `calendar`; `descriptor()` appends the calendar entries.
  - `cfgfile.rs`: a `calendar` field plus parse; `render_writer` skips dotted keys and appends
    the table.
  - `watch.rs`: the `cal_note` field, the poll in the loop, `Worker::calendar`, and the
    status-line suffix.
  - `Makefile`: a codesign step in `build`, `demo-cal`, and 1 validate line.
  - `tests/watch.rs`: the fake calendar is off, and the descriptor key count.
  - `tests/t3b.rs`: calendar keys are looked up in their table.
- The reminder has its own serde struct, so W1's `news::Script` / `origin` changes do not touch
  it. `Gen` is built with `..Default::default()`.
