#!/bin/sh
# The single entrance: `make radio`. Starts the station's background workers, then opens the one TUI
# (the player). Quitting the TUI stops everything it started.
#   RADIO_HOME (default ~/.samurai-radio), VOICE=B|D, NO_RENDER=1 (skip jingle rendering)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(dirname "$HERE")
export RADIO_HOME=${RADIO_HOME:-$HOME/.samurai-radio}
mkdir -p "$RADIO_HOME/scripts" "$RADIO_HOME/segments/library" "$RADIO_HOME/aired" "$RADIO_HOME/config" "$RADIO_HOME/logs"
PLAYER=$ROOT/player/target/release/radio-player
[ -x "$PLAYER" ] || (cd "$ROOT/player" && cargo build --release -q)
PIDS=""
cleanup() { for p in $PIDS; do kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT INT TERM

# Worker 1: jingle library. Renders integration/jingles/*.txt into segments/library/ (station voice + AM sound).
# Stand-in for the voice track's render/watch mode (V2/V3); replaced by `radio-voice watch` then.
if [ "${NO_RENDER:-0}" != 1 ]; then
  "$HERE/render_library.sh" >"$RADIO_HOME/logs/library.log" 2>&1 & PIDS="$PIDS $!"
fi
# Later workers (added as tracks merge): radio-writer watch (local git news -> scripts/),
# radio-voice watch (scripts/ -> segments/).

"$PLAYER" "$@"
