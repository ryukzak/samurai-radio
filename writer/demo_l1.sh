#!/bin/sh
# make demo-l1 (L1 spike): the `local` backend, a GGUF model (Qwen3-4B since L2; L1 measured Qwen3-1.7B Q8_0) with mistral.rs
# on Metal, its replies constrained to the JSON schema {text, title} (polish: + notes).
#   always (offline, silent, ~5 s): the backend without its model file falls back like any
#     failing backend (the template, or the next backend);
#   LOCAL=1: 20 generations by the local model (routine x4, retro x2, git news on this repo,
#     polish x4), each with its template next to it, plus load time, tokens/s, RSS and JSON
#     validity per reply, and 5 samples side by side. Needs the model:
#     radio-writer models download qwen3-4b (2.5 GB into ~/.samurai-radio/models/llm/).
# Every script written is checked by contracts/validate.py. A throwaway RADIO_HOME for config
# and scripts (the model is read from $RADIO_HOME/models/llm/, default ~/.samurai-radio).
#   usage: demo_l1.sh BIN [LOCAL] [MODEL]   (MODEL: qwen3-4b (default since L2) or qwen3-1.7b)
# The throwaway directory is removed on exit; the per-reply stats are kept in out/l1-stats.txt.
# shellcheck disable=SC2012
set -eu
BIN=$1
LOCAL=${2:-0}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VALIDATE=$ROOT/contracts/validate.py
NAME=${3:-qwen3-4b}
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-l1.XXXXXX")
trap 'rm -rf "$T"' EXIT INT TERM
H=$T/home
mkdir -p "$H" "$T/local" "$T/template" "$T/miss"
cfg() { printf '%s\n' "$@" >"$H/config.toml"; }
show() { jq -r '"   origin: \(.origin) | fallback_reason: \(.fallback_reason) | title: \(.title)"'; }

echo "== 1. backend = \"local\" with a missing model file: the template, with the reason"
cfg "[writer]" "languages = \"\"" "" "[writer.llm]" "backend = \"local\"" "model = \"$T/none.gguf\""
RADIO_WRITER_CLAUDE=/bin/false "$BIN" --home "$H" intro --out-dir "$T/miss" --json 2>/dev/null | tail -1 | show | sed "s|$T|\$T|g"
echo "   unknown model name:"
cfg "[writer]" "languages = \"\"" "" "[writer.llm]" "backend = \"local\"" "model = \"gpt-9\""
RADIO_WRITER_CLAUDE=/bin/false "$BIN" --home "$H" intro --out-dir "$T/miss" --json 2>/dev/null | tail -1 | show

if [ "$LOCAL" != 1 ]; then
  echo
  echo "(LOCAL=1 runs the model: make demo-l1 LOCAL=1)"
  python3 "$VALIDATE" "$T/miss"
  exit 0
fi

case "$NAME" in
  qwen3-1.7b) FILE=Qwen3-1.7B-Q8_0.gguf ;;
  *) FILE=Qwen3-4B-Instruct-2507-Q4_K_M.gguf ;;
esac
MODEL=${RADIO_HOME:-$HOME/.samurai-radio}/models/llm/$FILE
if [ ! -s "$MODEL" ]; then
  echo "no model at $MODEL: run radio-writer models download $NAME" >&2
  exit 1
fi
echo
echo "== 2. LOCAL=1: 20 generations by $(basename "$MODEL") ($(du -h "$MODEL" | cut -f1)), each with its template"
cfg "[writer]" "" "[writer.llm]" "backend = \"local\"" "model = \"$NAME\""
STATS=$T/stats
: >"$STATS"
run() { # LABEL ARGS...: once by the local model (stats to $STATS), once by the template
  label=$1; shift
  s=$(date +%s)
  RADIO_WRITER_LLM_STATS=1 RADIO_WRITER_CLAUDE=/bin/false /usr/bin/time -l "$BIN" --home "$H" "$@" \
    --out-dir "$T/local" 2>"$T/err" >/dev/null || true
  e=$(( $(date +%s) - s ))
  grep '^local-llm:' "$T/err" | sed "s/^/[$label] /" >>"$STATS"
  peak=$(awk '/peak memory footprint/ {printf "%d", $1/1048576}' "$T/err")
  n=$(grep -c 'local-llm: reply' "$T/err" || true)
  echo "   $label: $n replies in ${e} s (process peak footprint ${peak} MB)"
  echo "[$label] footprint $peak" >>"$STATS"
  "$BIN" --home "$H" "$@" --offline --out-dir "$T/template" >/dev/null 2>&1 || true
}
for r in intro closing station-id time-check; do run "routine $r" routine "$r"; done
run "retro day" retro --period day --repo "$ROOT"
run "retro week" retro --period week --repo "$ROOT"
run "git-news" git-news --repo "$ROOT" --since 14d --max 10

echo "   polish x4 (prints JSON, writes nothing):"
i=0
for d in "Ivan shipped the new player. It plays jingles between tracks now." \
         "CI is red on master: 3 tests failed in codegen after the merge." \
         "The voice crate renders a jingle in 4 seconds on Metal, twice as fast as last week." \
         "Reminder: team standup in ten minutes, room Kyoto."; do
  i=$((i + 1))
  RADIO_WRITER_LLM_STATS=1 /usr/bin/time -l "$BIN" --home "$H" polish --kind news --text "$d" >"$T/polish$i.json" 2>"$T/err" || true
  grep '^local-llm:' "$T/err" | sed "s/^/[polish $i] /" >>"$STATS"
  echo "     draft:    $d"
  jq -r '"     polished: \(.text)\n     title:    \(.title)\n     notes:    \(.notes)"' "$T/polish$i.json" 2>/dev/null || sed 's/^/     /' "$T/polish$i.json"
done

echo
echo "== 3. measurements"
grep 'loaded' "$STATS" | sed -E 's/.*loaded .* in ([0-9.]+) s.*/\1/' | sort -n | awk '{a[NR]=$1} END {printf "   model loads: %d, load time min %.2f s, median %.2f s, max %.2f s\n", NR, a[1], a[int((NR+1)/2)], a[NR]}'
grep 'local-llm: reply' "$STATS" | sed -E 's/.*completion tokens in ([0-9.]+) s \(([0-9.]+) tok\/s generate.*/\1 \2/' | sort -k2 -n |
  awk '{t+=$1; v[NR]=$2} END {printf "   replies: %d, generate tok/s min %.1f, median %.1f, max %.1f; mean reply time %.2f s\n", NR, v[1], v[int((NR+1)/2)], v[NR], t/NR}'
grep 'completion tokens' "$STATS" | sed -E 's/.* ([0-9]+) completion tokens.*/\1/' | awk '{s+=$1} END {printf "   completion tokens: mean %.0f per reply\n", s/NR}'
ok=$(grep -c 'json ok' "$STATS" || true); bad=$(grep -c 'json BAD' "$STATS" || true)
echo "   JSON valid (schema keys all strings): $ok of $((ok + bad))"
grep 'footprint' "$STATS" | awk '{print $NF}' | sort -n | tail -1 | sed 's/^/   process peak memory footprint (max over runs): /; s/$/ MB/'
grep 'local-llm: reply' "$STATS" | sed -E 's/.*RSS ([0-9]+) MB, peak ([0-9]+) MB.*/\1 \2/' | sort -n | tail -1 | awk '{printf "   RSS after a reply (max): %d MB; peak RSS (max): %d MB\n", $1, $2}'
origins=$(for f in "$T"/local/*.script.json; do jq -r .origin "$f"; done | sort | uniq -c | tr -s ' ' | tr '\n' ',')
echo "   scripts written by the local run, by origin: $origins"
for f in "$T"/local/*.script.json; do
  [ "$(jq -r .origin "$f")" = template ] && echo "   fell back: $(basename "$f" .script.json): $(jq -r '.sources[-1].title' "$f")"  || true
done

echo
echo "== 4. five side by side (local | template): routines, the daily retro, git news"
pick() { # the local scripts to show, one per line
  for g in station-intro routine-closing retro-day; do ls "$T"/local/$g*.script.json 2>/dev/null | head -1; done
  ls "$T"/local/git-*.script.json 2>/dev/null | head -2
}
for f in $(pick); do
  # The template twin: the same id (a routine's id carries the minute: any of that routine).
  tf=$T/template/$(basename "$f")
  [ -f "$tf" ] || tf=$(ls "$T"/template/"$(basename "$f" | cut -d- -f1-2)"*.script.json 2>/dev/null | head -1)
  [ -n "$tf" ] && [ -f "$tf" ] || continue
  echo "-- $(jq -r '.routine // .kind' "$f") ($(basename "$f" .script.json))"
  echo "   local    [$(jq -r .origin "$f")] $(jq -r .title "$f")"
  jq -r .text "$f" | fold -s -w 96 | sed 's/^/            /'
  echo "   template $(jq -r .title "$tf")"
  jq -r .text "$tf" | fold -s -w 96 | sed 's/^/            /'
done

echo
mkdir -p "$ROOT/writer/out" && cp "$T/stats" "$ROOT/writer/out/l1-stats.txt"
echo "per-reply stats: writer/out/l1-stats.txt"
python3 "$VALIDATE" "$T/local"
python3 "$VALIDATE" "$T/template"
