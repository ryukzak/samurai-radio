# Writer track: checkpoint "Buster's default voice is C"

Branch `track/buster-c-writer`. Only `writer/` changes. Nothing is pushed or merged.
(The L4 checkpoint: `git show master:writer/CHECKPOINT.md`.)

## Why

In the blind male-voice round VM1 (`~/.samurai-radio/vm-blind-1`) the user picked letter C
(= `M4_seed2` per `.key.csv`; the old voice B was letter B). The voice track installs C as
station voice `voice/ref/station-C.wav` + `.txt`; the writer makes it Buster's default.

## What changed

- `src/cast.rs`: the default cast is Buster Hale **voice "C"** (was "B"), male, and
  Viola Brandt voice "G" (unchanged). Names are unchanged. The doc comment and the
  bad-voice error ("want a reference NAME like C or G") follow.
- Tests: `default_cast_and_call_default` now pins the defaults (`buster` = C, `viola` = G);
  `tests/cast.rs` `one_speaker_no_duets_no_handoffs` writes Buster with voice C.
  `every_spool_script_gets_a_speaker` no longer hardcodes a letter: it expects the voice the
  home's cast (the contracts fixture) gives the speaker, so it passes both before and after
  the contracts commit that moves the fixture to C (checked against
  `track/buster-c-contract`'s `cast.toml`: `tests/cast.rs` 15 passed).
- No writer-generated config template or comment lists voice choices (the settings help
  for `cast_emit` names only the hosts), so there was nothing else to update.

## How it was tested

`cargo fmt`, `cargo clippy --all-targets -- -D warnings` (clean), `cargo test`: all suites
pass (unit 172 passed, 2 ignored; every integration suite ok). Stub voice only; no voice
model runs.

## Decisions needed

- **Contract fixtures still say B** for buster: `contracts/fixtures/config/cast.toml`
  (`voice = "B"  # voice/ref/station-B.wav`), `config/cast.json`, and the pending
  `fx-013` / `fx-014` script and segment fixtures. The writer may not edit `contracts/`.
  `track/buster-c-contract` changes them to "C"; the writer tests follow the fixture
  either way.
- A user's existing `config.toml` with an explicit `[[station.speakers]] voice = "B"` keeps
  B; only configs relying on the default cast move to C.
- `llm_ab.sh` / the L3 A/B kit still render with station voice B: a closed experiment, left
  as it was.
