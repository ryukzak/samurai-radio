# Player: checkpoint ROLL, "the one position line, and the jingle's rolling headline"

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
