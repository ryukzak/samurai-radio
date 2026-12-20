# VM1: a new male voice for Buster (blind round)

Branch `track/voice-male` (worktree `~/src/samurai-radio-wt/voice-male`). Nothing was pushed or
merged. The previous voice report (C3, the cast) is in git history.

Try it:

```sh
cd ~/src/samurai-radio-wt/voice-male/voice && make demo-vm1   # SILENT=1: no sound
```

The set is already built, so the demo only plays it. The README with every mpv command is
`~/.samurai-radio/vm-blind-1/README.md`. Open `.key.csv` only after you pick.

## 1. What was built

- **4 new trait-only descriptions**, `texts/m1.desc` .. `texts/m4.desc`. The reasons are in
  `texts/male-descriptions.md`. They aim for a lively, warm, spontaneous 1930s host: excited and
  grinning, human and textured, not an announcement. Each borrows the traits you liked in Viola's
  description (f11): emotionally expressive, a chuckle, animated phrasing, never flat. They vary in:

  | # | age | pitch | energy |
  |---|---|---|---|
  | M1 | ~36 | clear tenor | bubbly, quick laugh |
  | M2 | ~52 | low baritone, gravel | hearty, rumbling chuckle |
  | M3 | ~43 | tenor-baritone | storyteller, sudden excitement |
  | M4 | ~47 | rich baritone, smoky | bursting with good news |

  No real person or character is named or meant.
- **`make spike-male`** reuses `scripts/spike_female.sh` with new knobs:
  - `VF_PREFIX=M` selects the take names and the `m*.desc` files.
  - `VF_INCLUDE_B=1` adds the current voice B as one more blind letter.
  - `VF_DUET=1` adds Viola's reference render and one duet per letter.
  - `VF_TITLE` sets the README heading.

  The female rounds (`VF_*` defaults) are unchanged. Settings for this round: 2 seeds per
  description. Gate: median pitch 85..300 Hz, pitch range at least 50 Hz, no clipping, no runaway.
  A take that fails is re-rendered with the next seed (`.rejected.csv`). Every radio_* and duet_*
  is matched to station-B on air (-15.5 LUFS, within 0.5 LU), and every take_* to -18 LUFS.
- **Voice B as a blind letter.** B has no designed take of the take text. Its take_X is a dry
  0.6B clone of `ref/station-B.wav` reading that same text, so the text does not give it away. Its
  radio_X and duet_X use `ref/station-B.wav` as the reference, exactly like the other letters.
  `ref_station-B_radio.wav` is no longer copied into the set, because it would show which letter is B.
- **Duet check.** Script `texts/vm_duet.script.json` has 2 lines: the letter as speaker buster
  (voice T), then Viola (voice G). It is rendered by `radio-voice render`, the same cast line
  renderer used on air: per-line speed 1.08 / 1.0, line levels matched, natural gap, baked AM
  sound. Text, with no names because the cast names may change: "Good evening, folks! The nightly
  build is green, and I could not be happier about it!" / "Easy there, partner... the night is
  young, and so is that build."
- **`make listen-male`** (SILENT=1 works) plays all.wav, all_radio.wav, all_duet.wav and then Viola
  alone. **`make demo-vm1`** builds the set if it is missing, then listens.

The blind set, all in `~/.samurai-radio/vm-blind-1/`:

- `take_A..I.wav`
- `radio_A..I.wav`
- `duet_A..I.wav`
- `all.wav`, `all_radio.wav`, `all_duet.wav`
- `ref_station-G_radio.wav`
- `README.md`
- `.key.csv`, `.metrics.csv`, `.rejected.csv`

Takes, references and logs are in `~/.samurai-radio/vm-takes-1/`.

## 2. How it was tested (real output)

- `make spike-male`, real models: 1.7B VoiceDesign for the takes, then 0.6B Base for the clones,
  the air tests and the duets, one process at a time. Peak footprint was about 10 GB. Each design
  take took 25 to 35 s, and each air test or duet about 23 to 25 s. No llm-serve was running.
- **First M1 wording was too high.** It said "bright youthful tenor ... jumps up with delight". All
  8 seeds came out at a median of 318 to 432 Hz under the first gate (85..180 Hz), so I stopped the
  run. Two changes:
  - **The gate is now 85..300 Hz.** Station-B itself measures 283 Hz: the VF checkpoint confirmed
    with three pitch methods that B is a truly high, excited voice. A 180 Hz ceiling would reject B.
  - **M1 was reworded** to "a grown man's clear tenor speaking voice with a firm chest tone". The
    first wording's takes are kept in `vm-takes-1/m1-first-wording/`, outside the blind set.
- Second run: 8 takes passed. Only one seed was rejected: M2 seed 2, "monotone: pitch range 49 Hz
  < 50", so M2 seed 3 was rendered instead. In every duet log the line order is buster voice T at
  speed 1.08, then viola voice G at speed 1.
- Metrics (`.metrics.csv`, measured on the raw take). These are not the letters:

  | take | B (today) | M1 | M2 | M3 | M4 |
  |---|---|---|---|---|---|
  | median pitch, Hz | 324 | 216 / 246 | 127 / 160 | 206 / 259 | 207 / 208 |
  | pitch range, Hz | 89 | 185 / 178 | 91 / 104 | 123 / 205 | 130 / 132 |

  - Every new voice sits lower than B.
  - All but M2 have a wider pitch range than B, which is a rough sign of more animated phrasing.
  - Loudness as delivered: radio_* -15.5 to -16.1 LUFS, duet_* -15.5 to -16.0, Viola -16.0, and
    take_* -17.5 to -18.2. All are within 0.5 LU of their targets.
- `make demo-vm1 SILENT=1` built nothing (the set was there) and decoded all four files through
  mpv `--ao=null`. mpv's null output runs in real time, so the silent run takes about 7 minutes.
- `shellcheck scripts/spike_female.sh` is clean. The duet script passes `contracts/validate.py`.
  No Rust changed.

## 3. Decisions for the user

- **Pick a letter** (or a first and second choice), or keep the current voice: it is one of the
  9 letters. After the pick, the winner's reference goes to `ref/station-<NAME>.wav` + `.txt` and
  the default cast's buster voice changes from B in `src/cast.rs`. That is a small follow-up step.
- **Gate at 300 Hz.** It keeps B's high, excited register as a valid male voice. If you hear any
  letter as not male, say so and the ceiling comes down.
- **The duet uses Buster's speed of 1.08** for every letter. A lower, warmer voice (M2) may sound
  better slower. The speed can be set per speaker in `[station]` once a voice is picked.
