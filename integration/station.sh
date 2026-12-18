#!/bin/sh
# `make station`: the live station (G3). Like `make radio`, but it stays on air across merges:
#   - runs the player TUI in a loop: exit code 75 = restart with the new build, any other code = stop;
#   - watches master in the main checkout every STATION_POLL s; when it moves, builds the three crates in the
#     background (nice, log: $RADIO_HOME/logs/station-build.log) while the music plays, then asks the player
#     to restart (control/restart.json, contracts/README.md "Live station"). A failed build only reports an
#     error in status/station.status.json; the old build keeps playing;
#   - on every start where master moved since the last one, asks the writer for news about the merges in
#     between (git-news --since-commit ... --air-asap); radio-voice watch voices it, the player airs it asap.
# Env: RADIO_HOME, VOICE=B|D, NO_RENDER=1 (skip jingle rendering), NO_VOICE=1 (no voice worker), OFFLINE=1
#   (writer templates, no Claude CLI), STATION_ROOT (repo to watch and build; default: the main checkout),
#   STATION_BRANCH (default master), STATION_POLL (default 10 s), RESTART_MODE=file|kill (default file: ask
#   the player through control/restart.json, SIGTERM it if it has not taken the request in RESTART_WAIT s,
#   default 10; kill: SIGTERM at once; the player resumes its position from its state), NO_BUILD=1 (skip the
#   build at start), CARGO (default cargo).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
# The main checkout (master is checked out there and merges land there), also when run from a worktree.
if [ -z "${STATION_ROOT:-}" ]; then
  STATION_ROOT=$(dirname "$(git -C "$HERE" rev-parse --path-format=absolute --git-common-dir)")
fi
ROOT=$STATION_ROOT; export ROOT
BRANCH=${STATION_BRANCH:-master}
POLL=${STATION_POLL:-10}
RESTART_MODE=${RESTART_MODE:-file}
RESTART_WAIT=${RESTART_WAIT:-10}
# shellcheck source=integration/lib_env.sh
. "$HERE/lib_env.sh"
radio_env "$ROOT"
mkdir -p "$RADIO_HOME/control" "$RADIO_HOME/state" "$RADIO_HOME/status"
LOG=$RADIO_HOME/logs/station.log
BUILD_LOG=$RADIO_HOME/logs/station-build.log
STATUS=$RADIO_HOME/status/station.status.json
STATE=$RADIO_HOME/state/station.json
RESTART=$RADIO_HOME/control/restart.json
PIDFILE=$RADIO_HOME/state/station.player.pid
KILLED=$RADIO_HOME/state/station.kill-restart

now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
log() { echo "$(now) $*" >>"$LOG"; }
master() { git -C "$ROOT" rev-parse --verify -q "refs/heads/$BRANCH"; }
short() { printf '%.9s' "$1"; }
json_str() { printf '%s' "$1" | tr '\n\r\t' '   ' | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g'; }
# put FILE CONTENT: write through FILE.tmp + rename, so readers never see half a file.
put() { printf '%s\n' "$2" >"$1.tmp" && mv "$1.tmp" "$1"; }
# status STATE MESSAGE: status/station.status.json (status v1; the track enum has no "station" yet, so the
# supervisor reports as part of the player: see integration/CHECKPOINT.md, decisions).
status() {
  put "$STATUS" "{\"v\":1,\"track\":\"player\",\"state\":\"$1\",\"message\":\"station: $(json_str "$2")\",\"updated_at\":\"$(now)\",\"pid\":$$}"
}
state_field() { [ -f "$STATE" ] && sed -n "s/.*\"$1\" *: *\"\([^\"]*\)\".*/\1/p" "$STATE" | head -n 1; }
# kill_tree PID: PID and everything it started (a worker's cargo, sleep, ...).
kill_tree() {
  _kids=$(pgrep -P "$1" 2>/dev/null || true)
  kill "$1" 2>/dev/null || true
  for _kid in $_kids; do kill_tree "$_kid"; done
}
epoch_of() { date -u -j -f '%Y-%m-%dT%H:%M:%SZ' "$1" +%s 2>/dev/null || date -u -d "$1" +%s 2>/dev/null; }

# --- the watcher: master moved -> build in the background -> ask the player to restart ----------------------
request_restart() {
  if [ "$RESTART_MODE" != kill ]; then
    put "$RESTART" "{\"v\":1,\"reason\":\"merge\",\"commit\":\"$1\",\"requested_at\":\"$(now)\"}"
    log "restart requested (control/restart.json, commit $(short "$1"))"
    _w=0
    while [ -f "$RESTART" ] && [ "$_w" -lt "$RESTART_WAIT" ]; do sleep 1; _w=$((_w + 1)); done
    [ -f "$RESTART" ] || return 0
    log "the player did not take control/restart.json in ${RESTART_WAIT}s: fallback, SIGTERM and relaunch"
    rm -f "$RESTART"
  fi
  if [ -f "$PIDFILE" ]; then
    : >"$KILLED"
    log "restart: SIGTERM player $(cat "$PIDFILE")"
    kill "$(cat "$PIDFILE")" 2>/dev/null || true
  fi
}

watcher() {
  trap - EXIT INT TERM HUP
  seen=$(master || true); st=idle; msg="on air, watching $BRANCH at $(short "$seen")"
  while :; do
    status "$st" "$msg"
    sleep "$POLL"
    cur=$(master || true)
    [ -n "$cur" ] && [ "$cur" != "$seen" ] || continue
    seen=$cur
    head=$(git -C "$ROOT" symbolic-ref -q --short HEAD || true)
    if [ "$head" != "$BRANCH" ]; then
      st=error; msg="$BRANCH moved to $(short "$cur") but $ROOT has '$head' checked out: not building"
      log "$msg"; continue
    fi
    st=working; msg="$BRANCH moved to $(short "$cur"): building (the music keeps playing)"
    status "$st" "$msg"; log "$msg"
    echo "=== $(now) build $cur" >>"$BUILD_LOG"
    if CARGO="nice -n 10 ${CARGO:-cargo}" build_crates "$ROOT" --locked >>"$BUILD_LOG" 2>&1; then
      st=idle; msg="built $(short "$cur"); restarting the player"
      status "$st" "$msg"; log "$msg"
      request_restart "$cur"
      msg="on air, watching $BRANCH at $(short "$cur")"
    else
      err=$(grep -m 1 -E '^(error|fatal)' "$BUILD_LOG" 2>/dev/null || tail -n 1 "$BUILD_LOG")
      st=error; msg="build of $(short "$cur") failed: $err (old build keeps playing; log: $BUILD_LOG)"
      status "$st" "$msg"; log "$msg"
    fi
  done
}

# --- merge news: on every start where master moved since the last start -------------------------------------
merge_news() {
  cur=$(master || true); last=$(state_field last_commit || true); last_start=$(state_field last_start || true)
  since=""
  if [ -z "$last" ]; then
    log "first start: recording $BRANCH at $(short "$cur"), no merge news"
  elif [ -n "$cur" ] && [ "$cur" != "$last" ]; then
    off=""; [ "${OFFLINE:-0}" = 1 ] && off=--offline
    if "$RADIO_WRITER_BIN" git-news --help 2>/dev/null | grep -q -- --since-commit; then
      log "merge news: $BRANCH moved $(short "$last") -> $(short "$cur"); writer git-news --since-commit"
      since=$last
      "$RADIO_WRITER_BIN" git-news --repo "$ROOT" --since-commit "$last" --air-asap \
        --out-dir "$RADIO_HOME/scripts" ${off:+"$off"} >>"$RADIO_HOME/logs/station-news.log" 2>&1 &
    else
      e=$(epoch_of "$last_start" || true); h=1
      [ -n "$e" ] && h=$(( ($(date +%s) - e + 3599) / 3600 )) && [ "$h" -lt 1 ] && h=1
      log "merge news: the writer has no --since-commit yet: git-news --since ${h}h (air_asap not available yet:" \
        "the news waits on the timeline like any script)"
      "$RADIO_WRITER_BIN" git-news --repo "$ROOT" --since "${h}h" \
        --out-dir "$RADIO_HOME/scripts" ${off:+"$off"} >>"$RADIO_HOME/logs/station-news.log" 2>&1 &
    fi
    PIDS="$PIDS $!"
  fi
  # news_since: the player shows "merge news: writing… / voicing…" on its timeline until the news is voiced.
  [ -z "$cur" ] || put "$STATE" "{\"last_commit\":\"$cur\",\"last_start\":\"$(now)\"${since:+,\"news_since\":\"$since\"}}"
}

start_voice() {
  [ "${NO_VOICE:-0}" = 1 ] && return 0
  "$RADIO_VOICE_BIN" watch >>"$RADIO_HOME/logs/voice-watch.log" 2>&1 &
  VOICE_PID=$!; : >"$RADIO_HOME/state/station.voice-started"
  log "voice worker: radio-voice watch (pid $VOICE_PID)"
}

PIDS=""; VOICE_PID=""; PLAYER_PID=""; DONE=0
# shellcheck disable=SC2329 # invoked through the traps below
cleanup() {
  [ "$DONE" = 1 ] && return 0; DONE=1
  for p in $PIDS $VOICE_PID $PLAYER_PID; do kill_tree "$p"; done
  rm -f "$PIDFILE" "$KILLED"
  status stopped "off the air"
  log "station stopped"
  if [ -t 1 ] && [ -t 0 ]; then stty sane 2>/dev/null || true; fi
}
trap cleanup EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

log "station starting: root $ROOT, $BRANCH at $(short "$(master || true)"), restart mode $RESTART_MODE"
status starting "building"
if [ "${NO_BUILD:-0}" != 1 ]; then build_crates "$ROOT" --locked -q; fi
rm -f "$RESTART" "$KILLED"
if [ "${NO_RENDER:-0}" != 1 ]; then
  "$HERE/render_library.sh" >"$RADIO_HOME/logs/library.log" 2>&1 & PIDS="$PIDS $!"
fi
start_voice
watcher & PIDS="$PIDS $!"

# The player runs in the background of this shell (so a restart can signal it) but keeps the terminal: an
# async command's stdin would be /dev/null, so hand it the real one through fd 3.
exec 3<&0
while :; do
  merge_news
  "$RADIO_PLAYER_BIN" "$@" <&3 3<&- &
  PLAYER_PID=$!; echo "$PLAYER_PID" >"$PIDFILE"
  code=0; wait "$PLAYER_PID" || code=$?
  PLAYER_PID=""; rm -f "$PIDFILE"
  if [ -f "$KILLED" ]; then
    rm -f "$KILLED"; code=75
    # Killed mid-TUI: leave the alternate screen and show the cursor before the next start draws.
    if [ -t 1 ]; then stty sane <&3 2>/dev/null || true; printf '\033[?1049l\033[?25h'; fi
  fi
  [ "$code" = 75 ] || break
  log "player exited 75: restarting with the new build"
  # A new voice binary: restart the voice worker too (an unchanged one keeps working undisturbed).
  if [ -n "$VOICE_PID" ] && [ "$RADIO_VOICE_BIN" -nt "$RADIO_HOME/state/station.voice-started" ]; then
    kill_tree "$VOICE_PID"; start_voice
  fi
done
log "player exited $code: stopping the station"
exit "$code"
