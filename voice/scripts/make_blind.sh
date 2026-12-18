#!/bin/sh
# Build the blind listening set from spike/takes/*.wav:
#   spike/blind/take_A.wav ... (radio chain applied, random order)
#   spike/blind/take_<next>_unprocessed.wav (one take without the chain, for accent judging)
#   spike/blind/.key.csv  (the mapping; do not open before scoring)
# Usage: scripts/make_blind.sh [RAW_SOURCE_TAKE.wav]   (default: a random take)
#
# File metadata must not give the mapping away: every blind file has the same length (the
# longest take + 2 s, rounded up) and the same 44.1 kHz mono s16 format. Each voice starts after
# a random 0.2-1.5 s lead and is padded with silence to that length, so a file's duration says
# nothing about its source take or its twin. The mapping goes only to .key.csv.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
OUT=spike/blind
[ -n "$(ls spike/takes/*.wav 2>/dev/null)" ] || { echo "no takes in spike/takes (run make spike-design)" >&2; exit 1; }
rm -rf "$OUT"; mkdir -p "$OUT"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/radio-blind.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM HUP
echo "blind_file,source_take,processing,lead_ms,total_s" > "$OUT/.key.csv"
letters="A B C D E F G H I J K L M N O P Q R S T U V W X Y Z"
raw_src=${1:-}

rnd() { od -An -N4 -tu4 /dev/urandom | tr -d ' '; }           # 32-bit random number
lead_ms() { echo $(( 200 + $(rnd) % 1301 )); }                 # 200..1500 ms
dur() { ffprobe -v error -show_entries format=duration -of csv=p=0 "$1"; }
TOTAL=$(for t in spike/takes/*.wav; do dur "$t"; done | sort -n | tail -1 | awk '{ print int($1 + 2) + 1 }')
# pad SRC DST LEAD_MS [extra ffmpeg output args]: LEAD_MS of silence, then fill to TOTAL seconds.
pad() {
  src=$1; dst=$2; lead=$3; shift 3
  ffmpeg -hide_banner -loglevel error -nostdin -y -i "$src" \
    -af "adelay=${lead}:all=1,apad=whole_dur=${TOTAL},atrim=end=${TOTAL}" \
    "$@" -c:a pcm_s16le -f wav "$dst"
}

for take in spike/takes/*.wav; do echo "$(rnd) $take"; done | sort -n | cut -d' ' -f2- > "$WORK/order"
i=0
while IFS= read -r take; do
  i=$((i + 1)); L=$(echo "$letters" | cut -d' ' -f$i)
  lead=$(lead_ms)
  pad "$take" "$WORK/padded.wav" "$lead"
  "$BIN" radio "$WORK/padded.wav" "$OUT/take_$L.wav"
  echo "take_$L.wav,$(basename "$take"),am_1930s,$lead,$TOTAL" >> "$OUT/.key.csv"
done < "$WORK/order"

if [ -z "$raw_src" ]; then
  n=$(wc -l < "$WORK/order" | tr -d ' ')
  raw_src=$(sed -n "$(( $(rnd) % n + 1 ))p" "$WORK/order")
fi
i=$((i + 1)); L=$(echo "$letters" | cut -d' ' -f$i)
lead=$(lead_ms)
pad "$raw_src" "$OUT/take_${L}_unprocessed.wav.tmp" "$lead" -ar 44100 -ac 1
mv "$OUT/take_${L}_unprocessed.wav.tmp" "$OUT/take_${L}_unprocessed.wav"
echo "take_${L}_unprocessed.wav,$(basename "$raw_src"),none (44.1 kHz resample only),$lead,$TOTAL" >> "$OUT/.key.csv"

# Record which take the current reference clip (used by spike-s5 / demo-v1-radio) came from.
if [ -f spike/ref/announcer.wav ]; then
  for t in spike/takes/*.wav; do
    cmp -s "$t" spike/ref/announcer.wav && echo "announcer_ref,$(basename "$t"),spike/ref/announcer.wav (clone reference),," >> "$OUT/.key.csv"
  done
fi
ls "$OUT"
