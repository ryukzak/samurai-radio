# R0 + R1: safety net and flake fixes

Branch `track/r0` (worktree `~/src/samurai-radio-wt/r0`), from master f4f321a. Not pushed, not merged.
Cross-cutting (player, writer, integration, ci, .github, Makefile), as the refactor plan's R0/R1 items.
No product behaviour change (two small test seams in the writer, below).

Try it:

```sh
cd ~/src/samurai-radio-wt/r0 && make demo-r0     # goldens, snapshots, the de-flaked tests, g3 + e2e (~3 min, silent)
cd ~/src/samurai-radio-wt/r0 && make ci          # everything, now with g3 + e2e
```

## What was built

### R0: the safety net (refactors must keep these byte-identical)

- **Player headless golden**: `player/tests/golden_air.rs` runs `--headless --air-test --ao null`
  (the `make demo-p3-headless` run, on the lavfi tone, in an empty HOME) and compares its JSON lines
  with `player/tests/golden/air-test.jsonl`. Left out: `t`, pids, positions, and the events whose
  count is timing (position, volume ramp steps, duration, loading, buffering, playing, paused).
  Everything else is exact: settings saved, the effect graph and every live filter command with
  mpv's verdict, duck/on_air/aired/unduck per segment, fades, the summary.
- **TUI buffer snapshots**: `ui::tests::screen_snapshots_at_80x24_and_170x60` renders the studio rig
  (two schedule rows, a hand-written jingle, the library) into `player/tests/snapshots/ui-80x24.txt`
  and `ui-170x60.txt`. Masked: digits of clock times (`##:##`) and the date-time stamp in ids.
- **Writer goldens** (`writer/tests/golden.rs`; 14 prompt files and 12 offline-script files in
  `writer/tests/golden/`):
  - `prompts/<case>.txt`: each generator runs online against a stub `claude` that logs its whole
    argv per call (prompt, system prompt, CLI flags): routine intro/closing/station-id/time-check/
    weather, retro day/week, git-news singles, merge news roundup and singles (`--since-commit`),
    calendar reminder, polish, the desk's `git-news --from`, regenerate.
  - `offline/<case>.txt`: the same generators with `--offline`: the scripts they write.
  - Fixed clocks and repos everywhere (the W3 fixture, a git-news repo dated against a fixed time,
    a fake calendar anchored at a fixed time, TZ=UTC). Masked only: the temp dir, `created_at`
    (real clock), polish's "it is now ..." (polish has no `--now`), and `expires_at` for
    weather/retro (it follows the real clock there).
  - `UPDATE_GOLDEN=1` / `UPDATE_SNAPSHOTS=1` rewrite them (only for an intended, reviewed change).
- **g3 + e2e in CI**: `ci/run.sh integration` (`make ci-integration`; part of `make ci`) and a new
  macOS job `integration (g3, e2e)` in `.github/workflows/ci.yml` (in `CI ok`'s needs). e2e uses
  the checkout's own writer there (`E2E_WRITER`), not the main checkout's.
- **Toolchain pinned**: `rust-toolchain.toml` (1.100.1, rustfmt + clippy); every workflow
  installs the same version (`dtolnay/rust-toolchain@master`, `toolchain: "1.100.1"`);
  `ci/hygiene.sh` check 6 fails when they disagree.

### R1: flake fixes

- **Shared helpers**: `player/tests/common/mod.rs` (poll-until `wait_until`/`poll_for`,
  `silent_wav` (was 3 copies), the pty `Tui` (was 2 copies) with a small VT screen model and
  `Tui::wait_screen`) and `writer/tests/common/mod.rs` (`wait_until`/`wait_for`, `git`, `out_dir`,
  `script`).
- **Player pty tests**: no fixed sleeps. They wait for what the screen shows: `PLAYING` before the
  restart request or SIGTERM, `PAUSED` after space. Byte matching cannot do this (ratatui sends
  only changed cells: LOADING -> PLAYING sends "P", "L", "Y"), hence the screen model.
  **The SIGTERM test requires `state/player-history.json` again**, deterministically: the history
  is written on quit once the music played, and the test now waits for PLAYING first.
- **Player p3 air test (CI-5)**: it required the first volume line after `on_air` to be the duck
  level; on a loaded machine the last ramp step comes before or after `on_air`. It now checks the
  level in force under the voice (the last volume line from duck to unduck is 53.13, none below).
- **Writer w3 no-gh**: `RADIO_WRITER_GH` now covers every gh call (sources, `gh.rs`, `weather.rs`,
  `people.rs`); the w3 tests set it to their stub, so removing the stub means "gh not installed"
  whatever gh the machine has. **The exact assertion `"gh not installed"` is back.**
- **Writer set_var race**: `llm.rs`'s unit test passes the binary instead of calling `set_var` (it
  raced every other unit test's process spawns); the phrase test that must set
  `RADIO_WRITER_CLAUDE` moved to its own binary (`tests/llm_phrase.rs`), alone so nothing spawns
  beside it.
- **Writer cal.rs**: the three fixed sleeps ("three more polls", 2 s, 2 s) are now
  `two_more_polls`: a far meeting is added then removed, and the status line's "N meeting(s) ahead,
  M reminder(s) written" proves each complete poll (and that no duplicate was written).
- **Writer t3b reload**: `took <= 1300 ms` is gone; the first poll after the watch's own throttle
  period must see the edit (a deterministic "within a second").
- **Writer watch.rs**: the 500 ms after a config edit is now a wait for the logged reload (the
  config is written aside and renamed first).
- **g3_test.sh**: four fixed sleeps removed (each sat after a point where the outcome is already
  decided: news is decided before the player starts, the error status is written after the
  no-restart decision, the second station has already exited); the kill -9 check polls for
  "exactly one player and one voice"; poll bounds raised (60 s station stop, 15 s leftovers).
- **e2e_merge_news.sh**: `sleep 4` is now "wait until the music position reaches 4 s".
- **W3 fixture portability** (`writer/tests/data/w3/make_fixture.sh`): `VAR=x g commit` (g a shell
  function) keeps VAR afterwards under bash (macOS `/bin/sh`) but not under dash (Linux): on macOS
  Bob authored every later commit, so the fixture repo (and its hashes) differed per OS. Found by
  running the new goldens on Linux; Bob's commits now call git directly.

### Test seams in the writer (no behaviour change for users)

- `git-news --now <RFC 3339>` (hidden) now works without `--from` too (it was `requires = "from"`).
- `$RADIO_WRITER_GH` is honoured by every gh call (it was only the W3 sources).

## How it was tested (real output)

- `make ci`: `failed: 0, skipped: 0`, 24 checks, including `g3 PASS (17s)` and `e2e PASS (34s)`.
  Tests: player 222, writer 184 (+1 ignored), voice 72 (+2 ignored: no weights; the real voice
  model never ran).
- Stress: 20 rounds; each round runs at once the pty tests (5), p2 resume, p3 air, the air golden,
  the UI snapshots, writer cal/t3b/w3/llm/llm_phrase/watch/golden and g3, beside the full player
  and writer unit-test suites and 4 `yes` CPU burners:
  - run 1: 317/320 passed; all 3 failures were p3 air (CI-5, "15 % ducked"), fixed in 04d7e19;
  - run 2: 318/320; p3 air again, the other order of the same race, fixed in e103ccb;
  - run 3 (all fixes): 320/320. A verifier did not reproduce it: t3b
    concurrent_first_starts failed about 1 run in 6 (see run 4).
  - run 4, after the verifier's report: `cfgfile::unique_tmp` gets a per-process counter
    (macOS SystemTime is only microsecond-resolution, so two threads could share a tmp name and
    one hard_link failed with ENOENT). This round ran at 01:40-02:45 local time and found
    four tests that depend on the date or time of day (all predate R0 except the golden):
    writer golden retro (the period name follows the real clock: masked as `<PERIOD>`), t3c
    "yesterday" (26 h ago is two days back before 02:00: now yesterday at local noon), t3e
    retro day/week (the writer now runs in a fixed zone where it is mid-afternoon), and player
    jingle_ages_at_170_by_60 ("yesterday 20:50" is cut off at 170 columns). After these fixes:
    t3b alone 30/30; full writer and player suites in parallel **20/20 each, 0 failures**
    (01:55-02:43); `make ci` 0 failures.
- The goldens re-run a minute later (clock moved) and in parallel runs: identical.
- Linux (debian container; rustup auto-installed 1.100.1 from rust-toolchain.toml): writer golden,
  w3, cal, t3b, llm, llm_phrase, watch all pass, goldens byte-identical to macOS (after the W3
  fixture fix above; before it, 6 golden files differed).

## Decisions needed

1. Toolchain pin 1.100.1 (the Homebrew rust here). Bump `rust-toolchain.toml` and the workflows
   together; hygiene check 6 enforces it.
2. CI gets one more macOS job (integration). OK to keep it required in `CI ok`?
3. Midnight: the UI snapshot rig schedules "in 12 min" from the real clock; the timeline order
   could change if a run straddles midnight. Not seen; the injected clock of R8 removes it.
4. Not done here: the tmux smoke baseline of `make radio SILENT=1` (it starts the real voice
   worker, which must not run while the weights are re-downloaded).
