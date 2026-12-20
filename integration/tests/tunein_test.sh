#!/bin/sh
# Tune-in test (run by `ci/run.sh integration`, i.e. `make ci-integration`): the tune-in sound during the build
# at start of integration/station.sh, against a throwaway repo, fake player/writer/voice binaries and a slow
# stub cargo that waits for the test's go. The tune itself is the real mpv, always --ao=null (silent).
#   the tune runs during the build and the player is not up yet; once the player is up (its lock + its mpv
#   child) the tune fades out and stops within a few seconds; quit leaves no mpv; a failed build with a
#   previous build hands over the same way; a failed build without one, Ctrl-C (SIGINT) during the build, a
#   player that crashes and a station killed hard (kill -9) leave no mpv; TUNE_IN=0 plays no tune.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); REPO=$(dirname "$(dirname "$HERE")")
ST=$REPO/integration/station.sh
if ! command -v mpv >/dev/null; then echo "SKIP: tune-in test needs mpv"; exit 0; fi
T=$(mktemp -d "${TMPDIR:-/tmp}/tunetag.XXXXXX"); TAG=$(basename "$T")
FAKE=$T/fake; CALLS=$T/calls.log; H=$T/home; R=$T/root
mkdir -p "$FAKE/mpvchild" "$T/bin" "$H"; : >"$CALLS"
PASS=0
ok() { PASS=$((PASS + 1)); echo "ok $PASS - $*"; }
dump() {
  for f in "$CALLS" "$H/logs/station.log" "$H/logs/tune-in.log" "$T/station.out"; do
    [ -f "$f" ] && { echo "--- $f"; cat "$f"; }
  done
}
fail() { echo "FAIL - $*"; dump; finish 1; }
finish() {
  [ -n "${SPID:-}" ] && kill "$SPID" 2>/dev/null
  pkill -f "$TAG" 2>/dev/null || true
  [ "$1" = 0 ] && rm -rf "$T"
  exit "$1"
}
trap 'finish 1' INT TERM
# wait_for DESC SECONDS CMD...: poll CMD until it holds (an upper bound, never a delay).
wait_for() {
  _d=$1; _n=$(($2 * 10)); shift 2; _i=0
  until "$@"; do _i=$((_i + 1)); [ "$_i" -lt "$_n" ] || fail "timed out after $((_n / 10)) s: $_d"; sleep 0.1; done
}
count() { grep -c -- "$1" "$CALLS" || true; }
has() { grep -q -- "$1" "$2" 2>/dev/null; }
# shellcheck disable=SC2329 # invoked through wait_for
is_count() { [ "$(count "$1")" = "$2" ]; }
# The tune: the real mpv started by lib_tune.sh, recognised by its IPC socket in this test's home.
tune_on() { pgrep -f "$H/state/tune-in" >/dev/null; }
# shellcheck disable=SC2329 # invoked through wait_for
tune_off() { ! tune_on; }
# shellcheck disable=SC2329 # invoked through wait_for
gone() { ! kill -0 "$SPID" 2>/dev/null; }
no_leftovers() {
  _i=0
  while pgrep -f "$TAG" >/dev/null || tune_on; do
    _i=$((_i + 1)); [ "$_i" -lt 100 ] || { pgrep -fl "$TAG"; fail "leftover processes after $1"; }; sleep 0.1
  done
}
g() { git -C "$R" -c user.name=tune -c user.email=tune@example.invalid -c commit.gpgsign=false "$@"; }

# --- a throwaway repo, fake binaries, a slow cargo ---------------------------------------------------------------
mkdir -p "$R"; g init -q -b master
echo "target/" >"$R/.gitignore"; echo start >"$R/CHANGES"
for c in player writer voice; do mkdir -p "$R/$c/target/release"; echo "[package]" >"$R/$c/Cargo.toml"; done
# The player's mpv stand-in (a child named mpv, as radio-player has).
cat >"$FAKE/mpvchild/mpv" <<'EOF'
#!/bin/sh
while :; do sleep 0.2; done
EOF
# Fake player: takes state/player.lock (writes its pid, as the TUI does) and starts its "mpv" child, unless
# it is told to crash first.
cat >"$R/player/target/release/radio-player" <<EOF
#!/bin/sh
exec 2>/dev/null
echo "player start" >>"$CALLS"
if [ -f "$FAKE/player_crash" ]; then echo "player crash" >>"$CALLS"; exit 3; fi
printf '%s' \$\$ >"\$RADIO_HOME/state/player.lock"
"$FAKE/mpvchild/mpv" & c=\$!
trap 'kill \$c 2>/dev/null' EXIT
trap 'exit 143' TERM INT
echo "player up" >>"$CALLS"
while :; do
  if [ -f "$FAKE/player_quit" ]; then rm -f "$FAKE/player_quit"; echo "player quit" >>"$CALLS"; exit 0; fi
  sleep 0.1
done
EOF
cat >"$R/writer/target/release/radio-writer" <<EOF
#!/bin/sh
[ "\$1 \${2:-}" = "git-news --help" ] && { echo "      --since-commit <SHA>   --air-asap"; exit 0; }
echo "writer \$*" >>"$CALLS"
EOF
cat >"$R/voice/target/release/radio-voice" <<EOF
#!/bin/sh
while :; do sleep 1; done
EOF
chmod +x "$R"/*/target/release/radio-* "$FAKE/mpvchild/mpv"
# Slow cargo: the first crate waits for the test's go (the build at start is as long as the test wants).
cat >"$T/bin/cargo" <<EOF
#!/bin/sh
echo "cargo \$(basename "\$PWD")" >>"$CALLS"
while [ ! -f "$FAKE/build_go" ]; do sleep 0.1; done
if [ -f "$FAKE/cargo_fail" ]; then echo "error[E0425]: cannot find value in this scope" >&2; exit 101; fi
touch "target/release/radio-\$(basename "\$PWD")"
EOF
chmod +x "$T/bin/cargo"
g add -A; g commit -q -m "initial"

start_station() {
  rm -f "$FAKE/build_go"
  env -u CARGO_TARGET_DIR -u TUNE_IN PATH="$T/bin:$PATH" STATION_ROOT="$R" RADIO_HOME="$H" STATION_POLL=1 NO_RENDER=1 \
    NO_VOICE=1 OFFLINE=1 SILENT=1 TUNE_VOLUME=50 "$@" "$ST" --tune-test-"$TAG" </dev/null >>"$T/station.out" 2>&1 &
  SPID=$!
}
# stop_station EXPECTED_CODE: the player quits, the station exits with EXPECTED_CODE, nothing is left.
stop_station() {
  : >"$FAKE/player_quit"
  wait_for "station stops" 30 gone
  code=0; wait "$SPID" || code=$?; SPID=""
  [ "$code" = "$1" ] || fail "station exit code $code, expected $1"
  no_leftovers "quit"
}
# handover: the build is released, the player comes up, the tune fades out and stops in a few seconds.
handover() {
  n=$(count "player up")
  : >"$FAKE/build_go"
  wait_for "player up" 30 is_count "player up" $((n + 1))
  t0=$(date +%s)
  tune_on || fail "the tune stopped before the player was up"
  wait_for "tune stops after the player is up" 8 tune_off
  HANDOVER=$(($(date +%s) - t0))
}

echo "# tune-in test (repo $R, RADIO_HOME $H)"
# 1. The build at start: the tune plays while the build runs, the player is not up yet.
start_station
wait_for "build started" 30 is_count "cargo writer" 1
wait_for "tune started during the build" 10 tune_on
sleep 1 # the build is still running: still the tune, still no player
tune_on || fail "the tune stopped during the build"
[ "$(count 'player start')" = 0 ] || fail "the player started before the build ended"
has "building (tuning in)" "$H/status/station.status.json" || fail "status does not say tuning in"
ok "build at start: the tune plays (real mpv, --ao=null, $(pgrep -fl "$H/state/tune-in" | head -n 1 | cut -c1-60)...), no player yet"
handover
has "fading out" "$H/logs/tune-in.log" || fail "no fade logged"
ok "player up (its lock + mpv child): the tune faded out and stopped ${HANDOVER} s later (grace 1 s + 2 s fade)"
stop_station 0
ok "quit: station exit 0, no mpv and no other process left"

# 2. The build fails, a previous build exists (ST-6): on air with it, the tune still hands over.
: >"$FAKE/cargo_fail"
start_station
wait_for "tune started" 30 tune_on
handover
wait_for "status error" 10 has 'build at start failed' "$H/status/station.status.json"
rm -f "$FAKE/cargo_fail"
ok "failed build, previous build on air: the tune handed over in ${HANDOVER} s"
stop_station 0
ok "quit after a failed build: nothing left"

# 3. The build fails and there is no previous build: the station exits 1, the tune goes with it.
: >"$FAKE/cargo_fail"
mv "$R/player/target/release/radio-player" "$T/radio-player.saved"
start_station
wait_for "tune started" 30 tune_on
: >"$FAKE/build_go"
wait_for "station exits" 30 gone
code=0; wait "$SPID" || code=$?; SPID=""
[ "$code" = 1 ] || fail "exit $code without a previous build"
no_leftovers "a failed build without a previous build"
mv "$T/radio-player.saved" "$R/player/target/release/radio-player"; rm -f "$FAKE/cargo_fail"
ok "failed build, no previous build: exit 1, the tune stopped, no mpv left"

# 4. Ctrl-C (SIGINT) during the build. As a terminal does it: SIGINT to the station's whole process group
# (job control on, so the station runs in its own group and does not start with SIGINT ignored).
set -m
start_station
set +m
wait_for "tune started" 30 tune_on
kill -INT -- "-$SPID"
wait_for "station exits on SIGINT" 30 gone
code=0; wait "$SPID" || code=$?; SPID=""
[ "$code" = 130 ] || fail "exit $code on SIGINT"
no_leftovers "SIGINT"
ok "SIGINT during the build: exit 130, no mpv left"

# 5. The player crashes before the handover: the station stops, the tune with it.
: >"$FAKE/player_crash"
start_station
wait_for "tune started" 30 tune_on
: >"$FAKE/build_go"
wait_for "station exits after the crash" 30 gone
code=0; wait "$SPID" || code=$?; SPID=""
[ "$code" = 3 ] || fail "exit $code after a player crash"
no_leftovers "a player crash"
rm -f "$FAKE/player_crash"
ok "player crashed (exit 3) before the handover: station exit 3, no mpv left"

# 6. The station is killed hard during the build: its tune watcher notices and stops the tune.
start_station
wait_for "tune started" 30 tune_on
kill -9 "$SPID"; wait "$SPID" 2>/dev/null || true; SPID=""
wait_for "tune stops after kill -9" 5 tune_off
has "is gone: stopping" "$H/logs/tune-in.log" || fail "owner-gone stop not logged"
: >"$FAKE/build_go" # the orphaned cargo finishes
no_leftovers "kill -9"
rm -rf "$H/state/station.lock"
ok "station killed hard (kill -9): the tune stopped by itself, no mpv left"

# 7. TUNE_IN=0: no tune.
start_station TUNE_IN=0
wait_for "build started" 30 has "cargo" "$CALLS"
sleep 1
tune_on && fail "a tune plays with TUNE_IN=0"
has "off (TUNE_IN=0)" "$H/logs/tune-in.log" || fail "TUNE_IN=0 not logged"
: >"$FAKE/build_go"
wait_for "player up" 30 has "player up" "$CALLS"
stop_station 0
ok "TUNE_IN=0: no tune during the build"

echo "--- tune-in.log (real output)"; cat "$H/logs/tune-in.log"
echo "PASS: $PASS checks"
finish 0
