# Voice track: checkpoint V1 "Local voice spike" (all Rust)

Branch `track/voice`. Result: **gate passed.** Qwen3-TTS runs locally in Rust on Candle + Metal, built with
Command Line Tools only (no Xcode). Voice design and voice cloning both work. S5 renders in **92 s**
(gate: 180 s).

## 1. Choosing the Rust runtime

| Runtime | License | Builds on CLT with Metal | VoiceDesign 1.7B | Base clone (ref clip) | Verdict |
|---|---|---|---|---|---|
| [TrevorS/qwen3-tts-rs](https://github.com/TrevorS/qwen3-tts-rs) @711ceee | MIT, but only in its `Cargo.toml`; the repo has no LICENSE file | **yes** (built here, runs on Metal) | **yes** (`instruct`) | **yes** (ICL with ref text, or x-vector only) | **Chosen.** It is Metal-aware: bf16 on GPU, Metal SDPA, a pre-allocated KV cache. Its README calls it "an experiment". |
| `qwen_tts` 0.1.1 on crates.io ([danielclough](https://github.com/danielclough/qwen3-tts-rs)) | MIT OR Apache-2.0, with a LICENSE file | yes (`--features metal` lib built here in 49 s) | yes (`--voice-design`) | yes | Fallback. Clean license, but I did not test its quality or speed. |
| [lucasjinreal/Crane](https://github.com/lucasjinreal/Crane) | MIT | not built (a large multi-model engine on candle 0.11) | **no**: it has CustomVoice and Base ICL only | yes | Rejected: no voice design, heavy dependency. |
| [HeiSir2014/qwen3-tts-candle](https://github.com/HeiSir2014/qwen3-tts-candle) | none in the repo. Its Cargo.toml says MIT, and the README points only to the model license | yes (built here in 51 s) | yes | yes | Rejected for now: no license. It is a fork of TrevorS and adds fused Metal kernels, so it could be a later speed-up if it gets a license. |

The dependency is `qwen3-tts` as a git dependency pinned to `rev = 711ceee`, without vendoring.

## 2. What was built (`voice/`, crate `radio-voice`)

- `radio-voice design --desc --text|--text-file --out --seed [--split sentence|paragraph|none]`: 1.7B VoiceDesign.
- `radio-voice clone --ref WAV --ref-text TXT --text|--text-file --out [--seed]`: 0.6B Base, ICL clone.
- `radio-voice radio IN.wav OUT.wav [--tempo 1.08]`: runs ffmpeg with the `am_1930s` graph from
  docs/voice-research.md. A unit test checks it byte for byte against the doc. Output is 44.1 kHz at -16 LUFS
  (measured: S5 -16.4, demo line -16.0).
- `radio-voice split` shows how a text gets chunked. `radio-voice similarity` compares speaker embeddings.
- Long text is rendered one sentence at a time. Sentences under 3 words are merged with a neighbour, and
  `2.14`, `Mr.` and `crew... and` are not split. Each chunk is trimmed and faded. Pauses between chunks are
  220 ms, 450 ms after `...`, and 700 ms at a blank line. Each chunk has a frame cap so the model cannot run
  on forever, and every file is written as `.tmp` and then renamed.
- Models live in `voice/models/` (gitignored). The 12 Hz speech tokenizer is stored only once, because its
  sha256 is the same in both repos.
- Scripts: `fetch_models.sh` (pinned HF revisions; refuses to run if less than 5 GB would be left free),
  `timed.sh` (`/usr/bin/time -l` → `spike/timings.csv`), `spike_design.sh`, `make_blind.sh`, `demo_v1.sh`,
  `pick_ref.sh`, `play.sh` (`SILENT=1` → `mpv --ao=null`).
- Spike audio is gitignored. Only `spike/README.md` and `spike/timings.csv` are tracked.

## 3. Try it

```sh
cd voice
make test                  # 21 unit tests
make demo-v1               # list the blind set, play each take with afplay, prompt in between
make demo-v1-radio         # render one short line in the reference voice; play it dry, then on air
make demo-v1-radio LINE="Extra, extra! The build is green!"
SILENT=1 make demo-v1      # unattended: decodes through mpv --ao=null, no prompts
make pick-ref TAKE=C       # make your favourite take the clone reference (then: make spike-s5)
# rebuild from scratch: make models-design models-base spike spike-s5
```

`make demo-v1` also works from the repo root.

## 4. Spike results (real output)

Design round: S1 × the 3 trait-only descriptions from the research doc (`texts/v{1,2,3}.desc`) × seeds 1 and 2.
No prompt names a real person or a character. All 6 takes stopped on their own; none hit the frame cap.
They run 8.2 to 12.9 s for 27 words.

`spike/timings.csv` (M2 Pro, Metal; wall time and RSS from `/usr/bin/time -l`):

```
date,label,model,mode,chunks,chars,audio_s,load_s,prompt_s,synth_s,wall_s,rtf_synth,rtf_wall,max_rss_mb,peak_footprint_mb
2026-12-18T10:40:32Z,design_S1_V1_seed1,1.7b-voicedesign,design,1,159,10.83,3.22,0.00,21.23,24.95,1.961,2.304,4868,9515
2026-12-18T10:40:52Z,design_S1_V1_seed2,1.7b-voicedesign,design,1,159,9.14,2.54,0.00,17.41,20.10,1.905,2.199,6724,8808
2026-12-18T10:41:22Z,design_S1_V2_seed1,1.7b-voicedesign,design,1,159,12.92,3.41,0.00,26.08,29.71,2.018,2.300,4740,8809
2026-12-18T10:41:47Z,design_S1_V2_seed2,1.7b-voicedesign,design,1,159,11.26,3.26,0.00,20.94,24.54,1.859,2.179,4507,8751
2026-12-18T10:42:05Z,design_S1_V3_seed1,1.7b-voicedesign,design,1,159,8.21,2.91,0.00,15.14,18.18,1.844,2.214,4664,8810
2026-12-18T10:42:31Z,design_S1_V3_seed2,1.7b-voicedesign,design,1,159,8.25,3.99,0.00,22.05,26.20,2.672,3.176,4500,8807
2026-12-18T10:45:06Z,clone_S5_ref-provisional_sentence,0.6b-base,clone-icl,14,905,52.01,1.08,0.72,89.90,91.85,1.728,1.766,4170,10281
2026-12-18T10:46:32Z,clone_S5_ref-provisional_single-pass,0.6b-base,clone-icl,1,918,47.84,1.11,0.06,78.22,79.77,1.635,1.667,4892,14558
2026-12-18T10:48:00Z,design_S5_V3_sentence,1.7b-voicedesign,design,14,905,49.87,3.09,0.00,84.85,88.10,1.701,1.767,6194,8750
2026-12-18T10:55:20Z,clone_S5_announcer-ref_sentence,0.6b-base,clone-icl,14,905,52.01,1.47,0.07,90.25,92.12,1.735,1.771,3516,9967
```

**Gate: S5 (160 words, 52 s of audio) cloned sentence by sentence took 91.9 s and 92.1 s wall → PASS (≤ 180 s).**
The reference for this run was a provisional pick, chosen only on objective checks: no runaway, no long gaps,
a plausible pace. Which take it was is recorded as `announcer_ref` in `.key.csv`.

`make test`:
```
running 21 tests
test audio::tests::cosine_basics ... ok
test audio::tests::join_inserts_pauses ... ok
test audio::tests::fade_starts_and_ends_at_zero ... ok
test audio::tests::normalize_scales_to_peak ... ok
test audio::tests::trim_keeps_margin ... ok
test audio::tests::tmp_path_appends_suffix ... ok
test text::tests::frame_cap_scales_and_clamps ... ok
test radio::tests::tempo_is_inserted_first_and_validated ... ok
test text::tests::closing_quotes_are_kept_with_sentence ... ok
test text::tests::ellipsis_followed_by_lowercase_does_not_split ... ok
test text::tests::splits_simple_sentences ... ok
test text::tests::normalize_typography ... ok
test text::tests::short_sentences_merge_forward_and_last_merges_back ... ok
test text::tests::ellipsis_end_gets_longer_pause ... ok
test text::tests::exclamation_before_lowercase_or_dash_stays_together ... ok
test text::tests::paragraphs_and_pauses ... ok
test text::tests::empty_text_gives_no_chunks ... ok
test radio::tests::graph_matches_research_doc_exactly ... ok
test text::tests::version_numbers_and_abbreviations_do_not_split ... ok
test radio::tests::args_have_inputs_in_order_and_wav_output ... ok
test audio::tests::wav_roundtrip ... ok

test result: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`SILENT=1 make demo-v1` (run from the repo root) and `SILENT=1 make demo-v1-radio` both ran clean. The
demo line took 21.8 s, model load included.

**Blind set** in `voice/spike/blind/`: `take_A.wav` … `take_F.wav` are the 6 design takes through the
radio chain, in random order. `take_G_unprocessed.wav` is one of those takes without the chain, for judging
the accent. The mapping is in `.key.csv`, so please don't open it before scoring.

**Downloads** (pinned HF revisions, Apache-2.0 weights). Total: 6.35 GB, under the 7 GB budget.
- `Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign`: 4.52 GB (model 3,833 MB, speech tokenizer 682 MB, tokenizer and config about 5 MB).
- `Qwen/Qwen3-TTS-12Hz-0.6B-Base`: 1.83 GB (model 1,829 MB plus tokenizer and config; the speech tokenizer is shared).
- On disk: `voice/models` 5.9 GiB, `voice/target` 754 MB.
- Free space: 14 GB at the start, 12 GB at the lowest point I saw (the other tracks were building too), 129 GB now.

## 5. Known limitations

- **I could not listen.** Accent, grin and intelligibility are unverified, and no local speech recognizer
  is available to check that the words are right. The only checks were durations, gaps, levels and loudness.
  Your ears are the real test.
- **Slower than real time.** Rendering takes about 1.7–1.8× the audio length for both 0.6B clone and 1.7B
  design: per-frame overhead dominates, so the smaller model is no faster on Metal. A 60 s jingle takes
  about 1.5 min. A script at the contract maximum of 180 s would take about 5.3 min. That is fine only if
  the voice renders well ahead of air time.
- **Memory.** Peak footprint is about 9–10 GB in sentence mode. One-pass S5 reached 14.5 GB, so never use
  `--split none` for long text on this 16 GB Mac. Sentence mode is the default.
- The first Metal run of a session compiles shaders, which adds about 10–15 s to model load.
- Sentences are rendered independently, so intonation resets at each sentence. Pace is fixed by the
  reference take; `radio --tempo` is the only speed knob.
- `similarity` is a weak check. Both clones of the reference scored 0.994–0.996 against it and the other
  designed takes scored 0.968–0.987. Cloning holds the voice, but the margin is small.
- Take lengths differ, so the unprocessed take could be matched to its processed twin by duration.
- The runtime is an unpublished "experiment" repo that hasn't been updated since February 2026. It is
  pinned to a commit.
- Not built yet (that's the next milestone): reading `scripts/*.script.json` and writing `segments/` with
  the contract JSON.

## 6. Decisions needed from you

1. **Blind scoring.** Run `make demo-v1` and score each take 1–5 on era/accent, showman energy + grin and
   intelligibility, then run `make pick-ref TAKE=<letter>` (and `make spike-s5` / `make demo-v1-radio` to
   hear your pick cloned). If no take has the accent, options without Python are: more design rounds with
   reworded traits or other seeds (cheap, about 25 s per take); Qwen3 1.7B Base for higher clone fidelity
   (3.86 GB, should be about the same speed); or accept a generic American voice under the radio mask.
2. **Runtime license.** Keep TrevorS/qwen3-tts-rs (MIT declared only in its Cargo.toml, no LICENSE file), or
   switch to the `qwen_tts` crate (MIT OR Apache-2.0, on crates.io, builds with Metal here, untested for
   quality and speed). Switching would take about half a day.
3. **Disk after your pick.** Delete the 1.7B VoiceDesign weights (3.8 GB; re-download with
   `make models-design` if the voice is ever redesigned)? Production then needs only 0.6B Base plus the
   tokenizer, about 2.5 GB.
4. **Long scripts.** Accept slower-than-real-time rendering (the voice works ahead of the queue), or ask the
   writer track to keep `target_seconds` ≤ 90 so a segment is ready in 3 min or less.
5. **Commit the reference?** The research suggests committing the chosen `announcer.wav` (about 400 KB)
   and its transcript into `voice/`. Today it lives in the gitignored `spike/ref/`.
