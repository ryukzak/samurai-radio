# VM1 pick installed: Buster Hale speaks in voice C

Branch `track/voice-c` (worktree `~/src/samurai-radio-wt/voice-c`). Nothing was pushed or merged.
The VM1 blind round report is in git history (commit 6e0adac).

Try it:

```sh
cd ~/src/samurai-radio-wt/voice-c/voice && make demo-vm1-pick   # SILENT=1: no sound
```

The audio is already rendered, so the demo only plays it. Files are in `~/.samurai-radio/cast-demo-c/`:
`dialogue.wav` (Buster / Viola / Buster) and `buster.wav` (Buster alone). `RENDER=1` renders them again.

## 1. What was built

- **Voice C.** In the VM1 blind round you picked letter C. The key says C is `M4_seed2`: trait-only
  description `texts/m4.desc`, seed 2. Its cut reference is `vm-takes-1/M4_seed2_ref.wav` + `.txt`:
  15.9 s, 24 kHz mono 16-bit, with the ident transcript. radio_C and duet_C were rendered from that
  reference. It is now `ref/station-C.wav` + `.txt`, a byte-for-byte copy. No real person or character
  is named or meant.
- **The default cast** (`src/cast.rs`) now sets buster to voice C. His speed stays 1.08. Viola stays G
  at 1.0. Voice B stays available as a choice: it was not deleted, it is just not Buster's default.
- **The station default voice is now C as well.** `voices::DEFAULT` sets it, and `Config::default()`
  reads it. This is the voice used by the `voice` setting, by jingles without a speaker, and as the
  fallback when a speaker's reference is missing. Buster is the main host, so the station voice
  follows him. The choice lists now read `C, B, D, G`: the descriptor, `FALLBACK` and the
  config.toml comment. The help text names C (Buster), G (Viola), B (former station voice) and
  D (alternative).
- **Cast demo scripts.** `texts/cast/cast-buster` and `cast-dialogue` had pinned voice B for buster.
  They now pin C. `cast-viola` is unchanged.
- **Docs.** `ref/README.md` says what C is, and `scripts/demo_cast_voice.sh` names the new default
  cast.
- **`make demo-vm1-pick`** runs `scripts/demo_vm1_pick.sh`. Before rendering, it checks that
  station-C is byte-identical to the VM1 reference and that no llm-serve is running. It renders
  cast-dialogue and cast-buster once, using the default cast (no `[station]` table) and the baked
  am_1930s sound. It then checks that every buster line used voice C at 1.08, prints the segments
  and plays them.

## 2. How it was tested (real output)

- `cargo fmt --check` is clean. `cargo clippy --release --all-targets -- -D warnings` is clean.
- `cargo test --release`: 96 unit tests pass, and both real-model tests pass in 89.6 s.
  - The real-model tests are fx-003 and the 3-language line. They run by default whenever the
    weights are present, so they now render with the default voice C.
  - Tests changed for the new defaults:
    - the cast lookup: buster with no script voice resolves to C at 1.08
    - the default and fallback voice is C
    - the descriptor choices are `["C","B","D","G"]`
    - the config.toml comment and its `# voice = "C"` line
    - the missing-reference fallback: viola reads in C, with a note
    - a speakerless jingle reads in C
    - the scan order
- `reads_the_contract_fixture` now checks the default cast's ids and speeds against the fixture,
  plus the voices on each side: `["B","G"]` in the fixture, `["C","G"]` in the default. See 3a.
- One real render, `make demo-vm1-pick SILENT=1`. No llm-serve was running. 0.6B Base, one model
  load. Output:

  ```
  == ref/station-C.wav + .txt are byte-identical to the VM1 reference M4_seed2_ref (letter C)
  cast-dialogue: voicing duet 1/3 lines (buster, voice C, speed 1.08)
  cast-dialogue: voicing duet 2/3 lines (viola, voice G, speed 1)
  cast-dialogue: voicing duet 3/3 lines (buster, voice C, speed 1.08)
  render cast-buster (kind news, ..., voice of speaker buster)
  == buster -> station-C at 1.08 in the log and in both segments
  cast-dialogue  speaker=buster voice=C 28.64 s -16.1 LUFS  (lines C / G / C)
  cast-buster    speaker=buster voice=C 11.07 s -15.8 LUFS
  ```

  The VM1 duet (`vm-takes-1/logs/duet_M4_seed2_duet.log`) went through the same path:
  `radio-voice render`, the cast line renderer, `buster, voice T, speed 1.08`, and the same
  reference bytes under the name T. Both segments pass `contracts/validate.py` (2 files, 0 errors).
  `shellcheck scripts/demo_vm1_pick.sh` is clean.

## 3. Decisions for the user

a. **On air, Buster still speaks in B until two other tracks change.** The writer resolves each
   script's `voice` from its own default cast, `writer/src/cast.rs`, where buster is still B, and the
   voice gives priority to the script's voice. The player's default cast (`player/src/cast.rs`) shows
   B as well. Proposed follow-ups:
   - **writer:** set buster's default voice to C.
   - **player:** set buster's default voice to C.
   - **contracts:** in `fixtures/config/cast.toml`, set buster to `voice = "C"`, and update the
     default-cast text in `cast.v1.schema.json` ("buster: ... voice C"). Then
     `reads_the_contract_fixture` can go back to `assert_eq!(cast, default_cast())`.

   Until then, `[[station.speakers]] id = "buster" voice = "C"` in config.toml switches him now.
b. **The jingle library is now C (done on track/library-c).** `radio-voice library` and `jingle`
   take `--voice` from `voices::DEFAULT`, which is C. The library was rendered once in C:
   `lib-<name>-C` for 6 jingles, one model load, 3 min 25 s wall time. The B files were moved,
   not deleted, to `~/.samurai-radio/segments/library-old-B/`. The player now picks library
   jingles by name and prefers C.
   Loudness, measured with ffmpeg ebur128 as integrated LUFS (B -> C, delta):
   back-to-music -17.2 -> -16.9 (+0.3), intro -15.9 -> -15.6 (+0.3), news-flash -16.0 -> -15.7
   (+0.3), station-id -15.5 -> -15.6 (-0.1), top-of-hour -15.2 -> -15.6 (-0.4), weather
   -16.5 -> -16.3 (+0.2). All are within 0.5 LU. The mean is -16.05 for B and -15.95 for C. True
   peak is -1.5 dBTP on every file. `contracts/validate.py` reported 12 files, 0 errors.
c. **Reference length.** C's reference is 15.9 s, just over the README's "about 15 s" guideline and
   under the roughly 20 s cache limit. Every VM1 render and today's render with it ran fine.
d. **Names.** Buster Hale and Viola Brandt are unchanged. The new host names are still waiting for
   your pick.
