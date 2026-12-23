# Integration glue (orchestrator-owned)

Shell glue that joins the tracks through their CLIs and spool files. Not part of any track.

- `make jingle`: list predefined jingles (`jingles/*.txt`, first line `# sting: chime|flash|none`).
- `make jingle NAME=intro` / `NAME=all` / `TEXT="..." [STING=flash]`: render with the station voice
  (VOICE=C|B|D|G, default C), add the original stings and the 1930s AM sound, and play (SILENT=1 for no sound).
  Renders are cached in `out/jingles/`; FRESH=1 re-renders.
- `make demo-news` (after the writer merge): local git history -> writer scripts -> voice -> radio news.

All rendering is `radio-voice` (Rust): `radio-voice jingle` for one jingle, `radio-voice library` for the
jingle shelf (`make radio` / `make station` run it in the background: `jingles/*.txt` ->
`$RADIO_HOME/segments/library/lib-<name>-<VOICE>.wav` + segment, skipped when up to date; log
`$RADIO_HOME/logs/library.log`). The station voice is `voice/ref/station-<VOICE>.wav`. The voice model is
radio-voice's own lookup (`radio-voice model-dir`: `RADIO_VOICE_MODELS`, else `voice/models`, which may be a
symlink, else `$RADIO_HOME/models`, else `~/.samurai-radio/models`). No python in any of this.

## Live station (G3): `make station`

`make station` is `make radio` that stays on air across merges (contract: `contracts/README.md`, "Live station").

- Starts like `make radio` (same env, shared through `lib_env.sh`: `RADIO_HOME`, `VOICE`, `NO_RENDER`,
  the jingle library through `radio-voice library`), plus `radio-voice watch` in the background, so scripts get voiced.
  `radio-writer watch` is not started by the station: the player runs `radio-writer` itself when it needs a
  script (the studio, the news slots of the day view).
- The player TUI runs in a loop: exit code 75 = restart with the new build; any other code stops the station
  and its workers (voice worker, watcher, a running build, merge news).
- Every 10 s (`STATION_POLL`) it checks the branch on air in the main checkout (`STATION_ROOT`, default: the
  main checkout of this repo, also when run from a worktree). The branch on air is the one checked out there
  when the station starts (`master` when detached; `STATION_BRANCH` overrides it); the status line names it.
  When it moves, it builds the three crates in the
  background (`nice -n 10 cargo build --release --locked`, log `$RADIO_HOME/logs/station-build.log`) while the
  music plays. Build fails: no restart, the error goes to `$RADIO_HOME/status/station.status.json`. Build
  succeeds: it writes `control/restart.json`; the player saves its place, fades out, deletes the file and
  exits 75.
- A player that does not take the request (hung, or a build from before `control/restart.json`): if the file
  is still there after `RESTART_WAIT` s (default 10), the supervisor removes it, sends SIGTERM to the player
  and relaunches it (the player resumes its position from its state). `RESTART_MODE=kill` does that at once.
- One station per `RADIO_HOME`: `state/station.lock/` holds the pids of the station and its workers, each with
  its process start time. After a kill -9 the watcher and the voice loop exit by themselves (the loop stops its
  worker); the next start stops whatever else is left (the player, a jingle render, the tune-in), but only a
  process with the recorded start time and the expected command, never a pid reused by something else.
  `radio-voice` adds its own guard: one `radio-voice watch` per `RADIO_HOME` (`state/voice.lock`), and the
  jingle library waits while the worker holds the voice model (`state/voice.model.lock`).
- Merge news: `$RADIO_HOME/state/station.json` keeps `last_commit` and `last_start`. On every start where
  the branch on air moved since `last_commit` (a restart after a merge, or merges while the station was off), it runs
  `radio-writer git-news --since-commit <last_commit> --air-asap-if-focus` in the background; the voice
  worker voices the script. It breaks in (air_asap, aired as soon as it is ready) only when the station's repo
  is the writer's breaking-news focus (the repo you work in now, or the pinned one: `radio-writer focus`;
  contracts/README.md "Breaking news focus"); otherwise it is regular news. A writer from before the focus
  gets `--air-asap` (always breaks in). The rebuild and restart do not depend on the focus. STATION_ROOT is
  exported, so a writer with `[writer.breaking] mode = "station_root"` knows the station's repo. A writer
  without `--since-commit` yet gets
  `git-news --since <hours since last_start>h` instead (logged: no air_asap, the news waits on the timeline).
  The first start ever only records the commit.
- Logs: `$RADIO_HOME/logs/station.log` (supervisor), `station-build.log`, `station-news.log`,
  `voice-watch.log`. Changes to `station.sh` itself need a fresh `make station`.
- `make demo-g3`: `tests/g3_test.sh`, the supervisor against a throwaway git repo with fake
  player/writer/voice binaries and a stub cargo (silent, about 15 s).

## Tune-in at start: `make demo-tunein`

`make station` and `make radio` build the crates before the player starts (~80 s after a merge, more on a
clean checkout). That wait is not silent: an old AM radio "tunes in" (static, crackle, whistles sweeping as
the dial moves, the hiss narrowing, then a faint steady carrier), starting near silent and rising to the
listening level over ~24 s, then holding. When the player is up it fades out over 2 s and the music takes over.

- The sound: `tune/tune-in.ogg` (Ogg Opus, 50 s, 229 KB), made by `tune/make-tune-in.sh` (a dev tool:
  ffmpeg lavfi, fixed noise seeds, the same bytes on every run). Fully synthesized: nothing sampled, no
  voice, no melody. 0-30 s: the sweep with the volume ramp baked in; 30-50 s: a steady tail that mpv loops
  (`--ab-loop-a=30 --ab-loop-b=50`; the tail's last 0.5 s cross-fades into the 0.5 s before it starts, so the
  seam has no step), so a 15 s or a 4 min build sounds the same and the ramp never restarts.
- Loudness (ebur128): the held part is -18 LUFS (true peak -6 dBFS); the station's music measures about
  -11 LUFS and the jingles are -16 LUFS. It plays at the listener's volume (`state/player.json`), so it
  sits under the music the way the file does.
- Handover (`lib_tune.sh`): a watcher polls every 0.2 s for the player to be up: the pid in
  `state/player.lock` (or the pid station.sh started) is a live `radio-player` with its mpv child. Then it
  waits `TUNE_GRACE` (1 s) and ramps the tune's mpv volume to 0 over 2 s through its IPC socket, then quits it.
- Every exit path stops it: the station's exit trap (quit, Ctrl-C, SIGTERM, a failed build with nothing to
  play, a player crash); a station killed hard is noticed by the watcher, which stops the tune itself. A
  failed build with a previous build hands over like a good one. Rebuilds after a merge play under the music:
  no tune there.
- Knobs: `TUNE_IN=0` (off), `TUNE_VOLUME` (0-100), `TUNE_GRACE`, `TUNE_READY_MAX` (15 s: a player that never
  starts its mpv still gets the handover), `TUNE_MAX` (1200 s cap), `SILENT=1` (--ao=null). Log:
  `$RADIO_HOME/logs/tune-in.log`.
- `make demo-tunein`: writes `$RADIO_HOME/tune-in-demo/tune-in-preview.wav` (35 s: ramp, hold, fade), prints
  the loudness, then plays the tune for real through `lib_tune.sh` with a stand-in player that comes up at
  33 s (the 2 s handover fade), and checks no mpv is left. `SILENT=1` for no sound.
- Test: `tests/tunein_test.sh` (in `ci/run.sh integration`): station.sh with a slow fake build and the real
  mpv silent: tune during the build, handover within a few seconds of the player's ready signal, no mpv
  left after quit, a failed build (with and without a previous build), SIGINT, a player crash and kill -9;
  `TUNE_IN=0` plays nothing.
