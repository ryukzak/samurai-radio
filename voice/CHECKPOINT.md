# VF: a female station voice (blind round) and a plan for mixing two voices

Branch `track/voice-f` (worktree `~/src/samurai-radio-wt/voice-f`), master merged in (3e73f3e).
Not pushed, not merged. The previous voice report (R11) is in git history.

Try it:

```sh
cd ~/src/samurai-radio-wt/voice-f/voice && make demo-vf     # plays the blind set (SILENT=1: no sound)
```

or directly, from anywhere:

```sh
mpv --no-video ~/.samurai-radio/vf-blind/all.wav          # six raw takes A..F, 1 s gaps
mpv --no-video ~/.samurai-radio/vf-blind/all_radio.wav    # the same six letters as they would air
mpv --no-video ~/.samurai-radio/vf-blind/ref_station-B_radio.wav   # male station voice B, same jingle
```

The blind set is in `~/.samurai-radio/vf-blind/`, outside the repo, so removing the worktree does not
delete it. `README.md` there lists the texts. `.key.csv` (letter -> description + seed) and
`.metrics.csv` are hidden; open them only after picking.

## 1. What was built

- **Three original descriptions** (`texts/f1.desc`..`f3.desc`, explained in
  `texts/female-descriptions.md`): F1 a warm, brisk news-reader (alto); F2 a bright variety-hour
  hostess (high-medium soprano); F3 a low, cool late-evening voice (contralto). They describe traits
  only: age, pitch, pace, texture, accent and period manner. They name no person, performer, show or
  character, and give no "sounds like" cue. The descriptions were checked again for this round.
- **`make spike-female`** (`scripts/spike_female.sh`) does four steps:
  1. **Design.** 3 descriptions x seeds 1, 2 make 6 takes (`radio-voice design`, 1.7B VoiceDesign).
     Each take reads `texts/vf_take.txt`: the male round's ident plus one short news line ("Word
     from the wire: the nightly build is green.").
  2. **Reference.** The clone model holds about 20 s of reference. A take of 15 s or less is the
     reference as it is, with the whole text as transcript. A longer take is cut at the pause after
     "folks!" (silencedetect, picking the pause nearest to where the ident should end) and keeps the
     ident as transcript. 3 of the 6 takes were cut. In each, the part left over is 3.3 to 4.4 s,
     which fits the news line.
  3. **On air.** Each reference becomes a temporary `station-T` voice. `radio-voice render` then voices
     fixture fx-007 (news) exactly as the station would: 0.6B Base clone, default `[voice]` settings,
     chime, speed 1.05, baked am_1930s, -16 LUFS. station-B reads the same jingle as the yardstick.
  4. **Blind set.** Letters are shuffled. Takes are padded to one length with a random 0.2 to 1.0 s
     lead, and the air tests are padded to one length too. The step also writes `all.wav`,
     `all_radio.wav`, README, `.key.csv` and `.metrics.csv`.
  Takes and references are kept in `~/.samurai-radio/vf-takes/`, with per-step logs in `logs/`.
  Re-running reuses them and makes a new shuffle.
- **`make listen-female` / `make demo-vf`**. demo-vf builds the set only if it is missing, so the
  letters stay put. Both honour `SILENT=1` (mpv `--ao=null`).
- **Ref scan (`src/voices.rs`)**. Every `station-<NAME>.wav` + `station-<NAME>.txt` pair in the
  reference folder (`voice/ref/`, or `$RADIO_VOICE_REF`) is a choice for `voice`. That holds for
  the TUI descriptor (`settings --schema`) and for `[voice] voice = "<NAME>"` in `config.toml`. B stays
  the default and is listed first. If the folder cannot be read, the choices fall back to B and D.
  To add the chosen female voice, copy its reference into `ref/` as `station-F1.wav` + `.txt`. No
  code change is needed.
- **Merge of master.** Master's `config.toml` `[voice]` reader is kept (`from_table` /
  `from_config_toml`, last-good values on error). `from_table` now takes its voice choices from the
  scan (`from_table_with` for tests). The `VOICES` constant is gone.
- **`examples/pitch.rs`**: a dev-only pitch estimate (NSDF / McLeod, 60 to 500 Hz) for the
  metrics. It is not part of the product. It reads exact pitch on synthetic 110, 220 and 300 Hz
  tones.

## 2. How it was tested (real output)

- `cargo test --release`: 81 unit tests plus 2 real-model tests pass. Among them:
  `voices::scan_finds_complete_pairs_default_first` (pairs only, bad names skipped, B first),
  `shipped_refs_are_found`, `config::dropped_in_reference_becomes_a_voice_choice` (F1 accepted, an
  unknown F2 is an error and keeps B), and the descriptor and comment tests.
  `cargo fmt --check` and `cargo clippy --release --all-targets -D warnings` are clean.
- End to end, the scan works at runtime: each air test used `[voice] voice = "T"` with only a
  dropped-in `station-T` pair. No render logged "not one of", and each output has its own pitch.
  `RADIO_VOICE_REF=<B, D + station-F1> radio-voice settings --schema` lists
  `"choices": ["B", "D", "F1"]`.
- Design speed on Metal: 14.5 to 17.7 s of audio in 26 to 33 s (RTF about 1.9), with a peak
  footprint of about 11.7 GB. Each air test took about 29 s (0.6B clone, three sentence chunks).

Per letter (from `.metrics.csv`, unpadded audio; ebur128 integrated loudness; pitch = median
[p10 to p90] over voiced frames):

| letter | take s | take LUFS | take pitch Hz | on-air s | on-air LUFS | on-air pitch Hz | ref |
|---|---|---|---|---|---|---|---|
| A | 14.5 | -16.9 | 391 [266-470] | 11.0 | -15.6 | 361 | whole |
| B | 17.7 | -15.3 | 205 [174-244] | 11.9 | -16.2 | 220 | cut 13.3 s |
| C | 14.6 | -15.7 | 337 [242-451] | 9.8 | -15.7 | 303 | whole |
| D | 15.0 | -16.4 | 222 [172-295] | 10.9 | -16.1 | 216 | whole |
| E | 16.7 | -20.7 | 213 [163-281] | 10.9 | -16.6 | 233 | cut 13.4 s |
| F | 15.6 | -17.9 | 228 [154-284] | 10.8 | -16.3 | 277 | cut 12.2 s |
| station-B (male) | 9.1 | -14.3 | 283 [235-362] | 10.0 | -15.5 | 318 | (shipped) |

- Raw takes are not loudness-normalised (from -20.7 to -15.3 LUFS). On air, every letter lands within
  0.7 LU of the -16 target.
- **Pitch cannot show that a take sounds female, and station-B is a poor yardstick.** The
  check "mean F0 well above station-B" fails as written: only A and C are above station-B, and B, D,
  E and F are below it. This is not an estimator fault. Three methods agree on the shipped male
  reference: NSDF (this branch), first-dip YIN and global-minimum YIN (both run by the
  reviewer) put station-B's median at about 276 to 286 Hz. B is an unusually high, excited showman
  voice. A band check confirms it is truly high, not an octave error: it has little energy below
  180 Hz.

  | file | NSDF median Hz | YIN medians Hz (reviewer) | level, full / below 180 Hz (dB) |
  |---|---|---|---|
  | station-B | 283 | 276-286 | -14.9 / -42.6 |
  | A | 391 | 258-276 | -18.9 / -48.5 |
  | B | 205 | 200-205 | -15.4 / -25.4 |
  | C | 337 | 267-296 | -17.5 / -41.8 |
  | D | 222 | 216-222 | -17.6 / -32.8 |
  | E | 213 | 211-213 | -21.6 / -34.5 |
  | F | 228 | 222-229 | -19.2 / -32.6 |

  For A and C, NSDF reads higher than YIN; YIN is the safer number there. Replacement criterion:
  each take's median F0 falls in the typical adult female speaking range (about 165 to 255 Hz, or
  higher for a bright voice). All six pass with YIN: B, D, E and F at 200 to 229 Hz, and A and C at
  258 to 296 Hz. A high male voice can also sit at 200 to 230 Hz, though, so this is necessary but not
  sufficient. **Whether each take sounds female has to be decided by listening to `all.wav`.** No
  take is excluded on pitch, and no new takes were rendered: pitch gives no reason to redo any.
  The on-air p10 is 147 Hz in every row because the chime sting is in those files, so only the
  on-air median is shown in the table above.
- Speaker similarity (`radio-voice similarity`, Base-model embeddings) of each on-air file to its
  own reference is 0.865 to 0.883. Against station-B's on-air file it is 0.845 to 0.853. The baked
  AM chain makes everything alike, so this check barely separates the voices. Listening is the
  real test.

## 3. Mixing plan: two station voices

Proposal only. Nothing below is built. The contract part is for the contracts owner.

1. **Contract (additive, v1). Optional `speaker` on script v1 and segment v1.** This is a voice name from
   the scan (`"B"`, `"F1"`). The writer may set it on the script (for example, a story told "in her
   voice"). The voice copies the speaker it actually used into the segment, so the player and TUI can
   show who reads each jingle and `aired/` can record it. When the script has no `speaker`, the voice
   settings below decide. An unknown name falls back to `voice` and logs a warning.
2. **Voice settings (`[voice]` in config.toml)**:
   - `speaker_mode = "fixed" | "alternate" | "by_kind" | "random"`, default `fixed`, so today's
     behaviour does not change. `voice` stays the fixed and fallback speaker.
   - `speakers = ["B", "F1"]` is the pool used by `alternate` and `random`.
   - `alternate`: each new render takes the next speaker in the pool. The last one is kept in
     `$RADIO_HOME/state/voice.json`, so a restart does not reset the turn. `random`: uniform over the
     pool, never the same speaker three times in a row.
   - `by_kind`: one choice per kind, like the per-kind stings: `speaker_news`, `speaker_breaking`,
     `speaker_retro`, `speaker_routine`, `speaker_closing`. Suggested defaults (B = male, F = female):
     news F, breaking B (the showman's urgency), retro F, routine B, closing F (the evening voice, if
     the F3-type letter wins). Each one can also be `"alternate"`.
   - In every mode the script's `speaker` overrides the setting.
3. **Library jingles** are already rendered per voice (`lib-<name>-<V>.wav`). Render the library for
   both voices, so station idents can alternate without a render on the hot path.
4. **Later: two-voice dialogues.** Script v2 or an additive `lines: [{speaker, text}]` field. The
   voice renders each line with its own reference, joins them with the usual sentence pause
   (shorter for banter), and runs loudnorm and the AM chain once over the whole jingle, so both
   voices sit in one room. Writer prompts would get a "two hosts" format for `routine` and `retro`.
   The cost is two model passes per jingle (both use the same 0.6B model, so it stays loaded once).

## 4. Decisions needed

- **Confirm by ear that the takes sound female** (pitch cannot settle it; see section 2), and
  drop any letter that does not before picking.
- **Pick a female voice by ear.** Choose one or two letters from `~/.samurai-radio/vf-blind/`; the
  winner was not decided here. Then copy `vf-takes/<take>_ref.wav` and `<take>_ref.txt` to
  `voice/ref/station-F1.wav` and `.txt` (the take name comes from `.key.csv`), and update `ref/README.md`.
- If a picked letter has a cut reference ("cut" in `.key.csv`), check it by listening to
  `vf-takes/<take>_ref.wav`. It should end right after "Stay tuned, folks!".
- Approve or reject the `speaker` field (script and segment, optional, v1) and the
  `speaker_mode` settings, so mixing can be built as the next milestone.
- The design model (`~/.samurai-radio/models/1.7b-voicedesign`, 3.6 GB) is needed only for design
  rounds. It can be deleted once a voice is picked; free disk is now 38 GB.
