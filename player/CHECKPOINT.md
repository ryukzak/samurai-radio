# Player: checkpoint R9 (the airing state machine; refactor only)

Branch `track/p-lane`, on top of R8 (`08aa0b7`). Only `player/` changed, and the behaviour is the same. The R0 net
is byte-identical: `git diff master -- tests/golden/air-test.jsonl tests/snapshots` is empty. A new airing trace
golden was recorded before the refactor started. No commit since has changed it.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/p-lane/player && make demo-r9
```

It is silent and offline and takes about 2 minutes. It prints:
- the file sizes;
- the trace golden's git log (one commit, the one before the refactor);
- the trace's 11 scenarios and 223 steps.

Then it runs the trace, the station tests, the real-mpv airing tests, the headless golden and the snapshots.

## What was built

| Commit | What |
|---|---|
| `e046238` | **Safety net first.** `src/station/trace.rs` drives the station through every airing path. Each step's outs, the airing phase and the hold line go into `tests/golden/station-trace.txt` (1714 lines). The end state of each scenario goes in too: the history, the schedule, `aired/` and the log. The scenarios are: auto with a failure and mpv exits on previews; auto with the break-in (seek while it rises, jingle seeks, settings changed on air, pause and resume on air, skip, a second skip, pause in the static tail, skip while ducking); air now with the break-in off and on (busy refusals, pause while ducking drops it, a timed row paused while ducking airs later); scheduled rows with duck changes and a quit on air, at 0 s and while ducking; between episodes off and on (two jingles, a text-only one, then Next mid-break); merge news (asap, then air now of the same jingle is `direct`, a quit requeues); the hotfix wait-and-air, manual and auto; restart fades and the paused restart. Also: a test that an old `player-history.json` (every item type, no `how`, each `how`) loads and writes back the same. |
| `5d01fe0` | The station tests move to `src/station/tests.rs` (no changes). |
| `03f7280` | **The data.** New `src/station/air.rs`: `How` (`AirNow`, `Scheduled`, `AfterTrack`, `Auto`, `Preview`) is serialized with the same names as before (`"air now"`, ...). `Past::Jingle.how` is `Option<How>`, read leniently, so an unknown value is None and does not break the file. `OnAir` carries `how`, `entry` and `asap`, and `between()` is `how == AfterTrack`. `Air::Airing` carries `row`, the schedule row taken off when it went on air, which a quit puts back. `End` is `Completed`, `Skipped` or `Failed(why)`; it replaces `finish(completed, error)` and the `"skipped"` magic string. `Break { next }` replaces `between_pending` + `held_music`. Gone from `Station`: `airing_entry`, `asap_on_air`, `between_pending`, `held_music`. |
| `a0cb149` | `tick()` is 15 lines. It calls `pause_when_faded`, `skip_fade_step`, then `next_phase`, which dispatches to `go_on_air` / `restored` / `idle` (and `idle` to `idle_scan`). |
| `b7ebfe3` | `finish()` is about 45 lines. It calls `report_aired` (aired/ or "could not air"), then `bring_music_back`, which calls `break_out` or `unduck`. `OnAir::aired_reason` gives `asap` / `scheduled` / `direct`. |
| `8552c0a` | The state machine (tick phases, air_due/between/now, scan, duck/break-in, preview, segment events, finish) moves to `src/station/airing.rs`. `cancel_ducking` moves out of `play_pause`. |

Sizes now: station.rs 1019 lines (was 3109 with tests), airing.rs 740, air.rs 184, tests.rs 1407, trace.rs 634.

## How it was tested

- `cargo test --locked`: every test passed. That is 216 lib tests (213 before, plus the trace and 2 history-file
  tests) and every integration test, including `golden_air`, `airing`, `break_in`, `e2e_restart_pty` (restart.json)
  and `mouse_pty`.
- The trace golden is unchanged since it was recorded on the old code. `git log` on the file shows one commit.
- `make ci`: the player part passed (fmt, clippy, build, test 144 s, deny). I stopped the run during the writer
  build. That build (mistralrs, release) pushed free disk down to the 12 GB floor, and writer/voice are not
  changed here. I deleted its partial `writer/target/release` (1.4 GB), so free disk is back to 14 GB.
- `make demo-g3`: PASS (18 checks). `make demo-e2e`: PASS (merge to news on the air in 34 s, reason asap).
- `cargo clippy --all-targets`: clean. `cargo fmt --check`: clean. Layering guard: passes.
- Not run: the tmux smoke run of `make radio`, because it would rebuild the writer in release. The screen
  snapshots cover the drawn screens.

## Behaviour notes

- **One intended difference, in an edge case.** The merge-news flag used to be a station field. If a merge-news
  duck was cancelled by a pause, the flag stayed set, and a later air now of the same jingle was logged with
  reason `asap`. The flag now belongs to the airing, so that case logs `direct`.
- **History files.** A `how` value this build does not know now loads as None. The old code kept the string.
  The player never wrote any value outside the five names.
- **Two older quirks, kept as they were (the trace pins them):**
  1. An end event from the segment mpv while the music is ducking or coming back drops the station to idle. It
     does not wait for the jingle or log "music back". The trace shows it in `auto-break-in` at 13700 ms: a stale
     `Ended` while ducking, then the jingle ducks again.
  2. In auto mode, a timed row for a jingle that is still being voiced can air twice. Once voiced, the 1 s
     `segments/` scan can pick it up as `auto` before the due check, and then the row airs it again as
     `scheduled`. The trace shows it in `hotfix-auto`. The existing hotfix test does not catch it, because its
     tick phase lets the due check win.

  Each is a small fix if you want it: in (1), finish only an `Airing` phase; in (2), skip a due row whose
  segment is already in `done`. Fixing either changes the trace golden, so I did not do it in a refactor.

## Decisions needed

- Fix the two quirks above in a follow-up? (Recommended: yes, as one small item. Each fix changes the trace on
  purpose.)
- No contract changes.
