#!/bin/sh
# Play the blind set one take at a time, with a prompt in between. SILENT=1: no prompts, no sound.
set -eu
cd "$(dirname "$0")/.."
DIR=spike/blind
[ -n "$(ls $DIR/*.wav 2>/dev/null)" ] || { echo "no blind set yet: run 'make spike'" >&2; exit 1; }
echo "Blind set ($DIR):"
for f in $DIR/*.wav; do
  printf '  %-26s %5.1fs\n' "$(basename "$f")" "$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$f")"
done
echo
echo "Score each take 1-5 on: era/accent, showman energy + grin, intelligibility."
echo "take_*_unprocessed.wav is one of the takes without the radio chain (judge the accent)."
echo "The mapping is in $DIR/.key.csv; open it only after scoring."
echo
for f in $DIR/*.wav; do
  if [ "${SILENT:-0}" != 1 ]; then
    printf 'Press Enter to play %s (q + Enter to stop) ' "$(basename "$f")"
    read -r ans < /dev/tty || ans=q
    [ "$ans" = q ] && break
  else
    echo "playing $(basename "$f") (silent)"
  fi
  scripts/play.sh "$f"
done
echo "Done. Pick a favourite with: make pick-ref TAKE=<letter>"
