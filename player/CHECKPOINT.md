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
