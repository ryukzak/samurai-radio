# Player: checkpoint R6 (player layering, refactor only)

Branch `track/r6`, from master `31828bf`. Only `player/` changed. The behaviour is the same. The R0 net is
byte-identical: the headless air-test golden (`tests/golden/air-test.jsonl`) and the screen snapshots
(`tests/snapshots/ui-80x24.txt`, `ui-170x60.txt`) have no diff against master.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/r6 && make demo-r6
```

It is silent and offline and takes about 1 minute. It prints the module cycles, which modules use `crate::tui`, and
the views that draw from state. Then it runs the golden and snapshot tests and checks that their files match master.

## What was built

- **`timefmt.rs`** holds all the time labels:
  - `clock` (was in `tui.rs`).
  - `minutes_text`, `relative`, `written`, `clock_time` (were in `timeline.rs`).
  - New `hm` / `hms`. They replace eight copies of `x.with_timezone(&Local).format("%H:%M[:%S]")` in kind,
    studio, station, timeline, studio_view and status.
- **`style.rs`** holds the shared looks:
  - `BOLD`, `dim()`, `red()`. Before, each of 4 views defined its own.
  - `on_air()`: the white-on-red lamp, which was written out 4 times.
  - `state_color` and `fit`.
- **Run loop out of `tui.rs`:**
  - `event_loop.rs`: `run()`, the poll ticks, the resume-point save and the config watch.
  - `tui.rs` (47 lines): only the terminal plumbing. That is mouse capture, the panic hook and SIGTERM/SIGHUP.
  - `compact_view.rs`: the compact screen. That is `draw`, `now_line`, `air_line`, `draw_list`, `next_text` and
    `list_fits_from`.
  - `keys.rs`: `key_of` and `form_key_of`.
  - `SAVE_EVERY` moved to `state.rs`.
  - `news_repo(&str)` moved to `home.rs`.
  - `main.rs` calls `event_loop::run`.
- **No file reads while drawing:**
  - `status.rs` has `VoiceWorker` (moved from studio.rs) and `worker_line` / `update_line` (moved from
    studio_view.rs). It also has `Status`, which holds the STATION panel's lines.
  - The event loop calls `ui.sense(&home)` once per tick, before `draw`.
  - `Studio::tick` reads the voice worker once into `Studio::worker`. This happens at the same point where
    `watch_worker` used to read it.
  - `voice_queue`, `progress` and the timeline read that field. `studio_view::View` carries `status: &Status`, not
    `home`, and `Ui::draw(f)` no longer takes a home.
  - The ui test rig's `draw` does the same sensing first, so the tests see what the loop sees.
  - One file is still read live: `Studio::voice_worker()` for the "wrote X: in the voice queue" note on a write.
    That is an action, not drawing.
- **Module cycles broken:**
  - Before, there was one cycle of 16 modules (app, asap, deck, form, mouse, nowline, player_settings, restart,
    settings_view, station, studio, studio_view, timeline, tui, ui, voicing), plus config↔settings.
  - Now only restart↔station is left (see decision 1).
  - The moves that broke them: `settings::Config` + `config_path` → `config.rs`; `AGE_RELATIVE_HOURS` →
    `player_settings`; `fit` → `style`; `next_text` → `compact_view`; `VoiceWorker` → `status`; `clock` → `timefmt`.
- **`tests/layering.rs`**: a new guard for R7-R9. It parses `src/*.rs` (non-test code) and checks three things:
  - The import graph has no cycles except the known one.
  - Only `event_loop` uses `crate::tui`.
  - No view module (compact_view, studio_view, settings_view, nowline, style, timefmt) reads files.

## How it was tested (real output)

```
$ make demo-r6
== layering: module cycles, who uses crate::tui, screens read no files
cycle: restart <-> station
crate::tui is used by: ["event_loop"]
views draw from state: ["compact_view", "studio_view", "settings_view", "nowline", "style", "timefmt"]
test result: ok. 3 passed; 0 failed; ...
== R0 net: headless air-test golden + TUI snapshots (unchanged)
test result: ok. 1 passed; 0 failed; ... (golden_air, 44 s)
test result: ok. 1 passed; 0 failed; ... 191 filtered out (screen_snapshots)
goldens and snapshots: byte-identical to master
```

- `ci/run.sh player`: fmt, clippy `-D warnings`, build, test (all targets, 192 lib tests as before) and deny all
  PASS.
- `ci/run.sh integration`: g3 PASS (16 s), e2e PASS (67 s), with the stub voice.
- The pty tests exercise the moved event loop on a real terminal. These are `mouse_pty` and `e2e_restart_pty`
  (SIGTERM, restart exit 75). Both pass.

## Decisions needed

1. **restart↔station cycle.** `station.rs` uses `restart::short` and `restart::BANNER_FOR`, and `restart::begin`
   drives the `Station`. The plan lists restart.rs as "left alone", so I did not touch it. A small fix would move
   `BANNER_FOR` and `short` into `station.rs` and have restart.rs re-export them. Say if you want that (a 2-line
   change in restart.rs). Then `KNOWN_CYCLES` in `tests/layering.rs` becomes empty.
2. No contract change.
