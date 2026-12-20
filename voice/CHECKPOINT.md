# C3: the cast in the voice (speakers and two-voice lines)

Branch `track/cast-voice` (worktree `~/src/samurai-radio-wt/cast-voice`). `track/cast-contract` is
merged in. Nothing was pushed or merged into master. The previous voice report (VF) is in git history.

Try it:

```sh
cd ~/src/samurai-radio-wt/cast-voice/voice && make demo-cast-voice   # SILENT=1: no sound
```

Or listen to the files it already made:

```sh
afplay ~/.samurai-radio/cast-demo/dialogue.wav    # Buster / Viola / Buster, one segment
afplay ~/.samurai-radio/cast-demo/buster.wav      # Buster Hale alone (voice B)
afplay ~/.samurai-radio/cast-demo/viola.wav       # Viola Brandt alone (voice G)
afplay ~/.samurai-radio/cast-demo/retro-duet.wav  # contracts fx-014, a 4-line retro duet
```

## 1. What was built (docs/cast-design.md section 8)

- **The cast** (`src/cast.rs`): the voice reads the `[station]` table of config.toml for each speaker's
  id, `voice` and `speed`. With no table, or no `speakers`, it uses the default cast: buster = B at
  1.08, viola = G at 1.0. A bad entry is skipped and reported. If no speaker is usable, the last cast
  stays. The cast reloads live with the rest of config.toml.
- **Script and segment fields** `speaker`, `voice` and `lines`. The voice is lenient. A bad speaker
  id or reference name is dropped. Lines are also dropped, and the text is read by the lead, when there
  are not 2 to 4 of them, a line is empty, or fewer than two speakers take part. The lead is always the
  first line's speaker.
- **Single voice with a speaker**: the reference is the script's `voice`, else the cast's, else the
  `[voice] voice` setting. The speed is the speaker's, else `[voice] speed`. A reference with no files
  falls back to the setting and adds a note. The note goes to the log and the worker's "wrote" line.
  A script with no speaker renders exactly as before, with no new fields.
- **Lines**: each line is rendered in its speaker's reference and trimmed. Its tempo is set to its
  speaker's speed (ffmpeg atempo per line). Then it is matched to -20 LUFS: ebur128 measured through
  the 300-3400 Hz band the AM chain keeps, with an RMS fallback. The lines are joined with gaps of
  0.35 s ± 0.1 s, fixed per script id and line, or 0.6 s after "...". Then comes the usual single pass
  over the whole: stings around it, the baked radio sound once, and loudness normalised once. The
  final pass adds no tempo because each line already has its own speed.
- The segment copies `speaker`, `voice` and `lines`. Each line gets its resolved `voice`, plus
  `start_seconds` and `end_seconds` measured in the final audio, so they include the intro silence and
  the sting. `transcript` is the lines joined with "\n\n".
- **A failed line fails the whole segment** with an error like "line 2 (viola): ...", and no scratch
  files are left behind.
- `render_script` now works through a `Tts` trait, implemented by the model and by a stub in tests.
- Make targets: `make fmt` (`cargo fmt --check`), `make clippy` (`-D warnings`) and
  `make demo-cast-voice`. The demo scripts are in `texts/cast/`.

## 2. How it was tested (real output)

- `make test`: 96 unit tests passed, plus 2 real-model integration tests. `make fmt` and `make clippy`
  are clean.
- New stub-voice tests run the full ffmpeg pipeline with no model:
  - the reference lookup order, the missing-ref fallback with its note, and an unknown speaker
  - a cast read from config.toml
  - gaps are stable and natural
  - level matching
  - fx-014 renders one file: B,G,B,G calls, times in order and inside the audio, each line's length
    at its speaker's speed, gaps, B vs G level within 1.5 dB, no scratch files left, and validate.py
    passes
  - a failed line fails the segment and leaves no files
  - a missing G falls back to B with a note, and the segment records "B"
  - single-voice speaker cases (own voice and speed; none means the old behaviour)
  - script parsing of the cast fields
- Real render with `make demo-cast-voice` (SILENT=1, default cast, baked):

```
cast-buster        speaker=buster  voice=B  10.98 s -15.4 LUFS
cast-dialogue      speaker=buster  voice=B  28.03 s -16.0 LUFS
     2.29- 10.89  buster  (B)  Good evening, ladies and gentlemen! Buster Hale here, ...
    11.15- 20.52  viola   (G)  Not a single one, Buster? I distinctly remember ...
    20.96- 27.61  buster  (B)  She's being modest, folks! Stay tuned, ...
cast-viola         speaker=viola   voice=G   9.88 s -15.7 LUFS
fx-014-retro-duet  speaker=buster  voice=B  20.92 s -16.2 LUFS   (4 lines, 2.29 .. 20.51 s)
contracts/validate.py: 4 files checked, 0 errors
```

  Render times: about 18 s for a single jingle, 57 s for the 3-line dialogue and 46 s for fx-014. The
  model loads once.

## 3. Decisions / notes for the user

- **Viola is still about 2 dB quieter than Buster on air** inside a duet: -15.3 / -17.1 / -15.1 LUFS
  per line after the chain. The lines are matched before the chain, and the chain's compressor treats
  the two voices differently. A fix would be a per-line trim after the chain, which needs a second
  pass. Say if you hear it as a problem.
- A missing reference is reported in the log and in the worker's "wrote ... note:" line. The status
  file has no `last_failure` field today, so it is not shown in the TUI yet.
- Viola's speed is 1.0 and Buster's 1.08, both from the default cast. Single jingles by a speaker
  use that speed instead of `[voice] speed`.
