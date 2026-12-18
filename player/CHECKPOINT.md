# Player: checkpoint SMALL, merged with master `85af946` (P3d + PT on top of ROLL + HOTFIX)

Branch `track/player-small`. `git merge master` (85af946), conflicts resolved in `timeline.rs`, `ui.rs`,
`studio_view.rs`, `jingles.rs`, `studio.rs`, `mouse.rs`, `headless.rs`, `Makefile`, `CHECKPOINT.md`. Changed:
`player/` only.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/player-small/player && make demo-small            # out loud, stand-in voice worker
cd /Users/samurai/src/samurai-radio-wt/player-small/player && make demo-small-headless   # silent: tests + fake worker status check
```

## How the two sides were joined

- **Both sides kept.** From P3d/PT: `timeline::Progress`, row identities and pick by identity, kind badges, aired
  marks, PT written/voiced ages, pending writes, row drag, `plan_at`. From ROLL: the NOW position line. From
  HOTFIX: air-now on an unvoiced jingle waits and airs once voiced. From SMALL: the volume slider, double-click
  play, the voice-queue labels and badge, and the `ready to air` LOG line.
- `timeline::Progress` now carries SMALL's voice queue: `{ voice: voicing::Queue, writing, failed }`. A row's state
  is `writing…` (regenerate) first, then the queue's label (`⠋ voicing 14 s (≈35 s)` / `voiced 0:12` /
  `queued #2` / `voice failed: …` / `text only - press v`). P3d's `failed (see LOG)` is still shown for a
  regenerate that failed. Being voiced again (R) now shows over the old audio, as P3d did.
- Wording: P3d said `ready 0:02` and SMALL said `voiced 0:02`. The merge uses `voiced`, so P3d's tests now expect
  `voiced 0:02`. `ready to air: <title>` stays the LOG line.
- `Target::TimelineRow` has both P3d's `id` and SMALL's `episode`. `Drag` has both `Volume` and `Row`.
- Studio list: the state column is 31 wide, so `voice failed: see the voice log` fits. This also fixes an
  off-by-one in the column sum (the last column was cut by one cell).

## The two fixes asked for

1. **A double-clicked scheduled jingle airs once.** A voiced jingle airs now and its schedule entry is removed (if
   the station refuses because it is busy, the entry stays). A jingle that is not voiced yet has its own entry moved
   to now ("now (when voiced)"), so HOTFIX's wait-and-air finds it and adds no second row. The studio's SCHEDULE
   rows follow the same rule on a double-click. Tests: `ui::double_click_on_a_jingle_row_airs_it_or_waits_for_its_voice`
   (unvoiced: one entry, same `n`, moved to now; voiced after-track: entry gone) and the new
   `ui::double_click_on_a_voiced_timed_jingle_airs_it_once`.
2. **The header badge shows only while the worker's state is `working`.** `VoiceWorker.working` /
   `Queue.working`. An idle, stopped or missing worker means no badge, even while a `v` render runs (that render
   still shows `⠋ voicing …` in its row). Test: `voicing::tests::without_a_worker_...` (a `v` render with no worker
   and with an idle worker: no badge).

## How it was tested (real output)

- `make test`: 186 lib tests plus all integration suites green. `cargo fmt --check` and
  `cargo clippy --all-targets -- -D warnings` are clean.
- `make demo-small-headless`: 14 SMALL tests pass, and the fake worker's status files and segments give
  `7 files checked, 0 errors`.
- tmux at 170x60, `make demo-small AO=null`, fake writer and voice, no voice model. Rows are cut.

The badge while the worker works, the slider, and the PT/P3d columns:
```
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL    🎙 voicing 1 · 2 waiting                                             vol ▕██░░░░░░░░▏ 15   17:47:19 ║
│ ▸  BREAKING            Merge track/player i… ✎ 13:10           queued #1                       │
│    BREAKING            Release               ✎ 11:00           ⠹ voicing 2 s                   │
│    ROUTINE·station id  fx-003-station-id     ✎ 11:00           queued #2                       │
```
A slider click on the 7th cell, a drag to the end, then a click on the 5th cell:
```
                   vol ▕███████░░░▏ 70   17:47:28 ║
                   vol ▕██████████▏ 100  17:47:29 ║
                   vol ▕█████░░░░░▏ 50   17:47:30 ║
```
A double-click on the timeline row `#79 Corticyte (4:00:00)` plays it now:
```
┃17:47   #80 Nicolas Tilly · played 24:15–24:30                        ┃
┃17:47 ▶ #79 Corticyte · PLAYING 0:01 / 4:00:00                     [+]┃
```
`fx-003-station-id` scheduled in 5 min, not voiced yet (`queued #1`). A double-click moves its entry to now
(SCHEDULE stays at 1), and it waits for its voice:
```
│ ▸ at 17:47 (now)          ROUTINE·station id  fx-003-station-id         ⠸ voicing 3 s (≈12 s)  │
┃17:47 ▸ ♪  ROUTINE·station id  fx-003-station-id · ⠸ voicing 3 s (≈[+]┃
│ 17:47:46 waiting for fx-003-station-id to be voiced (v)              │
```
Once it is voiced it airs once. SCHEDULE is 0 and the badge is gone (the worker is idle):
```
║ SAMURAI RADIO   ▶ Episode 79: Corticyte    off air    MANUAL                                                                            vol ▕█████░░░░░▏ 50   17:48:06 ║
││ SCHEDULE (0)                                                                                   │
┃17:47   ROUTINE·station id “(fake voice) fx-003-station-id” · schedule┃
│ 17:47:56 ready to air: fx-003-station-id                             │
│ 17:47:56 break-in for fx-003-station-id                              │
│ 17:48:01 aired fx-003-station-id                                     │
```
Scheduled again in 5 min, now voiced. A double-click airs it now and removes the entry:
```
││ SCHEDULE (0)                                                                                   │
│ 17:49:03 break-in for fx-003-station-id                              │
│ 17:49:03 air now: fx-003-station-id                                  │
```

Note on the tmux check: in tmux, a double-click sent as SGR bytes right after the schedule dialog's Enter, with
press and release in one `send-keys` write, was sometimes read as keys (an `e` opened the EDIT dialog). Sent as
separate writes, it worked every time. The rig tests (same code path) pass. This looks like a tmux input artifact,
not a player bug, but a real-mouse check is worth a minute.

## Decisions needed

- The `voiced` vs `ready` wording (the merge uses `voiced 0:02`).
- Enter / `▶ air` on a picked scheduled timeline row still airs it without removing its entry (only the double-click
  does). Should Enter do the same?

---

# Player: checkpoint SMALL (volume slider, double-click plays, the voice queue on screen)

Branch `track/player-small` (its own worktree), **rebased onto master `8cf6e6a`** (after `track/player-roll` and
`track/player-hotfix` were merged). Changed: `player/` only (new `src/voicing.rs`, `demo/small-home.sh`, a `watch`
mode in the stand-in `demo/fake-bin/radio-voice`; small changes in `mouse.rs`, `ui.rs`, `app.rs`, `station.rs` (one
`set_volume` method, no airing logic), `studio.rs`, `studio_view.rs`, `timeline.rs`, `jingles.rs`, `tui.rs`,
`headless.rs`, `main.rs`, `Makefile`). ROLL's NOW position line and headline and HOTFIX's airing logic are kept as
merged.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/player-small/player && make demo-small            # out loud, stand-in voice worker
cd /Users/samurai/src/samurai-radio-wt/player-small/player && make demo-small-headless   # silent: tests + fake worker status check
```

`make demo-small` runs the TUI with three text-only fixture scripts and `demo/fake-bin/radio-voice watch` (a shell
stand-in for the worker, 12 s per script, writes `status/voice.status.json`). It never runs the voice model.
`make demo-small AO=null` is silent.

## What was built

1. **Volume slider** (`mouse::volume_parts`, `Target::VolumeBar`): `vol ▕███████░░░▏ 70` in the wide header and
   in the compact screen's status line. A click sets it (10 cells: cell i = (i+1)×10 %, the left edge = 0). A drag
   scrubs it (once per column, also past either end). The wheel steps it by 5, as before. The number is padded so
   the bar does not move. It goes through `Station::set_volume`, which sends the same outs as +/-.
2. **Double-click a timeline row plays it now** (two clicks on the same row within 400 ms). Timeline rows now carry
   their episode. An episode row plays that episode. The one on now resumes if it is paused (with the fade), and
   says "already playing" if it is not. A jingle row goes through `Action::AirNow`, the same path as Enter: a voiced
   jingle airs now with the break-in. A jingle not voiced yet takes HOTFIX's path: it goes on the timeline now
   ("now (when voiced)"), the note "waiting for <title> to be voiced (v)" shows, the music goes on, and the break-in
   airs it once its audio appears. A single click still only picks. The studio's double-click uses the same rule.
3. **The voice queue on screen** (`src/voicing.rs`, built by `Studio::voice_queue`):
   - header badge `🎙 voicing 1 · 2 waiting` (or `🎙 voicing 1`) while the worker is working or a `v` render
     runs. It is hidden when idle: an idle worker found nothing it will voice, so the scripts left are ones it skips
     (failed before, not voiceable) or newer than its last look. They are not shown as queued, so the badge does not
     stay up after a player restart.
   - studio list, schedule rows and timeline jingle rows: `queued #2` / `⠋ voicing 14 s (≈35 s)` / `voiced 0:12` /
     `voice failed: <reason>` / `text only - press v` (no worker, or the worker is idle).
   - Queue order: the worker does not publish its queue, so while it works, the player computes the worker's own
     order (priority highest first, then the oldest, then the id; expired and failed scripts left out). The estimate
     is `counters.last_render_s`, else how long our own last `v` render took.
   - Failures: a `v` render that fails shows its last stderr line. A worker failure is seen when the worker moves
     off a script without voicing it and `counters.failed_today` went up. The status file has no reason, so it says
     "see the voice log".
   - LOG `ready to air: <title>` (headless: `{"event":"ready_to_air"}`), once, when a jingle becomes voiced.

## How it was tested (real output)

`make test`: all green (149 lib tests, plus the integration suites). `cargo fmt --check` and `cargo clippy
--all-targets -- -D warnings` are clean. New tests: `mouse::the_volume_slider_draws_and_maps_columns`,
`ui::the_volume_slider_clicks_and_drags_on_the_{wide_header,compact_screen}`,
`ui::double_click_on_a_timeline_row_plays_it_now` (a single click and two slow clicks do not play),
`ui::double_click_on_a_jingle_row_airs_it_or_waits_for_its_voice` (unvoiced: only the waiting `air_now` log, no
music outs, the row "now (when voiced)" is on the timeline),
`ui::a_double_clicked_unvoiced_jingle_airs_once_it_is_voiced` (double-click, 3 s of ticks with no static, then the
segment lands in `segments/`: the break-in airs it), `ui::the_voice_queue_shows_in_the_header_studio_and_timeline`
(status fixtures: idle = no badge and nothing queued, working with the estimate, a failure, voiced + ready to air
once), `ui::a_failed_v_render_shows_why`, `voicing::*`, and episode indices in `timeline::tests`. After the rebase,
ROLL's `the_position_line_lives_in_now_...` test leaves out the volume slider when it checks that the header and
the screen have no other position bar.

`make demo-small-headless` (excerpt):

```
.the voice queue (status/voice.status.json):
  idle worker -> no badge, nothing queued
  working -> "🎙 voicing 1 · 1 waiting", ⠼ voicing 14 s (≈35 s), aside queued #1
  breaking failed -> voice failed: ...; aside voicing
  voiced -> LOG "ready to air: written by hand", badge gone
.the volume slider, 80x30:
  click   ( 28, 7) on the 4th cell
  drag    ( 34, 7) the last cell
  drag    ( 22, 7) past the left edge
  drag    ( 31, 7) the 7th cell
  -> volume 40 -> 100 -> 0 -> 70, wheel 75
.the volume slider, 170x60 header:
  click   (146, 1) on the 4th cell
  drag    (152, 1) the last cell
  drag    (140, 1) past the left edge
  drag    (149, 1) the 7th cell
  -> volume 40 -> 100 -> 0 -> 70, wheel 75
...
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 135 filtered out; finished in 0.58s
--- fake worker: status/voice.status.json
{"v": 1, "track": "voice", "state": "stopped", "message": "stopped", "updated_at": "2026-12-18T16:26:48Z", "pid": 12568, "counters": {"queue": 0, "rendered_today": 2, "failed_today": 1, "last_render_s": 1.0}}
fx-001-breaking.m4a
fx-001-breaking.segment.json
fx-005-git-merge.m4a
fx-005-git-merge.segment.json
7 files checked, 0 errors
```

Real tmux captures after the rebase: `make demo-small AO=null` in a 170x60 tmux pane. The mouse is sent as SGR
bytes with `tmux send-keys -l`. Rows are cut for length.

The worker voicing the first script, with two waiting (the first render has no estimate yet):

```
╔════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╗
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL    🎙 voicing 1 · 2 waiting                                             vol ▕██████████▏ 100  17:25:20 ║
╭ NOW ─────────────────────────────────────────────────────────────────╮╭ JINGLE STUDIO ─────────────────────────────────────────────────────────────────────────────────╮
│ PLAYING   vol 100   #80 · newest of 80                               ││ SCHEDULE (0)                                                                                   │
│ ▶ Episode 80: Nicolas Tilly  ███████░░░░░░░░░░░░░░░  19:54 / 1:04:06 ││   nothing scheduled · t on a jingle: after this track, in N min, at HH:MM                      │
│                                                                      ││                                                                                                │
│ nothing scheduled · j studio, then t to schedule or enter to air now ││ JINGLES (7)  newest first · library last                                                       │
│                                                                      ││ ▸ breaking   Merge track/player into master                   queued #1                        │
│                                                                      ││   breaking   Release                                          ⠦ voicing 6 s                    │
╰──────────────────────────────────────────────────────────────────────╯│   station_id fx-003-station-id                                queued #2                        │
```

12 s later: one is voiced and logged, and the estimate comes from `last_render_s`:

```
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL    🎙 voicing 1 · 1 waiting                                             vol ▕██████████▏ 100  17:25:39 ║
│                                                                      ││ ▸ breaking   Merge track/player into master                   ⠙ voicing 11 s (≈12 s)           │
│                                                                      ││   breaking   Release                                          voiced 0:02                      │
╰──────────────────────────────────────────────────────────────────────╯│   station_id fx-003-station-id                                queued #1                        │
╭ LOG ─────────────────────────────────────────────────────────────────╮│                                                                                                │
│ 17:25:27 ready to air: Release                                       ││                                                                                                │
│                                                                      ││                                                                                                │
```

The volume slider: a click on the 4th cell (40), then a drag to the 9th (90):

```
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL    🎙 voicing 1 · 1 waiting                                             vol ▕██████████▏ 100  17:25:39 ║ <- before
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL    🎙 voicing 1                                                         vol ▕████░░░░░░▏ 40   17:25:47 ║ <- after the click
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL    🎙 voicing 1                                                         vol ▕█████████░▏ 90   17:25:48 ║ <- after the drag
│ PLAYING   vol 90   #80 · newest of 80   volume 90                    ││ SCHEDULE (0)                                                                                   │
```

A double-click on the `#79 Corticyte` timeline row plays it now. All three scripts are voiced and the worker is idle,
so the badge is gone:

```
║ SAMURAI RADIO   ▶ Episode 79: Corticyte    off air    MANUAL                                                                            vol ▕█████████░▏ 90   17:25:57 ║
│ PLAYING   vol 90   #79 · 2nd newest of 80                            ││ SCHEDULE (0)                                                                                   │
│ ▶ Episode 79: Corticyte  ░░░░░░░░░░░░░░░░░░░░░░░░░░░  0:01 / 4:00:00 ││   nothing scheduled · t on a jingle: after this track, in N min, at HH:MM                      │
┏ TIMELINE ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓│   roundup    fx-002-roundup                                   voiced 0:15                      │
┃17:25   #80 Nicolas Tilly · played 19:48–20:28                        ┃│   breaking   news-flash (library)                             voiced 0:10 (library)            │
┃17:25 ▶ #79 Corticyte · PLAYING 0:01 / 4:00:00                        ┃│   roundup    roundup (library)                                voiced 0:15 (library)            │
┃21:25   #78 Datassette (1:30:00)                                      ┃│   station_id station-id (library)                             voiced 0:02 (library)            │
│ 17:25:27 ready to air: Release                                       ││                                                                                                │
│ 17:25:40 ready to air: Merge track/player into master                ││                                                                                                │
│ 17:25:52 ready to air: fx-003-station-id                             ││                                                                                                │
```

A new script lands. While the worker voices it, a double-click on its studio row puts it on the timeline now, and
the music plays on:

```
║ SAMURAI RADIO   ▶ Episode 79: Corticyte    off air    MANUAL    🎙 voicing 1    next: small-wait-1 at 17:26                              vol ▕█████████░▏ 90   17:26:20 ║
│ PLAYING   vol 90   #79 · 2nd newest of 80                            │┃ SCHEDULE (1)                                                                                   ┃
│ ▶ Episode 79: Corticyte  ░░░░░░░░░░░░░░░░░░░░░░░░░░░  0:25 / 4:00:00 │┃   at 17:26:19 (now (when voiced… · station_id · small-wait-1 · ⠴ voicing 5 s (≈12 s)           ┃
│                                                                      │┃                                                                                                ┃
│ next jingle in 0 s · small-wait-1 · 17:26                            │┃ JINGLES (8)  newest first · library last                                                       ┃
│ waiting for small-wait-1 to be voiced (v)                            │┃   breaking   Merge track/player into master                   voiced 0:02                      ┃
╰──────────────────────────────────────────────────────────────────────╯┃   station_id fx-003-station-id                                voiced 0:02                      ┃
╭ TIMELINE ────────────────────────────────────────────────────────────╮┃ ▸ station_id small-wait-1                                     ⠴ voicing 5 s (≈12 s)            ┃
│17:25   #80 Nicolas Tilly · played 19:48–20:28                        │┃   roundup    fx-002-roundup                                   voiced 0:15                      ┃
│17:26 ▶ #79 Corticyte · PLAYING 0:25 / 4:00:00                        │┃   breaking   news-flash (library)                             voiced 0:10 (library)            ┃
│17:26   ♪ station_id · small-wait-1 · now (when voiced) · ⠴ voicing 5 │┃   roundup    roundup (library)                                voiced 0:15 (library)            ┃
│ voice   working · queue 0 · rendering small-wait-1 (5 s) (1 s ago)   │┃                                                                                                ┃
│ player  playing · manual · 1 scheduled · waiting for small-wait-1…   │┃                                                                                                ┃
│ 17:26:19 waiting for small-wait-1 to be voiced (v)                   │┃                                                                                                ┃
│                                                                      │┃ › waiting for small-wait-1 to be voiced (v)                                                    ┃
```

Voiced 8 s later: the break-in airs it (no second click):

```
║ SAMURAI RADIO   ▶ Episode 79: Corticyte    off air    MANUAL                                                                            vol ▕█████████░▏ 90   17:26:32 ║
│17:25   #80 Nicolas Tilly · played 19:48–20:28                        │┃   roundup    fx-002-roundup                                   voiced 0:15                      ┃
│17:26   ♪ aired station_id · small-wait-1 · 0:02                      │┃   breaking   news-flash (library)                             voiced 0:10 (library)            ┃
│17:26 ▶ #79 Corticyte · PLAYING 0:36 / 4:00:00                        │┃   roundup    roundup (library)                                voiced 0:15 (library)            ┃
│ 17:25:40 ready to air: Merge track/player into master                │┃                                                                                                ┃
│ 17:25:52 ready to air: fx-003-station-id                             │┃                                                                                                ┃
│ 17:26:19 waiting for small-wait-1 to be voiced (v)                   │┃                                                                                                ┃
│ 17:26:27 ready to air: small-wait-1                                  │┃                                                                                                ┃
│ 17:26:27 break-in for small-wait-1                                   │┃ › static tail, music coming back                                                               ┃
│ 17:26:29 ON AIR: station_id small-wait-1                             │┃                                                                                                ┃
```

Compact 80x30 (a click on the slider's 3rd cell; the volume was 15):

```
║  NOW PLAYING · music for programming   #78 · 3rd newest of 80                ║
║  ▶ Episode 78: Datassette  ██████░░░░░░░░░░░░░░░░░░░░░░░░░  17:46 / 1:29:59  ║
║                                                                              ║
║                                                                              ║
║  state: PLAYING   vol ▕███░░░░░░░▏ 30   volume 30                            ║
```

## Known limitations

- The worker does not publish its queue, so "queued #n" is the player's copy of the worker's sort rule
  (`voice/src/script.rs sort_queue`). If that rule changes, the numbers can differ. A worker failure has no reason
  in the status file, so it shows "voice failed: see the voice log". Only a `v` render shows the real reason.
- For up to one poll of an idle worker, a script written just now shows "text only - press v" before it turns into
  "⠋ voicing".
- The wide NOW panel still shows a plain "vol 90" (the wheel works on it). The slider is in the header, as asked.
- Double-clicking a past ("played") episode row plays that episode from 0:00, not from where it stopped.
- Double-click on a scheduled jingle row airs it now and leaves the schedule entry in place (as the studio's
  "play now" does), so it airs again at its time.

## Decisions needed / contract proposals

- Proposal (status v1, voice): publish the queue and the last failure, e.g. `"queue_ids": [...]` and
  `"last_failure": {"id": ..., "reason": ...}`, so the player shows the worker's real order and reason instead of
  recomputing them. Optional fields; nothing breaks without them.
- Should a double-click air-now on a scheduled row also remove that schedule entry?

---

# Player: merge of P3d + PT onto master (ROLL, HOTFIX, E2E/asap, PFX)

- P3d (track/player) and PT (track/player-time) merged onto master; every master behaviour kept:
  no header progress bar, the one position line + rolling headline in NOW (nowline.rs), mouse seek
  on it, music hotfix, asap/restart, left-column layout, STATION update line, voice-queue labels
  ("in voice queue" / "voicing N s"), asap_delay_seconds 5, jingle_gain_db.
- P3d's header jingle gauge was dropped; its hint ("←/→ ±5 s · k skip") is now in the NOW jingle
  label. NOW grows one row: state, position, headline, next jingle, next episode, air.
- Air::Airing carries both: position/length/started (ROLL) and skip (P3d).
- Makefile: all targets kept (demo-roll, demo-hotfix, demo-pfx*, demo-p3d*, demo-pt).
- The sections below are the earlier checkpoints, kept as they were.

# Player: checkpoint ROLL, "the one position line, and the jingle's rolling headline"
# Player HOTFIX: a jingle still being voiced never stops the music
# Player: checkpoint PT, "Jingle ages" (on top of P3d)

Branch `track/player-time`, rebased onto `track/player` at `a527c5a`. P3d's report follows below, unchanged.
PT now **extends P3d's `✎` / `timeline::written()`** and does not add a second helper. The first PT
(`src/when.rs`, a separate `Jingle.written` field) is kept only as the local branch `track/player-time-v1`
(`e69cb43`) and is not meant to be merged. Only `player/` changed.

What PT adds to P3d's "when written":
- **One helper** in `timeline.rs`. `written(at, now, relative_hours)` gives a relative age under the setting
  ("just now", "5 min ago", "1 h 20 min ago"; a future time is "just now"). From then on it gives
  `clock_time()`: "14:05", "yesterday 18:30", "Tue 09:10", and "Dec 8 09:10" for older dates (P3d showed
  "Dec 17 …" for every other day). `guess_mark` adds "~" to a time taken from a file's mtime.
- **Voiced time.** `Jingle.voiced_at` comes from the segment's `voiced_at`, or from the segment file's mtime
  marked "~". `Jingle.created_guessed` is set for a segment that has no `created_at`: P3d already fell back
  to the mtime there, and PT now marks it. `Segment` also reads `created_at` / `voiced_at`.
- **Studio list.** The mark column shows `♪ 3 min ago` once a jingle is voiced, and P3d's `✎ 25 min ago`
  while it is text only. The column stays 17 wide: the word "voiced" did not fit without cutting titles at
  170 columns.
- **Text pane.** The times are on their own line under the title:
  `written 15:56 (25 min ago) · voiced ~16:21 (just now)`. Without a stored field, the line shows the guessed
  mtime marked "~".
- **Timeline.** This is P3d's `· ✎ …`, now with the setting and the "~".
- **Setting** `jingle_age_relative_hours`: Settings > Player > Studio, default 4, range 0–48, where 0 means
  always the clock time. It lives in `[player]` of config.toml like the other settings.
- **Headless JSON.** Each `jingles` event entry has `created_at`, `created_guessed`, `written_age`,
  `voiced_at`, `voiced_guessed` and `voiced_age`.
- Labels are computed at draw time, so they stay live.

## Try it
```
cd player
make demo-pt     # silent: helper + 170x60 render tests, then the studio flow's headless ages
make radio       # or make demo-p3d: look at the JINGLES list and the text pane under it
```

## Real output (`make demo-pt`)
```
. ▸  NEWS                written by hand         ✎ just now        text only - press v
    NEWS                written by hand         ♪ ~just now       ready 0:02
    NEWS                written by hand         ✎ 11:21           text only - press v
    ROUTINE·station id  station-id (library)                      ready 0:02
┃ written 15:56 (25 min ago) · voiced ~16:21 (just now)                                ┃
..jingle written (now Fri 15:00):
      -20 s before: just now
  -172800 s before: just now
        0 s before: just now
       59 s before: just now
      300 s before: 5 min ago
     4800 s before: 1 h 20 min ago
    14340 s before: 3 h 59 min ago
    14400 s before: 11:00
    57600 s before: yesterday 23:00
    73800 s before: yesterday 18:30
   280200 s before: Tue 09:10
   864000 s before: Dec 8 15:00
test result: ok. 4 passed; 0 failed
script:git-news-162204-40436  written "just now" ("2026-12-18T15:22:04.000Z")  voiced "~just now" ("2026-12-18T15:22:05.090Z")
seg:fx-002-roundup  written "~just now" ("2026-12-18T15:22:03.948Z")  voiced "~just now" ("2026-12-18T15:22:03.948Z")
lib:lib-news-flash-F  written null (null)  voiced null (null)
studio test exit 0
```
(The fake voice writes no `voiced_at`, so its time is the mtime, marked "~". fx-002 has neither field.)
`make test`: every suite passes (144 lib tests). `cargo fmt --check` and `cargo clippy --all-targets -D warnings`
are clean.

Tests:
- `timeline::written_is_relative_under_four_hours`: 0 s, 59 s, 5 min, 3h59, 4h00, yesterday, weekday, last
  week, the future, and the setting at 6 h and at 0.
- `a_guessed_time_is_marked`.
- `jingles::written_and_voiced_times_with_the_mtime_fallback`: script `created_at`; voiced with no `voiced_at`
  (mtime); a segment with neither field (mtime); fx-011 with both fields (exact); the library (none).
- `studio_view::jingle_ages_at_170_by_60`: the studio list, the timeline row and the text-pane line.
- The settings default and read test.

## Merge
PT sits directly on `track/player` `a527c5a`. If P3d has moved on since, the only shared lines are these:
- the studio list's mark `match` and the text-pane header in `studio_view.rs`;
- `timeline::Input` (`age_hours`) and `item_row`'s `✎` line;
- the test `Jingle` literal in `timeline.rs` (3 new fields);
- `written()`, which takes a third argument now.

## Decisions
- `♪ 3 min ago` instead of the spec's "voiced 3 min ago" in the list, to keep the title column at 170 wide.
  The words appear in the text pane.
- Timeline rows show the written age (P3d's `✎`), not the voiced age.

---

# Player: checkpoint P3d, "Timeline manages jingles" (kinds, played history, one config.toml)

Branch `track/player` (worktree `samurai-radio-wt/player`), crate `player/`. Master `d74dd3e` (PFX break-in, V2e,
T3b, T3c, desk contracts, V-a, the STATION update line) is merged in. Only `player/` changed.

## Try it

```
cd player
make demo-p3d             # the station TUI in a throwaway RADIO_HOME (AO=null is silent)
make demo-p3d-headless    # silent, offline: the P3d tests with their transcript, then the validated studio flow
make test                 # everything (174 tests), silent and offline
```
`make demo-p3d` builds a fresh home with `demo/p3d-home.sh`. Its `config.toml` is the contract fixture, and `aired/`
holds two past jingles, one of them skipped. The demo uses the real `radio-writer` / `radio-voice` when they are built,
and the stand-ins in `demo/fake-bin/` when they are not. Your own `~/.samurai-radio/config.toml` is never read or
written by the demo or by the tests: they use a temporary `RADIO_HOME` only. Open a 170 x 60 window and try:
- **Timeline = the jingle manager.** Pick a planned jingle row (with keys or a click) and use the keys below. They
  always act on the `▸` row, even after another action (such as adding a jingle) selected something else:
  - `[` / `]` to move it ±1 min, and `{` / `}` for ±5 min. You can also drag the row onto another row. The plan
    redraws at once with the new clock time.
  - `t` for "after this track", "in N min" or "at HH:MM". Double-click (or `▶ air now`) airs it now.
  - `R` writes the text again: same kind, routine and sources. The old files go to `state/replaced/`, and the jingle
    is back to text only.
  - `v` voices it again, `e` edits the text, `o` previews it (heard through the radio sound, not aired, no `aired/`
    record), and `x` removes it.
  - The right-click menu has all of these.
- **New jingle at a place:** select a row, then press `a` or click its `[+]`. The dialog title names the place:
  `ADD A JINGLE after this track · ~16:44, before #77 Artist 77`. A row's `[+]` means "just before this row". Pick a kind: news, a routine (intro /
  closing / station id / time check / weather), retro (today / this week), or write your own. A placeholder row
  shows `writing… N s`, then `voicing…`, then `ready`. The jingle is scheduled exactly there (after this track, or
  at the row's time). A failure shows `failed: …` on the row (`x` removes it) and goes to LOG. Nothing blocks the UI.
- **Kinds:** badges appear everywhere: `ROUTINE·intro`, `NEWS`, `BREAKING`, `RETRO·today`, `REMINDER 11:30`, and
  `OTHER·…` for a kind this player does not know yet. In the studio, `g` is news, `i` the routine menu and `r` retro.
  An older writer that lacks the command shows "writer: command not available".
- **Played history:** every airing in `aired/` (this run and earlier runs) is a dimmed past row in the timeline,
  showing how it aired (air now / scheduled / after track / skipped at 0:06). Pick one to read its full text. The
  studio marks aired jingles (`✓ aired 14:05 ×2`). `h` hides aired jingles, and `f` cycles the kind filter.
- **When a jingle was written (your request):** each jingle that has not aired shows `✎ 12 min ago` in the studio
  list, and `· written 12 min ago` above its text. Timeline jingle rows end with `· ✎ 12 min ago`. The time is
  relative under 4 hours (`just now`, `12 min ago`, `2 h 05 min ago`). After that it is the clock time (`09:12`), with
  the date if it was another day (`Dec 17 09:12`). It is computed live and never stored.
- **One progress bar:** only the full-width header bar is left. The NOW panel shows what comes next instead (next
  jingle in N min · kind, next episode). While a jingle airs, the bar is the jingle's (`JINGLE · kind · 0:07 / 0:18`).
  `←`/`→` seek ±5 s inside the jingle, a click or drag on the bar seeks too, and `k` skips the rest (fade out, music
  back up, `aired/` records `completed: false` at mm:ss).
- **Clock times only:** timeline rows show their clock time, with no stored "in 5 min". A live relative hint appears
  only on the NOW "next jingle" line and in the schedule list.
- **config.toml (CFG):** the Settings tabs write `[player]`, `[writer]` and `[voice]` in place. Comments, order and
  other tables are kept, and the write goes through tmp + rename. The file is checked every second. An outside edit
  applies live (LOG: `config.toml: reloaded, player settings applied`). An unknown key gets one warning. Bad TOML is
  reported in one line (`not valid TOML: … at line 3, column 8`) and the last good values stay. The Settings footer
  shows `config.toml: reloaded 15:47:13` or the error. On first run the old `config/<track>.toml` and `writer.toml`
  are migrated (race-safe), and every key is documented with a comment.
- **Writer tab, repos list:** this edits `[[writer.repos]]`, the `github = "owner/name"` entries and their local
  `paths` (`~` and globs work). `enter` edits, `x` removes, and `[+]` adds. Each entry checks its paths:
  `2 git clones ✓` or `✗ not a git repo: ~/src/x`. The save message says the same.

## Test output (real, `make demo-p3d-headless` and the CFG tests)

```
=== kinds, badges, timeline (aired rows, slots, clock-only times)
  fx-001-breaking.script.json        breaking  BREAKING           aired kind breaking
  fx-002-roundup.script.json         news      NEWS               aired kind roundup
  fx-003-station-id.script.json      routine   ROUTINE·station id aired kind station_id
  fx-004-expired.script.json         news      NEWS               aired kind aside
  fx-005-git-merge.script.json       breaking  BREAKING           aired kind breaking
  fx-006-routine-intro.script.json   routine   ROUTINE·intro      aired kind station_id
  fx-007-news.script.json            news      NEWS               aired kind roundup
  fx-008-retro-day.script.json       retro     RETRO·today        aired kind roundup
  fx-009-reminder.script.json        routine   REMINDER 11:30     aired kind station_id
  fx-010-redeploy-news.script.json   news      NEWS               aired kind roundup
....jingle written (now 15:00):
     -20 s before: just now
      40 s before: just now
     750 s before: 12 min ago
    3900 s before: 1 h 05 min ago
   14340 s before: 3 h 59 min ago
   14400 s before: 11:00
   57600 s before: Dec 17 23:00
.
=== jingle seek (±5 s) and skip (fade, aired as skipped)
seek inside a jingle, then skip it:
  on air: BREAKING at 2 of 10.7 s (the header bar is the jingle's)
  → : [SegmentSeek(7.0), Log(Object {"event": String("jingle_seek"), "length": Number(10.7), "to": Number(7.0)})]
  bar click at 80 %: seek to Some(8.56)
  skip: ["aired", "unduck"]
  aired/fx-001-breaking.aired.json: {   "aired_at": "2026-12-18T12:00:00.000Z",   "completed": false,   "id": "fx-001-breaking",   "kind": "breaking",   "played_seconds": 6.5,   "script_id": "fx-001-breaking",   "transcript": "Stop the presses, Samurai listeners! ... Fresh off the wire: Aidbox just shipped a brand new release! The changelog is longer than my mustache, and twice as handsome. ... Back to the music!",   "v": 1 } 
.
=== the timeline manages jingles (regenerate, move, add at a slot, drag, older writer, marks, filter, suggestions, when written)
 ▸  NEWS                written by hand         ✎ just now        text only - press v
  NEWS  written by hand · hand-20261218-144236 · written just now
.jingle written (now 15:00):
     -20 s before: just now
      40 s before: just now
     750 s before: 12 min ago
    3900 s before: 1 h 05 min ago
   14340 s before: 3 h 59 min ago
   14400 s before: 11:00
   57600 s before: Dec 17 23:00
.generate at a place in the timeline:
  placeholder: ROUTINE·time check writing… 0 s
  landed: ROUTINE·time check intro · ready 0:02 · ✎ just now
  retro at 15:54:46: RETRO·this week day summary · ready 0:02 · ✎ just now
  write my own: NEWS written by hand · ready 0:02 · ✎ just now
.  failed placeholder: ROUTINE·closing failed: writer: command not available (routine closing) · x removes
.mouse: drag a planned jingle, [+]:
  press   (  9,14) on Some(TimelineRow { index: 1, entry: Some(2), jingle: Some("script:hand-20261218-144240") })
  release (  9,19) on Some(TimelineRow { index: 4, entry: None, jingle: None })
  -> moved to after this track
  click   ( 78,13) on AddAt(0)
  click   ( 79,13) on Some(AddAt(0))
..move ±1 / ±5 min and after this track:
  ]: 15:55 NEWS written by hand · text only - press v · ✎ just now
  }: 16:00 NEWS written by hand · text only - press v · ✎ just now
  [: 15:59 NEWS written by hand · text only - press v · ✎ just now
  {: 15:54 NEWS written by hand · text only - press v · ✎ just now
  ] on the after-track jingle: at 16:24
  t + after this track: back after the track
.regenerate (fake writer and voice):
  R on the timeline row: ROUTINE·intro intro · writing… · ✎ 11:00
  new text: (intro, 15:42:40) Good morning, ladies and gentlemen! Доброе утро, друзья! ¡Buenos días, amigos! This is Samurai Radio, warming up the tubes for another day at Health Samurai. Stay tuned!
  state/replaced/: ["intro-1.m4a", "intro-1.script.json", "intro-1-seg.segment.json"]
  v: ROUTINE·intro intro · ready 0:02 · ✎ just now
  hand-written and library: refused with a reason
..aired marks, ×N, h and f:
  ✓ aired 15:37 ×2; timeline rows for both airings
  h hides aired; f: routine → news → breaking → retro → all
  after a restart: ["ROUTINE·station id “You're listening to Samurai…” · aired", "ROUTINE·station id “You're listening to Samurai…” · skipped at 0:01"]
.
=== config.toml
  in-place write seen after 11.167µs
  rename-over seen after 6.25µs
.repos: is each path a git repo?
  ["<tmp>/sansara"] -> Ok("git repo ✓")
  ["<tmp>/sansara", "<tmp>/sansara-*"] -> Ok("3 git clones ✓")
  ["<tmp>/sansara-?"] -> Ok("2 git clones ✓")
  ["<tmp>/notes"] -> Err("not a git repo: <tmp>/notes")
  ["<tmp>/gone-*"] -> Err("nothing at <tmp>/gone-*")
  [] -> Ok("")
.config.toml edited outside (as the 1 s watch sees it):
  LOG: ["ready", "config.toml: unknown key [player] volume_knob (ignored)", "config.toml: reloaded, player settings applied"]
  settings: ┃                      ║  s/esc back  space play/pause  +/- volume  q quit   config.toml: not valid TOML: TOML parse error at line 3, column 8 (  ║                      │
  settings: ┃                      ║  s/esc back  space play/pause  +/- volume  q quit   saved to config.toml at once · config.toml: reloaded 15:47:13        ║                      │
.writer tab: repos list ([[writer.repos]]):
  |┃16:28   ♪  ROUTINE·sta║  Repos  github = GitHub news, paths = local clones (globs ok); enter edit, x remove                                      ║                      │
  |┃         “You're liste║    HealthSamurai/sansara      ~/src/sansara, ~/src/sansara-*  2 git clones ✓                                             ║                      │
  |┃17:29   #76 Artist 76 ║    ryukzak/samurai-radio      ~/src/samurai-radio, ~/src/samurai-radio-wt/*  10 git clones ✓                             ║                      │
  |┃18:30   #75 Artist 75 ║    [+] add a repo (owner/name: ~/src/clone, …)                                                                           ║                      │
  click   ( 28,21) on Some(SettingRow(4))
  -> added healthsamurai/aidbox: ~/src/aidbox
  click   ( 28,19) on Some(SettingRow(2))
  click   ( 28,20) on Some(SettingRow(3))
  -> ["HealthSamurai/sansara: ~/src/sansara, ~/src/sansara-*", "atomic-ehr/codegen: ~/src/codegen", "healthsamurai/aidbox: ~/src/aidbox"]
  click   ( 28,21) on Some(SettingRow(4))
  -> "not-a-repo" refused: not owner/name
.
=== the studio flow, validated
--- python3 contracts/validate.py scripts/ segments/ aired/
9 files checked, 0 errors
studio test exit 0, validate exit 0
```

## Fix round 3 (verifier findings: boundary order, pending rows, overlapping writes)

1. **A jingle at a later track boundary is tied to the track, not to a time.** The `[+]` on `#78` used to store an
   absolute time (`When::At`), so after a 15 s pause or a seek back the jingle slid inside the previous track
   (`#79 continues … 0:12 left`). The slot is now `When::BeforeEpisode { url, label }`. In the schedule file it is
   `{"type": "before_episode", "url": "…78-datassette.mp3", "label": "#78 Datassette"}`. The timeline puts the jingle
   right before that episode's row, whatever the estimates. The station turns it into an "after this track" entry
   when that episode is the one starting (`Schedule::reach_boundary`). It also does this if the listener skipped
   past the boundary, so the jingle airs at the next track end. Only "in N min", "at HH:MM" and rows inside a track
   still store a clock time. The `[+]` on the next episode stays "after this track". **Old schedule files still load**
   (the new variant is additive; tested with a v1 file).
2. **Pending rows have a stable id.** Each add-at-slot write gets an id from a counter. The row id is
   `pending:<id>`, not its list position, so when an earlier write finishes the `▸` stays on its own row.
   `DropPending { id }` drops that write only. `x` on a pending row now asks first:
   `press x again to drop routine closing for before #77 Phonaut`.
3. **Each add-at-slot write has its own out dir** (`state/gen/<id>/`), as Regenerate does with `state/regen/<id>/`.
   When the write ends, its one script is renamed into `scripts/` and scheduled at its slot. Diffing `scripts/` before
   and after is gone for these writes, so two overlapping writes can no longer get each other's script. A dropped
   write's dir is removed, and what its job writes later is never scheduled. `g`/`i`/`r` without a slot still write
   straight into `scripts/`.
4. **Minors.** With the LOG focused, `[ ] { } R v o e x t` refuse (`the LOG is focused: tab to the timeline or the
   studio, then pick a jingle`) instead of acting on the studio selection. While the timeline `▸` is on a music
   row, the studio shows no `▸` (it showed the first jingle as a stand-in). All estimated times are whole seconds:
   track starts, the jingles between tracks, and "continues" rows. A stored clock time is shown exactly. The add
   dialog at a boundary names the place once: `ADD A JINGLE before #77 Phonaut · ~22:23`.

Tests (new; all in `make demo-p3d-headless`):
- `a_jingle_at_a_track_boundary_keeps_its_place_and_the_pick_its_row` (timeline, extended): `#78`'s slot is
  `BeforeEpisode`. Besides the 50 jittered redraws, it also covers a 15 s pause, a 10 min seek back, both together,
  and a 5 min pause with a seek forward. In every case the jingle stays right before `#78`:
  ```
  50 redraws with ±1 s jitter: #78 estimated at 3 different seconds; the jingle stayed before it, every pick on its row
  pause 15 s, position 1800: [… "18:01 #79 continues from 31:07, 30:12 left", "18:32 NEWS boundary · …", "18:32 #78 Artist 78 (1:01:18)", …]
  pause 15 s, position 1200: [… "18:01 #79 continues from 21:07, 40:12 left", "18:42 NEWS boundary · …", "18:42 #78 Artist 78 (1:01:18)", …]
  ```
- `a_jingle_before_a_later_episode_waits_for_that_boundary` (station): a jingle placed before the episode after next
  does not hold the first track end. After a pause and a seek back it is still not due. At the next track end it
  holds the music (`between_tracks`) and airs.
- `old_files_load_and_a_boundary_slot_waits_for_its_track` (schedule): a file with `after_track` and `at` entries
  loads. A `before_episode` entry round-trips, is never timed or due, and becomes after-track only at its boundary.
- `a_pending_pick_survives_an_earlier_write_finishing` (ui): two writes at slots (time check 0.2 s, retro 3 s, set
  with FAKE_WRITER_SLEEP through a small wrapper), with `▸` on the retro's row. The time check lands, and `▸` is
  still on the retro (`after the time check landed, ▸ pending:2 = RETRO·this week writing… 0 s`). The first `x` asks,
  the second drops the retro, and the time check stays scheduled. The retro's script is never scheduled, and
  `state/gen/` ends up empty.
- `two_overlapping_writes_schedule_their_own_scripts` (ui): both writes take 1 s, and the studio looks only after
  both are done. Before this fix, both new scripts would have been in `scripts/` at that point. Now each lands at its
  own slot exactly once: `time check: AfterTrack`, `retro week: BeforeEpisode { …76.mp3, "#76 Artist 76" }`.
- `jingle_keys_refuse_while_the_log_is_focused` (ui): a studio jingle is selected and the LOG is focused. `R x v t e
  o` open nothing, start no job, and leave the schedule as it was.
- `on_a_music_row_the_jingle_keys_refuse_and_touch_nothing` (extended): with `▸` on a music row, only one `▸` is on
  the screen (the timeline's). It fails without the fix.
- `an_older_writer_says_command_not_available`: `x` on the failed placeholder now needs two presses.

Driven in tmux at 170x60 (`radio-player --ao null` in a `demo/p3d-home.sh` home, fake writer and voice,
FAKE_WRITER_SLEEP=6):
- I added a time check at `#78`'s `[+]` and then a retro "this week" at `#77`'s `[+]` while the first was still
  writing. Both landed in their own places (`before #78 Datassette` and `before #77 Phonaut` in SCHEDULE), each
  voiced (`ready 0:02`).
- Then I paused for 16 s and seeked back 12 × 30 s (20:14 to 14:21). The order was unchanged:
  `21:43 ROUTINE·time check` was right before `21:43 #78 Datassette`, and the retro was right before `#77`.
  Estimated times moved by 6 min as a block.
- I started a station-id write after this track and, 3 s later, a "closing" write before `#77`, with `▸` on the
  closing row. The station id landed and `▸` stayed on `ROUTINE·closing writing… 4 s`. The first `x` showed
  `press x again to drop routine closing for before #77 Phonaut`, and the second `routine closing for before #77
  Phonaut: removed`. When its job ended, nothing was scheduled and `state/gen/` was empty.
- With `tab tab` to the LOG, `R` gave `the LOG is focused: tab to the timeline or the studio, then pick a jingle`.
- `state/player-schedule.json` held `before_episode` entries (with url and label) next to `after_track` ones.

All green: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean, `make test` 174 passed,
`make demo-p3d-headless` exit 0.

Seen, not fixed (not in this round's list): with fast repeated seeks, the timeline's past part gets one
zero-length row per seek (`#80 Nicolas Tilly · played 19:50–19:50`). This was already the case before this round.

## Fix round 2 (verifier findings in the real TUI)

1. **Timeline keys no longer hit a jingle that is not on the `▸` row.** Before, with `▸` on a music row the studio
   selection was empty, and `Studio::index()` fell back to the first jingle in the list, so `R` / `x` / `v` / `o` / `e`
   hit it (at 170x60: `▸` on `#79 Corticyte`, `R` rewrote the scheduled 22:21 intro). Now, with the timeline focused,
   the jingle keys (`[ ] { } R v o e x t`) resolve only from the `▸` row. On a music row, a row that is gone, or with
   no pick, they refuse with `pick a jingle in the timeline first` and touch nothing. `R` and `x` never fall back to
   the first studio jingle anywhere (the studio pane included). `R` on a voiced jingle now asks first:
   `press R again to write intro again (its voice is dropped)`. `x` already asked before deleting (unscheduling a
   timeline entry stays one key: it deletes no file).
2. **The `▸` pick is a row identity, not an index.** Each timeline row has a stable `id` (`entry:7`, `pending:0`,
   `now`, `ep:#78 Datassette`, `cont:entry:7` for the music after entry 7, aired/past rows by their fixed time). The
   pick stores the id and is resolved to a row at draw and key time, so `] { }` and drawing land on the same row as
   estimates move. **Boundary order is stable:** estimated track ends are rounded to whole seconds, equal times keep
   a fixed order (older entry first), and a timed jingle within 5 s after an estimated track start stays *before*
   that track (shown at the boundary). A jingle placed "before #77" stays before it.
3. **config.toml warnings:** `[[writer.repos]]`, `[writer.sources.*]`, `[writer.calendar]`, `[writer.desk]` and
   `[writer.people]` are the writer's own tables and are no longer reported as unknown keys on reload. A real typo
   (`tyop`) still is.

Tests (new or changed):
- `on_a_music_row_the_jingle_keys_refuse_and_touch_nothing` (ui): a voiced, scheduled intro; `▸` on a music row,
  then with no pick: `R R x x v o e t ] {` each refuse, open no dialog, and leave the schedule, `scripts/`,
  `segments/` and `state/replaced/` unchanged. The studio pane with nothing chosen: `R x` refuse too. Real output:
  ```
  ▸ on a music row (or no pick): R v o e x t [ ] refuse:
    ▸ #78 continues from 26:12, 37:54 left
    a music row: R R x x v o e t ] { -> 'pick a jingle in the timeline first', nothing changed
    no pick: R R x x v o e t ] { -> 'pick a jingle in the timeline first', nothing changed
    studio pane, nothing chosen: R x refuse too
    ▸ on the voiced intro: R asks first (press R again ...)
  ```
- `timeline_keys_act_on_the_picked_row_after_generating_at_a_slot` (kept; it now runs on the id-based pick): pick A,
  generate a time check at another `[+]`, then `]` moves A and `x` unschedules A.
- `a_jingle_at_a_track_boundary_keeps_its_place_and_the_pick_its_row` (timeline): a jingle at `#78`'s slot, plus one
  mid-`#79` (so a "continues" row exists). It runs 50 redraws with the position jittered by -1.0 to +1.0 s. The
  jingle stays right before `#78`, and the picks (the jingle, `#78`, `#79 continues`) resolve to the same rows every
  time: `50 redraws with ±1 s jitter: #78 estimated at 3 different seconds; the jingle stayed before it, every pick on
  its row`. With the 5 s slack set to 0, the test fails (`jitter 0.6: … #78 …, NEWS boundary …`).
- `the_writers_own_tables_are_not_unknown_keys` (config): the fixture `[writer]` plus calendar/desk/people tables
  gives `unknown ["tyop"]` only.
- `regenerate_replaces_the_text_and_resets_the_voice` and `move_a_planned_jingle_by_keys` now pick the row in the
  timeline (they used to select in the studio with the timeline focused, which is now refused), and press `R` twice
  on the voiced intro.

Driven in tmux at 170x60 (`make demo-p3d AO=null`, the fake writer and voice):
- `▸` on `#77 Phonaut`, `a` and then routine: intro. The intro row sits at 22:35, before `#77`, and `▸` stays on `#77`.
  Then `R x v o e` on `#77`: LOG `pick a jingle in the timeline first` ×5, nothing changed.
- `↑` to the intro, then `R`: `press R again to write intro again (its voice is dropped)`. A second `R`: `regenerated …
  (old files in state/replaced/…)`. `]`: `moved intro at 22:36`, and `▸` follows it. `↓` to `#77 continues`, then `x`:
  refused. `↑`, then `x`: `unscheduled intro`.
- A time check at `#78`'s `[+]`: 20 captures, 1 s apart, all show the same order (`time check` before `▸ #78`).
- An outside edit of `config.toml`, adding `[writer.calendar]`: LOG `config.toml: reloaded, player settings applied`,
  with no unknown-key warning.

All green: `cargo fmt`, `cargo clippy --all-targets -- -D warnings` clean, `make test` 169 passed,
`make demo-p3d-headless` exit 0 (`9 files checked, 0 errors`; it now runs the music-row test too).

## Fix round (verifier findings)

- **Blocking: timeline keys hit the wrong jingle.** The `▸` row came from `timeline_pick`, but `[ ] { } x R v o e t`
  acted on `studio.selected`. Adding a jingle at a slot moved `selected` to the new jingle, and a picked music row left
  `selected` on an old jingle. Fix (`ui.rs`, `sync_pick`): before every key while the timeline has focus, the
  selection is set from the `▸` row. A jingle row selects its entry or jingle, and a music row selects nothing, so
  `]` and `x` do nothing there. A right-click on a timeline row also selects that row, so the menu's keys act on it.
  New test `timeline_keys_act_on_the_picked_row_after_generating_at_a_slot` (in `demo-p3d-headless`). Without the
  fix it fails. Real output:
  ```
  ▸ row A, generate at another slot, then ] and x act on A:
    ▸ NEWS written by hand · text only - press v · ✎ just now
    [+] AddAt(0)
    click   ( 79,13) on Some(AddAt(0))
    ]: A 16:16:02 -> 16:17:02, the time check stays At { at: 2026-12-18T15:05:02.777478Z }
    x: unscheduled written by hand; the time check stays
    ▸ on a music row: ] and x leave the schedule alone
  ```
- **Branch behind master:** master (`b4025f3` T3c, `a71ee43`, the desk contracts, V-a, `d74dd3e`) is merged in.
  Master's new fixture `fx-011-desk-v2` (a breaking script with draft, origin, replaces and air_hint) is read as
  `BREAKING`, and the fixture-count test is now 11.
- **Which boundary `[+]` means:** the add dialog's title now names the clock time and the row the jingle lands
  before. Real output: `title: ADD A JINGLE after this track · ~16:44, before #77 Artist 77 (1:01:17)`.
- **`state/replaced/` stamp:** the folder name now uses local time (`20261218-155127.666`), the same clock as LOG and
  the UI.
- **Hermetic writer-tab test:** tests point `~` at the temp home (a test-only thread-local in `config.rs`; the
  product still uses `$HOME`). The test makes `src/sansara` and `src/sansara-2` there and expects
  `2 git clones ✓`. The real home is no longer read.
- **Fake writer titles:** `demo/fake-bin/radio-writer` titles its jingles after the request:
  `ROUTINE·time check time check`, `RETRO·this week this week in review`. These were `intro` / `day summary` before.
- **"When written" (your request: relative if under 4 hours):** this was already done and is unchanged. Rows show
  `✎ just now / 12 min ago / 3 h 59 min ago`, then a clock time, then a date once the jingle is older than a day.
- All green after the merge: `cargo fmt --check`, `cargo clippy --all-targets` clean, `make test` 166 passed,
  `make demo-p3d-headless` exit 0 (`9 files checked, 0 errors`).

## Merge with master (PFX)

- Kept both sides in `station.rs` and `deck.rs`: P3d's `SegmentSeek`/`SegmentStop` and PFX's `Static*` outs.
- Master's voice-queue labels: P3d's `timeline::Progress` gained `auto_voice`. With `radio-voice watch` running, a
  text-only jingle shows `in voice queue` (timeline, studio, headless snapshot), and a new script logs `wrote …: in the
  voice queue`. Failed and writing states still take precedence.
- `kind.rs` test: master added fixture fx-010 (news), so the fixture count is now 10.

## Known limitations

- Drag-to-move drops the jingle at the target row's slot (its time, or "after this track"). There is no
  minute-precise drag; use `[ ] { }` for that.
- A segment (`seg:`) has no `created_at` in the contract, so its "written" time is the segment file's mtime. Library
  jingles show none.
- The git check is a filesystem test (`<path>/.git` exists) and does not run `git`. Globs work only in the last path
  part (`~/src/sansara-*`).

## Decisions needed

- Contract (proposal): an optional `created_at` on segment v1. Today the player falls back to the file mtime.
- Is "written" wanted on aired jingles in the studio list too? Today that column shows the `✓ aired` mark once a
  jingle has aired, and the written time stays above its text.

# Previous milestone: PFX, "Radio break-in" (music -> jingle -> music)

Branch `track/player-hotfix`, from master `7a8f7fe`. Only `player/` changed (`src/station.rs`, `src/studio.rs`,
`Makefile`).

```
cd /Users/samurai/src/samurai-radio-wt/player-hotfix/player && make demo-hotfix   # silent, ~11 s, fake voice
```

**Cause.** Two problems on master when a jingle at the current position had no audio yet:
- Enter / double click ("air now") on a jingle that was still being written or voiced was **refused** ("text only:
  press v to voice it first"). Nothing aired once the voice finished, so the user had to keep trying.
- A due timed row that waits for its voice set "waiting for X to be voiced", but the next tick (the segment scan,
  or manual mode) cleared it at once, so the screen showed nothing about the wait.

The music itself is never held for a jingle without audio: the timed path, the "after this track" path (the next
track starts at once; the jingle waits for the next track end) and merge news only start the static/duck once the
segment and its audio exist. The tests below pin that down.

**Fix.** Air now on a jingle without audio puts it on the timeline at the current moment (row "now (when voiced)",
added once) and says "waiting for <title> to be voiced (v)". The music is untouched; the normal break-in airs it as
soon as the audio appears. The waiting note is kept until the row airs or is removed. Voiced jingles air now as
before.

**Tests** (`station.rs`, all silent): `hotfix_a_timed_jingle_still_voicing_...` (timed row due now, 10 s of ticks:
no static, no duck, volume 80, note shown, then airs), `hotfix_after_this_track_still_voicing_...` (next track starts
at once; voiced later, it airs at the next track end), `hotfix_air_now_on_a_jingle_still_voicing_...`,
`hotfix_auto_mode_airs_a_waiting_timed_jingle_once_when_voiced`, and
`hotfix_air_now_while_the_fake_voice_renders_for_10_s` (real time: studio, the fake `radio-voice` sleeping 10 s,
Enter right after the render starts). Real output of `make demo-hotfix`:

```
test station::tests::hotfix_a_timed_jingle_still_voicing_keeps_the_music_then_airs_when_voiced ... ok
test station::tests::hotfix_after_this_track_still_voicing_starts_the_next_track_then_airs_at_the_next_end ... ok
test station::tests::hotfix_air_now_on_a_jingle_still_voicing_keeps_the_music ... ok
test station::tests::hotfix_air_now_while_the_fake_voice_renders_for_10_s ... break-in 11.1 s after Enter (the fake voice takes 10 s)
test station::tests::hotfix_auto_mode_airs_a_waiting_timed_jingle_once_when_voiced ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 126 filtered out; finished in 11.22s
```

`make test` (all suites), `cargo fmt`, `cargo clippy --all-targets -- -D warnings`: green.

**Decision for you:** none needed. "Air now" on a text-only jingle with no voice worker running also waits (press
`v` to voice it; the note says so); `x` on the timeline row cancels it.

---

# Player: checkpoint E2E, "a merge becomes news on the air" (G3 restart + air_asap)

Branch `track/player-roll` (its own worktree), from master `70ffae1`. Changed: `player/` only (new `src/nowline.rs`;
`station.rs`, `segments.rs`, `deck.rs`, `studio_view.rs`, `tui.rs`, `ui.rs`, `main.rs` help text, `Makefile`,
new `demo/roll-home.sh`, one assertion in `tests/p3c_pty.rs`). Nothing in `contracts/`, `writer/` or `voice/`.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/player-roll/player && make demo-roll            # out loud
cd /Users/samurai/src/samurai-radio-wt/player-roll/player && SILENT=1 make demo-roll   # silent (mpv --ao=null)
```

A throwaway RADIO_HOME in auto mode. fx-001 airs at once (short title, does not move). About a minute later fx-002
airs (long title with Cyrillic and an emoji: it rolls), then fx-003 (no title: its first words). q quits.

## What was built

1. **No bar in the header.** The wide header is one row shorter (3 rows: title, ▶ episode, ON AIR lamp, mode, next,
   volume, clock). The one position line is in NOW, on both screens:
   `▶ Episode 79: Corticyte  ██████░░░░░░  2:53 / 4:00:00`. A click or drag on the bar seeks, the same as the old
   header bar (the same `Target::Progress`, the same keys). ▶/⏸ on the line toggles play/pause.
2. **Jingle mode.** While a jingle airs (merge news too) the line becomes `JINGLE · NEWS · 0:07 / 0:18` and the
   jingle's own bar. The row under it shows the **headline**: the segment's optional `title` (segment v1 already
   has it, so the writer can fill it), else the jingle's title (not a bare id), else the first words of the
   transcript (up to 60 characters, "…"). A click or drag on the bar seeks inside the jingle (`Out::SegmentSeek`
   goes to the segment mpv). Dragging to the end skips the rest, because mpv ends the segment and it is recorded
   as usual. The music is not touched. When the jingle ends, the line is the music's again.
3. **The marquee** (`nowline::marquee(text, width, elapsed)`, a pure function): 8 columns a second, computed from
   the time since the jingle went on air (not from ticks). It loops with `  ·  `, and text that fits does not
   move. Widths are display widths: a wide character cut by either edge shows as a space, so the row is always
   exactly `width` columns. While a jingle airs, the TUI redraws every 60 ms (otherwise it stays at 200 ms).

## How it was tested

`make test`: all green (134 unit tests + all integration suites). `cargo fmt --check` and `cargo clippy --all-targets
-D warnings` are clean. New tests:
- `nowline::tests` (4): short text stays still at 0, 1 and 60 s. Offsets over time (125 ms = 1 column, 999 ms = 7,
  1000 ms = 8). The end, the gap, the start again, and a full loop. The exact width at widths 1/2/3/7/10/11/25 over
  120 steps with Cyrillic, 📻 and CJK, plus a wide character cut at the left edge. Zero width and empty text.
- `studio_view::tests::the_position_line_lives_in_now_and_rolls_the_jingle_headline` at **170x60 and 80x30**: no
  bar and no time in the header, exactly one bar on the screen, and the NOW line shows ▶, the title and a half-full
  bar. In jingle mode: `JINGLE · NEWS · 0:07 / 0:18`, the headline window (its start, cut), and every row at full
  width. The fallback to first words (Cyrillic + emoji, short, still). After the jingle ends, back to music.
- `ui::tests::the_now_bar_seeks_the_jingle_while_one_airs` at 170x60 and 80x30: a click at the middle gives
  `SegmentSeek` about 10 s of 20 and nothing for the music. A drag to the end gives about 20 s (a skip). Once the
  jingle is off, the same bar seeks the music again.
- `station::tests`: `jingle_now` (position, mpv length, a seek moves the position, clamped to the end) and the
  headline fallbacks.
- Updated: the hit test (the bar is on NOW's row 5, inside the left column) and the old header seek test, which is
  now the NOW-line seek test with a one-column tolerance (the bar is narrower than the old full-width one).
  `tests/p3c_pty.rs` waited for "JINGLES (" to be redrawn after the settings dialog closed. That row is no longer
  under the dialog (the header is one row shorter), so it now waits for the list row that is under it.

## Real screen (tmux, `SILENT=1 make demo-roll`, 170x60)

Music (whole top; the header has no bar):
```
╔════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╗
║ SAMURAI RADIO   ▶ Episode 79: Corticyte    off air    AUTO                                                                                          vol 100   16:56:42 ║
╚════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════════╝
╭ NOW ─────────────────────────────────────────────────────────────────╮╭ JINGLE STUDIO ─────────────────────────────────────────────────────────────────────────────────╮
│ PLAYING   vol 100   #79 · 2nd newest of 80                           ││ SCHEDULE (0)                                                                                   │
│ ▶ Episode 79: Corticyte  ░░░░░░░░░░░░░░░░░░░░░░░░░░░  2:57 / 4:00:00 ││   nothing scheduled · t on a jingle: after this track, in N min, at HH:MM                      │
│                                                                      ││                                                                                                │
│ nothing scheduled · j studio, then t to schedule or enter to air now ││ JINGLES (4)  newest first · library last                                                       │
│ music back                                                           ││ ▸ breaking   fx-001-breaking                                            voiced 0:10            │
```

NOW rows only below. fx-001, short title, does not move:
```
│  JINGLE · BREAKING · 0:08 / 0:10  █████████████████████████░░░░░░░░░ │
│ Breaking: the build is green                                         │
```

fx-002, long title, three captures 1 s apart (it rolls and loops with "  ·  "):
```
│  JINGLE · ROUNDUP · 0:02 / 0:15  █████░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░ │
│ equests merged this morning, a flaky test fixed, Добрый вечер from t │
│  JINGLE · ROUNDUP · 0:03 / 0:15  ███████░░░░░░░░░░░░░░░░░░░░░░░░░░░░ │
│ erged this morning, a flaky test fixed, Добрый вечер from the blog   │
│  JINGLE · ROUNDUP · 0:04 / 0:15  █████████░░░░░░░░░░░░░░░░░░░░░░░░░░ │
│ is morning, a flaky test fixed, Добрый вечер from the blog 📻  ·  Ro │
```

## Real screen (same run, window resized to 80x30)

```
╔══════════════════════════════════════════════════════════════════════════════╗
║                              SAMURAI RADIO  AUTO                             ║
║                                                                              ║
║  NOW PLAYING · music for programming   #79 · 2nd newest of 80                ║
║   JINGLE · ROUNDUP · 0:13 / 0:15  ███████████████████████████████████░░░░░░  ║
║  d-up: three pull requests merged this morning, a flaky test fixed, Добрый   ║
║                                                                              ║
║  state: PLAYING   vol 100                                                    ║
║                                                                              ║
║   ON AIR  roundup · fx-002-roundup · 1930s radio effect · music at 15 %      ║
```
```
╔══════════════════════════════════════════════════════════════════════════════╗
║                              SAMURAI RADIO  AUTO                             ║
║                                                                              ║
║  NOW PLAYING · music for programming   #79 · 2nd newest of 80                ║
║  ▶ Episode 79: Corticyte  █░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░  4:12 / 4:00:00  ║
║                                                                              ║
║                                                                              ║
║  state: PLAYING   vol 100                                                    ║
║                                                                              ║
║  static tail, music coming back                                              ║
```
fx-003, no title (its first words):
```
╔══════════════════════════════════════════════════════════════════════════════╗
║                              SAMURAI RADIO  AUTO                             ║
║                                                                              ║
║  NOW PLAYING · music for programming   #79 · 2nd newest of 80                ║
║   JINGLE · STATION ID · 0:01 / 0:02  ██████████████░░░░░░░░░░░░░░░░░░░░░░░░  ║
║  You're listening to Samurai Radio! ... Stay tuned!                          ║
║                                                                              ║
║  state: PLAYING   vol 100                                                    ║
║                                                                              ║
║   ON AIR  station_id · fx-003-station-id · music at 15 %                     ║
```

aired/ after the run: fx-001-breaking, fx-002-roundup, fx-003-station-id (all three as usual).

## Decisions needed

- **Writer:** fill the segment's `title` for every jingle (the contract already allows it: optional, at most 200
  characters, never read on air). The voice must copy it from the script to the segment. Until then, the player
  uses the jingle's title or the first words, which works today.
- The music's total in the capture (`4:00:00` for #79) comes from the feed cache. It was like this before ROLL.
