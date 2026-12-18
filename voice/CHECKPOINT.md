# Voice track: checkpoint V1 "Local voice spike" (all Rust)

Branch `track/voice`. Result: **gate passed.** Qwen3-TTS runs locally in Rust on Candle + Metal, built with
Command Line Tools only (no Xcode). Voice design and voice cloning both work. S5 renders in **92 s**
(gate: 180 s).

**Fix round after review (V1.1):** a reviewer showed the blind mapping could be worked out from the
per-take lengths in this report, the tracked `timings.csv` and the `make demo-v1` listing. All three are
fixed: every blind file now has one fixed length and one format (44.1 kHz mono s16, including the
unprocessed take), the set was reshuffled, per-take design timings live only in a gitignored file, and
the demo prints names only. Also fixed: `radio` now removes its `.tmp` and stops ffmpeg on Ctrl-C or
`kill`, and empty text is rejected before the model loads.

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
  `timed.sh` (`/usr/bin/time -l` → `spike/timings.csv`, or `$TIMINGS_CSV`), `spike_design.sh` (per-take
  rows to the gitignored `spike/logs/design_takes.csv`, one aggregate row to `timings.csv`), `make_blind.sh`
  (shuffle, random 0.2–1.5 s lead-in, pad every file to the same length), `demo_v1.sh`, `pick_ref.sh`,
  `play.sh` (`SILENT=1` → `mpv --ao=null`).
- `radio` catches SIGINT/SIGTERM/SIGHUP, kills ffmpeg, deletes `OUT.wav.tmp` and exits 128+signal.
  `design`/`clone` reject empty text (and `clone` a missing `--ref`) before loading the model.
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
Per-take lengths and timings are deliberately not listed here (they would reveal the blind mapping); they
are in the gitignored `spike/logs/design_takes.csv`, next to the key.

`spike/timings.csv` (M2 Pro, Metal; wall time and RSS from `/usr/bin/time -l`):

```
date,label,model,mode,chunks,chars,audio_s,load_s,prompt_s,synth_s,wall_s,rtf_synth,rtf_wall,max_rss_mb,peak_footprint_mb
2026-12-18T10:42:31Z,design_S1_all_6_takes_total,1.7b-voicedesign,design,6,954,60.61,19.33,0.00,122.85,143.68,2.027,2.371,6724,9515
2026-12-18T10:45:06Z,clone_S5_ref-provisional_sentence,0.6b-base,clone-icl,14,905,52.01,1.08,0.72,89.90,91.85,1.728,1.766,4170,10281
2026-12-18T10:46:32Z,clone_S5_ref-provisional_single-pass,0.6b-base,clone-icl,1,918,47.84,1.11,0.06,78.22,79.77,1.635,1.667,4892,14558
2026-12-18T10:48:00Z,design_S5_provisional-desc_sentence,1.7b-voicedesign,design,14,905,49.87,3.09,0.00,84.85,88.10,1.701,1.767,6194,8750
2026-12-18T10:55:20Z,clone_S5_announcer-ref_sentence,0.6b-base,clone-icl,14,905,52.01,1.47,0.07,90.25,92.12,1.735,1.771,3516,9967
```

The first row sums the six design takes (S1, single pass each, about 24 s wall per take on average); its
RSS and footprint columns are the maxima.

**Gate: S5 (160 words, 52 s of audio) cloned sentence by sentence took 91.9 s and 92.1 s wall → PASS (≤ 180 s).**
The reference for this run was a provisional pick, chosen only on objective checks: no runaway, no long gaps,
a plausible pace. Which take it was is recorded as `announcer_ref` in `.key.csv`.

`make test` (re-run after the fix round):
```
running 21 tests
test audio::tests::cosine_basics ... ok
test audio::tests::join_inserts_pauses ... ok
test audio::tests::normalize_scales_to_peak ... ok
test audio::tests::fade_starts_and_ends_at_zero ... ok
test audio::tests::tmp_path_appends_suffix ... ok
test audio::tests::trim_keeps_margin ... ok
test radio::tests::args_have_inputs_in_order_and_wav_output ... ok
test radio::tests::graph_matches_research_doc_exactly ... ok
test radio::tests::tempo_is_inserted_first_and_validated ... ok
test text::tests::closing_quotes_are_kept_with_sentence ... ok
test text::tests::ellipsis_end_gets_longer_pause ... ok
test text::tests::ellipsis_followed_by_lowercase_does_not_split ... ok
test text::tests::empty_text_gives_no_chunks ... ok
test text::tests::exclamation_before_lowercase_or_dash_stays_together ... ok
test text::tests::frame_cap_scales_and_clamps ... ok
test text::tests::normalize_typography ... ok
test text::tests::paragraphs_and_pauses ... ok
test text::tests::short_sentences_merge_forward_and_last_merges_back ... ok
test text::tests::splits_simple_sentences ... ok
test text::tests::version_numbers_and_abbreviations_do_not_split ... ok
test audio::tests::wav_roundtrip ... ok

test result: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

After the fix round: `SILENT=1 make demo-v1` from the repo root listed the 7 names (no durations), decoded
each through mpv `--ao=null` and finished in 1:47. `SILENT=1 make demo-v1-radio` ran on Metal (4.5 s of
audio, 23.6 s wall with model load); `line_radio.wav` is 44.1 kHz. A blind take measures -16.5 LUFS.

Edge cases checked after the fix: `design --text "   "` fails in 0.29 s with `nothing to say: text is empty`
(no Metal init); `clone --ref /nope.wav` fails with `reference not found`; `radio` on a 10-minute input
interrupted with SIGINT to the parent only (rc 130), SIGTERM (rc 143) and a process-group SIGINT (rc 130)
left no `.tmp`, no output file and no ffmpeg process; an uninterrupted run still writes the file.

**Blind set** in `voice/spike/blind/`: `take_A.wav` … `take_F.wav` are the 6 design takes through the
radio chain, in a fresh random order. `take_G_unprocessed.wav` is one of those takes without the chain
(only resampled to 44.1 kHz), for judging the accent. All seven files are 15.0 s, 44.1 kHz mono 16-bit:
each voice starts after a random 0.2–1.5 s lead-in and is padded with silence. The mapping is in
`.key.csv`, so please don't open it before scoring.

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
- `design`/`clone` have no signal handler: a Ctrl-C mid-render just exits. Output is written only at the
  end (`.tmp` then rename), so a partial file is left only if the interrupt lands during that final write.
- The first Metal run of a session compiles shaders, which adds about 10–15 s to model load.
- Sentences are rendered independently, so intonation resets at each sentence. Pace is fixed by the
  reference take; `radio --tempo` is the only speed knob.
- `similarity` is a weak check. Both clones of the reference scored 0.994–0.996 against it and the other
  designed takes scored 0.968–0.987. Cloning holds the voice, but the margin is small.
- The blind set hides lengths and formats, but not the speech itself: the unprocessed take is
  recognisably the same performance as one processed take (that is unavoidable and harmless). Commits on
  this branch before the fix round logged per-take lengths, so please score before reading git history.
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
