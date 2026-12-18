# Voice track: checkpoint V2 "voice worker + settings" (all Rust)

Branch `track/voice`, 4 commits on top of master (`541b881`, `6c9b1ac`, `1f48710`, `edf607a`, plus this report).
**Result:** scripts in `$RADIO_HOME/scripts/` now turn into contract-valid segments in
`$RADIO_HOME/segments/`. Rendering uses station voice B and the stings, pauses and tempo from the
jingles you approved. The voice worker runs on its own, writes its status file and stops cleanly on
SIGTERM/SIGINT. The TTS runtime has not changed (TrevorS/qwen3-tts-rs @711ceee).

## 1. What was built

- **Station reference committed** (`voice/ref/`). `station-B.wav` + `.txt` is the station voice
  (spike take `V1_seed2`, blind letter B). `station-D.wav` + `.txt` is the alternative (`V1_seed1`).
  Both are 24 kHz mono and 430–510 KB each. The transcript is `texts/s1_ident.txt`, and
  `ref/README.md` records where each file came from. Production no longer reads anything in `spike/`.
- **`radio-voice render SCRIPT.json --out-dir DIR`** writes `DIR/<id>.segment.json` + `DIR/<id>.wav`.
  It is a Rust port of `integration/lib_audio.sh`:
  1. ICL clone in the station voice: 0.6B Base, `--split sentence`, seed 7.
  2. Layout: intro silence, then the sting for the kind + a 0.35 s gap, then the voice, then
     [0.35 s gap + closing sting], then outro silence. `breaking` gets the flash and a closing chime.
     `station_id` and `roundup` get the chime. `aside` gets no sting. With `stings = false` no kind
     gets one.
  3. One ffmpeg pass: `atempo=<speed>`, then either loudnorm alone or the full am_1930s chain
     (`bake_effect`), then 44.1 kHz mono s16 WAV.
     - `bake_effect = false` (the default) writes dry audio and sets `"effect": "am_1930s"`.
     - `bake_effect = true` bakes the chain (loudnorm at the configured target) and leaves `effect` out.
  4. Integrated loudness is measured with ffmpeg `ebur128` and written to `loudness_lufs`.

  Intro and outro silences are stretched by `speed` before the tempo stage, so they come out at the
  set length. Sentence pauses use the `sentence_pause` setting: after `...` a pause is 0.23 s longer,
  and at a blank line it is 0.48 s longer. Audio is written first and the segment JSON last, both as
  `.tmp` + rename. An expired script is logged and skipped, and nothing is written for it.
- **Stings in Rust** (`src/stings.rs`), synthesised sample by sample, no ffmpeg:
  - The chime is the ascending D-major arpeggio D4 F#4 A4 D5, 180 ms apart, with an exp(−3.2t)
    decay, 1.74 s long.
  - The flash is a 1 kHz telegraph pattern, 1.6 s long.

  A unit test checks that their peak and RMS match the ffmpeg originals from `lib_audio.sh` (measured
  with `astats`). The originals are chime −18.36 / −31.24 dB and flash −27.18 / −34.77 dB. The Rust
  chime is within 0.32 dB, because ffmpeg evaluates the decay once per frame.
- **`radio-voice watch`** is the long-running worker. Each cycle (default every 2 s, `--poll-ms`):
  - it re-reads `config/voice.toml` if it changed and scans `scripts/*.script.json`;
  - it skips any script that already has `segments/<id>.segment.json` or `aired/<id>.aired.json`;
  - it never renders an expired script (logged once) and logs an invalid one once;
  - it renders the best remaining script: highest priority first, then the oldest `created_at`,
    then id. It rescans after every render, so a breaking script that arrives mid-render goes next.

  The model and the clone prompts (one per voice) stay loaded between renders. A failed render is
  logged and skipped until its script file changes. `--exit-when-idle` is for demos and tests.
- **Shutdown.** On SIGTERM/SIGINT/SIGHUP a guard thread kills any running ffmpeg, removes the
  current script's `.tmp` files and writes status `"stopped"`. `watch` then exits with 0, and
  `render`/`preview` exit with 128+signal and write nothing.
- **Settings.**
  - `radio-voice settings --schema` prints the settings v1 descriptor (`track: voice`,
    `preview: ["radio-voice","preview"]`). It has eight settings, all `live: false`: `voice` (choice
    B|D), `speed`, `intro_silence`, `outro_silence`, `sentence_pause`, `loudness_lufs`, `stings`
    (bool) and `bake_effect` (bool).
  - `radio-voice settings` with no flag prints the settings currently in effect.
  - `config/voice.toml` follows the contract: unknown keys are ignored, missing keys take the
    default, out-of-range numbers are clamped, and bad values are logged and fall back to the default.
  - **`radio-voice preview [--text ...]`** renders one short station-ID line with the current
    settings, then prints the WAV path (`$RADIO_HOME/cache/voice/preview/preview.wav`).
- **Status.** `$RADIO_HOME/status/voice.status.json` (status v1) is rewritten on every state change
  and every 10 s.
  - States: `starting` / `idle` / `working` / `error` (model load failed) / `stopped`.
  - Message: e.g. `rendering fx-002-roundup (7 s), 0 queued`.
  - `current`: the id being rendered.
  - `counters`: `queue`, `rendered_today` (taken from today's segment files at start, reset at local
    midnight), `failed_today` and `last_render_s`.
  - `stopped` is final, so the render loop cannot overwrite it while the process exits.
- **Build.** `build.rs` sets `cfg(models_absent)` when the 0.6B weights are missing, which marks the
  real-model test `#[ignore]`. Paths can be overridden with `RADIO_VOICE_MODELS` and `RADIO_VOICE_REF`.
- **Make targets.** `make test`, `make demo-v2` and `make preview` (all in `voice/`; `demo-v2` also
  works from the repo root).

## 2. How it was tested (real output)

`make test`: 43 unit tests, no model (the last one runs ffmpeg), plus 1 real-model integration test:
```
running 43 tests
test audio::tests::cosine_basics ... ok
...
test config::tests::values_are_read_clamped_and_bad_ones_reported ... ok
test config::tests::descriptor_has_every_key_with_its_default_and_is_not_live ... ok
test config::tests::unknown_voice_and_broken_toml_fall_back ... ok
test config::tests::watched_reloads_on_change ... ok
test radio::tests::loudness_target_replaces_only_the_loudnorm_level ... ok
test render::tests::dry_graph_has_tempo_and_loudness_only ... ok
test render::tests::parses_ebur128_summary ... ok
test script::tests::rejects_bad_ids_and_empty_text ... ok
test script::tests::expiry ... ok
test script::tests::segment_serializes_effect_only_when_set ... ok
test script::tests::ties_break_by_age_then_id ... ok
test script::tests::every_fixture_script_parses ... ok
test script::tests::plan_orders_by_priority_and_skips_expired_done_and_invalid ... ok
test status::tests::json_shape_per_state ... ok
test stings::tests::assemble_lengths ... ok
test stings::tests::chime_shape ... ok
test stings::tests::flash_pattern ... ok
test stings::tests::sting_selection_by_kind ... ok
test stings::tests::levels_match_the_ffmpeg_originals ... ok
test text::tests::scale_pause_keeps_extra_length ... ok
...
test render::tests::finish_writes_a_dry_or_baked_segment ... ok
test result: ok. 43 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.38s
running 1 test
test renders_station_id_fixture_with_the_real_model ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 9.44s
```

- The integration test renders `fx-003-station-id` with the real model, checks every segment field
  and the loudness (±1.5 LU), checks that no `.tmp` files are left and runs
  `contracts/validate.py` on the output.
- `finish_writes_a_dry_or_baked_segment` runs the whole post-model pipeline through ffmpeg with a
  synthetic voice, in both dry and baked mode.
- Without weights (`RADIO_VOICE_MODELS=/nonexistent`) the test prints:
  `test renders_station_id_fixture_with_the_real_model ... ignored, Qwen3-TTS 0.6B Base not in voice/models (make models-base)`.

`SILENT=1 make demo-v2` from the repo root took 1:52 wall and exited with rc 0:
```
id:fx-001-breaking kind:breaking priority:90 expires_at:2030-01-01T00:00:00Z
id:fx-002-roundup kind:roundup priority:50 expires_at:2030-01-01T00:00:00Z
id:fx-004-expired kind:aside priority:10 expires_at:2020-01-01T00:00:00Z
id:fx-005-git-merge kind:breaking priority:80 expires_at:2030-01-01T00:00:00Z
13:01:13 voice: model 0.6b-base loaded in 1.5 s
13:01:13 voice: config: Config { voice: "B", speed: 1.05, intro_silence: 0.4, outro_silence: 0.6, sentence_pause: 0.22, stings: true, loudness_lufs: -16.0, bake_effect: false }
13:01:13 voice: skip fx-004-expired: expired, never rendered
13:01:13 voice: render fx-001-breaking (kind breaking, priority 90, voice B, 2 queued after it)
13:01:37 voice: wrote .../segments/fx-001-breaking.segment.json (16.3 s audio, -16.2 LUFS, effect am_1930s) in 24.7 s
13:01:37 voice: render fx-005-git-merge (kind breaking, priority 80, voice B, 1 queued after it)
13:01:56 voice: wrote .../segments/fx-005-git-merge.segment.json (13.5 s audio, -16.4 LUFS, effect am_1930s) in 18.6 s
13:01:56 voice: render fx-002-roundup (kind roundup, priority 50, voice B, 0 queued after it)
13:02:28 voice: wrote .../segments/fx-002-roundup.segment.json (19.9 s audio, -16.4 LUFS, effect am_1930s) in 32.1 s
13:02:28 voice: queue empty, exiting
== segments/:  fx-001-breaking.{segment.json,wav}  fx-002-roundup.{...}  fx-005-git-merge.{...}
== fx-004 (expired): no fx-004 segment: OK
== status: {"counters":{"failed_today":0,"last_render_s":32.1,"queue":0,"rendered_today":3},
            "message":"queue empty, exited (--exit-when-idle)","state":"stopped","track":"voice",...}
== contracts/validate.py (dev tool): 9 files checked, 0 errors
```
The demo then plays `fx-001-breaking.wav` dry, and then the same file through `radio-voice radio`
as a rough idea of the on-air sound. The 100 ms RMS envelope of `fx-001-breaking.wav` has the
expected shape: 0.4 s of silence, the flash (3 dots, a pause, 4 dots, about −28 dB), a gap, the
voice (−12 to −17 dB), a gap, a decaying chime and 0.6 s of silence.

Live worker checks, run by hand on a temp `RADIO_HOME`:
- **Idle status:** `"state":"idle","message":"watching scripts/, 0 rendered today"`.
- **Config reload with the worker running:** I wrote `voice = "D"`, `bake_effect = true`,
  `stings = false` and `speed = 1.0`. The log showed `config reloaded ... voice: "D" ... bake_effect: true`.
  The next render used voice D and baked the chain, and its segment JSON has no `effect` key
  (4.2 s, −15.6 LUFS).
- **SIGTERM mid-render** (`fx-002-roundup`, 8 s into a render): the worker exited with rc 0. The
  status file says `"state":"stopped","message":"stopped by signal 15"`, the log says
  `stopped (abandoned fx-002-roundup)`, and no `.tmp`, worker or ffmpeg was left behind.
- **Restart:** `fx-003` already had a segment and was not rendered again. `fx-002` was rendered.
- **Failure:** with `RADIO_VOICE_REF=/nonexistent` the log says
  `FAILED fx-003-station-id: reading /nonexistent/station-B.txt ... (skipped until the script changes)`,
  the counter shows `failed_today: 1` and the worker went on. An invalid
  `bad.script.json` was logged once as `skip invalid script`.
- **`render` on `fx-004-expired`:** the log says `skip fx-004-expired: expired at 2020-01-01T00:00:00Z, not rendered`,
  the exit code is 0 and no files were written. **SIGINT during `render`:** rc 130, the log says
  `interrupted by signal 2; nothing written`, and the output folder is empty.
- **`preview`:** it printed `.../cache/voice/preview/preview.wav` in 12.3 s wall, model load included.

Speed: about 1.5× the audio length. For example, 16.3 s of audio took 24.7 s, and the model loads in
about 1.5 s when shaders are warm.

## 3. Try it

```sh
cd voice
make test                       # 43 unit + 1 real-model test, silent
make demo-v2                    # worker on a temp RADIO_HOME, then plays fx-001 (SILENT=1 for mpv --ao=null)
make preview                    # one line with $RADIO_HOME/config/voice.toml, played
./target/release/radio-voice settings --schema
./target/release/radio-voice render ../contracts/fixtures/scripts/fx-001-breaking.script.json --out-dir /tmp/seg
RADIO_HOME=~/.samurai-radio ./target/release/radio-voice watch      # the real worker (Ctrl-C to stop)
```

## 4. Known limitations

- **I could not listen.** Voice quality and how the stings balance against the voice are checked
  only by levels and envelopes. Renders are deterministic (seed 7), so a line in voice B should
  sound like the `make jingle` output you liked. It will not be bit-identical: the silences are new,
  the chime is 1.74 s long, and loudnorm in dry mode replaces the radio chain.
- **Dry mode leaves the stings quiet.** They are about 12 dB below the speech: the level ratio is
  the original one, but the original then went through the chain's compressor, which lifted them.
  If the player's live chain has no compressor, the stings will sound quieter than before. See decision 3.
- **Polling, not filesystem events.** The worker scans every 2 s, so a new script waits up to 2 s
  plus the current render. The model call cannot be interrupted, so a signal stops the process from
  the guard thread rather than between sentences.
- **Memory.** `preview` loads its own copy of the model, so running it alongside a busy `watch`
  needs another 4–5 GB.
- **Paths are baked in at build time.** The binary finds `voice/models` and `voice/ref` through
  the build path (`CARGO_MANIFEST_DIR`), so a moved binary needs `RADIO_VOICE_MODELS` and
  `RADIO_VOICE_REF` set.
- **WAV output, not m4a.** That is about 88 KB/s, so a 20 s jingle is about 1.7 MB. Nobody deletes
  aired segments yet.
- **Defaults differ from the contract fixture.** `speed` is 1.05 and `sentence_pause` is 0.22 s,
  the values of the jingles you liked. The sample in `contracts/fixtures/settings/voice.settings.json`
  uses 1.08 and 0.25. The descriptor also adds `voice`, `loudness_lufs` and `bake_effect`. Treat
  the fixture as a sample: the TUI must read the descriptor from `settings --schema`.

## 5. Decisions needed from you

1. **Runtime license (not switched in this milestone, as asked).** We still use
   TrevorS/qwen3-tts-rs, whose MIT license appears only in its Cargo.toml (the repo has no LICENSE
   file). The option is the `qwen_tts` crate on crates.io (danielclough; MIT OR Apache-2.0 with a
   LICENSE file). Its Metal build works here, but its quality and speed are untested. Switching
   touches only `src/tts.rs` (about half a day, plus a listening check). Keep, or switch in V3?
2. **Integration stand-in.** `integration/lib_audio.sh` could now call
   `radio-voice render`, or rely on `radio-voice watch`, instead of chaining `clone` + ffmpeg
   itself. Its jingle library could be rendered the same way. That file belongs to the
   orchestrator, so I did not touch it.
3. **Sting level in dry mode.** Keep the original ratio (stings about 12 dB under the voice), or
   lift the stings by about 6–8 dB when `bake_effect = false`?
4. **Preview sound.** Right now the preview follows `bake_effect`, so by default it is dry speech with no
   radio sound. Should the preview always bake the am_1930s chain? Or should the TUI apply its
   live effect when it plays a preview?
5. **Cleanup and disk.** Who deletes old segments after they air: the player, or a voice
   janitor? Should segments be m4a (smaller, but needs an AAC encode step)? The 1.7B
   VoiceDesign weights (3.8 GB) are still on disk, untouched as instructed. Production uses only
   the 0.6B Base model and the tokenizer.
6. **Contract nit (proposal, `contracts/` untouched).** The description inside
   `status.v1.schema.json` says `status/<track>.json`, but the README and `validate.py` use
   `<track>.status.json`. I write `status/voice.status.json`.
