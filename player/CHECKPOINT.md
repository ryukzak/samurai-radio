# Player: checkpoint R8 (views and input split, injected clock; refactor only)

Branch `track/p-lane`, on top of R7 (`9dd2538`). Only `player/` changed. The behaviour is the same. The R0 net
is byte-identical: the headless air-test golden (`tests/golden/air-test.jsonl`) and the screen snapshots
(`tests/snapshots/ui-80x24.txt`, `ui-170x60.txt`) have no diff against master.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/p-lane/player && make demo-r8
```

It is silent and offline and takes about 1 minute. It prints the file sizes and shows the two snapshot screens
pinned at 00:30, 21:00 and noon ten days ago, each the same as at noon. Then it runs the ui event tests, the
timeline tests, the layering guard, the golden and the snapshots, and checks that the golden and snapshot files
match master.

## What was built

| Commit | What |
|---|---|
| `2bc4f8b` | The ui.rs tests moved to `src/ui/tests.rs` (ui.rs: 3485 lines to 1078). |
| `39cf10b` | `studio_view.rs` split into `studio_view/{dialogs,studio_panel,tests}.rs`. `clock.rs` added: the `Clock` trait, `SystemClock`, and `FixedClock` (with `today_at(h, m)`). `Ui` holds an `Arc<dyn Clock>`: `Ui::new` uses the system clock, and `Ui::with_clock` replaces it. Every `Utc::now()` / `Local::now()` in ui.rs now reads it. `compact_view::next_text` takes `now`. `compact_view::draw_at` takes the wall-clock time (`draw` keeps its signature). |
| `dbba401` | `draw_dialogs` calls one function per dialog: `draw_settings`, `draw_playlist`, and `draw_write` (built from `write_kind_line`, `draw_write_text` and `draw_write_help`). `draw_schedule` is built from `picker_choices` and `add_picker_hits`. The menu and the overlay stay as they were. `draw_studio` calls one function per part: `draw_schedule` (with `entry_when`), `draw_jingles` (with `jingles_title` and `jingle_line`), `draw_text` (with `jingle_text`), `draw_jobs` and `draw_buttons`. They share a `Panel` context. `draw_studio` takes the `View`, so it reads `view.local`, not `Local::now()`. |
| `fc1b31f` | `timeline::plan` moved to `timeline/plan.rs`. `plan` now calls `past_rows` / `aired_row`, `now_row` / `on_air_badge`, then `split_items` (timed, after this track, before a later episode). A `Planner` (rows, timed items, the next jingle) does the rest with `push_item`, `in_episode(Stretch)`, `next_episodes` and `leftovers`. The tests moved to `timeline/tests.rs`. |
| `dba9a8c` | ui keys moved to `ui/keys.rs`. Each dialog gets one key handler, returning `Step::{Done, Act, Next}`: `settings_key`, `menu_key`, `playlist_key`, `screen_key`, plus the editor and picker. The screen keys come from the `SCREEN_KEYS` table (`s`, `k`, `[` `]` `{` `}`, `a`). After that comes `station_key`, the player's own keys. ui clicks moved to `ui/click.rs`. `click` dispatches each target to one handler: `click_pane`, `click_timeline_row`, `click_studio_row`, `click_playlist_row`, `click_outside`, and so on. |
| `e1228aa` | The snapshot test runs on `FixedClock::today_at(12, 0)`. The studio rig (`studio_view::tests::rig_at`, `ui::tests::rig_at`) writes the script, schedules its entries and stamps "ready" at the clock's time. A new test, `snapshots_do_not_depend_on_the_wall_clock`, renders both screens pinned at 00:30, 21:00 and noon ten days ago, and checks that each is identical to noon. The layering guard (`tests/layering.rs`) also reads submodule files (`src/<m>/*.rs` except `tests.rs`) as part of their module. |
| `7d3379f` + this | `make demo-r8` and this report. |

Sizes now: ui.rs 442 (+ keys 326, click 480), studio_view.rs 685 (+ dialogs 343, studio_panel 529),
timeline.rs 227 (+ plan 564).

## How it was tested

- `cargo test --locked`: 246 passed, 0 failed. That is 213 lib tests (212 before, plus the new clock test) and
  every integration test, including `golden_air`, `layering` and the pty tests (`mouse_pty`, `e2e_restart_pty`).
- The snapshots are compared cell for cell (masked clock). `git diff master -- tests/golden tests/snapshots` is
  empty. The ui event tests (37), which inject keys and clicks into the drawn layout, all pass unchanged.
- `cargo clippy --all-targets`: clean. `cargo fmt --check`: clean.

## Notes

- The midnight issue from the CI checkpoint is fixed for the snapshot rig. It scheduled "in 12 min" from the
  real clock, so a run at 23:50 would show "at 00:02 tomorrow". It is pinned to noon now.
- The station and the studio still read the real clock internally: log stamps, `paused_since`, the aired
  window, `Studio::tick`. Injecting the clock there would touch `station.rs`, which is R9's file. The test rig
  sets the one log stamp the screen shows. Everything drawn goes through the `Clock` or the `View`, and the
  pinned-clock test proves it: a real-clock read on the screen would differ at the ten-days-ago pin.
- Monotonic `Instant`s (spinners, double-click, job ages) stay as they are. They are not wall-clock time.

## Decisions needed

None.
