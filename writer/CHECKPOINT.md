# Writer track: checkpoint CAL "Calendar reminders"

Branch `track/writer-cal` (from master `d74dd3e`, master `70ffae1` merged in). Only `writer/` changed.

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

Branch `track/writer` (W1 below it, still unmerged). The user's words: "use name from the
commits. Maybe first names is ok. ... if you writer like email names -- use them instead. Don't
pin the user name, use it as usually as possible."

## Try it

    cd ~/src/samurai-radio-wt/writer/writer && make demo-t3d            # offline, ~5 s
    cd ~/src/samurai-radio-wt/writer/writer && ONLINE=1 make demo-t3d   # + one real claude run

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
    Handles and addresses: "giga.bidze@..." -> Giga, "ivan_p" -> Ivan, "ivanPetrov" -> Ivan,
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

## How it was tested

- `make test`: green (exit 0); `cargo fmt`; `cargo clippy --all-targets -- -D warnings`: clean.
  `validate.py` reports 0 errors on every output dir, the new `target/test-t3d/*` included.
- Unit tests (people.rs, gitlog.rs, settings.rs):
  - first names and Cyrillic names;
  - email and handle derivation;
  - bots and AI co-authors, including "Claude Dupont" and "John Talbot", who are kept;
  - same-email best name, and a shared address that does not merge people;
  - aliases and never_name;
  - crew and credit wording;
  - the PR author through a stub `gh`: asked once, and never when offline;
  - `[writer.people]` parsing errors and warnings;
  - PR numbers.
- `tests/t3d.rs` on the fixture repo:
  - every author shape gets its expected name;
  - the config (aliases and never_name) reaches `people` and the templates;
  - templates name each story's people exactly once, and the roundup says "Ivan, Anna, Maria and
    friends";
  - the prompt holds the names (stub claude records the arguments);
  - no "@", Claude, dependabot, surname or raw handle anywhere.
- Existing tests updated for first names. The retro on the T3 week repo now says
  "Carol and Alice" and "Alice, Carol and Bob" instead of full names. Bot commits are still not
  counted in the retro numbers.

### Real output: `ONLINE=1 make demo-t3d` (`$T` is the temp dir; fixture addresses are example.invalid)

```
== 1. a station repo at $T/repo: who wrote what (git log, author names as git has them)
   a5084ba Ivan Petrov                  Merge track/writer: names in the news
   3dc76d4 old-handle                   writer: when-words for every story
   0c8d1fb dependabot[bot]              Bump serde from 1.0.1 to 1.0.2
   6fce8bc kenji_s                      writer: names in the news
   58a208b Ivan Petrov                  Merge track/voice: the announcer on Metal
   edf9127 maria.lopez@example.invalid  voice: a warmer microphone
   05d755b giga.bidze@example.invalid   voice: the announcer renders on Metal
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
   merge of the voice track                     Maria, Giga
   merge of the writer track                    Olga, Kenji
   new milestone version 0 point 4 point 0      Ivan
   roundup crew: Ivan, Anna, Maria and friends

== 2a. three single stories (git-news --since 1d --max 3, template words)
--- git-merge-3435892e0660a42c (breaking, ~18.0 s) ---
Flash! From the Samurai workshop ... The writer track was merged into the main line forty minutes ago, three commits in all. ... Among the changes: names in the news and when-words for every story. ... Credit where it is due: Olga and Kenji. ... More news as it breaks. Now, back to the music!

--- git-merge-affbd93e5392af2f (breaking, ~18.0 s) ---
Flash! From the Samurai workshop ... The voice track was merged into the main line about two hours ago, two commits in all. ... Among the changes: the announcer on Metal and a warmer microphone. ... Our thanks to Maria and Giga for that one. ... More news as it breaks. Now, back to the music!

--- git-merge-fc381b844d491041 (breaking, ~18.0 s) ---
Flash! From the Samurai workshop ... The player track was merged into the main line about three hours ago, two commits in all. ... Among the changes: seek and a playlist and a playlist panel. ... Our thanks to Ivan and Anna for that one. ... More news as it breaks. Now, back to the music!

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
   merge of the voice track                     Giga
   merge of the writer track                    Olga, Ken
   new milestone version 0 point 4 point 0      Ivan
   roundup crew: Ivan, Anna, Giga and friends
--- git-merge-3435892e0660a42c (breaking, ~18.0 s) ---
Flash! ... Credit where it is due: Olga and Ken. ... More news as it breaks. Now, back to the music!
--- git-merge-affbd93e5392af2f (breaking, ~18.0 s) ---
Flash! ... Our thanks to Giga for that one. ... More news as it breaks. Now, back to the music!
2 files checked, 0 errors

== 4. what claude is told (a stub claude records the prompt; its reply is canned)
   single story:
     Event: the writer track was merged into the main line (3 commits).
     Who did it: Olga and Kenji. Credit them by these first names, naturally and once or twice ("thanks to ...", "... has done it again"), not in every sentence; never invent other names.
   roundup:
     - Merge of the player track (changes: seek and a playlist; a playlist panel) [by: Ivan and Anna] [when: about three hours ago]
     - Merge of the voice track (changes: the announcer on Metal; a warmer microphone) [by: Maria and Giga] [when: about two hours ago]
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

## Decisions needed

1. The real claude copied the prompt's example "has done it again" word for word. Should I
   remove the examples from the prompt, or keep them as a nudge? The W1 recent-airs rule already
   keeps it from being repeated on air.
2. A merge says "three commits in all" even when one of the three is a bot's commit. This was
   already so before T3d, and the bot is never named. Should bot commits also stop counting?
3. When a watch-worker commit batch is cut down to its unannounced commits (`batch_of`), it keeps
   the people of the whole batch. Is that fine, or should it be exact per commit?
4. Contract: `[writer.people]` is a writer-owned sub-table of config.toml, like `[[writer.repos]]`.
   No contract change is proposed, but the settings descriptor does not list it, because it is a
   table and not a flat setting. Should the player's settings screen show it, or is editing it by
   hand enough?

---

# Writer track: checkpoint W1 "Ground fixes for the Writer desk"

Branch `track/writer`. Master is merged in (T3c, Step 0 contracts, V-a voice). Only `writer/` changed.
Design: writer_desk_design.md (B), (E), (G). This milestone has no contract change. It does fill
script v1's optional `origin`, which Step 0 put on master.

## Try it

```
cd writer && make demo-w1             # real claude for the two git-news runs; stub claudes for 2 and 3
cd writer && make demo-w1 OFFLINE=1   # template words everywhere
```

The demo uses a throwaway repo and home in `$TMPDIR`. It never touches `~/.samurai-radio` or the
repo. It shows these things:
1. `git-news` run twice gives 2 files.
2. The fresh story is ranked first.
3. A template fallback is labelled with its reason.
4. A cancelled run (SIGTERM) leaves no file and no claude process.
5. The `kinds` and `measure` JSON.

## What was built (audit items)

| Item | Fix |
|---|---|
| A4 one config path | Everything reads `$RADIO_HOME/config.toml`. Only the one-shot migration reads the old paths, renamed `paths::old_writer_toml` and `settings::old_config_path` so nothing else calls them by mistake. Stale docs that pointed at `writer.toml` / `config/writer.toml` are fixed. The fixture-dump format (`tests/data/writer.toml`) is a test fixture, not a home path. |
| C11 settings + recent airs everywhere | `git-news`, `intro`, `routine`, `retro`, `polish` all apply `use_claude`, `languages`, `phrase_chance`, `breaking_score`, `relative_hours`. `git-news` also applies `target_seconds`, `since_days` (default `--since`) and `min_score` (new `--min-score`). All of them send the last 3 aired transcripts to claude, topped up with the newest scripts already in `--out-dir`, so a second run does not repeat the first one's words. `polish` refuses (exit 4) when `use_claude = false`. New `--target-seconds` on every generating command. |
| B5 ranking | `gitlog::score`: size adds at most 5 (was 10), and age takes 1 point per 6 hours, up to 30 (was 1 a day, up to 9). Test: a 2-hour-old merge of 2 commits (90) now beats a 5-day-old merge of 20 (75; before it was 95 against 91). Both W1 ranking tests fail with the old formula (checked). A day-old merge still beats a fresh new branch. The GitHub scorer (`score.rs`, preview) was not changed: it already loses 0.04 a day, up to 0.25. |
| B6 overwrite | `git-news`, `intro`, `routine`, `retro` write under a fresh id. That is the event id (or `station-intro`, `routine-…`, `retro-…`) when free, else `<id>-<4 hex>`. An id is taken if any of these exist: `out_dir/<id>.script.json`, `segments/<id>.segment.json`, `aired/<id>.aired.json` (in `$RADIO_HOME` and next to `out_dir`). Files are written as `.tmp` then renamed. The `--since-commit` ledger de-dup is unchanged. |
| C10 silent fallback | Every script now records who wrote it, in three places: (1) `"origin": "claude"\|"template"` (script v1, from Step 0); (2) a last `sources[]` entry `{"type":"station","title":"words: template (<reason>)"}` or `"words: claude"`, last so the player's title (the first source) does not change; (3) stderr `written (TEMPLATE words: <reason>)` and the `done` JSON. Possible reasons: `offline`, `use_claude = false`, `claude timed out after 90 s`, `claude exited with …: <first stderr line>`, `unusable: claude's reply was empty or too long`, `unusable: claude left out the fixed greetings`. The watch worker and the merge news label their scripts the same way. |
| C12 cancel | SIGTERM or SIGINT sets a flag. The claude call (in its own process group, polled every 100 ms) kills the whole group. The command writes nothing, prints `{"event":"error","code":"cancelled",…}` and exits 2. Because every script of a run is generated before any is written, a cancel never leaves a partial set. A second signal ends the process at once. |

### Protocol (`--json-progress`, alias `--json`) on git-news / intro / routine / retro / polish

stdout carries only JSON lines. Human logs go to stderr.

```
{"event":"progress","stage":"collect|prompt|claude|check|write","t":3.33,"elapsed_ms":3329,"detail":"..."}
...
{"event":"done", ...payload, "elapsed_ms":N}            exactly one of these two
{"event":"error","code":"cancelled|not_found|no_claude|malformed|usage|error","message":"..."}
```

I followed the design's `{"event":..}` shape. The `t` field from the brief is included in every
progress line.

Exit codes: `0` ok, `1` error, `2` cancelled, `3` not found (unknown `--since-commit`, or no repo
for the weather; before W1 an unknown commit gave exit 2), `4` no claude (polish), `5` malformed
reply (polish), `64` usage. A usage error with `--json-progress` also prints an error line with
code `usage`. Without the flag the output is as before: one script path per line on stdout, and
`polish` prints `{"text","notes","seconds"}`.

### New: `kinds --json`, `measure`

- `kinds --json` lists the kinds `news`, `breaking`, `retro`, `routine`, with the routines intro,
  closing, station_id, time_check and weather (reminder is not built yet). Each comes with its
  priority, expiry, default and allowed seconds, and the command that makes it. It also gives the
  team `languages`, the current `settings`, and `words_per_second`.
- `measure --json (--text-file F|- | --text T) [--target-seconds N]` gives: `words`, `chars`,
  `seconds` (= words / 2.5), `target_seconds`, `over_by`, `fits`, `langs_found` (en/ru/es),
  `unreadable` (`[{at, text}]`) and `urls`.
- `measure --constants --json` gives `{"words_per_second":2.5,"voice_chars_per_second":15.0,"min_seconds":3.0,"max_seconds":180.0}`.
- The 2.5 words a second is the same constant the writer's prompts use (`speak::WORDS_PER_SECOND`)
  and the same as the player's `jingles.rs` (`words / 2.5`). The voice has no words-per-second
  constant. Its only pacing number is the ~15 chars/s frame bound in `voice/src/text.rs`, which
  is shown for information only.

## How it was tested

- `make test` passed: 124 cargo tests and `validate.py` over every output dir (all 0 errors).
  `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- New `tests/w1.rs` (7 tests) runs the real binary on throwaway repos and homes, with stub claudes
  (never the real one):
  - git-news run twice gives 2 files (`<id>` and `<id>-xxxx`), and the fresh merge wins.
  - intro, routine station-id and retro week each run twice give +2 files each.
  - A failing claude, a too-long reply and a good reply each set the right origin, reason and
    words note. The stages come in order: collect, prompt, claude, check, write, then done.
  - SIGTERM to the writer while a sleeping stub claude and its grandchild run: exit 2 in under 2 s,
    an error line with code `cancelled`, no files, and both processes gone.
  - With `config.toml` `target_seconds = 12`, `languages = "es"` and an aired transcript: the
    claude prompt of every command (git-news, intro, routine closing, retro, polish) holds the
    aired text, git-news says "12 seconds", and intro asks for Spanish. With `use_claude = false`
    there is no claude call: intro is labelled `use_claude = false` and polish exits 4.
    `min_score = 100` writes nothing.
  - Ranking unit test; `kinds`; `measure`; a bad flag gives exit 64 and a usage line.
- Existing tests updated: t3b and t3c expect the words note as the last source, and an unknown
  commit now exits 3.

### Real output (`make demo-w1`, real claude; `$T` = the temp dir)

```
== 1. git-news twice: two files, the fresh story first
   0a13693 2 hours ago  Merge track/player: the seek bar and the resume button
   3023490 5 days ago  Merge track/voice: the announcer renders on Metal

$ radio-writer git-news --repo REPO --since 7d --out-dir $T/scripts --json-progress    # run 1
{"detail":"git history of $T/repo since 7d","elapsed_ms":1,"event":"progress","stage":"collect","t":0.0}
{"detail":"227 words of prompt","elapsed_ms":224,"event":"progress","stage":"prompt","t":0.22}
{"detail":"asking claude (timeout 90 s)","elapsed_ms":224,"event":"progress","stage":"claude","t":0.22}
{"detail":"checking claude's words","elapsed_ms":3329,"event":"progress","stage":"check","t":3.33}
git news from $T/repo since 7d (5 events, min score 20):
 -> [ 90] merge       2h  Merge track/player into master (2 commits): ...
    [ 75] merge     120h  Merge track/voice into master (20 commits): ...
    [ 50] branch      2h  New branch track/player
{"detail":"git-merge-5b10153ee747e5b2","elapsed_ms":3329,"event":"progress","stage":"write","t":3.33}
written (words by claude): $T/scripts/git-merge-5b10153ee747e5b2.script.json
{"elapsed_ms":3330,"event":"done","events":5,"fallback_reason":null,"id":"git-merge-5b10153ee747e5b2","min_score":20,"origin":"claude","script":"$T/scripts/git-merge-5b10153ee747e5b2.script.json","scripts":[{"fallback_reason":null,"id":"git-merge-5b10153ee747e5b2","kind":"breaking","origin":"claude","path":"...","seconds":20.4,"target_seconds":18.0,"words":51}],"since":"7d"}
# run 2: same story, a fresh id
written (words by claude): $T/scripts/git-merge-5b10153ee747e5b2-514d.script.json

--- git-merge-5b10153ee747e5b2-514d (breaking, ~18.0 s) ---
Ladies and gentlemen, stop the presses! Some two hours ago, the player track joined the main line at the Samurai workshop. Skip ahead in any program, or resume right where you stopped... Now, let the band play on!

Хорошей пятницы, друзья!

--- git-merge-5b10153ee747e5b2 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... about two hours ago, the player track was merged into the main line! Listeners may now slide along a program with a brand new seek bar, and pick up right where they left off. And now... back to the music!

Так держать, друзья!
2 files checked, 0 errors

== 2. claude fails: the template, labelled with the reason
  claude failed (claude exited with exit status: 1: Not logged in (demo stub)), using the template
{"detail":"template words: claude exited with exit status: 1: Not logged in (demo stub)",...,"stage":"check",...}
written (TEMPLATE words: claude exited with exit status: 1: Not logged in (demo stub)): $T/scripts/git-merge-5b10153ee747e5b2-bdd8.script.json
{..."event":"done",...,"fallback_reason":"claude exited with exit status: 1: Not logged in (demo stub)","origin":"template",...}
the file: ... "sources": [{"type":"git","title":"Merge track/player into master (2 commits): ..."},
                         {"type":"station","title":"words: template (claude exited with exit status: 1: Not logged in (demo stub))"}],
          "origin": "template"
3 files checked, 0 errors

== 3. SIGTERM while claude runs: exit 2, no file, no claude left
{"detail":"asking claude (timeout 90 s)","elapsed_ms":152,"event":"progress","stage":"claude","t":0.15}
   claude stub running: pids 35311 35272 - sending SIGTERM to the writer (35094)
{"code":"cancelled","event":"error","message":"cancelled (SIGTERM): nothing written"}
   writer exit code: 2
   files in the out dir: 0
   claude processes still alive: 0
   OK

== 4. for the desk
$ radio-writer measure --json --text-file draft.txt --target-seconds 8
{"chars":118,"elapsed_ms":0,"event":"done","fits":false,"langs_found":{"en":22,"es":0,"ru":0},"over_by":0.8,"seconds":8.8,"target_seconds":8.0,"unreadable":[],"urls":0,"words":22,"words_per_second":2.5}
```

## What the player desk (P1) calls

All commands take `--home "$RADIO_HOME"`. Read stdout line by line. Each line is progress until
`event` is `done` or `error`. To cancel, send SIGTERM to the writer pid; the writer kills claude
itself.

```
radio-writer kinds --json
radio-writer measure --constants --json
radio-writer measure --json --text-file - --target-seconds 20          # text on stdin
radio-writer git-news --repo <repo> [--since 7d] [--max 1] [--min-score N] [--target-seconds N] --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer intro --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer routine closing|station-id|time-check|weather --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer retro --period day|week --repo <repo> --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer polish --kind news --text-file - [--instruction "..."] [--target-seconds N] --json-progress
```

- `done` for the script commands: `{"event":"done","script":<path|null>,"id":<id|null>,"origin":"claude|template"|null,"fallback_reason":<str|null>,"scripts":[{"path","id","kind","routine"?,"origin","fallback_reason","words","seconds","target_seconds"}],...}`.
  git-news adds `"events"`, `"since"` and `"min_score"`. `--since-commit` adds `"air_asap"` and
  `"skipped"`. `scripts: []` with `script: null` means nothing was newsworthy: not an error.
- `done` for polish: `{"event":"done","text","notes","seconds","origin":"claude","target_seconds"}`.
  It stores nothing. There is no template fallback: the error codes are `no_claude` (exit 4) and
  `malformed` (exit 5).

## Player milestone: id rule the fake writer needs (not edited, player-owned)

`player/demo/fake-bin/radio-writer` already makes fresh ids (`git-news-HHMMSS-$$`), so it never
overwrites. To match the real writer it needs these changes:
1. Accept `--json-progress`/`--json` and print the same JSON lines (`collect` … `write`, then
   `done` with `script`, `id`, `origin`, `fallback_reason`, `scripts`).
2. Use the real id rule: the base id (e.g. `git-merge-<hex>`), plus `-<4 hex>` when the script,
   segment or aired file already exists. Today `headless.rs:731` looks for ids starting with
   `git-news`, but the real ids start with `git-merge-` / `git-tag-` / `station-intro` /
   `routine-` / `retro-`.
3. Write `"origin"` and the `words: …` source.
4. `FAKE_WRITER_FAIL=timeout` gives `origin: template`, `fallback_reason: "claude timed out after 90 s"`.
5. Handle SIGTERM: exit 2 with `{"event":"error","code":"cancelled"}`.
6. Support `kinds --json` and `measure --json`.

## Contract notes (no change proposed in W1)

- `origin` (script v1) is on master since Step 0, and the writer now fills it with `claude` or
  `template`. The fallback reason has no script field; draft.v1 has `fallback_reason`, which W2
  will fill. Until then the reason is in the `words: …` source.
- The `[writer.desk]` settings fixture waits for W2. The writer's `config.toml` parser still knows
  only the `repos` and `sources` sub-tables, so W2 adds `desk`.

## Decisions needed

1. **Age penalty numbers:** 4 points a day, up to 30. With these, commit batches (base 20) fall
   under `min_score` 20 once they are about 6 hours old (size helps a little: +1 for every 4
   commits). The watch worker scores at scan time, so it still announces fresh batches. OK, or
   should commit batches age more slowly?
2. **Words note in `sources[]`:** it is added to every script (claude and template). The player's
   title comes from the first source, so nothing visible changes. Once W2's drafts carry
   `fallback_reason`, should it stay, or go for template scripts only?
