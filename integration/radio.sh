#!/bin/sh
# The single entrance: `make radio`. Starts the station's background workers, then opens the one TUI
# (the player). Quitting the TUI stops everything it started.
#   RADIO_HOME (default ~/.samurai-radio), VOICE=C|B|D|G (default C), NO_RENDER=1 (skip jingle rendering), TUNE_IN=0 (no
#   tune-in sound during the build; the other TUNE_* knobs: lib_tune.sh)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(dirname "$HERE")
# shellcheck source=integration/lib_env.sh
. "$HERE/lib_env.sh"
radio_env "$ROOT"
# shellcheck source=integration/lib_tune.sh
. "$HERE/lib_tune.sh"
PLAYER=$RADIO_PLAYER_BIN
PIDS=""
cleanup() { tune_stop; for p in $PIDS; do kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP
# The build is a silent wait: the tune-in sound plays meanwhile and fades out once the player is up.
tune_start "$HERE/tune/tune-in.ogg"
build_crates "$ROOT" -q

# Worker 1: jingle library. Renders integration/jingles/*.txt into segments/library/ (station voice + AM sound).
# `radio-voice library`: only jingles whose text changed are rendered again.
if [ "${NO_RENDER:-0}" != 1 ]; then
  render_library "$ROOT" >"$RADIO_HOME/logs/library.log" 2>&1 & PIDS="$PIDS $!"
fi
# Worker 2: voice. Voices every script that lands in scripts/ (studio, writer, station), one at a time;
# its queue length shows in the TUI's STATION panel (status/voice.status.json). AUTO_VOICE=0 turns it off.
if [ "${AUTO_VOICE:-1}" != 0 ]; then
  "$RADIO_VOICE_BIN" watch >"$RADIO_HOME/logs/voice-watch.log" 2>&1 & PIDS="$PIDS $!"
fi
# Later: radio-writer watch (local git news -> scripts/), only when automatic news is switched on.

"$PLAYER" "$@"
