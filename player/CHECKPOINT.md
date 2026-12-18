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

# Player: checkpoint ROLL, "the one position line, and the jingle's rolling headline"
# Player HOTFIX: a jingle still being voiced never stops the music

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
