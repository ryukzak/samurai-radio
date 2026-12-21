# Player: checkpoint "Samurai-style default hosts: Kenta Ikazuchi and Kaede Yūgure"

Branch `track/host-names` (one cross-track branch). Nothing was pushed or merged. No demo (declined).

## What changed

- `src/cast.rs`: `Cast::builtin()` is `kenta` Kenta Ikazuchi (C, male) and `kaede` Kaede Yūgure (G,
  female). `get` / `canon` / `index` read the old ids `buster` / `viola` as the new ones (unless the
  user's cast defines them), so old day files and aired segments show "Kenta" / "Kaede";
  `[station] host = "viola"` reads as `kaede`.
- `src/slots.rs`: `H` reads a slot's old ids as the new ones and writes only new ids; the
  same-speaker hand-off check compares the mapped ids.
- `src/nowline.rs`: when the jingle label is too wide, the speaker shortens to the first word of the
  name ("Kenta, with Kaede") so the time stays whole.
- `src/schedule_view.rs`: speaker colours use `Cast::index` (old ids included). Doc comments renamed.
- Snapshot `tests/snapshots/ui-cast-170x60.txt` regenerated: "Kenta & Kaede", "Ken+Kae",
  "Kaede Yūgure · takes it from 09:45 (Kenta)". The macron is one column wide, rows stay aligned.

## How it was tested

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean; `cargo test`: lib 297 passed,
all integration binaries green. New: `old_default_ids_read_as_the_new_ones`,
`old_ids_in_the_day_file_show_and_swap_as_the_new_cast` (fixture day file with buster/viola: rows
show Kenta/Kaede, H writes kaede/kenta, validate.py passes), `a_long_name_shortens_to_its_first_word`.
