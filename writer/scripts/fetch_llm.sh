#!/bin/sh
# L1/L3: download a local writer model into $RADIO_HOME/models/llm/, pinned to a known revision
# and checked by sha256. Now a wrapper around `radio-writer models download` (the pins, the size
# line and the free-space check live in writer/src/llm/models.rs).
# Usage: scripts/fetch_llm.sh [qwen3-4b|qwen3-1.7b]
set -eu
here="$(cd "$(dirname "$0")/.." && pwd)"
bin="$here/target/release/radio-writer"
[ -x "$bin" ] || (cd "$here" && cargo build --release --quiet)
exec "$bin" models download "${1:-qwen3-4b}"
