# Writer track: checkpoint T3e "A headline on every jingle"
# Writer track: checkpoint CAL "Calendar reminders"

Branch `track/writer-cal` (from master `d74dd3e`, master `70ffae1` merged in). Only `writer/` changed.

The user asked: "can we get events from the system calendar and generate reminder jingles?",
"In settings we need to setup calendar. For the start it should be only working calendar from
health-samurai".
# Writer track: checkpoint W3 "Sources for the Writer desk"

Branch `track/writer-w3`, based on `track/writer` (W1 + T3d). Only `writer/` changed. It makes no
contract change: it writes `inbox.v1` (already on master) and the optional script fields from
Step 0 (`title`, `replaces`, `sources[].id` / `repo`, type `ci`).
Design: writer_desk_design.md (C) mockups 1-2, (E) `sources` / `inbox mark` / `regenerate`,
(F)b inbox contract.

The new code is mostly in new files, so the merge with track/writer stays easy:
`src/sources/{mod,git,github,ci}.rs`, `src/inbox.rs`, `src/compose.rs`, `src/desk_cmds.rs` (the
CLI handlers), `tests/w3.rs`, `tests/data/w3/`, `demo_w3.sh`. Existing files got small hooks:
`main.rs` (+34 lines: 3 subcommands and a `--from` flatten on git-news), `lib.rs` (+7: 3 modules),
`Makefile` (+10: demo-w3, validate the W3 outputs). This file conflicts with track/writer's
CHECKPOINT.md by design, because each milestone overwrites it.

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

## Merge prep (master merged in: W1, T3d names, T3c)

- `git merge master` resolved as a union of both sides in `CHECKPOINT.md` (CAL on top, T3d and
  W1 below), `Makefile`, `src/lib.rs`, `src/main.rs` and `src/settings.rs`.
  `SUBTABLES = ["repos", "sources", "people", "calendar"]`. There is no `[writer.desk]` table.
- W1 `kinds --json`: `routines` now lists `reminder` with its own details (12 s, priority 70,
  expires at the meeting start, `reminder --next | --uid <uid>`). The `not_yet` key is gone and
  the desk.rs test was updated.
- T3d names: reminders name no people. They never read attendees, so there is nothing to
  credit.
- Reviewer minors:
  - A hidden meeting (deny word, `read_titles = false`, no title) never has its location or link
    kept. They are cleared in the plan, so they are never printed, sent to claude or written.
    Only the words "on the video line" stay for a video call.
  - A deny word in the location or URL also hides the location (the title stays if it is clean).
  - `calendar --json` adds `title_hidden` (`deny_word` / `read_titles_off` / `no_title` / null)
    next to `title_on_air`. For hidden meetings `location` is null and `place` is empty. Tested
    in `tests/cal.rs` and in the plan unit test.
  - `demo_t2b.sh` and `demo_t3b.sh` export `RADIO_WRITER_FAKE_CALENDAR=off`. The only tests that
    start a real `watch` are `tests/watch.rs` (already off) and `tests/cal.rs` (fake file).
  - `demo_cal.sh` deletes its temp home on exit or Ctrl-C, and stops the watch if it is still
    running.
  - A reminder that was retracted and whose meeting is live again is written again, once. This
    was already fixed in 6fd8251. Test: `poller::a_meeting_moved_and_moved_back_gets_its_reminder_again`.
- Checked after the merge: `make test` green, validate.py 0 errors, `cargo fmt --check`, and
  `cargo clippy --all-targets -D warnings` with default features and with
  `--no-default-features`. `make demo-cal` also ran.

---

# Writer track: checkpoint T3d "Names in the news"

Branch `track/writer`. The user's words: "For each jingle generate short text line, which should
shown in music position line." The player shows the line while the jingle airs; this milestone
is the writer's part only: every generated script now has the optional script v1 `title`. The
voice already copies `title` into the segment.

## Try it

    cd ~/src/samurai-radio-wt/writer/writer && make demo-t3e            # offline, ~5 s
    cd ~/src/samurai-radio-wt/writer/writer && ONLINE=1 make demo-t3e   # + real claude, ~1-2 min

## What was built

- `src/people.rs` (new). Every name comes from the data. No person is named in the code or the
  prompts.
  - Sources: commit authors, `Co-authored-by` trailers (with `.mailmap` through
    `git check-mailmap`), the tagger, and the PR author of a GitHub `Merge pull request #N`
    merge (`gh api repos/O/R/pulls/N`, then `users/<login>` for the profile name). `gh` runs only
    when online, with an 8 s cap per call and one call per PR per run. The merger is credited only
    when nobody else is.
  - Left out: bots (`[bot]`, one-word names ending in "bot", github-actions, renovate,
    `noreply@github.com`) and AI co-authors (Claude, Copilot, ChatGPT, Codex, Gemini, Cursor,
    Devin, when the address is a noreply or vendor one, or missing). "Claude Dupont
    <claude@dupont...>" is still a person.
  - Speakable names: "Ivan Petrov" -> Ivan, "Petrov, Ivan" -> Ivan, "J. Robert Smith" -> Robert.
    Handles and addresses: "nino.beridze@..." -> Nino, "ivan_p" -> Ivan, "ivanPetrov" -> Ivan,
    "ryukzak" -> Ryukzak, "123+login@users.noreply.github.com" -> the login.
  - Same email, best name: a handle or address name takes the real name another commit gives the
    same address (counted over all refs, `.mailmap` applied). A real name is never replaced, so a
    shared address such as team@ never merges two people into one.
  - `[writer.people]` in config.toml: `aliases = { kenji_s = "Ken" }` and `never_name = [...]`.
    Both match a git name, a first name, an email, its local part or a login, ignoring case. Bad
    types are errors, unknown keys are warnings. Live reload works as for the other settings.
  - Emails never get out. `Person`'s Debug leaves them out, they never reach a prompt, and
    nothing logs them.
- Each `GitEvent` now carries `people` and `pr`, filled by `gitlog` for merges, commit batches,
  new branches and tags.
- `Gen.people` is a `Namer` that applies the config. The one-shot commands and the watch worker
  set it. `gh` is used only when not `--offline`.
- Prompts:
  - Single news (`git-news`, watch, merge news): "Who did it: Olga and Kenji. Credit them by
    these first names, naturally and once or twice ..., not in every sentence; never invent
    other names."
  - Roundups: `[by: ...]` on each item, plus "The main contributors: A, B, C (and others) ...
    at most 3 names, then "and friends"".
  - Retro: thanks first names, at most three and friends.
- Templates (the fallback names people too):
  - Single stories get one credit sentence. Its wording is picked by the script id from five
    variants ("Hats off to ...", "Our thanks to ... for that one", "Credit where it is due: ...",
    ...).
  - Roundups end with the crew: three names, then "and friends".
  - The retro says "At the workbench: Carol, Alice and Bob".
- New `radio-writer people [--repo R] [--since 7d | --since-commit SHA] [--offline]` prints who
  each story would credit. It never prints an email.
- Kept as before: W1 `--json-progress`/exit codes, T3c when-words, ids, kinds, priorities.
- `t3d_fixture.sh` builds the fixture repo. Both the demo and the tests use it.
- `src/headline.rs` (new).
  - `clean` makes any headline fit the title line. It folds the text to one line and removes
    quote marks, backticks, markdown and emoji. An apostrophe inside a word stays ("Ivan's"). It
    also drops a leading "Title:" and a trailing full stop.
  - If the result is still over 60 characters, it is cut on a word boundary, without a dangling
    "and", "the", "to" or a half-open bracket at the end. An empty result means no headline.
  - `for_event` makes the deterministic headline for one git event:
    - a merge uses its own summary: "Merge track/writer: T3d names in the news (verified)" gives
      "Writer track: T3d names in the news";
    - a "Merge branch 'x'" or "Merge pull request #N from o/x" merge has no summary, so it uses
      the first real change instead, or "X merged into the main line";
    - a tag gives "Release v1.2.0 is out";
    - a new branch gives "Work begins on the voice track";
    - commits give "3 commits on the player track: ...".
  - The T3d names rule applies when the result fits: "Ivan ships the writer track: ...",
    "Olga and Kenji ship ...", "Ivan and crew ...", "Ivan tags release v0.3.1". Each headline has
    a list of candidates, and the first one that fits whole wins. So a name is dropped before the
    story is cut.
  - `for_roundup` gives "Workshop roundup: voice track and player track", or "... N stories from
    Ivan and crew" when the full list does not fit.
  - `from_text` makes a headline from the first sentence of spoken words, without "Flash!", "This
    just in" or "Ladies and gentlemen". Only polish uses it.
- Claude's reply format is now `{"text": ..., "title": ...}`.
  - The system prompt (`llm::SYSTEM_PROMPT`) sets the title rules: at most 60 characters, plain,
    no quotes or emoji, newspaper-headline style in the station's voice, the two example
    headlines, and a person's first name when the facts credit one.
  - The language-phrase request now says the `PHRASE:` line goes at the end of "text".
  - `llm::split_reply` reads the object even inside ```json fences or prose.
  - It stays backward compatible: a `{text}` reply without a title, or the older plain-text reply,
    still works. The words are used as before, and the headline comes from the template.
- `Gen.text()` keeps Claude's cleaned title. `Gen::headline(fallback)` returns it, or the cleaned
  template headline when the words are a template, Claude gave no title, or the reply was
  unusable. Every script builder sets `title` this way.
- Each command's template headline:
  - intro: "Good afternoon from Samurai Radio";
  - closing: "Samurai Radio signs off for the day";
  - station id: "You are tuned to Samurai Radio";
  - time check: "Time check: twenty to five at Health Samurai";
  - git-news (singles and roundup): `for_event` / `for_roundup`;
  - `--since-commit` restart news: singles, or "Back on a fresh build: ...";
  - retro: "Today in review: 3 merges, 1 release, 6 commits". It keeps as many whole counts as fit,
    never "4 commits, 2 new";
  - weather, from the stormiest repo: "Storm over codegen: 1 build still failing", "Sunny skies
    over X: 12 green builds", "Calm seas across the workshop".
- `polish` asks Claude for "title" too. Its output JSON is now `{text, notes, title, seconds}`
  (plus origin and target_seconds with `--json-progress`). The title is always there: Claude's
  cleaned title, or else the first sentence of the polished text.
- Other places that now show the title:
  - the `done` JSON line: `title` of the first script, and `title` in each entry of `scripts[]`;
  - the stderr summary: a `  title: ...` line;
  - `show`: a `title:` line, and the new `show --brief`, which prints id, title and the first 60
    characters of text (the demo uses it).
- The writer never adds a title to a hand-written script. It does not write those scripts: the
  desk does. Polish returns a title the desk may copy, and when it does not, the player falls back
  to the first words.

## How it was tested

- `make test`: all green. Lib 66 (4 new in `headline`, 1 new in `llm`, polish parsing extended),
  plus every integration suite. New: `tests/t3e.rs` (3 tests).
  - `every_command_writes_a_title_of_at_most_60_chars` runs intro, closing, station-id,
    time-check, git-news, `--since-commit --air-asap` (a 4-item roundup), retro day and week, and
    weather (recorded CI). It checks that every script has a title of 1 to 60 characters with no
    quotes or markup, and checks the exact headlines.
  - `claude_title_is_used_cleaned_or_derived_when_missing` uses a stub claude in four cases:
    `{text,title}`, a messy title, `{text}` with no title, and plain text. In every case the
    origin is claude, the words are claude's with no JSON in them, and the title is claude's,
    the cleaned one, or the template headline.
  - `polish_returns_a_title_with_or_without_claude_giving_one` covers polish.
  - `tests/git_news.rs` `check_script_v1` now requires a title of at most 60 characters on every
    offline script.
- `contracts/validate.py`: 0 errors on all the test output dirs, including the new
  `target/test-t3e/*` (17 files).
- `cargo fmt --check` and `cargo clippy --all-targets --release -- -D warnings` are clean.
- Unit tests check headlines made from typical merge, PR and CI titles:
  - "Merge track/writer: T3d names in the news (verified)" gives "Writer track: T3d names in the
    news", or with Ivan, "Ivan ships the writer track: T3d names in the news";
  - "Merge branch 'feature/live-seek'" gives "Live seek feature: Seek in the live stream";
  - "Merge pull request #42 from org/fix/ci-cache" with only a fmt commit gives "Ci cache fix
    merged into the main line", or "Olga ships the ci cache fix";
  - a tag gives "Release v1.2.0 is out";
  - an 80-character word is hard-cut to 60.

### Real output: `make demo-t3e` (offline part)

```
== 1. a station repo at $T/repo: who wrote what (git log, author names as git has them)
   a5084ba Ivan Petrov                  Merge track/writer: names in the news
   3dc76d4 old-handle                   writer: when-words for every story
   0c8d1fb dependabot[bot]              Bump serde from 1.0.1 to 1.0.2
   6fce8bc kenji_s                      writer: names in the news
   58a208b Ivan Petrov                  Merge track/voice: the announcer on Metal
   edf9127 maria.lopez@example.invalid  voice: a warmer microphone
   05d755b nino.beridze@example.invalid   voice: the announcer renders on Metal
   22755b2 Ivan Petrov                  Merge track/player: seek and a playlist
   1d9d543 Ivan Petrov                  player: a playlist panel
   847d793 Ivan Petrov                  player: seek with the arrow keys
   11eb7c6 Ivan Petrov                  Station on air
   .mailmap: Olga Ivanova <...> <...>
   trailers on 'player: a playlist panel':
     Anna Smith <...>
     Claude <...>

$ radio-writer people --repo REPO --since-commit 11eb7c663 --offline
   merge of the player track                    Ivan, Anna
   merge of the voice track                     Maria, Nino
   merge of the writer track                    Olga, Kenji
   new milestone version 0 point 4 point 0      Ivan
   roundup crew: Ivan, Anna, Maria and friends
    $ radio-writer intro
       station-intro
           title: Good afternoon from Samurai Radio
           text:  Good afternoon, ladies and gentlemen! Добрый день, друзья! ¡
    $ radio-writer routine closing
       routine-closing-20261218
           title: Samurai Radio signs off for the day
           text:  Good evening to you, ladies and gentlemen! That brings our b
    $ radio-writer routine station-id
       routine-station-id-20261218-1641
           title: You are tuned to Samurai Radio
           text:  You are listening to Samurai Radio ... broadcasting from the
    $ radio-writer routine time-check
       routine-time-check-20261218-1641
           title: Time check: twenty to five at Health Samurai
           text:  It's twenty to five at Health Samurai ... and you are listen
    $ radio-writer git-news --since 1d --max 3
       git-merge-61ad254b4e04a686
           title: Olga and Kenji ship the writer track: Names in the news
           text:  Flash! From the Samurai workshop ... The writer track was me
       git-merge-c51e9be9d1996a92
           title: Maria and Giga ship the voice track: The announcer on Metal
           text:  Flash! From the Samurai workshop ... The voice track was mer
       git-merge-166190f2fab7b02e
           title: Ivan and Anna ship the player track: Seek and a playlist
           text:  Flash! From the Samurai workshop ... The player track was me
    $ radio-writer git-news --since-commit BASE --air-asap   (the restart roundup)
       git-merges-2d6bf9ff37558e65
           title: Back on a fresh build: 4 stories from Ivan and crew
           text:  Welcome back, ladies and gentlemen ... Samurai Radio returns
    $ radio-writer retro --period day
       retro-day-20261218
           title: Today in review: 3 merges, 1 release, 6 commits
           text:  And now, a look back at today on Samurai Radio! In the Samur
    $ radio-writer retro --period week
       retro-week-2026-w51
           title: This week in review: 3 merges, 1 release, 8 commits
           text:  And now, a look back at this week on Samurai Radio! In the S
    $ radio-writer routine weather   (recorded CI runs of atomic-ehr/codegen)
       routine-weather-20261218-18
           title: Storm over codegen: 1 build still failing
           text:  And now the weather in the repos! A storm front over codegen
    11 files checked, 0 errors

    == 2. claude's headline (a stub claude, canned replies; git-news --max 1)
       reply {text, title}:
       git-merge-61ad254b4e04a686
           title: Writer desk learns to put fresh news first
           text:  Flash! This just in from the Samurai workshop ... the writer
       reply with a messy title (quotes, emoji, 77 characters): cleaned and cut on a word
       git-merge-61ad254b4e04a686
           title: Flash! The writer desk learns, at long last, to put
           text:  Flash! This just in from the Samurai workshop ... the writer
       reply {text} with no title: the template headline
       git-merge-61ad254b4e04a686
           title: Olga and Kenji ship the writer track: Names in the news
           text:  Flash! This just in from the Samurai workshop ... the writer
       the older plain-text reply: the template headline
       git-merge-61ad254b4e04a686
           title: Olga and Kenji ship the writer track: Names in the news
           text:  Flash! This just in from the Samurai workshop ... the writer

    == 3. polish (stub claude): the output JSON carries a title
    (pwith)    {"text":"Ladies and gentlemen ... Olga has finished the voice workshop today! Come and listen.","notes":"period voice","title":"Olga ships the voice workshop","seconds":5.6}
    (pwithout) {"text":"Ladies and gentlemen ... Olga has finished the voice workshop today! Come and listen.","notes":"period voice","title":"Olga has finished the voice workshop today","seconds":5.6}

--- git-merge-affbd93e5392af2f (breaking, ~18.0 s) ---
Flash! From the Samurai workshop ... The voice track was merged into the main line about two hours ago, two commits in all. ... Among the changes: the announcer on Metal and a warmer microphone. ... Our thanks to Maria and Nino for that one. ... More news as it breaks. Now, back to the music!
### Real output: `ONLINE=1 make demo-t3e` (the real claude, this repo's last 3 merges)

    == 4. ONLINE: the real claude on this repo's last 3 merges (git-news --since-commit)
       ab9fa3b Merge track/player-asap: E2E test merge -> restart -> merge news on air (verified)
       5152cff Merge track/writer: T3d names in the news (verified)
       bd12b07 Merge desk W1: g never overwrites, newer news first, labelled fallback, progress + cancel (verified)
       git-merge-a48b1d77ac18d623
           title: Aleksandr puts fresh news first at the writer desk
           text:  Flash! Ladies and gentlemen, Samurai Radio is back on the ai
       git-merge-474741d2eebac7ad
           title: Aleksandr teaches the news desk to name names
           text:  Flash! Ladies and gentlemen, Samurai Radio is back on the ai
       git-merge-2658f043b17b5039
           title: Aleksandr puts the player through its paces
           text:  Flash! Ladies and gentlemen, Samurai Radio is back on the ai
    3 files checked, 0 errors
    $ radio-writer polish --kind news --text 'Ivan made the writer give every jingle a short headline for the player.'
       {"text":"This just in, ladies and gentlemen! Ivan has set the writer to a fine new task... every jingle now carries a short headline for the player. Keep your eyes on the dial, folks, and you will see them!","notes":"Recast in the 1930s newsreader voice and kept within 50 words. The draft gave no time, so I added none.","title":"Ivan gives every jingle a headline","seconds":15.2}

3 files checked, 0 errors

== 2b. the restart roundup (git-news --since-commit BASE --air-asap, template words)
--- git-merges-d93f96f1a8418ab2 (news, ~18.0 s) ---
Welcome back, ladies and gentlemen ... Samurai Radio returns on a fresh build, with four pieces of news from the workshop ... Merge of the player track about three hours ago, with seek and a playlist, merge of the voice track about two hours ago, with the announcer on Metal, merge of the writer track forty minutes ago, with names in the news, and new milestone version 0 point 4 point 0 half an hour ago, with names on air. ... Credit where it is due: Ivan, Anna, Maria and friends. ... That is the news. Now, back to the music!

1 files checked, 0 errors

== 3. [writer.people] in config.toml
   [writer]

   [writer.people]
   aliases = { kenji_s = "Ken" }
   never_name = ["maria.lopez@example.invalid"]
   merge of the player track                    Ivan, Anna
   merge of the voice track                     Nino
   merge of the writer track                    Olga, Ken
   new milestone version 0 point 4 point 0      Ivan
   roundup crew: Ivan, Anna, Nino and friends
--- git-merge-3435892e0660a42c (breaking, ~18.0 s) ---
Flash! ... Credit where it is due: Olga and Ken. ... More news as it breaks. Now, back to the music!
--- git-merge-affbd93e5392af2f (breaking, ~18.0 s) ---
Flash! ... Our thanks to Nino for that one. ... More news as it breaks. Now, back to the music!
2 files checked, 0 errors

== 4. what claude is told (a stub claude records the prompt; its reply is canned)
   single story:
     Event: the writer track was merged into the main line (3 commits).
     Who did it: Olga and Kenji. Credit them by these first names, naturally and once or twice ("thanks to ...", "... has done it again"), not in every sentence; never invent other names.
   roundup:
     - Merge of the player track (changes: seek and a playlist; a playlist panel) [by: Ivan and Anna] [when: about three hours ago]
     - Merge of the voice track (changes: the announcer on Metal; a warmer microphone) [by: Maria and Nino] [when: about two hours ago]
     - Merge of the writer track (changes: names in the news; when-words for every story) [by: Olga and Kenji] [when: forty minutes ago]
     - New milestone version 0 point 4 point 0 (changes: names on air) [by: Ivan] [when: half an hour ago]
     The main contributors: Ivan, Anna, Maria (and others). Name them once, naturally (at most 3 names, then "and friends"), and you may credit an item's person in its sentence; not every sentence; never invent other names.

== 5. ONLINE: the real claude on this repo's own last merge
   5d963e2 Merge track/voice: V-a copy-through of desk fields + created_at/voiced_at (verified)
$ radio-writer people --repo NEWS_REPO --since-commit 5d963e230^1
   merge of the voice track                     Aleksandr
   roundup crew: Aleksandr
$ radio-writer git-news --repo NEWS_REPO --since-commit 5d963e230^1 --out-dir $T/online
merge news since 5d963e230188da669ee3b8aa2037ed595b84d6f7^1 in /Users/samurai/src/samurai-radio: 1 item(s), 1 new, 0 already announced
  merge  Merge track/voice into master (2 commits): Merge track/voice: V-a copy-through of desk fields + created_at/voiced_at (verified)
written (words by claude): $T/online/git-merge-9ce22d2479903c0b.script.json
--- git-merge-9ce22d2479903c0b (news, ~18.0 s) ---
Flash! Samurai Radio is back with something new! Half an hour ago the voice track joined the main line... now every bulletin keeps its title and writing time on the way to your announcer. Aleksandr has done it again! Back to the music!

1 files checked, 0 errors
```

In section 3, the middle of the two template texts is cut ("...") to save space. They match 2a
except for the names.
The three stories print oldest first: the restart news airs in history order.

## Decisions needed

1. Claude now replies with a JSON object for every jingle, not plain words.
   - A reply that is not such an object is still used as plain words, so nothing breaks.
   - If Claude ever wraps the words oddly, the existing sanitizer (empty or too long) still falls
     back to the template.
   - OK to keep JSON as the one format?
2. All three real stories open the same way ("Flash! Ladies and gentlemen, Samurai Radio is back
   on the ai..."). That is the restart news's own prompt, not this milestone, but the rolling
   titles now make the repetition easy to see. Should the restart singles vary their opening
   (each is told the others)? That would be a small separate writer change.
3. The orchestrator's list mentioned "regenerate", "--from" and a calendar "reminder". The writer
   CLI has none of these. Regenerate in the player desk re-runs these same commands, so it gets
   titles. No reminder routine exists yet; when one is built it gets a headline through the same
   `Gen::headline` path.
4. Contract: no change is needed. `title` is the existing optional script v1 field (max 200 in the
   schema; the writer keeps it to 60). One proposal: should the schema say "at most 60 for the
   title line", or stay at 200 for desk titles?
cd writer && make demo-w3             # offline: fixture repo with 3 clones, recorded gh replies (stub gh), stub claude
cd writer && make demo-w3 ONLINE=1    # the real gh (read-only) on YOUR config.toml repos, temp RADIO_HOME, top 15
```

Neither touches `~/.samurai-radio` or the repo. ONLINE=1 copies `config.toml` into a temp home and
calls only `gh auth status`, `gh repo view`, and `gh pr|release|run list`.

## What was built

1. **`radio-writer sources [--json] [--cached|--refresh] [--since 7d] [--repo X]... [--kind git|gh|ci]... [--min-score N] [--limit 200] [--include-archived] [--offline]`**
   - One inbox from every `[[writer.repos]]` entry. Old `[writer] repos` paths count as path-only
     entries. With no repos at all, the git repo of the current directory is used.
   - **git**: merges on the default branch's first-parent line (the local branch and
     `origin/<default>`), plus tags, from **every clone** (globs work). Clones are read in
     parallel. A commit or tag found in several clones is one item. Its id uses the entry's
     label (`OWNER/NAME`, or the first path as written), never the clone's path, so it is the
     same from any clone.
   - **github** (gh): merged PRs (`gh pr list --state merged`) and releases (drafts skipped).
     Bot PRs get `bot: -25`.
   - **ci** (gh): `gh run list --branch <default>`, folded per commit:
     - A red streak is **one** item ("master red: CI failed", later "master still red: …,
       N commits in a row"). Its id is the streak's first commit, and the later red commits'
       ids go into `folded`.
     - The next green commit gives "green again after N red commits". After that the streak
       item gets `fixed: -25` and suggests `news`, no longer `breaking`.
     - A green commit that passed only on a retry gives "flaky".
     - Runs still in progress and runs on other branches are ignored.
   - **Folding**: a local merge and its GitHub PR (same merge commit) are one item, and so are a
     tag and its release. The GitHub item is kept and the git id goes into `folded`. A CI item
     names the PR or merge its commit came from (a fact).
   - **Stable ids**: `git:<repo>:sha:<7>`, `git:<repo>:tag:<name>`, `gh:<repo>:pr:<n>`,
     `gh:<repo>:release:<tag>`, `ci:<repo>:run:<lowest run id of the commit>`.
   - **Score with the breakdown** (`score_parts`; the score is their sum, clamped to 0..100):
     - `base`: red CI 60, release 55, tag 50, PR 45, merge 45, green again 40, flaky 30.
     - `size`: PR +1 per 100 changed lines, up to 8; merge +1 per 4 commits, up to 5.
     - `bot`: -25.
     - `fixed`: -25.
     - `fresh`: under 1 h +20, 3 h +15, 6 h +10, 24 h +5.
     - `age`: -1 per 6 h, down to -30, the same as W1's git-news.
     - `used`: -10 when used in a script, -20 when aired.

     fresh, age and used are recomputed at every read, so `--cached` scores as of now.
   - Each item also has `kind_hint` (breaking for red main and fresh releases/tags, else news),
     `seconds_hint`, `facts`, `body` (≤ 4 KB, goes into the prompt), `url`, `author` (a name or
     login, never an email), `at` (the age is computed from it) and `dedupe_key`.
   - **Feed health**: one entry per source and repo with `ok`, `fetched_at`, `new` (ids not in
     the previous cache) and `error`. Each feed fails on its own. A feed that fails on a refresh
     keeps its last items, and its health says it failed.
   - **No gh**: the github and ci feeds report `gh not installed` or `gh not signed in`, and the
     inbox is git-only. With `--offline` they report `offline`.
   - **Cache**: a refresh writes `$RADIO_HOME/inbox/items.json` (inbox.v1, `.tmp` + rename).
     `--cached` answers from it at once (state and used_in are re-read from the files). With no
     cache it returns `"cache":"missing"` and no items.
   - With neither flag, the cache is used while it is under 10 minutes old; otherwise the command
     refreshes.
   - A refresh fetches at least 7 days. `--since` only filters what is shown. Archived items are
     hidden unless `--include-archived` is given.
2. **used_in / aired**: every script in `$RADIO_HOME/scripts` that cites the item (or an id folded
   into it) through `sources[].id` gives `{"draft": <script.draft.id or script id>, "script": <id>,
   "aired_at": <newest aired/ record of that script, or null>}`. A W2 draft
   (`drafts/<id>/draft.json`) that was never published gives `script: null`. Segments have no
   `sources`, so "voiced" is for the player to read from `segments/`.
3. **`radio-writer inbox mark <id>... --seen|--archived|--new [--json]`** →
   `$RADIO_HOME/inbox/state.json` (inbox.v1 state_file). `--new` removes the entry. The write
   happens under a lock file, then `.tmp` + rename. Output: `{"event":"done","changed":N,"state":..,"ids":[..]}`.
4. **`git-news --from <id>[,<id>...]`** writes ONE script about exactly these items, in the
   given order.
   - An id that was folded into another item gives that item.
   - Overrides: `--kind routine|news|breaking|retro`, `--routine`, `--target-seconds`,
     `--title`, `--note` (passed to Claude: "The editor asks (follow it; it wins over anything
     above, length included)").
   - Defaults: kind = breaking if any item suggests it, else news. Length = the longest hint
     + 6 s per extra item, at most 45 s.
   - Script id: `<kind>-<MMDD>-<HHMM>-<slug>`, fresh (never overwrites).
   - `sources[]` = one entry per item `{type, title, id, repo, url}`, then the W1 words note.
     The title is the first item's ("… (+1 more)").
   - The prompt gives each item with its when-words (T3c clock), facts and details, the
     people's spoken names (T3d `[writer.people]` applied), the no-blame rule for red CI, and
     the note.
   - Template fallback: one plain sentence per item, labelled as in W1.
   - When an item is not in the cache, it refreshes once. Still missing: exit 3, `not_found`,
     nothing written.
5. **`radio-writer regenerate <script-id|path> [--note "shorter"] [--kind] [--routine] [--title] [--target-seconds] [--out-dir] [--offline] [--json]`**
   writes a NEW script and never overwrites.
   - The id is the next free `<base>-v<N>`: regenerating v1 twice gives v2, then v3.
   - It sets `replaces` = the old id, drops `draft` and `air_asap`, and keeps the other fields
     (`air_hint`, title, sources with their ids).
   - The prompt has the old text, the items (re-read from the cache by `sources[].id`), the
     note, the names ("keep every person's name, number and fact; invent none") and the time
     rule ("written half an hour ago …; it is now …: restate every time word as of now").
   - Template fallback: the items template, or the old text when the script has no items.
   - Unknown script: exit 3.

## How it was tested

- `make test` passed: 144 cargo tests (6 new in `tests/w3.rs`), plus `validate.py` with 0 errors
  over every output dir, including `target/test-w3/*/home/inbox` (items.json and state.json) and
  `target/test-w3/from/home/scripts`. `cargo fmt --check` and
  `cargo clippy --all-targets -- -D warnings` are clean.
- The `tests/w3.rs` fixture (`tests/data/w3/make_fixture.sh`) is a repo "acme/codegen" with 3
  clones (`origin`, `codegen-a`, `codegen-b`, which has one merge of its own). All dates are
  fixed against `--now 2026-12-18T14:30:00Z`, so the shas are reproducible. The recorded gh JSON
  sits behind a stub `gh` first on PATH (it logs every call), and stub claudes log their prompt.
  - **ids stable, clones de-duplicated, ordering**: the 7 expected items exactly. The 5-day-old
    merge in all 3 clones is one item, and the clone-only merge is there. PR #233 folds its git
    merge and the release folds its tag. The red CI streak is one breaking item with the later
    red commit folded in, and it names PR #233. Order: fresh red CI (80) first, the 5-day-old
    merge (26) last. Every score is the sum of its parts. A second refresh gives the same ids
    and `new: 0`, and `--cached` gives the same ids. The `--kind`, `--min-score`, `--repo` and
    `--since` filters work. Every gh call is read-only.
  - **CI folding** (unit, on `ci::items_from`): red, red (timed_out), then green gives "still red,
    2 in a row" (run 2, run 3 folded), "green again after 2", then "flaky" (attempt 2). Cancelled
    runs say nothing. The streak's id is the same before and after its second red commit. A
    streak that is over gets `fixed: -25` and suggests news.
  - **No gh**: without gh on PATH, the feeds say `gh not installed` and the inbox is git-only
    (4 items, unfolded). With gh signed out they say `gh not signed in`. Once gh is back, all 7
    items return.
  - **used_in from fixture scripts/aired**: a script citing the PR's folded git id, which aired
    once, gives `aired_at` and `used: -20`. A script citing the release that has not aired gives
    `aired_at: null` and `used: -10`.
  - **mark round trip**: seen twice gives `changed` 2, then 0. An archived item is hidden unless
    `--include-archived` is given. `--new` empties state.json. A missing state exits 64.
  - **--from writes exactly the ticked items**: the sources[] ids are exactly the 2 ticked ones,
    in order (the git id resolves to the PR item). The kind is breaking (red CI) at priority 90.
    The prompt holds both items, the note and "Alice", and none of the 5 unticked items. The
    inbox then shows both as used in that script. The kind, length and title overrides work. An
    unknown id exits 3 and writes nothing.
  - **regenerate never overwrites**: v2 replaces v1, v3 replaces v2, and v1's bytes are unchanged.
    Regenerating v1 again gives v4. The prompt carries the old text, the note, the names and the
    time rule. An unknown script exits 3.

### Real output: `make demo-w3 ONLINE=1` (the real gh on the user's 4 repos, read-only, temp home)

```
FEEDS
  git  HealthSamurai/sansara              ok, 2 new
  gh   HealthSamurai/sansara              ok, 27 new
  ci   HealthSamurai/sansara              ok, 0 new
  git  atomic-ehr/codegen                 ok, 6 new
  gh   atomic-ehr/codegen                 ok, 6 new
  ci   atomic-ehr/codegen                 ok, 0 new
  git  ryukzak/wtf                        ok, 4 new
  gh   ryukzak/wtf                        ok, 3 new
  ci   ryukzak/wtf                        ok, 2 new
  git  ryukzak/samurai-radio              ok, 29 new
  gh   ryukzak/samurai-radio              ok, 0 new
  ci   ryukzak/samurai-radio              ok, 3 new
INBOX (15 items)
  score src  repo                     title                                                         age  state
     80 ci   samurai-radio            master still red: CI failed, 6 commits in a row               12m  ● new
     66 git  samurai-radio            merge track/writer: T3d names in the news (verified)          10m  ● new
     66 git  samurai-radio            merge desk: g never overwrites, newer news first, labelle…    15m  ● new
     66 git  samurai-radio            merge track/contracts: Writer desk step 0 (drafts/, inbox…    44m  ● new
     66 git  samurai-radio            merge track/writer: T3c merge news since last start, poli…    53m  ● new
     65 git  samurai-radio            merge track/player-asap: E2E test merge -> restart -> mer…     0m  ● new
     65 git  samurai-radio            merge track/player-gain: jingles 6 dB louder than the mus…    15m  ● new
     65 git  samurai-radio            merge E2E: takes the station's restart request (fade, res…    15m  ● new
     65 git  samurai-radio            merge track/voice: V-a copy-through of desk fields + crea…    44m  ● new
     63 gh   sansara                  PR #9127 merged: [#9102] Run bulk $export on the async-ap…     3h  ● new
     62 git  samurai-radio            merge track/player: P3c mouse, quieter noise defaults, br…     1h  ● new
     62 git  samurai-radio            merge track/player: P3b new 170x60 TUI, timeline + jingle…     2h  ● new
     62 git  samurai-radio            merge track/release: samurai-radio command, make install,…     2h  ● new
     61 git  samurai-radio            merge track/player-fx: PFX radio break-in transition (ver…     1h  ● new
     61 git  samurai-radio            merge track/station: G3 make station supervisor (restart …     1h  ● new
top: ci:ryukzak/samurai-radio:run:50313709887 (score 80 = base +60 fresh +20)
1 files checked, 0 errors                      (inbox/items.json, 71 items in all)
```

The refresh took about 2.5 s offline and about 15 s with gh across 4 repos (sansara has 12
clones). The top item is real: **samurai-radio's master CI has been red for 6 commits**. An
earlier red streak ended green, so its item now has `fixed: -25` and is out of the top 15.

Then one real Claude call per command, in the same temp home:

```
$ radio-writer git-news --from ci:ryukzak/samurai-radio:run:50313709887,gh:HealthSamurai/sansara:pr:9127 --out-dir $H/scripts --json
{"event":"done","origin":"claude","fallback_reason":null,"from":[...both ids...],"id":"breaking-1218-1637-master-still-red",...}   (8.1 s)
  Flash! Just a few minutes ago the main line of Samurai Radio stayed red... the checks failed again, six changes in a
  row, the latest adding settings that reload live within a second. And this just in from Sansara... nearly four hours
  ago Andrey has done it again! Bulk exports now queue instead of being refused, and survive a restart. Back to the music!
  sources[].id: ci:ryukzak/samurai-radio:run:50313709887, gh:HealthSamurai/sansara:pr:9127, (words note)

$ radio-writer regenerate breaking-1218-1637-master-still-red --note "shorter, and no exclamation marks" --json
  -> breaking-1218-1637-master-still-red-v2 ... then again from v1 -> -v3 (v2 taken), replaces = the v1 id; v1 unchanged
  v3 (59 words, was 62): Good afternoon, listeners. Just a few minutes ago our main line went red yet again... six changes
  running, the newest bringing settings that reload live within a second. From Sansara, about four hours ago, Andrey saw
  to it that bulk exports wait in line rather than being turned away, and carry on after a restart. And the music resumes.
3 files checked, 0 errors
```

The offline `make demo-w3` output (fixture, all 5 steps) is reproducible: its shas are fixed. It
shows the table above for acme/codegen, the full JSON of the top item, the 5 read-only gh calls,
the mark states, the script with `sources[].id`, the prompt, "✎ used in" in the inbox, v1 + v2
with `replaces`, and the no-gh feed errors.

## What the player desk (P1) calls

All commands take `--home "$RADIO_HOME"`. Read stdout as JSON lines until `done` or `error`
(the W1 protocol). Exit codes: 0 ok, 1 error, 2 cancelled (SIGTERM), 3 not found, 64 usage.

```
radio-writer sources --cached --json                       # instant: draw the inbox
radio-writer sources --refresh --json                      # background (r): progress lines, then done; SIGTERM cancels
radio-writer sources --cached --json --kind ci --repo codegen --since 1d --min-score 50 --include-archived
radio-writer inbox mark <id>... --seen|--archived|--new --json
radio-writer git-news --from <id>,<id> [--kind breaking] [--routine reminder] [--target-seconds 20] [--title T] [--note "..."] --out-dir "$RADIO_HOME/scripts" --json
radio-writer regenerate <script-id> [--note "shorter"] [--kind ..] [--target-seconds N] --json
```

`sources` done line (items and feeds are exactly inbox.v1 `$defs/item` / `$defs/feed`):

```json
{"event":"done","fetched_at":"2026-12-18T14:30:00Z","cached":true,"cache":"<home>/inbox/items.json","total":7,"shown":7,
 "feeds":[{"source":"git","name":"acme/codegen","ok":true,"fetched_at":"2026-12-18T14:30:00Z","new":4,"error":null},
          {"source":"github","name":"acme/codegen","ok":false,"fetched_at":null,"new":0,"error":"gh not signed in"}],
 "items":[{"id":"ci:acme/codegen:run:9001","source":"ci","repo":"acme/codegen",
           "title":"master still red: CI failed, 2 commits in a row",
           "facts":["commit fa05393 \"Merge pull request #233 from acme/feature/enums\" on master","failed: CI",
                    "also red: commit eeeeeee \"ts: try the fix\" (CI failed)","the commit is PR #233 merged: TS: emit enums for bound value sets"],
           "url":"https://github.com/acme/codegen/actions/runs/9010","at":"2026-12-18T14:20:00Z",
           "score":80,"score_parts":{"age":0,"base":60,"fresh":20,"used":0},
           "kind_hint":"breaking","seconds_hint":15,"dedupe_key":"sha:fa05393","folded":["ci:acme/codegen:run:9010"],
           "state":"new","used_in":[]}, ...],
 "elapsed_ms":3}
```

- **Age column**: `now - at`. **Score tooltip**: `score_parts` (the CLI's human form is
  `80 = base +60 fresh +20`). **State column**: `used_in` with an `aired_at` = ▶ aired; any
  other `used_in` = ✎ `<script>`; otherwise `state` (new / seen / archived).
- **Ticks**: send the item ids in tick order. Folded ids are accepted too.
- **"tick + w"**: `git-news --from` (done = the W1 shape: `script`, `id`, `origin`,
  `fallback_reason`, `scripts[]`, plus `from`: the item ids used). **R**: `regenerate` (done
  adds `replaces` and `items`).
- **`--cached` with no cache**: `"cache":"missing"`, `items: []`. Then start a `--refresh`.
- **Feeds pane**: one row per `feeds[]` entry. Show `error` when `ok` is false.

## Fake writer parity (player-owned, not edited)

`player/demo/fake-bin/radio-writer` needs `sources --json` (it can just `cat` a copy of
`contracts/fixtures/inbox/items.json` into the done line), `inbox mark` (print
`{"event":"done","changed":N}`), `git-news --from` (a script with `sources[].id` set), and
`regenerate` (a new id `<id>-v2` with `replaces`).

## Contract notes (no change made)

- `used_in[].draft` is required by inbox.v1. Until W2's drafts exist it holds the script's
  `draft.id` when present, else the script id.
- inbox.v1 has no `voiced` in `used_in`. The player can see voicing from `segments/` by the script
  id.
- The design fixture lists a PR id in a CI item's `folded`. W3 keeps a CI story and a PR story
  apart, because they are different news: `folded` holds only same-story ids (git merge/tag
  folded into PR/release, later red commits folded into a streak). The CI item names its PR in
  `facts`.

## Decisions needed

1. **Score numbers**: red CI 60, release 55, tag 50, PR/merge 45, green again 40, flaky 30, plus
   the freshness bonus (+20 under 1 h … +5 under a day) and W1's age penalty. On the real repos the
   many fresh samurai-radio merges (61-66) outrank most sansara PRs (63 at 3 h). Should there be a
   per-repo weight in `[[writer.repos]]` (e.g. `weight = 10`)? The design mockup shows
   "repo weight 12".
2. **Bot PRs**: scored down by 25, not hidden. Should they be hidden by default, using the T1
   filter rules (bot logins, title patterns)?
3. **samurai-radio master CI is red** (6 commits in a row on GitHub Actions). This is not a writer
   issue, but it tops the real inbox.
4. **Merge order**: this branch is based on track/writer (W1 + T3d). Only `main.rs` (+34 lines),
   `lib.rs` (+7), `Makefile` (+10) and this file touch existing files.
