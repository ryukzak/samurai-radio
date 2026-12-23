#!/bin/sh
# E2E (`make demo-e2e`): a merge into master becomes news on the air, end to end, silent (mpv --ao=null).
#   build -> control/restart.json -> player exit 75 -> relaunch -> resume -> git-news --since-commit ->
#   script air_asap -> segment -> scheduled at +3 s -> on air (break-in) -> aired/ record (reason asap).
# Real: integration/station.sh (the supervisor), the player (built from this checkout), the writer (master's
# release build, offline templates), git (a throwaway repo standing in for master), mpv (silent).
# Stand-ins: cargo (the "build" after a merge copies nothing new: the binaries are already in place) and the
# voice: a stub that turns each script into a segment with a fixture audio after VOICE_DELAY s (default 3).
# REAL=1 uses `radio-voice watch` from the main checkout instead (needs its models; slower).
# Env: KEEP=1 keeps the temp folder; E2E_WRITER=<path> another radio-writer.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); REPO=$(dirname "$(dirname "$HERE")")
MAIN=$(dirname "$(git -C "$REPO" rev-parse --path-format=absolute --git-common-dir)")
ST=$REPO/integration/station.sh
# shellcheck source=integration/lib_env.sh
. "$REPO/integration/lib_env.sh"
FIX=$REPO/contracts/fixtures
T=$(mktemp -d "${TMPDIR:-/tmp}/e2etag.XXXXXX"); TAG=$(basename "$T")
H=$T/home; R=$T/root; OUT=$T/station.out; CALLS=$T/calls.log; STEPS=$T/steps.log
REAL=${REAL:-0}; VOICE_DELAY=${VOICE_DELAY:-3}
if [ "$REAL" = 1 ]; then LONG=600; else LONG=60; fi
mkdir -p "$T/bin" "$H"; : >"$CALLS"; : >"$OUT"; : >"$STEPS"
T0=$(date +%s)

step() { printf '%s +%3ss  %-16s %s\n' "$(date +%H:%M:%S)" "$(($(date +%s) - T0))" "$1" "$2" | tee -a "$STEPS"; }
dump() {
  for f in "$H/logs/station.log" "$H/logs/station-news.log" "$CALLS"; do
    [ -f "$f" ] && { echo "--- $f"; tail -n 40 "$f"; }
  done
  echo "--- player events (last 40, positions left out)"; grep -v '"event":"position"' "$OUT" | tail -n 40
}
finish() {
  [ -n "${SPID:-}" ] && kill "$SPID" 2>/dev/null
  sleep 0.5; pkill -f "$TAG" 2>/dev/null || true
  if [ "$1" = 0 ] && [ "${KEEP:-0}" != 1 ]; then rm -rf "$T"; else echo "kept: $T"; fi
  exit "$1"
}
fail() { echo "FAIL - $*"; dump; finish 1; }
trap 'finish 130' INT TERM
# wait_for SECONDS DESC CMD...: poll CMD every 0.1 s.
wait_for() {
  _n=$(($1 * 10)); _d=$2; shift 2; _i=0
  until "$@"; do _i=$((_i + 1)); [ "$_i" -lt "$_n" ] || fail "timed out after ${_n}0 ms: $_d"; sleep 0.1; done
}
has() { grep -q -- "$1" "$2" 2>/dev/null; }
# shellcheck disable=SC2329 # invoked through wait_for
count_is() { [ "$(grep -c -- "$1" "$2" 2>/dev/null || true)" -ge "$3" ]; }
# event NAME [FILTER]: the player's JSON lines of that event (and containing FILTER).
event() { grep "\"event\":\"$1\"" "$OUT" | grep -- "${2:-}" || true; }
# shellcheck disable=SC2329 # invoked through wait_for
has_event() { [ -n "$(event "$1" "${2:-}")" ]; }
# played SECONDS: the music's position has reached SECONDS.
# shellcheck disable=SC2329 # invoked through wait_for
played() {
  event position | sed -n 's/.*"seconds" *: *\([0-9.]*\).*/\1/p' | awk -v s="$1" '$1 >= s { f = 1 } END { exit !f }'
}
field() { sed -n "s/.*\"$1\" *: *\"\([^\"]*\)\".*/\1/p" | head -n 1; }
num() { sed -n "s/.*\"$1\" *: *\([0-9.]*\).*/\1/p" | head -n 1; }
epoch() { date -u -j -f '%Y-%m-%dT%H:%M:%S' "$(printf '%.19s' "$1")" +%s 2>/dev/null || date -u -d "$1" +%s; }
g() { git -C "$R" -c user.name=e2e -c user.email=e2e@example.invalid -c commit.gpgsign=false "$@"; }

echo "# E2E merge news (temp $T, voice: $([ "$REAL" = 1 ] && echo 'radio-voice watch (REAL=1)' || echo stub))"

# --- the binaries -------------------------------------------------------------------------------------------
(cd "$REPO/player" && cargo build --release -q) || fail "player build"
PLAYER=$(release_dir "$REPO" player)/radio-player
WRITER=${E2E_WRITER:-$(release_dir "$MAIN" writer)/radio-writer}
if [ ! -x "$WRITER" ]; then (cd "$MAIN/writer" && cargo build --release -q) || fail "writer build"; fi
"$WRITER" git-news --help | grep -q -- --since-commit || fail "$WRITER has no git-news --since-commit"
step "binaries" "player $(git -C "$REPO" rev-parse --short HEAD) (this checkout), writer from $MAIN"

# --- a throwaway repo standing in for master, with the binaries in place --------------------------------------
mkdir -p "$R"; g init -q -b master
echo "target/" >"$R/.gitignore"; echo "# e2e" >"$R/README.md"
for c in player writer voice; do mkdir -p "$R/$c/target/release"; echo "[package]" >"$R/$c/Cargo.toml"; done
cp "$PLAYER" "$R/player/target/release/radio-player"
cp "$WRITER" "$R/writer/target/release/radio-writer"
if [ "$REAL" = 1 ]; then
  cp "$MAIN/voice/target/release/radio-voice" "$R/voice/target/release/radio-voice" || fail "no real radio-voice"
  # The models: radio-voice's own lookup (RADIO_VOICE_MODELS, $MAIN/voice/models, ~/.samurai-radio/models).
else
  cat >"$R/voice/target/release/radio-voice" <<EOF
#!/bin/sh
# Stub voice: every script without a segment becomes one after $VOICE_DELAY s (fixture audio, the script's fields).
[ "\${1:-}" = watch ] || exit 0
echo "voice watch" >>"$CALLS"
S=\$RADIO_HOME/scripts; G=\$RADIO_HOME/segments
f() { sed -n "s/.*\"\$1\" *: *\"\\([^\"]*\\)\".*/\\1/p" "\$2" | head -n 1; }
while :; do
  for s in "\$S"/*.script.json; do
    [ -f "\$s" ] || continue
    id=\$(f id "\$s"); [ -n "\$id" ] && [ ! -f "\$G/\$id.segment.json" ] || continue
    [ -f "\$G/.\$id.seen" ] || { : >"\$G/.\$id.seen"; echo "voice saw \$id" >>"$CALLS"; continue; }
    [ "\$(( \$(date +%s) - \$(stat -f %m "\$G/.\$id.seen") ))" -ge $VOICE_DELAY ] || continue
    asap=false; grep -q '"air_asap": *true' "\$s" && asap=true
    pr=\$(sed -n 's/.*"priority" *: *\\([0-9]*\\).*/\\1/p' "\$s" | head -n 1)
    cp "$FIX/segments/fx-002-roundup.m4a" "\$G/\$id.m4a"
    printf '{"v":1,"id":"%s","script_id":"%s","kind":"%s","priority":%s,"expires_at":"%s","audio":"%s.m4a","duration_seconds":15.5,"loudness_lufs":-16,"transcript":"(stub voice) %s","effect":"am_1930s","air_asap":%s}\n' \\
      "\$id" "\$id" "\$(f kind "\$s")" "\${pr:-50}" "\$(f expires_at "\$s")" "\$id" "\$id" "\$asap" >"\$G/\$id.segment.json.tmp"
    mv "\$G/\$id.segment.json.tmp" "\$G/\$id.segment.json"; rm -f "\$G/.\$id.seen"
    echo "voice voiced \$id" >>"$CALLS"
  done
  sleep 0.5
done
EOF
  chmod +x "$R/voice/target/release/radio-voice"
fi
cat >"$T/bin/cargo" <<EOF
#!/bin/sh
echo "cargo \$* in \$(basename "\$PWD")" >>"$CALLS"
touch "target/release/radio-\$(basename "\$PWD")"
EOF
chmod +x "$T/bin/cargo"
g add -A; g commit -q -m "initial"; C1=$(g rev-parse HEAD)

# 10 minutes of a quiet tone: the "music" (a file, so the resume can seek in it).
ffmpeg -loglevel error -f lavfi -i "sine=frequency=220:sample_rate=8000:duration=600" -ac 1 "$T/music.wav" \
  || fail "ffmpeg"

# --- 1. the station on air -------------------------------------------------------------------------------------
# SILENT=1: the tune-in during the build at start runs too, with --ao=null (the player is --ao null as well).
env -u CARGO_TARGET_DIR PATH="$T/bin:$PATH" STATION_ROOT="$R" RADIO_HOME="$H" STATION_POLL=1 RESTART_WAIT=10 NO_RENDER=1 SILENT=1 \
  OFFLINE=1 "$ST" --headless --seconds 900 --url "$T/music.wav" --ao null </dev/null >"$OUT" 2>&1 &
SPID=$!
wait_for 20 "player started" has_event started
wait_for 10 "station state" has "$C1" "$H/state/station.json"
step "on air" "station up, master $(printf '%.7s' "$C1"), player pid $(sed -n 1p "$H/state/station.player.pid"), manual mode"
# The tune-in that covered the build at start handed over to the player (its pid + its mpv) and stopped.
if command -v mpv >/dev/null; then
  wait_for 15 "tune-in handed over" has "tune-in: stopped" "$H/logs/tune-in.log"
  step "tune-in" "$(grep -o 'the player is up.*' "$H/logs/tune-in.log" | head -n 1); stopped"
fi
# Some music played (a spot worth saving and resuming 3 s early): wait for it, not for a fixed time.
wait_for 30 "4 s of music" played 4

# --- 2. a merge into master ------------------------------------------------------------------------------------
g checkout -q -b track/e2e-demo
echo "The jingle studio learned to whistle." >>"$R/README.md"; g commit -q -am "studio: whistle"
g checkout -q master
g merge -q --no-ff -m "Merge track/e2e-demo: the studio whistles" track/e2e-demo
C2=$(g rev-parse HEAD)
step "merge" "$(g log -1 --format=%s) -> master $(printf '%.7s' "$C2")"

wait_for 20 "background build" has "cargo build --release --locked in player" "$CALLS"
step "build" "station.sh: cargo build --release --locked (writer, voice, player) while the music plays"

wait_for 20 "restart.json" test -f "$H/control/restart.json"
step "restart.json" "$(cat "$H/control/restart.json")"

wait_for 20 "player answered" has_event restart
SAVED=$(event restart_saved | num position_seconds)
wait_for 20 "player gone" has_event summary '"stopped_by":"restart"'
[ ! -f "$H/control/restart.json" ] || fail "restart.json left behind"
wait_for 20 "exit 75" has "player exited 75" "$H/logs/station.log"
has "fallback, SIGTERM" "$H/logs/station.log" && fail "the supervisor had to SIGTERM the player"
step "exit 75" "player saved its spot ($SAVED s), faded out 1 s, deleted restart.json, exited 75"

wait_for 20 "relaunch" count_is '"event":"started"' "$OUT" 2
START2=$(event started | sed -n 2p | num start_at)
step "relaunch" "station.sh started the new build"
wait_for 10 "resume" has_event resumed_after_update
awk -v a="$START2" -v b="$SAVED" 'BEGIN { d = b - a; exit !(d >= 2 && d <= 4) }' \
  || fail "resumed at $START2, saved $SAVED (expected saved - 3)"
step "resume" "start_at $START2 s (saved $SAVED - 3 s rewind), fade-in; LOG/header: $(event resumed_after_update | field banner)"

wait_for 20 "git-news" has "writer git-news --since-commit" "$H/logs/station.log"
step "git-news" "$(grep 'merge news:' "$H/logs/station.log" | tail -n 1 | cut -c22-)"

# shellcheck disable=SC2329 # invoked through wait_for
asap_script() { grep -l '"air_asap": *true' "$H"/scripts/*.script.json >/dev/null 2>&1; }
wait_for 60 "air_asap script" asap_script
SCRIPT=$(grep -l '"air_asap": *true' "$H"/scripts/*.script.json | head -n 1)
ID=$(field id <"$SCRIPT")
step "script" "scripts/$(basename "$SCRIPT"): air_asap true, priority $(num priority <"$SCRIPT")"

wait_for "$LONG" "segment" test -f "$H/segments/$ID.segment.json"
SEG_AT=$(date +%s)
step "segment" "segments/$ID.segment.json (+ audio), voiced"

wait_for 10 "scheduled" has_event scheduled "\"id\":\"$ID\""
AT=$(event scheduled "\"id\":\"$ID\"" | field at)
DELAY=$(( $(epoch "$AT") - SEG_AT ))
WANT=${ASAP_DELAY:-5}   # player setting asap_delay_seconds (default 5); the player polls once a second
[ "$DELAY" -ge $((WANT - 1)) ] && [ "$DELAY" -le $((WANT + 2)) ] || fail "scheduled $DELAY s after the segment appeared (want ~$WANT)"
step "scheduled" "timeline row 'news from the update' at $AT (~+${DELAY} s; delay setting ${WANT} s), manual mode"

wait_for 20 "on air" has_event on_air "\"id\":\"$ID\""
STYLE=$(event duck "\"id\":\"$ID\"" | field style)
[ "$STYLE" = break_in ] || fail "no break-in (style '$STYLE')"
step "on air" "ON AIR $ID with the radio break-in (static in, music ducks, voice)"

wait_for "$LONG" "aired" has_event aired "\"id\":\"$ID\""
event aired "\"id\":\"$ID\"" | grep -q '"reason":"asap"' || fail "aired without reason asap"
[ -f "$H/aired/$ID.aired.json" ] || fail "no aired/ record"
step "aired" "aired/$ID.aired.json, player event reason asap: $(event aired "\"id\":\"$ID\"" | cut -c1-160)"

PH=$(event merge_news | grep -o '"merge news: [^"]*' | cut -c2- | sort -u | tr '\n' ';')
[ -n "$PH" ] || fail "no placeholder row was shown"
step "placeholders" "timeline showed: $PH"
if command -v python3 >/dev/null; then
  python3 "$REPO/contracts/validate.py" "$H/scripts" "$H/segments" >/dev/null || fail "scripts/segments invalid"
  if python3 "$REPO/contracts/validate.py" "$H/aired" >/dev/null 2>&1; then v=valid; else v="INVALID (see CHECKPOINT)"; fi
  step "contracts" "scripts/, segments/ validate; aired/: $v"
fi

kill "$SPID" 2>/dev/null; wait "$SPID" 2>/dev/null || true; SPID=""
echo "--- station.log (real output)"; cat "$H/logs/station.log"
echo "--- step log"; cat "$STEPS"
echo "PASS: merge -> news on the air in $(($(date +%s) - T0)) s"
finish 0
