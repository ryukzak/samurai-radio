# Player: Buster's default voice is now C

Branch `track/buster-c-player`. Only `player/` changed. Nothing was pushed or merged.

## What changed

- `src/cast.rs`: the default cast (`Cast::builtin()`, used when config.toml has no `[station]`
  table) now gives Buster Hale voice **C** instead of B. Your blind round VM1 picked C
  (M4_seed2). Viola Brandt stays on **G**. Neither name changed.
- `default_cast_without_a_station_table` now checks that Buster is on C and Viola is on G.

## How it was tested

`cargo fmt --check` passes. `cargo clippy --all-targets -- -D warnings` passes. `cargo test`
passes: 296 unit tests and all integration tests, 0 failures. Tests use the stub voice; the real
voice model was not run.

## Notes and decisions

- The player has no voice-choice list in its settings or UI. A speaker's voice is only a letter
  in the cast, so there was nothing to add C to.
- `the_fixture_cast_reads` now expects `"C"` for Buster, to match
  `contracts/fixtures/config/cast.toml` on track/buster-c-contract (commit 2b9efd9). On this
  branch alone the fixture still says `"B"`, so that one test fails until the contracts branch
  is merged first. Tested with the contracts branch's fixture copied in: all tests pass (fixture
  restored afterwards, not committed).
- A config.toml with a `[station]` table that sets `voice = "B"` for Buster keeps B. Only the
  built-in default moved.
