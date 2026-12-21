# Voice track: checkpoint "Samurai-style default hosts: Kenta Ikazuchi and Kaede Yūgure"

Branch `track/host-names` (one cross-track branch). Nothing is pushed or merged. No demo renders and
no model run: stub voice only (you declined a demo).

## What changed

- `src/cast.rs`: the default cast is `kenta` (voice C, 1.08) and `kaede` (voice G, 1.0); voices and
  speeds unchanged. `find` / `canon`: the old ids `buster` / `viola` read as `kenta` / `kaede` unless the
  cast defines them.
- `src/render.rs`: `render_script` maps a script's old speaker ids before rendering, so an old script in
  the spool gets the right voice and speed and its segment carries only the new ids.
- `src/text.rs`: `normalize` folds Latin macron vowels ("Yūgure" -> "Yugure") before the TTS, a safety
  net; the writer already writes the plain spelling.
- `texts/cast/cast-kenta`, `cast-kaede`, `cast-dialogue` (ends "Over to you, Kaede-san!"), `vm_duet`, demo
  scripts, Makefile, `ref/README.md`, config help: new names. `texts/male-descriptions.md` (the VM1 round)
  stays as written, with a note.

## How it was tested

`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean; `cargo test`: 99 passed. New:
`legacy_ids_read_as_the_new_ones`, `macron_vowels_read_plain`,
`a_duet_with_the_old_ids_reads_as_the_new_cast` (fx-014 with buster/viola through the stub pipeline:
voices C,G,C,G, no notes, segment lines kenta/kaede, validate.py passes), and an old "viola" case in
`a_speaker_reads_in_their_own_voice_and_speed`.
