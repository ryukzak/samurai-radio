#!/bin/sh
# `make station`: the live station (G3). Like `make radio`, but it stays on air across merges:
#   - runs the player TUI in a loop: exit code 75 = restart with the new build, any other code = stop;
#   - watches the branch on air (the one checked out in the main checkout at start, normally master) every
#     STATION_POLL s; when it moves, builds the three crates in the
#     background (nice, log: $RADIO_HOME/logs/station-build.log) while the music plays, then asks the player
#     to restart (control/restart.json, contracts/README.md "Live station"). A failed build only reports an
#     error in status/station.status.json; the old build keeps playing;
#   - on every start where the branch moved since the last one, asks the writer for news about the merges in
#     between (git-news --since-commit ... --air-asap); radio-voice watch voices it, the player airs it asap.
#   - every helper (watcher, voice loop) exits by itself when the station's shell is gone (kill -9), and the
#     lock's pid files carry each process's start time, so a reused pid is never taken for a leftover.
# Env: RADIO_HOME, VOICE=<name> (the station voice for the jingle library; default radio-voice's, C; the
#   choices: `radio-voice voices`), NO_RENDER=1 (skip jingle rendering), NO_VOICE=1 (no voice worker), OFFLINE=1
#   (writer templates, no LLM), STATION_ROOT (repo to watch and build; default: the main checkout),
#   STATION_BRANCH (default: the branch checked out in STATION_ROOT at start, master when detached),
#   STATION_POLL (default 10 s), RESTART_MODE=file|kill (default file: ask
#   the player through control/restart.json, SIGTERM it if it has not taken the request in RESTART_WAIT s,
#   default 10; kill: SIGTERM at once; the player resumes its position from its state), NO_BUILD=1 (skip the
#   build at start), CARGO (default cargo), TUNE_IN=0 (no tune-in sound during the build at start; the other
#   TUNE_* knobs: lib_tune.sh).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
# The main checkout (merges land there), also when run from a worktree.
if [ -z "${STATION_ROOT:-}" ]; then
  STATION_ROOT=$(dirname "$(git -C "$HERE" rev-parse --path-format=absolute --git-common-dir)")
fi
ROOT=$STATION_ROOT; export ROOT STATION_ROOT
# The branch on air: the main checkout's at start (a station run while it has a branch checked out watches that
# branch, not master), unless STATION_BRANCH says otherwise.
BRANCH=${STATION_BRANCH:-$(git -C "$ROOT" symbolic-ref -q --short HEAD 2>/dev/null || true)}
BRANCH=${BRANCH:-master}
POLL=${STATION_POLL:-10}
RESTART_MODE=${RESTART_MODE:-file}
RESTART_WAIT=${RESTART_WAIT:-10}
# shellcheck source=integration/lib_env.sh
. "$HERE/lib_env.sh"
radio_env "$ROOT"
# shellcheck source=integration/lib_tune.sh
. "$HERE/lib_tune.sh"
mkdir -p "$RADIO_HOME/control" "$RADIO_HOME/state" "$RADIO_HOME/status"
LOG=$RADIO_HOME/logs/station.log
BUILD_LOG=$RADIO_HOME/logs/station-build.log
STATUS=$RADIO_HOME/status/station.status.json
STATE=$RADIO_HOME/state/station.json
RESTART=$RADIO_HOME/control/restart.json
PIDFILE=$RADIO_HOME/state/station.player.pid
KILLED=$RADIO_HOME/state/station.kill-restart
LOCK=$RADIO_HOME/state/station.lock
VOICE_ERR=$RADIO_HOME/state/station.voice-error

now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
# Never fatal under set -e: a full disk must not kill a helper loop (or the station) through its log.
log() { echo "$(now) $*" >>"$LOG" 2>/dev/null || true; }
master() { git -C "$ROOT" rev-parse --verify -q "refs/heads/$BRANCH"; }
short() { printf '%.9s' "$1"; }
json_str() { printf '%s' "$1" | tr '\n\r\t' '   ' | tr -d '\000-\037' | sed 's/\\/\\\\/g; s/"/\\"/g'; }
# put FILE CONTENT: write through FILE.tmp + rename, so readers never see half a file.
# The tmp name is per shell process, so two writers never share one (ST-1).
put() { printf '%s\n' "$2" >"$1.$$.tmp" && mv "$1.$$.tmp" "$1"; }
# status STATE MESSAGE: status/station.status.json (status v1; the track enum has no "station" yet, so the
# supervisor reports as part of the player: see integration/CHECKPOINT.md, decisions).
# Never fatal under set -e: a failed status write must not kill the watcher (ST-1).
status() {
  _st=$1; _msg=$2
  # A voice worker that died in the last 5 minutes is an error the station reports (ST-2).
  if [ "$_st" != stopped ] && [ -n "$(find "$VOICE_ERR" -mmin -5 2>/dev/null)" ]; then _st=error; _msg="$_msg; $(cat "$VOICE_ERR")"; fi
  set -- "$_st" "$_msg"
  put "$STATUS" "{\"v\":1,\"track\":\"player\",\"state\":\"$1\",\"message\":\"station: $(json_str "$2")\",\"updated_at\":\"$(now)\",\"pid\":$$}" || log "cannot write $STATUS"
}
# pid_put FILE PID: PID and its start time (ps lstart), so a later check tells that very process from a new
# one that got the same pid after a reboot or a long time. Never fatal.
pid_put() { printf '%s\n%s\n' "$2" "$(ps -o lstart= -p "$2" 2>/dev/null || true)" >"$1" 2>/dev/null || true; }
# pid_live FILE PATTERN: prints the pid in FILE when that process still runs (the same start time, when FILE
# has one) and its command line matches PATTERN; fails otherwise.
pid_live() {
  _pl=$(sed -n 1p "$1" 2>/dev/null | tr -cd 0-9); [ -n "$_pl" ] || return 1
  _pt=$(sed -n 2p "$1" 2>/dev/null)
  _pn=$(ps -o lstart= -p "$_pl" 2>/dev/null) && [ -n "$_pn" ] || return 1
  [ -z "$_pt" ] || [ "$_pn" = "$_pt" ] || return 1
  ps -o command= -p "$_pl" 2>/dev/null | grep -q -- "$2" || return 1
  echo "$_pl"
}
state_field() { [ -f "$STATE" ] && sed -n "s/.*\"$1\" *: *\"\([^\"]*\)\".*/\1/p" "$STATE" | head -n 1; }
# kill_tree PID: PID and everything it started (a worker's cargo, sleep, ...).
kill_tree() {
  _kids=$(pgrep -P "$1" 2>/dev/null || true)
  kill "$1" 2>/dev/null || true
  for _kid in $_kids; do kill_tree "$_kid"; done
}
# The first error of the last build in the build log (not an older build's).
last_build_error() {
  awk '/^=== /{n=0} {l[n++]=$0} END{for(i=0;i<n;i++) print l[i]}' "$BUILD_LOG" 2>/dev/null \
    | grep -m 1 -E '^(error|fatal)' || tail -n 1 "$BUILD_LOG"
}
epoch_of() { date -u -j -f '%Y-%m-%dT%H:%M:%SZ' "$1" +%s 2>/dev/null || date -u -d "$1" +%s 2>/dev/null; }

# --- the watcher: master moved -> build in the background -> ask the player to restart ----------------------
request_restart() {
  if [ "$RESTART_MODE" != kill ]; then
    put "$RESTART" "{\"v\":1,\"reason\":\"merge\",\"commit\":\"$1\",\"requested_at\":\"$(now)\"}" \
      || log "cannot write $RESTART"
    log "restart requested (control/restart.json, commit $(short "$1"))"
    _w=0
    while [ -f "$RESTART" ] && [ "$_w" -lt "$RESTART_WAIT" ]; do sleep 1; _w=$((_w + 1)); done
    [ -f "$RESTART" ] || return 0
    log "the player did not take control/restart.json in ${RESTART_WAIT}s: fallback, SIGTERM and relaunch"
    rm -f "$RESTART"
  fi
  if _pp=$(pid_live "$PIDFILE" radio-player); then
    : >"$KILLED" 2>/dev/null || log "cannot write $KILLED"
    log "restart: SIGTERM player $_pp"
    kill "$_pp" 2>/dev/null || true
  fi
}

watcher() {
  trap - EXIT INT TERM HUP
  seen=$(master || true); st=idle; msg="on air: branch $BRANCH, watching it at $(short "$seen")"
  if [ -n "$START_ERR" ]; then st=error; msg="$START_ERR; $msg"; fi
  while :; do
    # The station's shell is gone (killed hard): nobody to report to, stop (the next start cleans up).
    kill -0 "$STATION_PID" 2>/dev/null || exit 0
    status "$st" "$msg"
    sleep "$POLL"
    kill -0 "$STATION_PID" 2>/dev/null || exit 0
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
    echo "=== $(now) build $cur" >>"$BUILD_LOG" 2>/dev/null || true
    if CARGO="nice -n 10 ${CARGO:-cargo}" build_crates "$ROOT" --locked >>"$BUILD_LOG" 2>&1; then
      st=idle; msg="built $(short "$cur"); restarting the player"
      status "$st" "$msg"; log "$msg"
      request_restart "$cur"
      msg="on air: branch $BRANCH, watching it at $(short "$cur")"
    else
      err=$(last_build_error)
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
    news_help=$("$RADIO_WRITER_BIN" git-news --help 2>/dev/null || true)
    if printf '%s\n' "$news_help" | grep -q -- --since-commit; then
      # Breaking (air_asap) only when the station's repo is the writer's breaking-news focus (the repo the user
      # works in now, or pinned: `radio-writer focus`); otherwise the merges are regular news. A writer from
      # before the focus gets --air-asap (the old rule: merge news always breaks in).
      asap=--air-asap
      if printf '%s\n' "$news_help" | grep -q -- --air-asap-if-focus; then asap=--air-asap-if-focus; fi
      log "merge news: $BRANCH moved $(short "$last") -> $(short "$cur"); writer git-news --since-commit $asap"
      since=$last
      # A writer that fails puts last_commit back, so the next start asks again (ST-4). The state is
      # written first, so the put-back always comes after it.
      put "$STATE" "{\"last_commit\":\"$cur\",\"last_start\":\"$(now)\",\"news_since\":\"$since\"}" \
        || log "cannot write $STATE"
      (
        trap - EXIT INT TERM HUP
        rc=0
        "$RADIO_WRITER_BIN" git-news --repo "$ROOT" --since-commit "$last" "$asap" \
          --out-dir "$RADIO_HOME/scripts" ${off:+"$off"} >>"$RADIO_HOME/logs/station-news.log" 2>&1 || rc=$?
        if [ "$rc" != 0 ]; then
          log "merge news: the writer failed (exit $rc; logs/station-news.log): $(short "$last")..$(short "$cur") is tried again on the next start"
          put "$STATE" "{\"last_commit\":\"$last\",\"last_start\":\"$(now)\"}" || true
        fi
      ) &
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
  # A start without new merges keeps the news still on its way (asked for in the last 10 minutes), and its
  # start time (ST-8).
  e=$(epoch_of "$last_start" || true)
  if [ -z "$since" ] && [ -n "$last" ] && [ "$cur" = "$last" ] && [ -n "$e" ] \
    && [ $(($(date +%s) - e)) -lt 600 ]; then
    since=$(state_field news_since || true)
    if [ -n "$since" ]; then
      put "$STATE" "{\"last_commit\":\"$cur\",\"last_start\":\"$last_start\",\"news_since\":\"$since\"}" \
        || log "cannot write $STATE"
      return 0
    fi
  fi
  [ -n "$since" ] && return 0 # written above, before the writer started
  [ -z "$cur" ] || put "$STATE" "{\"last_commit\":\"$cur\",\"last_start\":\"$(now)\"}" || log "cannot write $STATE"
}

# The voice worker, supervised (ST-2): when it exits it is logged, reported in the status and started again
# after a backoff (5 s, doubling to 60 s; back to 5 s after a run of a minute or more). When the station's shell
# is gone (killed hard) the loop stops its worker and exits, so no worker is left behind voicing on its own.
voice_loop() {
  trap - EXIT INT TERM HUP
  _back=5
  while :; do
    kill -0 "$STATION_PID" 2>/dev/null || exit 0
    _t0=$(date +%s)
    "$RADIO_VOICE_BIN" watch >>"$RADIO_HOME/logs/voice-watch.log" 2>&1 &
    _vp=$!; log "voice worker: radio-voice watch (pid $_vp)"
    while kill -0 "$_vp" 2>/dev/null; do
      if ! kill -0 "$STATION_PID" 2>/dev/null; then kill_tree "$_vp"; exit 0; fi
      sleep 1
    done
    _vc=0; wait "$_vp" || _vc=$?
    if [ $(($(date +%s) - _t0)) -ge 60 ]; then _back=5; fi
    _e=$(tail -n 1 "$RADIO_HOME/logs/voice-watch.log" 2>/dev/null | cut -c1-160 || true)
    log "voice worker exited $_vc: restarting in ${_back}s (${_e})"
    put "$VOICE_ERR" "voice worker exited $_vc at $(now), restarting: $_e" || true
    sleep "$_back"
    _back=$((_back * 2)); [ "$_back" -le 60 ] || _back=60
  done
}
start_voice() {
  [ "${NO_VOICE:-0}" = 1 ] && return 0
  rm -f "$VOICE_ERR"
  voice_loop &
  VOICE_PID=$!; : >"$RADIO_HOME/state/station.voice-started"; pid_put "$LOCK/voice.pid" "$VOICE_PID"
}

# --- one station per RADIO_HOME (ST-1, ST-5) ----------------------------------------------------------------
# $LOCK is a directory (mkdir is atomic) holding the station's pid and its workers' pids, each with its start
# time (pid_put). A live holder: refuse. A dead one (killed hard): stop the workers it left behind, then take
# over. A pid is only taken for a leftover when the process has the recorded start time and the expected
# command, so a pid reused by an unrelated process (after a reboot) is never signalled.
if ! mkdir "$LOCK" 2>/dev/null; then
  old=$(sed -n 1p "$LOCK/pid" 2>/dev/null | tr -cd 0-9)
  if live=$(pid_live "$LOCK/pid" station.sh); then
    echo "station.sh: another station is already on air on $RADIO_HOME (pid $live); quit it first" >&2
    exit 1
  fi
  log "a station that was killed hard (pid ${old:-?}) left $LOCK: stopping what it left running"
  for f in "$LOCK/watcher.pid:station.sh" "$LOCK/voice.pid:station.sh" "$LOCK/library.pid:radio-voice" \
    "$LOCK/tune.pid:mpv" "$PIDFILE:radio-player"; do
    if p=$(pid_live "${f%:*}" "${f##*:}"); then log "stopping leftover pid $p ($(basename "${f%:*}"))"; kill_tree "$p"; fi
  done
  _i=0
  while p=$(pid_live "$PIDFILE" radio-player) && [ "$_i" -lt 50 ]; do sleep 0.2; _i=$((_i + 1)); done
  rm -rf "$LOCK"; mkdir "$LOCK"
fi
STATION_PID=$$
pid_put "$LOCK/pid" "$STATION_PID"

PIDS=""; VOICE_PID=""; PLAYER_PID=""; DONE=0; START_ERR=""
# shellcheck disable=SC2329 # invoked through the traps below
cleanup() {
  [ "$DONE" = 1 ] && return 0; DONE=1
  tune_stop
  for p in $PIDS $VOICE_PID $PLAYER_PID; do kill_tree "$p"; done
  rm -f "$PIDFILE" "$KILLED" "$VOICE_ERR"
  status stopped "off the air"
  rm -rf "$LOCK"
  log "station stopped"
  if [ -t 1 ] && [ -t 0 ]; then stty sane 2>/dev/null || true; fi
}
trap cleanup EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

log "station starting: root $ROOT, branch $BRANCH at $(short "$(master || true)"), restart mode $RESTART_MODE"
status starting "building: branch $BRANCH"
# The silent wait for the build at start: the tune-in sound (lib_tune.sh) plays and rises; it fades out by
# itself once the player is up (also after a failed build, when the previous build goes on air).
if [ "${NO_BUILD:-0}" != 1 ]; then
  TUNE_PLAYER_PIDFILE=$PIDFILE; tune_start "$HERE/tune/tune-in.ogg"
  [ -z "$TUNE_PID" ] || { pid_put "$LOCK/tune.pid" "$TUNE_PID"; status starting "building (tuning in): branch $BRANCH"; }
fi
# A failed build at start (ST-6): go on air with the previous build if there is one, and say so.
[ "${NO_BUILD:-0}" = 1 ] || echo "=== $(now) build at start" >>"$BUILD_LOG"
if [ "${NO_BUILD:-0}" != 1 ] && ! build_crates "$ROOT" --locked -q 2>>"$BUILD_LOG"; then
  err=$(last_build_error)
  if [ -x "$RADIO_PLAYER_BIN" ] && [ -x "$RADIO_WRITER_BIN" ] && [ -x "$RADIO_VOICE_BIN" ]; then
    START_ERR="build at start failed: $err (on air with the previous build; log: $BUILD_LOG)"
    log "$START_ERR"; status error "$START_ERR"
  else
    log "build at start failed and there is no previous build: $err (log: $BUILD_LOG)"
    echo "station.sh: the build failed and there is no previous build to play: $err (log: $BUILD_LOG)" >&2
    exit 1
  fi
fi
rm -f "$RESTART" "$KILLED"
if [ "${NO_RENDER:-0}" != 1 ]; then
  render_library "$ROOT" >"$RADIO_HOME/logs/library.log" 2>&1 & PIDS="$PIDS $!"
  pid_put "$LOCK/library.pid" "$!"
fi
start_voice
watcher & PIDS="$PIDS $!"; pid_put "$LOCK/watcher.pid" "$!"

# The player runs in the background of this shell (so a restart can signal it) but keeps the terminal: an
# async command's stdin would be /dev/null, so hand it the real one through fd 3.
exec 3<&0
while :; do
  merge_news
  "$RADIO_PLAYER_BIN" "$@" <&3 3<&- &
  PLAYER_PID=$!; pid_put "$PIDFILE" "$PLAYER_PID"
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
