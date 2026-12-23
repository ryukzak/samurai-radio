# shellcheck shell=sh
# The tune-in: while the station builds at start (no music yet), an old AM radio "tunes in" quietly,
# rising to the listening level; when the player is up it fades out over ~2 s and the music takes over.
# Shared by radio.sh (`make radio`) and station.sh (`make station`); the demo is tune/demo.sh.
#
# The sound is integration/tune/tune-in.ogg (made by tune/make-tune-in.sh, fully synthesized): 0-30 s the
# dial sweep with the volume ramp baked in, 30-50 s a steady tail that mpv loops (--ab-loop), so any wait
# length is covered without restarting the ramp.
#
# Env: TUNE_IN=0 turns it off. SILENT=1 plays it with --ao=null. TUNE_VOLUME (0-100, mpv volume; default:
# the listener's volume from $RADIO_HOME/state/player.json, else 70). TUNE_GRACE (s, default 1): wait after
# the player is up before the fade, so its stream starts under the tune. TUNE_READY_MAX (s, default 15): a
# player that runs but never starts its mpv still gets the handover then. TUNE_MAX (s, default 1200): the
# tune never plays longer than this. TUNE_MPV (default mpv). Log: $RADIO_HOME/logs/tune-in.log.
#
# The player's "up" signal (no contract change): state/player.lock holds the pid of the running player
# (it takes the lock at start, the kernel drops it at exit; station.sh also names the pid it started), and
# that player has started its mpv child.

TUNE_PID=""; TUNE_WATCH_PID=""; TUNE_SOCK=""
TUNE_LOOP_A=30; TUNE_LOOP_B=50
TUNE_FADE_STEPS=20 # x 0.1 s = the 2 s fade-out

tune_log() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) $*" >>"$RADIO_HOME/logs/tune-in.log" 2>/dev/null || true; }

# tune_volume: TUNE_VOLUME, else the listener's volume (the player's resume point), else 70.
tune_volume() {
  if [ -n "${TUNE_VOLUME:-}" ]; then echo "$TUNE_VOLUME"; return 0; fi
  _tv=$(sed -n 's/.*"volume" *: *\([0-9][0-9]*\).*/\1/p' "$RADIO_HOME/state/player.json" 2>/dev/null | head -n 1)
  echo "${_tv:-70}"
}

# tune_kill_tree PID: PID and everything it started.
tune_kill_tree() {
  _tk=$(pgrep -P "$1" 2>/dev/null || true)
  kill "$1" 2>/dev/null || true
  for _tc in $_tk; do tune_kill_tree "$_tc"; done
}

# tune_player: the pid of the running player, or nothing: state/player.lock (the TUI writes its pid there), or
# TUNE_PLAYER_PIDFILE (station.sh: the pid it started, also a headless player, which takes no lock).
tune_player() {
  for _tf in "$RADIO_HOME/state/player.lock" ${TUNE_PLAYER_PIDFILE:+"$TUNE_PLAYER_PIDFILE"}; do
    [ -f "$_tf" ] || continue
    # The first line: station.sh's pid files carry the process start time on the second.
    _tp=$(sed -n 1p "$_tf" 2>/dev/null | tr -cd 0-9)
    if [ -z "$_tp" ] || ! kill -0 "$_tp" 2>/dev/null; then continue; fi
    if ps -o command= -p "$_tp" 2>/dev/null | grep -q radio-player; then echo "$_tp"; return 0; fi
  done
  return 0
}

# tune_fade_out VOLUME: ramp mpv's volume to 0 over 2 s through its IPC socket, then quit it. Without nc or
# the socket it just stops it.
tune_fade_out() {
  if command -v nc >/dev/null 2>&1 && [ -S "$TUNE_SOCK" ]; then
    {
      _ti=1
      while [ "$_ti" -le "$TUNE_FADE_STEPS" ]; do
        printf '{"command":["set_property","volume",%s]}\n' "$(($1 * (TUNE_FADE_STEPS - _ti) / TUNE_FADE_STEPS))"
        sleep 0.1; _ti=$((_ti + 1))
      done
      echo '{"command":["quit"]}'
    } | nc -U -w 2 "$TUNE_SOCK" >/dev/null 2>&1 || true
  fi
  _ti=0
  while kill -0 "$TUNE_PID" 2>/dev/null && [ "$_ti" -lt 10 ]; do sleep 0.1; _ti=$((_ti + 1)); done
  kill "$TUNE_PID" 2>/dev/null || true
  rm -f "$TUNE_SOCK"
  tune_log "tune-in: stopped (pid $TUNE_PID)"
}

# tune_watch OWNER VOLUME (in the background): hands over to the player once it is up; stops the tune if
# OWNER (the station's shell) is gone, e.g. killed hard, so no mpv is ever left behind.
tune_watch() {
  trap - EXIT INT TERM HUP
  _t0=$(date +%s); _seen=""; _why=""
  while kill -0 "$TUNE_PID" 2>/dev/null; do
    if ! kill -0 "$1" 2>/dev/null; then
      tune_log "tune-in: the station ($1) is gone: stopping"; kill "$TUNE_PID" 2>/dev/null || true; rm -f "$TUNE_SOCK"; return 0
    fi
    _p=$(tune_player)
    if [ -n "$_p" ]; then
      [ -n "$_seen" ] || _seen=$(date +%s)
      if pgrep -P "$_p" -f mpv >/dev/null 2>&1; then _why="the player is up (pid $_p, its mpv runs)"; break; fi
      if [ $(($(date +%s) - _seen)) -ge "${TUNE_READY_MAX:-15}" ]; then
        _why="the player runs for ${TUNE_READY_MAX:-15} s (pid $_p) without its mpv"; break
      fi
    fi
    if [ $(($(date +%s) - _t0)) -ge "${TUNE_MAX:-1200}" ]; then _why="played for ${TUNE_MAX:-1200} s"; break; fi
    sleep 0.2
  done
  kill -0 "$TUNE_PID" 2>/dev/null || return 0
  tune_log "tune-in: $_why after $(($(date +%s) - _t0)) s: fading out"
  sleep "${TUNE_GRACE:-1}"
  tune_fade_out "$2"
}

# tune_start FILE: play FILE (the tune) in the background, looping its tail, and start the handover watcher.
# Sets TUNE_PID (mpv) and TUNE_WATCH_PID. Does nothing with TUNE_IN=0, without mpv or without FILE.
tune_start() {
  [ "${TUNE_IN:-1}" != 0 ] || { tune_log "tune-in: off (TUNE_IN=0)"; return 0; }
  command -v "${TUNE_MPV:-mpv}" >/dev/null 2>&1 || { tune_log "tune-in: no mpv, no tune"; return 0; }
  [ -f "$1" ] || { tune_log "tune-in: missing $1, no tune"; return 0; }
  mkdir -p "$RADIO_HOME/state" "$RADIO_HOME/logs"
  TUNE_SOCK=$RADIO_HOME/state/tune-in.$$.sock
  rm -f "$TUNE_SOCK"
  _tvol=$(tune_volume); _tao=""
  [ "${SILENT:-0}" != 1 ] || _tao=--ao=null
  "${TUNE_MPV:-mpv}" --no-config --no-video --really-quiet --input-terminal=no --volume="$_tvol" \
    --ab-loop-a="$TUNE_LOOP_A" --ab-loop-b="$TUNE_LOOP_B" --input-ipc-server="$TUNE_SOCK" ${_tao:+"$_tao"} \
    "$1" </dev/null >/dev/null 2>&1 &
  TUNE_PID=$!
  tune_log "tune-in: playing $1 (pid $TUNE_PID, volume $_tvol${_tao:+, $_tao})"
  tune_watch "$$" "$_tvol" &
  TUNE_WATCH_PID=$!
}

# tune_stop: stop the tune at once (every exit path: build failure without a player, Ctrl-C, quit, crash).
tune_stop() {
  [ -z "$TUNE_WATCH_PID" ] || tune_kill_tree "$TUNE_WATCH_PID"
  if [ -n "$TUNE_PID" ] && kill -0 "$TUNE_PID" 2>/dev/null; then
    kill "$TUNE_PID" 2>/dev/null || true
    tune_log "tune-in: stopped on exit (pid $TUNE_PID)"
  fi
  [ -z "$TUNE_SOCK" ] || rm -f "$TUNE_SOCK"
  TUNE_PID=""; TUNE_WATCH_PID=""
}
