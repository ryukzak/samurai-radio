# Player: checkpoint "a new jingle shows at once" (placeholders)

Branch `track/placeholder`, from master (the SCHEDULE of jingle slots). Only `player/` changed. Nothing was
pushed or merged. The user's ask: "On adding new jingle -- add it immediately as a placeholder."

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/placeholder/player && make demo-placeholder
```

Silent and offline, about 1.5 minutes, needs tmux. It runs the TUI-buffer tests for every way a jingle is
added. Then it runs the real station TUI in a detached tmux (`--ao null`, the stand-in writer and voice
worker, a throwaway `RADIO_HOME`), presses the keys, and prints the rows after each key.

## What was built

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

## How it was tested (real output)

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

## Decisions needed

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
