#!/bin/sh
# The single entrance: `make radio`. Starts the station's background workers, then opens the one TUI
# (the player). Quitting the TUI stops everything it started.
#   RADIO_HOME (default ~/.samurai-radio), VOICE=B|D, NO_RENDER=1 (skip jingle rendering)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(dirname "$HERE")
export RADIO_HOME=${RADIO_HOME:-$HOME/.samurai-radio}
mkdir -p "$RADIO_HOME/scripts" "$RADIO_HOME/segments/library" "$RADIO_HOME/aired" "$RADIO_HOME/config" "$RADIO_HOME/logs"
PLAYER=$ROOT/player/target/release/radio-player
# Let the TUI find the writer and voice (Settings tabs, Preview, studio buttons) without installing them.
for c in writer voice; do [ -x "$ROOT/$c/target/release/radio-$c" ] || (cd "$ROOT/$c" && cargo build --release -q); done
export PATH="$ROOT/voice/target/release:$ROOT/writer/target/release:$PATH"
export RADIO_WRITER_BIN=$ROOT/writer/target/release/radio-writer RADIO_VOICE_BIN=$ROOT/voice/target/release/radio-voice
# Voice model weights are gitignored; use master's if present, else the voice worktree's.
if [ -z "${RADIO_VOICE_MODELS:-}" ] && [ ! -d "$ROOT/voice/models" ]; then
  export RADIO_VOICE_MODELS="$(dirname "$ROOT")/samurai-radio-wt/voice/voice/models"
fi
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
