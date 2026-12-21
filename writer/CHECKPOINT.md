# Writer track: checkpoint "Samurai-style default hosts: Kenta Ikazuchi and Kaede Yūgure"

Branch `track/host-names` (one cross-track branch: writer, voice, player, contracts, docs). Nothing is
pushed or merged. No demo target: you declined a demo; no voice model was run.

## What changed

- `src/cast.rs`: the default cast is `kenta` Kenta Ikazuchi (male, voice C, speed 1.08, ru "Кента Икадзути",
  the excited grinning showman) and `kaede` Kaede Yūgure (female, voice G, ru "Каэдэ Югурэ", warm, husky,
  dry humor). The persona text adds "A samurai-style stage name on a 1930s-style radio show."
- **Spoken spelling**: `name` keeps the macron; every name the writer puts into a prompt or script goes
  through `spoken_name` ("Kaede Yugure"): persona, rundown block, duet prompt and templates, "X here.",
  ru/es hellos.
- **Honorific**: `cast::address` gives the hand-off template "over to Kaede-san" about one time in three
  (fixed per target slot id); the persona block lets the model do the same "not every time". Only the
  built-in hosts get it.
- **Old ids** (`LEGACY_IDS`: buster -> kenta, viola -> kaede): `Station::speaker` / `canon` read them
  (unless the user's cast defines them); `[station] host = "viola"` is stored as `kaede`; the assignment
  pass (`speakers::canon_ids`, every `plan`) rewrites old ids in a day file (slot speaker/cohost, program
  and daypart host); `--keep-text` reads an old script's line speakers as the new ids.
- The rundown prompt's name column is 16 wide (was 14: "Kenta Ikazuchi" ran into the state word).
- Goldens renamed (`persona-kenta`, `phrases-kaede-ru`, ...), demo script and Makefile comments, settings help.

## How it was tested

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean; `cargo test`: lib 176 passed
(2 ignored), `tests/cast.rs` 15 passed, every other test binary green. New tests:
`legacy_ids_are_aliases`, `honorific_now_and_then`, `spoken_names_are_plain`,
`legacy_ids_in_a_day_file_become_the_new_ids`; `claude_words_keep_the_handoff_and_persona` checks the
prompt has no "ū". `make ci` at the root: see the branch report.

## Decisions

- Spoken spelling "Kaede Yugure" (no macron) everywhere the TTS reads; "Yūgure" on screen only.
