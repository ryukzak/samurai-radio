#!/bin/sh
# Build the blind listening set from spike/takes/*.wav:
#   spike/blind/take_A.wav ... (radio chain applied, random order)
#   spike/blind/take_<next>_unprocessed.wav (one take without the chain, for accent judging)
#   spike/blind/.key.csv  (the mapping; do not open before scoring)
# Usage: scripts/make_blind.sh [RAW_SOURCE_TAKE.wav]   (default: a random take)
# The mapping goes only to .key.csv, never to stdout.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
OUT=spike/blind
[ -n "$(ls spike/takes/*.wav 2>/dev/null)" ] || { echo "no takes in spike/takes (run make spike-design)" >&2; exit 1; }
rm -rf "$OUT"; mkdir -p "$OUT"
echo "blind_file,source_take,processing" > "$OUT/.key.csv"
letters="A B C D E F G H I J K L M N O P Q R S T U V W X Y Z"
set -- "${1:-}"
raw_src=$1
ls spike/takes/*.wav | awk 'BEGIN { srand() } { print rand() "\t" $0 }' | sort | cut -f2 > "$OUT/.order"
i=0
for take in $(cat "$OUT/.order"); do
  i=$((i + 1)); L=$(echo $letters | cut -d' ' -f$i)
  "$BIN" radio "$take" "$OUT/take_$L.wav"
  echo "take_$L.wav,$(basename "$take"),am_1930s" >> "$OUT/.key.csv"
done
[ -n "$raw_src" ] || raw_src=$(awk 'BEGIN { srand() } { print rand() "\t" $0 }' "$OUT/.order" | sort | head -1 | cut -f2)
i=$((i + 1)); L=$(echo $letters | cut -d' ' -f$i)
cp "$raw_src" "$OUT/take_${L}_unprocessed.wav"
echo "take_${L}_unprocessed.wav,$(basename "$raw_src"),none" >> "$OUT/.key.csv"
rm "$OUT/.order"
# Record which take the current reference clip (used by spike-s5 / demo-v1-radio) came from.
if [ -f spike/ref/announcer.wav ]; then
  for t in spike/takes/*.wav; do
    cmp -s "$t" spike/ref/announcer.wav && echo "announcer_ref,$(basename "$t"),spike/ref/announcer.wav (clone reference)" >> "$OUT/.key.csv"
  done
fi
ls "$OUT"
