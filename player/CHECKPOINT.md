# Player: checkpoint P3+P4 (programs: RUNDOWN, picker, meeting silence) + master merged (placeholders)

Branch `track/prog-player`. It starts with a fast-forward merge of `track/prog-contract` (P1). After that,
only `player/` changed. Nothing was pushed or merged.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/prog-player/player && make demo-programs-player
```

The demo is silent and offline. It takes about 5 minutes and runs these steps:
1. The programs unit tests.
2. The station on a fake clock, with a meeting in MANUAL printed step by step.
3. The screen tests.
4. It prints the 170x60 golden screen.
5. It runs the real player headless with mpv `--ao=null`, on the live clock, through a one-minute meeting.

To try it by hand: `make demo-programs-tui` (add `AO=null` for no sound). The "Demo focus" program starts by
itself. A two-minute meeting begins 3 to 4 minutes later. Things to try:
- Tab to the RUNDOWN.
- `P` opens the Programs picker.
- During the meeting: `E` ends it now, `>` adds 5 minutes, `C` cancels the silence. Space plays the music anyway.

## What was built

| Commit | What |
|---|---|
| `4504d47` | **Model.** `slots.rs` reads and writes the day file's `program` and `blocks`, the new slot fields (`program`, `daypart`, `block_id`, `seconds`) and the new reasons (`meeting`, `quiet`, `talk_cap`). `deny_unknown_fields` is gone: the day file, slots, blocks and the program keep unknown fields when the player rewrites the file (P9). **`slots/program.rs`** has: the four presets (`program/presets.toml`, a test checks it is byte-equal to the contract fixture); the `[[program]]` tables of config.toml with a preset underneath (lists replace); time specs; dayparts; the expansion (sign-on, top-of-hour ids, news minutes, weather, tease, retro with Friday's week retro, sign-off, quiet blocks and the slots they hold); start, switch and stop on a day file (P6.2); end now, extend and cancel on a meeting; talk estimates and priorities (P6.4); `set_auto` (S, via toml_edit). The `Desk` gains the catalog, `start_program`, `stop_program`, `auto_start` and `schedule_program`. |
| `d3710cb` | **On air** (`station/blocks.rs`, plus changes in `slotting.rs`). The meeting silence: `meeting_fade_seconds` before the start, the music fades out and pauses; a jingle on air finishes first. The block becomes `active`. Nothing arms itself; Enter still airs a slot. Hard slots wait past their 30-minute grace with the note "held: meeting until 14:45". A soft slot whose window ends inside the block becomes `skipped: meeting` instead of `missed`. At the end the block is `done`, the welcome back airs over the silence, the music fades in where it paused, and then the held slots air. A welcome back not ready 2 minutes after the end becomes `missed: late`, and the music comes back without it. After a restart inside a meeting the music pauses at once with no fade. Space hands the music back to the listener. Quiet blocks: the music plays; everything except the meeting reminders waits for the block's end. Talk cap at airing time (P7.3) for soft clock slots of priority 3 or lower; the slot's `seconds` is set when it becomes ready. meeting_before and meeting_after air by themselves in MANUAL (P12.2). Programs: start, switch and stop from the station; the `auto` program starts by itself; the program's `mode` sets the air mode. |
| `6573b48` | **Screens.** SCHEDULE is renamed RUNDOWN: the panel, the studio's list ("RUNDOWN (n)"), the "ADD TO RUNDOWN" dialog, the docs and the Makefile. The RUNDOWN with a program on air has: the title `RUNDOWN · Fri 8 Jan · Workday 09:00–18:00 · talk cap 4 min/h`; a day ribbon (─ music, ░ quiet, █ meeting, ▲ now) with the dayparts under it; daypart rule lines; a meeting bracket (`┌ 14:00–14:45 MEETING … · active`, `│` rows inside, `└` the welcome back); `░ QUIET` rows; "held: meeting" and "held: quiet" rows; and a third key line (`on a MEETING: E end now > extend C cancel silence   P programs`). The header shows `ON AIR: Workday · Afternoon · until 17:00` (a click opens the picker), `■ MEETING Sprint review · until 14:45` and `talk 0:00/4:00 this hour`. NOW during a silence shows the meeting, the minutes gone, where the music paused, and what comes after. The compact header shows `Workday · ■ MEETING until 14:45`. **Programs picker** (`P`, over the right column): the program on air, the presets, then yours (length, news, weather, talk cap, meetings), and the picked program's plan for today including today's meetings from the day file. Keys: Enter starts it now; while another program is on air, Enter asks and a second Enter switches. S writes `auto = true` in config.toml and copies a preset into a new `[[program]]`. x stops the program. Esc closes. `E`, `>` and `C` work on the RUNDOWN (the picked row's meeting) and from anywhere during a silence. |
| `e8a6c8a` | Golden screens `tests/snapshots/ui-program-170x60.txt` and `-80x30.txt`: the contract fixture day moved to local time, at 14:12 inside the Sprint review. Also tests for the picker keys and the meeting keys. |
| `8b11f92` | `make demo-programs-player`, `make demo-programs-tui`, `demo/programs-home.sh`, `demo/programs-headless.sh`. A `meeting_paused` log line records where the music stopped. `fake_slot_writer show` prints the program and the blocks. |
| `f5c7937` | X on a held row (meeting, quiet or talk cap) un-skips it and locks it, so it airs despite a quiet block (P8.3). |

## How it was tested (real output)

`make demo-programs-player` exited 0. The headless part ran the real binary and mpv:

```
{"by":"auto","event":"program_start","name":"Demo focus","t":0.028}
{"event":"on_air","id":"lib-station-id-F",...,"t":52.152}            <- meeting_before, 21:12, MANUAL
{"block":"20261219-2113-meeting-5e1f0a2b","event":"meeting_silence","fade_seconds":4,"position":106.03,"t":106.814}
{"event":"volume","music":89.64} ... {"event":"volume","music":0.0,"t":110.815}   <- 4 s fade
{"event":"meeting_paused","position":110.051273,"t":110.879}
{"event":"meeting_end","t":170.805}
{"event":"on_air","music_volume":0.0,"t":172.818}                   <- welcome back over the silence
{"event":"meeting_over","music_resumes":true,"position":110.051273,"t":177.966}
{"event":"volume","music":10.19} ...                                <- fade in
{"event":"on_air","t":180.013}                                      <- the merge news that came in at 21:13:20
4 files checked, 0 errors                                           <- contracts/validate.py
music paused at 110.05 s, came back at 110.05 s (the same: it was paused)
jingles aired: 3 (want 3: the reminder before, the welcome back, then the merge news)
jingles on air during the silence: 0 (want 0)
PASS
```

After the run, the day file says: program "Demo focus" (Auto); the block is `done`; the reminder aired
21:12:02, the welcome back 21:14:02, the merge news 21:14:09.

`cargo test`: 266 lib tests pass (23 new), and so does every integration test: golden_air, airing, break_in,
studio, the pty tests, and layering (no new import cycle). The new tests:
- `slots::program::tests` (9):
  - The presets equal the fixture.
  - The fixture day round-trips, and unknown fields survive.
  - Workday on a Monday makes the 27 slots of P4, with the 3 held by Lunch and Friday's week retro.
  - 2h focus at 14:07; 4h at 10:00 (weather 10:05 and 12:05, retro 13:45); 6h (weather +0:05 +2:05 +4:05, tease 12:30).
  - `programs.user.toml` overrides and auto start.
  - Start, switch and stop on a day file.
  - End now, extend and cancel; talk estimates.
- `station::block_tests` (8):
  - The silence in MANUAL and in AUTO: the fade is sampled at 66.67 → 0, nothing airs inside, then the welcome back, the music at the paused position, then the merge news.
  - A restart inside a meeting.
  - E, > and C.
  - The welcome back not ready.
  - A quiet block holds the merge news and lets the reminder air.
  - The talk cap drops the 14:45 news ("the hour had 2:59 of 3:00").
  - Start, switch, stop and auto start.
- `ui::program_tests` (5): the snapshots; the RUNDOWN content; the picker (start, confirm and switch, S into config.toml, S refused on a "now" preset, x); the meeting keys; X on a held row.
- Old snapshots changed only by the rename (SCHEDULE → RUNDOWN), the legend (`–skipped/held`), and the key bar (`A auto  P programs`). `tests/mouse_pty.rs` follows the new key bar.

Disk: 23 GB free.

## Verifier fixes

- `make ci` shellcheck: `demo/programs-headless.sh` sources `meeting.env` with a
  `# shellcheck source=/dev/null` directive. `make ci` passes (every step).
- Program switch kept a stale day file: now the old program's open, unwritten slots (the still-empty
  sign-on of this minute too) are removed. An old open slot at the same minute and kind as a new one is
  `skipped superseded`. The slots that stay (aired, skipped, ready) lose `program` (note "from <old>"),
  plus any daypart the new program does not have. `start_switch_stop_and_auto_start` now checks every
  write with contracts/validate.py and the same cross-field rules in Rust.
- Joined and overlapping meetings (P6.6 step 5) now share one silence. When a meeting ends, a live
  silence block that starts before its end plus `meeting_join_gap_minutes` (default 10) takes over the
  silence (log `meeting_joined`). The music stays paused, and the first meeting's welcome back and the
  next meeting's reminder are `skipped meeting` if the writer did not already skip them. One welcome back
  airs at the end. A meeting the user ended with E (`locked`) does not join. Tests:
  `joined_meetings_share_one_silence` and `overlapping_meetings_share_one_silence`: no music volume above 0
  and no jingle between the meetings.
- Known edge: if the player restarts inside the gap between two joined meetings, the music plays until
  the second meeting's fade.

## Not done (follow-ups)

- **A program across midnight.** Only the start date's day file gets the slots, which is enough for the four presets.
- **`after_end = "stop"`** (pausing after the sign-off).
- **`merge_news = false`.**
- **Mouse:** a click on the day ribbon does not scroll yet.
- **`hosts`** is stored only; the cast step comes later.
- **The ribbon** is one line plus the daypart names; the mockup's hour-tick line is left out to keep room for rows.

## Decisions needed

1. **Who defines the program `hash`?** The player uses FNV-1a 32 over the JSON of the merged `[[program]]` table, then `|`, then `started_at`. The writer (P2) must make the same hash, or both tracks will keep re-expanding the same program. Proposal: write this rule into contracts/README.md.
2. **2h focus at 14:07: does it get a 16:00 station id?** P11 lists 15:00 only, but rule P6.3 ("every HH:00 inside the span") also gives 16:00. The player follows the rule. Which one is right?
3. **A program started late.** An `HH:MM` program picked late, or auto-started after its start time, starts now: the sign-on airs now and the end stays the same. P6.2 says this for the picker; I applied it to auto start too. OK?
4. **The header, to fit 170 columns.** With a program on air the header drops the episode title (NOW shows it) and the "off air" lamp. It also shortens the texts: "■ MEETING Sprint review · until 14:45" and "talk 0:00/4:00 this hour". OK?
5. **E, > and C during a silence** work from any panel (and from the RUNDOWN at any time). Outside the RUNDOWN they act on the meeting on air now; on the RUNDOWN, on the picked row's meeting. OK?

## Merge of master into this branch

`git merge master` brought in the placeholder change (below), the time-zone pin (`.cargo/config.toml`
TZ, `utc_stamps` in `station/trace.rs`), and the programs contract and writer. Conflicts were resolved
keeping both sides:
- `schedule_view.rs`: a slot row gets the live state (`◐ writing… ⠋ 3 s`, `voicing…`, `failed: …`) and
  the meeting bracket (`│ ` / `└ `). `slot_line(s, live, width, picked, now, bracket)`. `Item` has both
  the program rows (Rule, Block, Open, Close) and `Merge` (merge news under now).
- `ui.rs`: both test modules, `placeholder_tests` and `program_tests`.
- Makefile: `.PHONY` union; `demo-programs-player`, `demo-programs-tui` and `demo-placeholder`.
- Comments and demo output from master that said SCHEDULE now say RUNDOWN.

After the merge: `make test` passes under the pinned TZ (279 lib tests, including the 10
`ui::placeholder_tests` and 5 `ui::program_tests`, and every integration test, golden screens unchanged).
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `make ci` are clean.

## Merged from master: "a new jingle shows at once" (placeholders)

(The section below is master's checkpoint for that change, kept as it was.)

Branch `track/placeholder`, from master (the SCHEDULE of jingle slots). Only `player/` changed. Nothing was
pushed or merged. The user's ask: "On adding new jingle -- add it immediately as a placeholder."

### Run it

```
cd /Users/samurai/src/samurai-radio-wt/prog-player/player && make demo-placeholder
```

Silent and offline, about 1.5 minutes, needs tmux. It runs the TUI-buffer tests for every way a jingle is
added. Then it runs the real station TUI in a detached tmux (`--ao null`, the stand-in writer and voice
worker, a throwaway `RADIO_HOME`), presses the keys, and prints the rows after each key.

### What was built

Before this change, `g`, `i` and `r` showed nothing until the writer finished. F, Enter and `a` showed
`empty` until the writer wrote to the day file. "Add a jingle here" did not show in the SCHEDULE at all
until the jingle was written, and merge news showed nothing in the SCHEDULE until it was voiced.

- **One placeholder per write** (`studio/gen.rs` `Pending`, id = the write's number, kept through retries).
  `g`, `i`, `r`, "add a jingle here" and every slot fill (F, R, Enter, a double-click, `a`) make one at the
  key press. The studio list gets a new row kind, `Sel::Pending(id)`. A placeholder shows at the top of the
  jingles, where the written jingle will appear (newest first), with its kind badge and
  `⠋ writing… N s`. It is selected when a studio key made it. When the script lands, the selection moves
  from `Sel::Pending(id)` to the jingle, in the same row. From there the row shows the usual
  voicing / queued / voiced. Writes without a place now also write into `state/gen/<id>/` and move into
  `scripts/` when done.
- **SCHEDULE** (`schedule_view::live`). A slot with a studio write or fill running shows
  `◐ writing… ⠋ N s` from the key press, whatever the day file says yet. Without a studio write, the
  writer's own `writing` (its plan, a calendar reminder) and `voicing` show a spinner too, with seconds
  since `updated_at`, or the voice's seconds or `queued #n`. Merge news on its way gets a row right under
  `── now ──` (`now ◐ NEWS HARD merge writing… ⠋ N s`).
- **Add a jingle at a place** on the program clock makes its user slot when the key is pressed: empty,
  locked, at the place (an "after this track" anchor, or a time). When the script is written, that slot
  gets it (`voicing`, then the driver makes it ready). Hand-written "write my own…" makes the slot on save.
  Neither adds a schedule entry that `adopt_rows` would later turn into a slot.
- **`a` in the SCHEDULE** with no jingle picked in the studio starts the writer at once (it used to leave
  an empty slot for F).
- **Failures stay.** The row says `failed: <why>` (red, the job name stripped). In the SCHEDULE the picked
  row's second line says "F writes it again". In the studio list the row says `· R retries`. F (SCHEDULE)
  or R (studio) runs the same write again in the same row with the same id. x twice drops it, along with
  the empty user slot made for it. The text pane of a selected placeholder says what it is, its state and
  its keys.
- `make demo-placeholder`, `demo/placeholder-tmux.sh`, `src/ui/placeholder_tests.rs`.

### How it was tested (real output)

`make test`: all green. 254 lib tests (11 new or changed) and every integration test (golden_air, studio,
layering…). `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
`tests/snapshots/ui-slots-170x60.txt` changed on purpose: `writing…`/`voicing…` in the SCHEDULE, and the
14:30 slot the writer is writing now also has a row in the studio list. The 80x30 snapshot is unchanged.

`src/ui/placeholder_tests.rs` (10 tests) uses the slot fixture day (Fri 18 Dec, 14:11) on a 170x60
`TestBackend`. The stand-in writer and voice wait for a gate file, so each phase is drawn and checked: the
row is in the frame right after the key, and it keeps its line (SCHEDULE) or its index (studio list) and the
pick through writing → voicing → ready.
Paths: `g` `i` `r` (then `v`), F, Enter, double-click, `a`, "add a jingle here", `w` and "write my own…",
R in both panels, merge news, a reminder the writer adds, a failing writer (F retries), and x/R on a failed
placeholder. Excerpt from `make demo-placeholder`:

```
== f_fill_shows_writing_at_once_then_voicing_then_ready_in_place
  F next frame: ┃▸15:15 ◐ NEWS writing… ⠋ 0 s                                          ┃
  studio list:  │    NEWS                fill · slot 15:15  ⠋ writing… 0 s           │
  voicing:      ┃▸15:15 ◐ NEWS voicing… ⠋ 0 s · two merges, one release                ┃
  ready:        ┃▸15:15 ● NEWS ready · two merges, one release                         ┃
== merge_news_shows_writing_under_now
  SCHEDULE: ┃  now ◐ NEWS HARD merge writing… ⠋ 0 s                                ┃
== a_reminder_the_writer_adds_shows_writing_at_its_time
  SCHEDULE: ┃ 14:50 ◐ ROUTINE·reminder HARD reminder writing… ⠋ 4 s · Retro at 15… ┃
  studio:   │    REMINDER            slot 14:50 · Retro at 15:00, Osaka room  ⠼ writing… 4 s │
```

**Real tmux captures** (`demo/placeholder-tmux.sh`, the release binary, 170x50; right-hand columns trimmed):

```
=== a in the SCHEDULE (nothing picked in the studio): a user slot, writing at once
--- a + 0.1 s
  ┃▸20:37 ◐ NEWS user writing… ⠋ 0 s                                     ┃│    NEWS                fill · slot 20:37  ⠋ writing… 0 s
--- a + 9 s: written and voiced, the same slot, still picked
  ┃▸20:37 ● NEWS user ready · news for 20:37: two merges, one release    ┃
=== g (git news, studio): the row is there on the next frame, picked
--- g + 0.1 s
  │ ▸  NEWS                git-news    ⠋ writing… 0 s                                              │
--- g + 2 s
  │ ▸  NEWS                git-news    ⠙ writing… 2 s                                              │
--- g + 6 s: written, the same row, still picked (in the voice queue)
  │ ▸  BREAKING            Merge track/player i… ✎ just now        ⠙ voicing 1 s (≈4 s)            │
--- g + 12 s: voiced
  │ ▸  BREAKING            Merge track/player i… ♪ ~just now       voiced 0:02                     │
=== F on an empty slot: writing at once, then voicing, then ready
--- F + 0.1 s: SCHEDULE
  ┃▸20:33 ◐ ROUTINE·time_check writing… ⠋ 0 s · station id + time        ┃
--- F + 0.1 s: studio list
  │    ROUTINE·time check  fill · slot 20:33  ⠋ writing… 0 s                                       │
--- F + 1.5 s: the writer's headline arrives
  ┃▸20:33 ◐ ROUTINE·time_check writing… ⠦ 1 s · It is 20:33, Samurai Ra… ┃
--- F + 4.5 s: voicing
  ┃▸20:33 ◐ ROUTINE·time_check voicing… ⠋ 0 s · It is 20:33, Samurai Ra… ┃
--- F + 10 s: ready
  ┃▸20:33 ● ROUTINE·time_check ready · It is 20:33, Samurai Radio        ┃
=== the studio's a (add a jingle here: after this track), routine: closing
--- Enter + 0.1 s
  │▸20:32 ◐ ROUTINE·closing user writing… ⠋ 0 s                    locked│┃ ▸  ROUTINE·closing     routine closing · after this track  ⠋ writing… 0 s
--- + 9 s
  │▸20:32 ● ROUTINE·closing user ready · closing                   locked│┃ ▸  ROUTINE·closing     closing               ♪ ~just now       voiced 0:02
=== a writer that thinks 2 s, then fails (the stand-in with FAKE_WRITER_FAIL=1)
--- g + 0.1 s
  │ ▸  NEWS                git-news    ⠋ writing… 0 s                                              │
--- g + 3 s: failed, kept, with the retry key
  │ ▸  NEWS                git-news    failed: fake writer: claude is not signed in · R retries    │
--- F + 0.1 s
  ┃▸20:32 ◐ NEWS writing… ⠋ 0 s                                          ┃
--- F + 3 s: failed, kept; the picked row's second line has the key
  ┃▸20:32 ✗ NEWS failed: fake writer: claude is not signed in            ┃
  ┃       F writes it again (the writer failed: the reason is above)     ┃
```

### Decisions needed

1. **Text only without the voice worker.** A jingle written with `g`, `i`, `r`, `w` or studio R and no
   place still ends as `text only - press v` when `radio-voice watch` is not running, as before (with the
   worker, as in `make station` and the demos, it goes on to voicing and voiced by itself). Jingles with a
   place (slot fills, "add here") are voiced by the studio as before. Should the studio also voice the
   placeless ones when there is no worker? It is a one-line change in `follow_up`, but it changes 4
   existing tests that rely on `w` → `v`.
2. **`a` in the SCHEDULE now starts the writer** when no jingle is picked in the studio. It used to leave
   an empty slot for F. Keep it?
3. Two things stay as they were. Enter or a double-click on an empty slot means "air now", so the slot moves
   to now and is written there (writing… at once). The studio panel's small "SCHEDULE (n)" box (the armed
   rows) can grow by one row when a slot is armed, which moves the whole jingle list down a line. The
   placeholder keeps its index in the list.
4. `make demo-r6`/`demo-r7`'s "snapshots byte-identical to master" check now reports a difference for
   `ui-slots-170x60.txt` (changed on purpose, see above).
