# Integration checkpoint: TUNE-IN, a radio tuning in while the station builds at start

Branch `track/station-tunein`. Ask (user): "Should music start right away ...? -- fill it with tune sound with
growing volume." `make station` (and `make radio`) build the three crates before the player starts: ~80 s of
silence after a merge. Now an old AM radio tunes in during that wait and hands over to the music.

## What was built

- `integration/tune/tune-in.ogg` (Ogg Opus, mono, 50 s, 229 KB), made by `integration/tune/make-tune-in.sh`
  (dev tool: ffmpeg lavfi in sh, fixed seeds; two runs give the same bytes). ORIGINAL and fully synthesized:
  - 0-26 s: the dial swings (damped) past four other stations and ours: band-limited pink static (250-3000 Hz),
    soft filtered crackle, heterodyne whistles whose pitch is the distance to a station (800 Hz per "kHz";
    silent beyond 2.2 kHz, so high whistles are never loud; all under a 1.8 kHz low-pass), three hand-jiggle
    warbles (5.3 Hz) at 8, 15 and 21 s;
  - 22-30 s: locks on: the whistle beats down to zero, the wide hiss gives way to a narrow band around 850 Hz,
    a faint steady carrier hum (110 + 220 Hz) comes in;
  - 30-50 s: the steady tail. Every part is stationary or 10/20 s periodic there, and its last 0.5 s
    cross-fades into the 0.5 s before 30 s, so mpv loops it (`--ab-loop-a=30 --ab-loop-b=50`) with no seam;
  - the volume ramp is baked in: -40 dB at 0 s to full at ~24 s (eased), then held; any wait length works:
    the ramp plays once, only the tail loops.
- `integration/lib_tune.sh` (shared by station.sh and radio.sh): `tune_start` plays it in the background
  (mpv, `--no-config`, IPC socket in `$RADIO_HOME/state/`, `--ao=null` with SILENT=1, at the listener's
  volume from `state/player.json`, else 70); a watcher hands over when the player is up: the pid in
  `state/player.lock` (station.sh: also the pid it started, for a headless player) is a live `radio-player`
  with an mpv child. Then 1 s grace (the stream starts under the tune), a 2 s volume ramp to 0 through the
  IPC socket (`nc -U`), quit. `tune_stop` in every exit trap. The watcher also stops the tune if the station's
  shell is gone (kill -9), so no mpv is orphaned. Log: `$RADIO_HOME/logs/tune-in.log`.
- `station.sh`: the tune during the build at start only (not with NO_BUILD=1, not on merge rebuilds, which
  already play under the music). Its pid also goes into the station lock dir (`tune.pid`), so a start after
  a kill -9 stops a leftover. Status while building: "station: building (tuning in)".
- `radio.sh`: the same during its build; its traps now come before the build (Ctrl-C during the build stops
  the tune) and INT/TERM exit 130/143.
- Knobs: `TUNE_IN=0` (off), `TUNE_VOLUME`, `TUNE_GRACE`, `TUNE_READY_MAX`, `TUNE_MAX`; documented in
  `integration/README.md` ("Tune-in at start") and the `make radio` / `make station` help lines.
- `make demo-tunein` (`integration/tune/demo.sh`): writes `~/.samurai-radio/tune-in-demo/tune-in-preview.wav`
  (35 s: ramp, hold, 2 s fade-out), prints the loudness, then plays the tune for real through `lib_tune.sh`
  with a stand-in player that comes up at 33 s, and checks the handover and that no mpv is left. SILENT=1
  plays it with --ao=null.
- Tests: `integration/tests/tunein_test.sh`, run by `ci/run.sh integration` (check `tunein`). `g3_test.sh`
  runs with TUNE_IN=0 (it tests the supervisor); `e2e_merge_news.sh` now runs the station with SILENT=1 and
  checks the tune handed over to the real (headless) player.

## How it was tested (real output)

`SILENT=1 make demo-tunein`:

```
== preview: /Users/.../.samurai-radio/tune-in-demo/tune-in-preview.wav (35.00 s)
== loudness (ebur128):
   held part (30-50 s, the loop):  -18.1 LUFS, true peak -6.0 dBFS
   dial sweep (12-26 s):          -19.8 LUFS, true peak -6.4 dBFS
   first 8 s (starts near silent): -52.0 LUFS, true peak -36.0 dBFS
   station music: about -11 LUFS (MFP episode 80, measured), jingles -16 LUFS
== playing the tune-in (SILENT=1: --ao=null) at volume 40; the player comes up at 33 s
   player up at 33 s; the tune faded out and stopped 3 s later
   log: ... tune-in: the player is up (pid 83008, its mpv runs) after 34 s: fading out
   log: ... tune-in: stopped (pid 81008)
PASS: tune-in played, handed over in ~2 s, no mpv left.
```

Short-term loudness per second (LUFS): 3 s -56, 8 s -49, 12 s -41, 16 s -33, 19 s -22, 22 s -18.5, then
-17.6 to -19.3 held (30-50 s). Music: MFP episode 80, 60 s from 25:00, measured -11.0 LUFS, true peak
-0.5 dBFS; jingle library -16 LUFS.

Loop seam (mpv `--ab-loop`, captured with `--ao=pcm`, 18 s across one 50 -> 30 s jump): no dropout (no 5 ms
window under 30 % of the median RMS); largest sample step within 10 ms of the seam 0.023 vs 0.124 for the
crackle elsewhere (before the cross-fade it was 0.123, the size of a crackle tick).

`integration/tests/tunein_test.sh` (station.sh, a fake build blocked until the test releases it, the real mpv
silent):

```
ok 1 - build at start: the tune plays (real mpv, --ao=null, ...), no player yet
ok 2 - player up (its lock + mpv child): the tune faded out and stopped 3 s later (grace 1 s + 2 s fade)
ok 3 - quit: station exit 0, no mpv and no other process left
ok 4 - failed build, previous build on air: the tune handed over in 3 s
ok 5 - quit after a failed build: nothing left
ok 6 - failed build, no previous build: exit 1, the tune stopped, no mpv left
ok 7 - SIGINT during the build: exit 130, no mpv left
ok 8 - player crashed (exit 3) before the handover: station exit 3, no mpv left
ok 9 - station killed hard (kill -9): the tune stopped by itself, no mpv left
ok 10 - TUNE_IN=0: no tune during the build
PASS: 10 checks
```

(no leftovers = `pgrep -f` on the test's temp tag and on the tune's socket path find nothing.)

e2e (real station.sh + real headless player): `+40s tune-in  the player is up (pid 52303, its mpv runs) after
1 s: fading out; stopped`. `ci/run.sh integration`: g3 PASS, tunein PASS, e2e PASS. Generator run twice: same
md5. shellcheck clean. Not tested by a script: radio.sh (it builds this checkout itself; same lib_tune.sh
calls as station.sh).

## Decisions needed

1. Listen: `make demo-tunein` (audible, ~36 s), or `afplay ~/.samurai-radio/tune-in-demo/tune-in-preview.wav`.
   Character, the whistles, and the carrier hum (110/220 Hz) are taste: say what to change.
2. Level: the hold is -18 LUFS, 7 dB under the music (-11) and 2 dB under the jingles (-16), peaks -6 dBFS vs
   the music's -0.5. Static as loud as the music seemed too much; louder or softer is one number
   (`TARGET_LUFS=... integration/tune/make-tune-in.sh`, then commit the .ogg).
3. Ready signal: there is no "playing" signal in the contracts, so the handover uses `state/player.lock` (the
   player's pid) + "that pid has an mpv child", plus 1 s grace. An episode that takes long to buffer could
   leave a short gap after the fade. Proposal for a later contract change: the player writes
   `status/player.status.json` (or a `playing_since` field) when audio actually starts; lib_tune.sh would
   then wait for it. Reading `state/player.json` for the volume is also a read of player-private state
   (read only; TUNE_VOLUME overrides).
4. The installed `samurai-radio` launcher (packaging/) does not build at start, so it has no tune; nothing to
   do unless it should play one too.
