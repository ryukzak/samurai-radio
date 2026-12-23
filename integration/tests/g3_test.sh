#!/bin/sh
# G3 test (`make demo-g3`): the live station supervisor (integration/station.sh) against a throwaway git repo
# with fake player/writer/voice binaries and a stub cargo. No audio, no real build, no Claude: runs unattended.
#   master moves -> build -> control/restart.json -> player exits 75 -> relaunched -> merge news --since-commit;
#   build failure -> no restart, status error; first start -> no news; player ignores the request -> SIGTERM
#   fallback; RESTART_MODE=kill; old writer -> --since fallback; quit -> no leftover processes; kill -9 -> the
#   helpers exit by themselves, a reused pid in the stale lock is left alone; a checked-out branch is on air.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); REPO=$(dirname "$(dirname "$HERE")")
ST=$REPO/integration/station.sh
T=$(mktemp -d "${TMPDIR:-/tmp}/g3tag.XXXXXX"); TAG=$(basename "$T")
FAKE=$T/fake; CALLS=$T/calls.log; H=$T/home; R=$T/root
mkdir -p "$FAKE" "$T/bin" "$H"; : >"$CALLS"
PASS=0
ok() { PASS=$((PASS + 1)); echo "ok $PASS - $*"; }
dump() {
  for f in "$CALLS" "$H/logs/station.log" "$T/station.out"; do [ -f "$f" ] && { echo "--- $f"; cat "$f"; }; done
}
fail() { echo "FAIL - $*"; dump; finish 1; }
finish() {
  [ -n "${SPID:-}" ] && kill "$SPID" 2>/dev/null
  pkill -f "$TAG" 2>/dev/null || true
  [ "$1" = 0 ] && rm -rf "$T"
  exit "$1"
}
# wait_for DESC CMD...: poll CMD until it holds, for up to 60 s (an upper bound for a loaded machine,
# never a delay: it returns as soon as CMD holds).
wait_for() {
  _d=$1; shift; _i=0
  until "$@"; do _i=$((_i + 1)); [ "$_i" -lt 600 ] || fail "timed out: $_d"; sleep 0.1; done
}
count() { grep -c -- "$1" "$CALLS" || true; }
has() { grep -q -- "$1" "$2" 2>/dev/null; }
# shellcheck disable=SC2329 # invoked through wait_for
is_count() { [ "$(count "$1")" = "$2" ]; }
# shellcheck disable=SC2329 # invoked through wait_for
is_running() { [ "$(pgrep -f "$1" | wc -l | tr -d ' ')" = "$2" ]; }
field() { sed -n "s/.*\"$1\" *: *\"\([^\"]*\)\".*/\1/p" "$2"; }
g() { git -C "$R" -c user.name=g3 -c user.email=g3@example.invalid -c commit.gpgsign=false "$@"; }
merge() { echo "$1" >>"$R/CHANGES"; g commit -q -am "Merge $1"; g rev-parse HEAD; }

# --- a throwaway repo with three fake crates ------------------------------------------------------------------
mkdir -p "$R"; g init -q -b master
echo "target/" >"$R/.gitignore"; echo start >"$R/CHANGES"
for c in player writer voice; do mkdir -p "$R/$c/target/release"; echo "[package]" >"$R/$c/Cargo.toml"; done
cat >"$R/player/target/release/radio-player" <<EOF
#!/bin/sh
echo "player start \$*" >>"$CALLS"
while :; do
  if [ -f "\$RADIO_HOME/control/restart.json" ] && [ ! -f "$FAKE/player_ignores_restart" ]; then
    echo "player restart \$(cat "\$RADIO_HOME/control/restart.json")" >>"$CALLS"
    rm -f "\$RADIO_HOME/control/restart.json"; exit 75
  fi
  if [ -f "$FAKE/player_quit" ]; then rm -f "$FAKE/player_quit"; echo "player quit" >>"$CALLS"; exit 0; fi
  sleep 0.2
done
EOF
cat >"$R/writer/target/release/radio-writer" <<EOF
#!/bin/sh
if [ "\$1 \${2:-}" = "git-news --help" ]; then
  echo "Usage: radio-writer git-news [--repo R] [--since S] --out-dir D"
  [ -f "$FAKE/writer_old" ] || echo "      --since-commit <SHA>   --air-asap"
  [ -f "$FAKE/writer_old" ] || [ -f "$FAKE/writer_pre_focus" ] || echo "      --air-asap-if-focus"
  exit 0
fi
echo "writer \$*" >>"$CALLS"
if [ -f "$FAKE/writer_fails" ]; then echo "boom" >&2; exit 1; fi
EOF
cat >"$R/voice/target/release/radio-voice" <<EOF
#!/bin/sh
echo "voice \$*" >>"$CALLS"
while :; do sleep 1; done
EOF
chmod +x "$R"/*/target/release/radio-*
cat >"$T/bin/cargo" <<EOF
#!/bin/sh
echo "cargo \$* in \$(basename "\$PWD")" >>"$CALLS"
if [ -f "$FAKE/cargo_fail" ]; then echo "error[E0425]: cannot find value \\\`x\\\` in this scope" >&2; exit 101; fi
touch "target/release/radio-\$(basename "\$PWD")"
EOF
chmod +x "$T/bin/cargo"
g add -A; g commit -q -m "initial"; C1=$(g rev-parse HEAD)

start_station() {
  env -u CARGO_TARGET_DIR PATH="$T/bin:$PATH" STATION_ROOT="$R" RADIO_HOME="$H" STATION_POLL=1 RESTART_WAIT=2 NO_RENDER=1 TUNE_IN=0 \
    OFFLINE=0 "$@" "$ST" --headless-g3-test </dev/null >>"$T/station.out" 2>&1 &
  SPID=$!
}
stop_station() {
  : >"$FAKE/player_quit"
  _i=0; while kill -0 "$SPID" 2>/dev/null; do _i=$((_i + 1)); [ "$_i" -lt 600 ] || fail "station did not stop"; sleep 0.1; done
  code=0; wait "$SPID" || code=$?; SPID=""
  [ "$code" = 0 ] || fail "station exit code $code"
  _i=0; while pgrep -f "$TAG" >/dev/null; do
    _i=$((_i + 1)); [ "$_i" -lt 150 ] || { pgrep -fl "$TAG"; fail "leftover processes"; }; sleep 0.1
  done
}

echo "# G3 live station test (repo $R, RADIO_HOME $H)"
# 1. first start: build at start, player + voice worker up, state recorded, no news.
start_station
wait_for "player started" is_count "player start" 1
wait_for "voice worker" is_count "voice watch" 1
wait_for "state file" has "$C1" "$H/state/station.json"
[ "$(count 'cargo build --release --locked -q in')" = 3 ] || fail "startup build"
ok "first start: built 3 crates, player and radio-voice watch running, state last_commit=$(printf '%.9s' "$C1")"
# No wait needed: station.sh decides on merge news before it starts the player, and the player has started.
[ "$(count 'writer git-news')" = 0 ] || fail "news on first start"
[ "$(count 'writer watch')" = 0 ] || fail "writer watch started"
ok "first start: no merge news, no writer watch"

# 2. a merge: background build -> restart.json -> player exits 75 -> relaunched -> news --since-commit C1.
C2=$(merge "track/player")
wait_for "restart request obeyed" is_count "player restart" 1
has "\"commit\":\"$C2\"" "$CALLS" || fail "restart.json commit"
has '"reason":"merge"' "$CALLS" || fail "restart.json reason"
[ "$(count 'cargo build --release --locked in')" = 3 ] || fail "background build"
ok "master moved: built (nice, --locked), control/restart.json {reason merge, commit $(printf '%.9s' "$C2")}, player exited 75"
wait_for "player relaunched" is_count "player start" 2
wait_for "merge news" has "writer git-news" "$CALLS"
has "writer git-news --repo $R --since-commit $C1 --air-asap-if-focus --out-dir $H/scripts" "$CALLS" || fail "news args"
ok "relaunched; merge news: git-news --since-commit $(printf '%.9s' "$C1") --air-asap-if-focus (breaks in only when this repo is the writer's focus)"
wait_for "state moved" has "$C2" "$H/state/station.json"
wait_for "voice restarted on a new voice binary" is_count "voice watch" 2
ok "state last_commit=$(printf '%.9s' "$C2"); voice worker restarted on the new voice binary"

# 3. a broken merge: build fails -> no restart, status error, old build keeps playing.
: >"$FAKE/cargo_fail"
C3=$(merge "track/broken")
wait_for "status error" has '"state":"error"' "$H/status/station.status.json"
has 'E0425' "$H/status/station.status.json" || fail "error text in status"
# The watcher writes the error status only after deciding not to restart: nothing to wait for.
[ "$(count 'player start')" = 2 ] && [ ! -f "$H/control/restart.json" ] || fail "restarted on a failed build"
ok "build of $(printf '%.9s' "$C3") failed: no restart; status: $(field message "$H/status/station.status.json" | cut -c1-90)..."
if command -v python3 >/dev/null; then
  python3 "$REPO/contracts/validate.py" "$H/status" >/dev/null || fail "status file invalid"
  ok "status/station.status.json validates (status v1)"
fi

# 4. the fix lands, but this player ignores control/restart.json: SIGTERM fallback after RESTART_WAIT.
#    The writer is one from before the breaking-news focus (no --air-asap-if-focus): the old --air-asap.
rm -f "$FAKE/cargo_fail"; : >"$FAKE/player_ignores_restart"; : >"$FAKE/writer_pre_focus"
C4=$(merge "track/fix")
wait_for "fallback relaunch" is_count "player start" 3
has "fallback, SIGTERM" "$H/logs/station.log" || fail "fallback not logged"
[ ! -f "$H/control/restart.json" ] || fail "restart.json left behind"
ok "player ignored control/restart.json for 2 s: SIGTERM fallback, relaunched on $(printf '%.9s' "$C4")"
rm -f "$FAKE/player_ignores_restart"
wait_for "news since C2" has "writer git-news --repo $R --since-commit $C2 --air-asap --out-dir" "$CALLS"
rm -f "$FAKE/writer_pre_focus"
ok "merge news covers the failed and the fixed merge: --since-commit $(printf '%.9s' "$C2"); a writer without --air-asap-if-focus gets --air-asap"

# 5. quit: the station stops with the player, takes its workers along.
stop_station
has '"state":"stopped"' "$H/status/station.status.json" || fail "status stopped"
ok "player quit (exit 0): station stopped, no leftover processes (pgrep -f $TAG), status stopped"

# 6. merged while off the air + an old writer (no --since-commit) + RESTART_MODE=kill.
: >"$FAKE/writer_old"
C5=$(merge "track/writer")
start_station RESTART_MODE=kill
wait_for "fallback news" has "writer git-news --repo $R --since 1h --out-dir $H/scripts" "$CALLS"
has "air_asap not available yet" "$H/logs/station.log" || fail "air_asap fallback not logged"
ok "merged while off ($(printf '%.9s' "$C5")): old writer -> git-news --since 1h, logged 'air_asap not available yet'"
n=$(count "player start")
C6=$(merge "track/voice")
wait_for "kill-mode relaunch" is_count "player start" $((n + 1))
has "restart: SIGTERM player" "$H/logs/station.log" || fail "kill mode"
[ "$(count 'player restart')" = 1 ] || fail "kill mode used restart.json"
ok "RESTART_MODE=kill: SIGTERM at once, relaunched on $(printf '%.9s' "$C6")"
stop_station
ok "second run stopped, no leftover processes"

# 7. ST-6: the build at start fails, but a previous build exists: on air with it, status error says why.
: >"$FAKE/cargo_fail"
n=$(count "player start")
start_station
wait_for "on air with the old build" is_count "player start" $((n + 1))
wait_for "status error at start" has 'build at start failed' "$H/status/station.status.json"
has '"state":"error"' "$H/status/station.status.json" || fail "status state after a failed start build"
rm -f "$FAKE/cargo_fail"
ok "startup build failed: on air with the previous build, status error"

# 8. ST-1: a second station on the same RADIO_HOME is refused; the first keeps its status and its player.
code=0
env -u CARGO_TARGET_DIR PATH="$T/bin:$PATH" STATION_ROOT="$R" RADIO_HOME="$H" NO_RENDER=1 NO_BUILD=1 "$ST" </dev/null \
  >"$T/second.out" 2>&1 || code=$?
[ "$code" = 1 ] || fail "second station: exit $code"
has "another station is already on air" "$T/second.out" || fail "second station: no message"
# The second station has exited (run in the foreground above): whatever it did is done.
[ "$(count "player start")" = $((n + 1)) ] || fail "second station started a player"
has '"state":"stopped"' "$H/status/station.status.json" && fail "second station wrote stopped"
ok "a second station on the same home exits 1 ('another station is already on air'), the first is untouched"

# 9. ST-2: the voice worker dies: logged, reported, started again.
v=$(count "voice watch")
pkill -f "$R/voice/target/release/radio-voice" || fail "no voice worker to kill"
wait_for "voice exit logged" has "voice worker exited" "$H/logs/station.log"
wait_for "voice restarted" is_count "voice watch" $((v + 1))
ok "voice worker killed: logged, restarted after the backoff"

# 10. ST-5: the station is killed hard; the next start stops what it left and runs one player, one voice.
kill -9 "$SPID"; wait "$SPID" 2>/dev/null || true; SPID=""
pgrep -f "$R/player/target/release/radio-player" >/dev/null || fail "expected an orphaned player"
# The voice loop sees the station gone, stops its worker and exits; the watcher exits too.
wait_for "voice worker gone with the station" is_running "$R/voice/target/release/radio-voice" 0
wait_for "helpers gone with the station" is_running "$ST" 0
ok "station killed hard: the voice loop stopped its worker and the watcher exited by themselves"
# A pid in the stale lock that now belongs to another process is never signalled: one with the expected
# command but another start time (a pid reused after a reboot), one with the right start time but not radio-voice.
sh -c "sleep 300; : mpv $TAG" </dev/null >/dev/null 2>&1 & REUSED=$!
sh -c "sleep 300; : $TAG" </dev/null >/dev/null 2>&1 & OTHER=$!
printf '%s\nThu Jan  1 00:00:00 1970\n' "$REUSED" >"$H/state/station.lock/tune.pid"
printf '%s\n%s\n' "$OTHER" "$(ps -o lstart= -p "$OTHER")" >"$H/state/station.lock/library.pid"
n=$(count "player start")
start_station NO_BUILD=1
wait_for "relaunch after kill -9" is_count "player start" $((n + 1))
has "killed hard" "$H/logs/station.log" || fail "stale lock not logged"
kill -0 "$REUSED" 2>/dev/null || fail "a reused pid (another start time) was killed"
kill -0 "$OTHER" 2>/dev/null || fail "a pid of another command was killed"
has "leftover pid $REUSED " "$H/logs/station.log" && fail "a reused pid was taken for a leftover"
has "leftover pid $OTHER " "$H/logs/station.log" && fail "a pid of another command was taken for a leftover"
pkill -P "$REUSED" 2>/dev/null || true; pkill -P "$OTHER" 2>/dev/null || true; kill "$REUSED" "$OTHER" 2>/dev/null || true
ok "stale lock: pids now owned by other processes (another start time, another command) are left alone"
# The leftovers get SIGTERM and take a moment to go: poll until exactly one of each is left.
wait_for "one player after kill -9" is_running "$R/player/target/release/radio-player" 1
wait_for "one voice worker after kill -9" is_running "$R/voice/target/release/radio-voice" 1
stop_station
ok "after kill -9 the next start stopped the leftovers: one player, one voice; quit leaves nothing behind"

# 11. ST-4: the writer fails on the merge news: logged, last_commit put back, the next start asks again.
rm -f "$FAKE/writer_old"
: >"$FAKE/writer_fails"
PREV=$(field last_commit "$H/state/station.json")
C7=$(merge "track/news")
start_station NO_BUILD=1
wait_for "writer failure logged" has "the writer failed" "$H/logs/station.log"
wait_for "last_commit put back" has "\"last_commit\":\"$PREV\"" "$H/state/station.json"
stop_station
rm -f "$FAKE/writer_fails"
n=$(count "writer git-news --repo $R --since-commit $PREV")
start_station NO_BUILD=1
wait_for "news asked again" is_count "writer git-news --repo $R --since-commit $PREV" $((n + 1))
wait_for "state moved on" has "$C7" "$H/state/station.json"
stop_station
ok "writer failed: logged, $(printf '%.9s' "$PREV")..$(printf '%.9s' "$C7") asked again on the next start"

# 12. the branch on air: the station watches the branch checked out at start, and says so.
g checkout -q -b feature/x
n=$(count "player start")
start_station NO_BUILD=1
wait_for "branch in status" has "branch feature/x" "$H/status/station.status.json"
# Count from the first player of this start: the status can come before it.
wait_for "player started" is_count "player start" $((n + 1))
n=$((n + 1))
C8=$(merge "track/feature")
wait_for "built the branch" is_count "player start" $((n + 1))
has "feature/x moved to $(printf '%.9s' "$C8")" "$H/logs/station.log" || fail "branch move not logged"
stop_station
g checkout -q master
ok "on branch feature/x: status names it, a commit on it is built and goes on air"

echo "--- station.log (real output)"; cat "$H/logs/station.log"
echo "--- fake binaries were called with"; cat "$CALLS"
echo "PASS: $PASS checks"
finish 0
