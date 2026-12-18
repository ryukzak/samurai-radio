# Integration checkpoint: G3, live station (restart on merge)

Branch `track/station`. Ask (user): "G3 ... after restart, start as soon as possible (after writer/voice work
complete) news about what we merged before the last rerun." This milestone is the integration part: the
supervisor. The player part (obey `control/restart.json`, air `air_asap`) and the writer part
(`git-news --since-commit --air-asap`) are their tracks' milestones and land later.

## What was built

- `make station` (`integration/station.sh`): `make radio` in a loop that stays on air.
  - Player TUI in a loop: exit 75 = restart with the new binaries, any other code = stop the station.
  - Watcher (every 10 s): `git rev-parse master` in the main checkout. Moved: background build
    (`nice -n 10 cargo build --release --locked`, three crates, log `logs/station-build.log`), music keeps
    playing. Fails: no restart, `status/station.status.json` state `error` with the first `error` line.
    Succeeds: `control/restart.json` (tmp + rename, `{"v":1,"reason":"merge","commit","requested_at"}`).
  - Not obeyed in 10 s (today's player): SIGTERM + relaunch (the player resumes from its state).
    `RESTART_MODE=kill` skips the request file.
  - Merge news on every start where master moved since `state/station.json.last_commit`:
    `radio-writer git-news --repo <root> --since-commit <last_commit> --air-asap --out-dir $RADIO_HOME/scripts`
    in the background; `radio-voice watch` (started by the supervisor) voices it. Writer without
    `--since-commit` (today's master): `git-news --since <N>h` and a log line "air_asap not available yet".
    First start: records the commit, no news.
  - Exit (player quits, Ctrl-C, SIGTERM): kills the watcher, a running build, the voice worker and merge news
    by process tree; `stty sane` on a terminal; status `stopped`. A new voice binary also restarts the voice
    worker on a player restart.
- `integration/lib_env.sh`: the env `radio.sh` had inline (RADIO_HOME + spool dirs, binaries, PATH, voice
  models fallback, crate builds), now shared by `radio.sh` and `station.sh`.
- `make demo-g3` (`integration/tests/g3_test.sh`), docs in `integration/README.md` and `README.md`.

## How it was tested

`make demo-g3`: a throwaway git repo as the root, fake player/writer/voice (shell scripts that log their
arguments; the player exits 75 on `control/restart.json`), a stub `cargo` on PATH, `pgrep -f <unique tag>`
for leftovers. Real output (silent, about 15 s):

```
# G3 live station test (repo /var/folders/c1/fvqkbyfn3v74cpwwgpk3_9nr0000gp/T//g3tag.pscn26/root, RADIO_HOME /var/folders/c1/fvqkbyfn3v74cpwwgpk3_9nr0000gp/T//g3tag.pscn26/home)
ok 1 - first start: built 3 crates, player and radio-voice watch running, state last_commit=f9b149b62
ok 2 - first start: no merge news, no writer watch
ok 3 - master moved: built (nice, --locked), control/restart.json {reason merge, commit c1e975029}, player exited 75
ok 4 - relaunched; merge news: git-news --since-commit f9b149b62 --air-asap
ok 5 - state last_commit=c1e975029; voice worker restarted on the new voice binary
ok 6 - build of 28336693b failed: no restart; status: station: build of 28336693b failed: error[E0425]: cannot find value `x` in this scope (old...
ok 7 - status/station.status.json validates (status v1)
ok 8 - player ignored control/restart.json for 2 s: SIGTERM fallback, relaunched on 168205128
ok 9 - merge news covers the failed and the fixed merge: --since-commit c1e975029
ok 10 - player quit (exit 0): station stopped, no leftover processes (pgrep -f g3tag.pscn26), status stopped
ok 11 - merged while off (dfcc8482b): old writer -> git-news --since 1h, logged 'air_asap not available yet'
ok 12 - RESTART_MODE=kill: SIGTERM at once, relaunched on 03543172c
ok 13 - second run stopped, no leftover processes
PASS: 13 checks
```

Supervisor log from that run (`$RADIO_HOME/logs/station.log`, paths shortened to `$T`):

```
2026-12-18T13:56:57Z station starting: root $T/root, master at f9b149b62, restart mode file
2026-12-18T13:56:57Z voice worker: radio-voice watch (pid 27749)
2026-12-18T13:56:57Z first start: recording master at f9b149b62, no merge news
2026-12-18T13:56:59Z master moved to c1e975029: building (the music keeps playing)
2026-12-18T13:56:59Z built c1e975029; restarting the player
2026-12-18T13:56:59Z restart requested (control/restart.json, commit c1e975029)
2026-12-18T13:56:59Z player exited 75: restarting with the new build
2026-12-18T13:56:59Z voice worker: radio-voice watch (pid 28090)
2026-12-18T13:56:59Z merge news: master moved f9b149b62 -> c1e975029; writer git-news --since-commit
2026-12-18T13:57:03Z master moved to 28336693b: building (the music keeps playing)
2026-12-18T13:57:03Z build of 28336693b failed: error[E0425]: cannot find value `x` in this scope (old build keeps playing; log: $T/home/logs/station-build.log)
2026-12-18T13:57:07Z master moved to 168205128: building (the music keeps playing)
2026-12-18T13:57:08Z built 168205128; restarting the player
2026-12-18T13:57:08Z restart requested (control/restart.json, commit 168205128)
2026-12-18T13:57:10Z the player did not take control/restart.json in 2s: fallback, SIGTERM and relaunch
2026-12-18T13:57:10Z restart: SIGTERM player 28122
2026-12-18T13:57:10Z player exited 75: restarting with the new build
2026-12-18T13:57:10Z voice worker: radio-voice watch (pid 30342)
2026-12-18T13:57:10Z merge news: master moved c1e975029 -> 168205128; writer git-news --since-commit
2026-12-18T13:57:10Z player exited 0: stopping the station
2026-12-18T13:57:10Z station stopped
2026-12-18T13:57:10Z station starting: root $T/root, master at dfcc8482b, restart mode kill
2026-12-18T13:57:10Z voice worker: radio-voice watch (pid 30519)
2026-12-18T13:57:10Z merge news: the writer has no --since-commit yet: git-news --since 1h (air_asap not available yet: the news waits on the timeline like any script)
2026-12-18T13:57:11Z master moved to 03543172c: building (the music keeps playing)
2026-12-18T13:57:11Z built 03543172c; restarting the player
2026-12-18T13:57:11Z restart: SIGTERM player 30555
2026-12-18T13:57:11Z player exited 75: restarting with the new build
2026-12-18T13:57:12Z voice worker: radio-voice watch (pid 30769)
2026-12-18T13:57:12Z merge news: the writer has no --since-commit yet: git-news --since 1h (air_asap not available yet: the news waits on the timeline like any script)
2026-12-18T13:57:12Z player exited 0: stopping the station
2026-12-18T13:57:12Z station stopped
```

Also: the real headless player under the supervisor (`STATION_ROOT` = main checkout, `NO_BUILD=1`, temp
RADIO_HOME, `--headless --seconds 4 --url tone.wav`): first start recorded master, no news; the player's exit
code (1 here: the headless position check on a local tone) stopped the station; status `stopped` validates
with `contracts/validate.py`; no leftover processes.

`shellcheck` is clean on every file this milestone touched. On this branch `git ls-files '*.sh' | xargs
shellcheck` still reports `writer/demo_t3.sh:38` SC2013, inherited from the branch point; master already
fixed it (5eadc03), so the check exits 0 once this branch is merged.

## How to try

```
cd ~/src/samurai-radio && make station
```

Then merge anything to master (in the main checkout). Within 10 s `~/.samurai-radio/logs/station.log` says
"building"; the music keeps playing; when the build is done the player restarts (today: SIGTERM after 10 s,
because the player does not handle `control/restart.json` yet), and the merge news is written to
`scripts/`. Watch `~/.samurai-radio/status/station.status.json`. `make demo-g3` runs the test.

## Decisions needed

1. Contract: `status.v1` `track` enum has no `station`. The supervisor writes `status/station.status.json`
   with `"track": "player"` and a message starting `station: ` so it validates. Proposal: add `station` to the
   enum.
2. Contract: `state/station.json` and `control/restart.json` have no schema in `contracts/` (only the README
   prose); a `restart.v1` / `station-state.v1` schema would let `validate.py` check them.
3. Until the writer milestone lands, merge news uses `--since <hours>h` without `air_asap`, so in manual mode
   it waits on the timeline. The switch to `--since-commit --air-asap` is automatic (detected via `--help`).
4. The player runs as an async child of the supervisor (so a restart can signal it); with job control off it
   ignores SIGINT. The TUI reads Ctrl-C as a key, so nothing changes there; a Ctrl-C delivered as a signal
   stops the supervisor, which SIGTERMs the player.
5. The supervisor builds the main checkout's working tree: it refuses to build (status error) if the main
   checkout does not have `master` checked out. Changes to `station.sh` itself need a fresh `make station`.
