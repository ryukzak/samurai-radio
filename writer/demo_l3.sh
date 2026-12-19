#!/bin/sh
# make demo-l3: the local model made production-ready (the default backend stays claude).
#   1. radio-writer models: the pinned models, their size, present, sha256 (verify hashes now);
#   2. radio-writer doctor: config, the words backend chain, claude, the local model (present,
#      sha256), the watch worker; once as configured, once with backend = local in a throwaway home;
#   3. the eval fixes: numbers in words, single punctuation and unnatural ru/es phrases (unit
#      tests), then the eval on every case once (local:qwen3-4b vs claude) with the new `digits`
#      check in the rubric and the pass bar;
#   4. STATION=1: the full-station run (writer watch with backend = local, radio-voice watch with
#      the real voice, the player, all silent) measuring memory pressure; ~6 min per run, first a
#      template-words baseline, then local.
# usage: demo_l3.sh WRITER_BIN [STATION] [MAIN_CHECKOUT]
set -eu
W=$1; STATION=${2:-}; MAIN=${3:-}
HERE=$(cd "$(dirname "$0")" && pwd)
cd "$HERE"
echo "== 1. radio-writer models"
"$W" models
"$W" models verify
echo
echo "== 2. radio-writer doctor (as configured)"
"$W" doctor || true
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-l3d.XXXXXX")
trap 'rm -rf "$T"' EXIT INT TERM
printf '[writer.llm]\nbackend = "local"\nfallback = ["claude"]\n' >"$T/config.toml"
echo "-- with backend = local, fallback = [\"claude\"] (throwaway home)"
"$W" --home "$T" doctor || true
echo
echo "== 3. eval fixes"
cargo test --release --quiet --lib -- numbers:: lang::tests::unnatural judge_tests polish:: 2>&1 | grep -E "test result|FAILED|panicked"
echo "-- every eval case once, local:qwen3-4b vs claude (~4 min; report out/llm-eval-l3.md)"
caffeinate -i "$W" eval --backends local:qwen3-4b,claude --seeds 1 --report out/llm-eval-l3.md 2>/dev/null
if [ "$STATION" = 1 ]; then
  [ -n "$MAIN" ] || MAIN=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")
  echo
  echo "== 4. full-station run (silent): baseline with template words, then backend = local"
  for b in template local; do
    echo "-- words by $b"
    BACKEND=$b caffeinate -i ./demo_l3_station.sh "$W" "$MAIN/voice/target/release/radio-voice" \
      "$MAIN/player/target/release/radio-player" 300 4 50 300
  done
fi
