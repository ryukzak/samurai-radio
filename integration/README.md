# Integration glue (orchestrator-owned)

Shell glue that joins the tracks through their CLIs and spool files. Not part of any track.

- `make jingle`: list predefined jingles (`jingles/*.txt`, first line `# sting: chime|flash|none`).
- `make jingle NAME=intro` / `NAME=all` / `TEXT="..." [STING=flash]`: render with the station voice
  (VOICE=B|D), add the original stings and the 1930s AM sound, and play (SILENT=1 for no sound).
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
  `radio-writer watch` is not started (the station is manual first).
- The player TUI runs in a loop: exit code 75 = restart with the new build; any other code stops the station
  and its workers (voice worker, watcher, a running build, merge news).
- Every 10 s (`STATION_POLL`) it checks `master` in the main checkout (`STATION_ROOT`, default: the main
  checkout of this repo, also when run from a worktree). When master moves, it builds the three crates in the
  background (`nice -n 10 cargo build --release --locked`, log `$RADIO_HOME/logs/station-build.log`) while the
  music plays. Build fails: no restart, the error goes to `$RADIO_HOME/status/station.status.json`. Build
  succeeds: it writes `control/restart.json`; the player saves its place, fades out, deletes the file and
  exits 75.
- Until the player supports `control/restart.json`, the request is not obeyed: if the file is still there
  after `RESTART_WAIT` s (default 10), the supervisor removes it, sends SIGTERM to the player and relaunches
  it (the player resumes its position from its state). `RESTART_MODE=kill` does that at once.
- Merge news: `$RADIO_HOME/state/station.json` keeps `last_commit` and `last_start`. On every start where
  master moved since `last_commit` (a restart after a merge, or merges while the station was off), it runs
  `radio-writer git-news --since-commit <last_commit> --air-asap` in the background; the voice worker voices
  the script and the player airs it as soon as it is ready. A writer without `--since-commit` yet gets
  `git-news --since <hours since last_start>h` instead (logged: no air_asap, the news waits on the timeline).
  The first start ever only records the commit.
- Logs: `$RADIO_HOME/logs/station.log` (supervisor), `station-build.log`, `station-news.log`,
  `voice-watch.log`. Changes to `station.sh` itself need a fresh `make station`.
- `make demo-g3`: `tests/g3_test.sh`, the supervisor against a throwaway git repo with fake
  player/writer/voice binaries and a stub cargo (silent, about 15 s).
