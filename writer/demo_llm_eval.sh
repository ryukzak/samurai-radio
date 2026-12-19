#!/bin/sh
# make demo-llm-eval (L2): the writer's local models against claude on the frozen eval cases.
#   usage: demo_llm_eval.sh BIN [QUICK] [BACKENDS]
# Reads models from $RADIO_HOME/models/llm/ (default ~/.samurai-radio); writes nothing there.
# Report: writer/out/llm-eval.md and every run in writer/out/llm-eval.json (gitignored).
set -eu
BIN=$1
QUICK=${2:-}
BACKENDS=${3:-}
cd "$(dirname "$0")"
DIR=${RADIO_HOME:-$HOME/.samurai-radio}/models/llm
if [ -z "$BACKENDS" ]; then
  for m in qwen3-1.7b:Qwen3-1.7B-Q8_0.gguf qwen3-4b:Qwen3-4B-Instruct-2507-Q4_K_M.gguf; do
    name=${m%%:*}; file=${m#*:}
    if [ -s "$DIR/$file" ]; then
      BACKENDS="${BACKENDS:+$BACKENDS,}local:$name"
    else
      echo "skip local:$name: no $DIR/$file (radio-writer models download $name)"
    fi
  done
  if command -v "${RADIO_WRITER_CLAUDE:-claude}" >/dev/null 2>&1; then
    BACKENDS="${BACKENDS:+$BACKENDS,}claude"
  else
    echo "skip claude: no claude CLI on PATH"
  fi
fi
[ -n "$BACKENDS" ] || { echo "nothing to evaluate" >&2; exit 1; }
SEEDS=3
[ "$QUICK" = 1 ] && SEEDS=1
echo "== eval: $BACKENDS, $SEEDS run(s) per case (progress on stderr)"
"$BIN" eval --backends "$BACKENDS" --seeds "$SEEDS" --report out/llm-eval.md
