#!/bin/sh
# C3 demo: the cast in the voice. The worker on a throwaway $RADIO_HOME (default cast: Buster Hale,
# voice C, the VM1 pick; Viola Brandt, voice G; baked am_1930s sound) renders
#   - texts/cast/cast-dialogue: a 3-line Buster / Viola / Buster dialogue (one segment),
#   - texts/cast/cast-buster and cast-viola: one single-voice jingle each,
#   - contracts fx-014 (pending): the 4-line retro duet,
# prints each segment's speaker/voice and the line times, validates, copies the audio to
# $OUT (default ~/.samurai-radio/cast-demo/) and plays it. SILENT=1: decode with mpv --ao=null.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
OUT=${OUT:-$HOME/.samurai-radio/cast-demo}
RADIO_HOME=$(mktemp -d "${TMPDIR:-/tmp}/radio-cast.XXXXXX")
export RADIO_HOME
mkdir -p "$RADIO_HOME/scripts" "$OUT"
printf '[voice]\nbake_effect = true\n' > "$RADIO_HOME/config.toml"
cp texts/cast/*.script.json "$RADIO_HOME/scripts/"
cp ../contracts/fixtures/pending/scripts/fx-014-retro-duet.script.json "$RADIO_HOME/scripts/"
echo "== RADIO_HOME=$RADIO_HOME (no [station] table: the default cast)"
echo "== radio-voice watch --exit-when-idle (about 30-90 s per jingle)"
$BIN watch --exit-when-idle >"$RADIO_HOME/watch.log" 2>&1 || {
  echo "voice worker failed:"; tail -20 "$RADIO_HOME/watch.log"; exit 1; }
grep -E 'voicing duet|render |wrote |note' "$RADIO_HOME/watch.log" | sed 's/^/   /'
echo
echo "== segments:"
for f in "$RADIO_HOME"/segments/*.segment.json; do
  python3 -c 'import json,sys
s=json.load(open(sys.argv[1]))
print("   %-18s speaker=%-7s voice=%-2s %5.2f s %s LUFS" % (s["id"], s.get("speaker","-"), s.get("voice","-"), s["duration_seconds"], s["loudness_lufs"]))
for l in s.get("lines", []):
    print("      %6.2f-%6.2f  %-7s (%s)  %s" % (l["start_seconds"], l["end_seconds"], l["speaker"], l["voice"], l["text"][:60]))' "$f"
done
if python3 -c 'import jsonschema' 2>/dev/null; then
  echo "== contracts/validate.py (dev tool):"
  python3 ../contracts/validate.py "$RADIO_HOME/segments"
fi
cp "$RADIO_HOME/segments/cast-dialogue.wav" "$OUT/dialogue.wav"
cp "$RADIO_HOME/segments/cast-buster.wav" "$OUT/buster.wav"
cp "$RADIO_HOME/segments/cast-viola.wav" "$OUT/viola.wav"
cp "$RADIO_HOME/segments/fx-014-retro-duet.wav" "$OUT/retro-duet.wav"
cp "$RADIO_HOME/segments/cast-dialogue.segment.json" "$OUT/dialogue.segment.json"
echo "== saved: $OUT/{dialogue,buster,viola,retro-duet}.wav"
for f in dialogue buster viola retro-duet; do
  echo "== play $f"
  scripts/play.sh "$OUT/$f.wav"
done
rm -rf "$RADIO_HOME"
