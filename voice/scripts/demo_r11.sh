#!/bin/sh
# R11 demo: the jingle library rendered in Rust (`radio-voice library`, no python, no shell stings).
# On a throwaway $RADIO_HOME: renders the 6 library jingles, renders again (all skipped, no model
# load), validates the segments, prints length and loudness per jingle, and compares them with the
# shell renders kept in out/r11-ab/<name>-old.wav (duration within 0.1 s, loudness within 0.5 LU)
# when those are there. Plays the news flash. SILENT=1: decode through mpv --ao=null instead.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
AB=out/r11-ab
RADIO_HOME=$(mktemp -d "${TMPDIR:-/tmp}/radio-r11.XXXXXX")
export RADIO_HOME
trap 'rm -rf "$RADIO_HOME"' EXIT
LIB=$RADIO_HOME/segments/library
echo "== voice model: $($BIN model-dir)"
echo "== radio-voice library (6 jingles, about 1.5 min)"
t0=$(date +%s)
$BIN library 2>&1 | grep -E '^(rendering|library)'
echo "   took $(( $(date +%s) - t0 )) s"
echo "== again: everything is up to date, so nothing renders"
$BIN library
echo "== validate.py"
python3 ../contracts/validate.py "$LIB" | tail -n 1
lufs() { ffmpeg -hide_banner -nostats -i "$1" -af ebur128=framelog=quiet -f null - 2>&1 | awk '/I:/ {v=$2} END {print v}'; }
dur() { ffprobe -v error -show_entries format=duration -of csv=p=0 "$1"; }
echo "== length and loudness (old = the shell pipeline, $AB/<name>-old.wav)"
bad=0
for w in "$LIB"/lib-*-B.wav; do
  n=$(basename "$w" .wav); n=${n#lib-}; n=${n%-B}
  d=$(dur "$w"); l=$(lufs "$w")
  if [ -f "$AB/$n-old.wav" ]; then
    od=$(dur "$AB/$n-old.wav"); ol=$(lufs "$AB/$n-old.wav")
    v=$(awk -v d="$d" -v od="$od" -v l="$l" -v ol="$ol" 'BEGIN {
      dd = d - od; dl = l - ol; ok = (dd < 0.1 && dd > -0.1 && dl <= 0.5 && dl >= -0.5)
      printf "old %6.2f s %6.1f LUFS  diff %+.3f s %+.1f LU  %s", od, ol, dd, dl, ok ? "ok" : "FAIL" }')
    case $v in *FAIL) bad=1 ;; esac
  else
    v="(no old render to compare)"
  fi
  printf '  %-14s new %6.2f s %6.1f LUFS  %s\n' "$n" "$d" "$l" "$v"
done
echo "== on air: news-flash"
scripts/play.sh "$LIB/lib-news-flash-B.wav"
if [ "$bad" != 0 ]; then echo "R11 demo: FAIL"; exit 1; fi
echo "R11 demo: PASS"
