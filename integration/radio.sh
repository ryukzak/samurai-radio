#!/bin/sh
# The single entrance: `make radio`. Starts the station's background workers, then opens the one TUI
# (the player). Quitting the TUI stops everything it started.
#   RADIO_HOME (default ~/.samurai-radio), VOICE=B|D, NO_RENDER=1 (skip jingle rendering)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(dirname "$HERE")
# shellcheck source=integration/lib_env.sh
. "$HERE/lib_env.sh"
radio_env "$ROOT"
PLAYER=$RADIO_PLAYER_BIN
build_crates "$ROOT" -q
PIDS=""
cleanup() { for p in $PIDS; do kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT INT TERM

# Worker 1: jingle library. Renders integration/jingles/*.txt into segments/library/ (station voice + AM sound).
# Stand-in for the voice track's render/watch mode (V2/V3); replaced by `radio-voice watch` then.
if [ "${NO_RENDER:-0}" != 1 ]; then
  "$HERE/render_library.sh" >"$RADIO_HOME/logs/library.log" 2>&1 & PIDS="$PIDS $!"
fi
# Worker 2: voice. Voices every script that lands in scripts/ (studio, writer, station), one at a time;
# its queue length shows in the TUI's STATION panel (status/voice.status.json). AUTO_VOICE=0 turns it off.
if [ "${AUTO_VOICE:-1}" != 0 ]; then
  "$RADIO_VOICE_BIN" watch >"$RADIO_HOME/logs/voice-watch.log" 2>&1 & PIDS="$PIDS $!"
fi
# Later: radio-writer watch (local git news -> scripts/), only when automatic news is switched on.

"$PLAYER" "$@"
