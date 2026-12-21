# Player: library jingles by name, in the station voice (C) first

Branch `track/library-c`. Changed `player/`, plus `voice/` and `integration/` in their own
commits. Nothing was pushed or merged.

## What changed

- `src/jingles.rs`: the player no longer hard-codes a library voice letter.
  - `STATION_VOICE = "C"` is the voice track's `voices::DEFAULT`. A library id is
    `lib-<name>-<voice>`.
  - The studio list shows **one row per jingle name**. It uses the station voice's take when one
    exists, otherwise the first other voice (sorted by file name). An old B-only library still
    works, and a B library next to a C library no longer shows each jingle twice.
  - `find_in` / `find`: a library key whose take is gone (`lib:lib-station-id-B` in a schedule
    entry or a slot's `library/lib-station-id-B`) finds the same jingle in another voice. This
    is used by airing, slotting, the timeline plan, slot migration and the studio's own `find`.
  - `library_audio(dir, name)`: the station voice's wav, otherwise any voice's.
    `render-break` (`src/main.rs`) now uses it for `news-flash` instead of `lib-news-flash-B`.
  - Voice suffix parsing is stricter: 1-2 characters, starting with an upper-case letter. Before,
    `fx-003-station-id` was titled `fx-003-station`, because `id` was taken for a voice. The
    golden airing trace (`tests/golden/station-trace.txt`) was updated for that title. The diff
    is 16 lines, all `fx-003-station` -> `fx-003-station-id`.

## How it was tested

- `cargo fmt --check` passes. `cargo clippy --all-targets -- -D warnings` passes.
- `cargo test` passes: 339 tests, 0 failures (300 unit tests plus the integration tests).
- New tests, using the stub voice and the fixture audio:
  - `library_ids_split_into_name_and_voice`
  - `the_library_lists_each_jingle_once_in_the_station_voice_else_another`: with B only, B is
    listed. When C, A and D takes are added, C wins for station-id and B stays for weather. There
    is no duplicate. The old B key resolves to C. After B is removed, weather falls back to D.
  - `library_audio_prefers_the_station_voice`
  - `slots::tests::a_slot_of_an_old_library_take_finds_the_station_voice_take`
- The real library at `~/.samurai-radio/segments/library` is now C only. The B files were moved
  to `segments/library-old-B/`.

## Notes and decisions

- `STATION_VOICE` is a constant that mirrors `voices::DEFAULT`, because tracks may not import
  each other's code. If the station default changes again, change both. The player does not read
  `[voice] voice` from config.toml, so a user who sets the voice there still sees C takes first
  when they exist.
- "Aired N times" in the studio is counted by segment id. For the new C takes the count starts
  from zero, and the history of the B takes stays under their old ids.
