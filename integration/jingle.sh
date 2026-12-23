#!/bin/sh
# Play predefined jingles by hand (station voice + stings + 1930s AM sound).
#   integration/jingle.sh                 list the jingles
#   integration/jingle.sh NAME [NAME...]  render (cached) and play; "all" plays every one
#   integration/jingle.sh --text "..." [--sting chime|flash|none]
# Env: VOICE=C|B|D|G (station voice, default C), SILENT=1 (no sound), FRESH=1 (re-render), TEMPO=1.05
set -eu
# shellcheck source=integration/lib_audio.sh
. "$(cd "$(dirname "$0")" && pwd)/lib_audio.sh"
J=$ROOT/integration/jingles; OUT=$ROOT/integration/out/jingles; mkdir -p "$OUT"
if [ $# -eq 0 ]; then
  echo "Jingles (voice $V) - play one: make jingle NAME=<name>   or any text: make jingle TEXT=\"...\""
  for f in "$J"/*.txt; do n=$(basename "$f" .txt); printf "  %-14s %s\n" "$n" "$(sed -n 2p "$f" | cut -c1-70)..."; done; exit 0
fi
if [ "$1" = --text ]; then
  t=$2; s=${4:-chime}; o=$OUT/custom.wav
  echo "rendering custom jingle..."; render_jingle "$t" "$s" "$o"; echo "on air: $t"; play_wav "$o"; exit 0
fi
if [ "$1" = all ]; then set --; for f in "$J"/*.txt; do set -- "$@" "$(basename "$f" .txt)"; done; fi
for n in "$@"; do
  f=$J/$n.txt; [ -f "$f" ] || { echo "no jingle '$n' (run: make jingle)" >&2; exit 1; }
  t=$(grep -v '^#' "$f")
  o=$OUT/$n-$V.wav
  if [ "${FRESH:-0}" = 1 ] || [ ! -f "$o" ] || [ "$f" -nt "$o" ]; then
    echo "rendering $n (about 20-40 s)..."
    "$VOICE_BIN" jingle --file "$f" --voice "$V" --tempo "${TEMPO:-1.05}" --out "$o" >/dev/null
  fi
  echo "on air [$n]: $t"; play_wav "$o"; sleep 0.5
done
