# R11: voice and integration (jingle library in Rust, no python in the product)

Branch `track/r11` (worktree `~/src/samurai-radio-wt/r11`), from master 31828bf. Not pushed, not merged.
Touches voice/, integration/, packaging/ and the root Makefile (install), as the refactor plan's R11 item.
The previous voice report (V-a) is in git history.

Try it:

```sh
cd ~/src/samurai-radio-wt/r11 && make demo-r11              # renders the 6 jingles, then the A/B table (~1.5 min)
cd ~/src/samurai-radio-wt/r11 && SILENT=1 make demo-install  # install into a temp prefix, one rendered jingle
```

A/B listen (gitignored, old = shell pipeline, new = `radio-voice library`):
`voice/out/r11-ab/<name>-old.wav` and `<name>-new.wav` for back-to-music, intro, news-flash,
station-id, top-of-hour, weather.

## 1. What was built

- `radio-voice library [--jingles DIR] [--out-dir DIR] [--voice B] [--tempo 1.05] [--force] [--only NAME]`
  (`src/library.rs`). Renders `integration/jingles/*.txt` into `$RADIO_HOME/segments/library/lib-<name>-<V>.wav`
  plus a segment v1. It uses the same steps as the shell pipeline: clone voice (seed 7, sentence split, the
  splitter's own pauses, auto language), the Rust stings (`stings.rs`) at their original level, the baked
  am_1930s chain at tempo 1.05, and no intro or outro silence. It skips a jingle when its segment is newer
  than its text, as before. The model loads only if something needs rendering, so a run with nothing to
  do takes 0.03 s. A failed jingle does not stop the others; the command exits non-zero at the end.
- `radio-voice jingle (--text T | --file F.txt | --script S.json) [--sting] --out X.wav`: renders one jingle
  the same way. jingle.sh, demo_news.sh and `samurai-radio jingle` use it.
- `radio-voice model-dir`: the one model lookup (`tts::default_models_dir`). It checks
  `RADIO_VOICE_MODELS`, then `voice/models` (a symlink is fine), then `$RADIO_HOME/models`, then
  `~/.samurai-radio/models`. It prints the folder and exits 1 when the model is missing. The worktree paths
  (`samurai-radio-wt/...`) are gone from lib_audio.sh, lib_env.sh, e2e_merge_news.sh and demo_install.sh.
- `src/fsutil.rs`: every atomic write uses `<name>.<pid>.<n>.tmp` + rename (contracts/README). This covers
  render, audio, script/status JSON, cfgfile `publish_new`, radio and library. Cleanup removes only this
  process's own tmp files.
- `radio.rs` uses `signals::guard` + `signals::run`, replacing its own handler and poll loop. Tested: a
  SIGTERM during `radio-voice radio` exits 143, kills ffmpeg and leaves no tmp file.
- Deleted `integration/render_library.sh` (the python3 one) and `packaging/station.sh` (the shell copy).
  `integration/lib_audio.sh` now only finds the binary and plays audio. `make radio` and `make station` run
  `render_library` from lib_env.sh. It execs `radio-voice library`, so quitting the TUI kills the render
  itself; before, the kill only reached the shell wrapper. `make install` no longer ships
  `share/samurai-radio/lib/station.sh`, and doctor now checks `jingles/` + `ref/`.
- Fixed a bug that was already there: demo_news.sh looked for the intro by `"station_id"`, but the writer
  now writes `kind: routine`, `routine: intro`.
- `make demo-r11` (voice/Makefile, `scripts/demo_r11.sh`).

## 2. How it was tested (real output, real model in ~/.samurai-radio/models)

The old renders came from the unchanged base commit's binary and the shell pipeline (packaging/station.sh
`render_library`, ref `voice/ref/station-B.wav`). `render_library.sh` itself could not run: the blind-take
folder it reads (`spike/blind/.key.csv`) exists nowhere now. Per the ref README, station-B is that same take.

```
  back-to-music  new   1.94 s  -16.0 LUFS  old   1.93 s  -16.0 LUFS  diff +0.009 s +0.0 LU  ok
  intro          new   9.92 s  -15.7 LUFS  old   9.91 s  -15.6 LUFS  diff +0.007 s -0.1 LU  ok
  news-flash     new  13.84 s  -15.9 LUFS  old  13.84 s  -15.9 LUFS  diff +0.000 s +0.0 LU  ok
  station-id     new   8.55 s  -15.4 LUFS  old   8.54 s  -15.4 LUFS  diff +0.011 s +0.0 LU  ok
  top-of-hour    new   7.69 s  -15.3 LUFS  old   7.70 s  -15.3 LUFS  diff -0.001 s +0.0 LU  ok
  weather        new  12.26 s  -16.1 LUFS  old  12.26 s  -16.2 LUFS  diff -0.001 s +0.1 LU  ok
R11 demo: PASS
```

- validate.py: `12 files checked, 0 errors` (old + new library); `6 files checked, 0 errors` in demo-r11.
- `make ci`: every check PASS. That includes the R0 goldens and snapshots, g3 and e2e. Shellcheck flagged
  SC2015 in demo_r11.sh; it is fixed and passes now. Voice tests: 77 unit tests (new: fsutil, library,
  model lookup) plus the 2 real-model tests (`--ignored`), all pass.
- `SILENT=1 make demo-install`: install to a temp prefix, doctor all ok (voice model found by
  `model-dir`), then `samurai-radio jingle station-id` renders and plays, then uninstall.
- `make radio` in tmux 170x60 with a fresh RADIO_HOME: library.log shows 6 renders then "library ready",
  and the TUI lists the 6 `(library)` jingles. That run did not use `--ao null`, so a few seconds of the
  episode may have played out loud.
- `make jingle NAME=back-to-music SILENT=1`, `make jingle TEXT=... STING=none SILENT=1`, and
  `SILENT=1 OFFLINE=1 make demo-news`: all OK.

## 3. Decisions needed

- A/B listen to `voice/out/r11-ab/*-old.wav` vs `*-new.wav`. The numbers match; please confirm by ear.
- Library segments now carry the measured `loudness_lufs` (for example -15.9) and a `voiced_at`. Before,
  they had a fixed -16 and no time. Both are optional fields in the v1 contract.
- A tmp file left by a crashed process (`<name>.<pid>.<n>.tmp`) is no longer removed by a later process.
  Readers skip it. A periodic sweep of stale tmp files could come later if wanted.
