#!/bin/sh
# V2b demo: one line in English, Russian and Spanish, rendered dry and baked into a temp dir.
# Prints the language chosen for each sentence, the sting/voice levels of the dry render, then
# plays the baked one. SILENT=1: decode through mpv --ao=null instead of playing.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
LINE=${LINE:-"Good evening, ladies and gentlemen! Добрый вечер, друзья! ¡Buenas noches, amigos! This is Samurai Radio."}
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-v2b.XXXXXX")
mkdir -p "$T/config"
cat > "$T/v2b-languages.script.json" <<JSON
{"v":1,"id":"v2b-languages","kind":"station_id","priority":10,
 "created_at":"2026-12-18T10:00:00Z","expires_at":"2099-01-01T00:00:00Z","target_seconds":10,
 "text":"$LINE"}
JSON
echo "== dir: $T"
echo "== line: $LINE"
echo
echo "== per-sentence languages (language = auto):"
$BIN split --text "$LINE" | sed 's/^/   /'
for mode in dry baked; do
  if [ $mode = dry ]; then echo "bake_effect = false" > "$T/config/voice.toml"; else echo "bake_effect = true" > "$T/config/voice.toml"; fi
  echo
  echo "== render $mode ($(cat "$T/config/voice.toml")):"
  RADIO_HOME=$T $BIN render "$T/v2b-languages.script.json" --out-dir "$T/$mode" 2>&1 | grep -E '^\s*\[|rendered' | sed 's/^ */   /'
done
echo
echo "== dry render: loudest 100 ms RMS of the chime vs the voice (station_id: 0.4 s, chime, gap, voice, 0.6 s)"
DRY=$T/dry/v2b-languages.wav
rms_peak() { # file start end -> loudest 100 ms RMS in dBFS
  ffmpeg -hide_banner -nostats -i "$1" -af "atrim=$2:$3,astats=length=0.1:metadata=0" -f null - 2>&1 \
    | awk '/Overall/{o=1} o && /RMS peak dB/{print $NF; exit}'
}
DUR=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$DRY")
CHIME_END=$(echo "0.4 + 1.74/1.05" | bc -l)
VOICE_START=$(echo "0.4 + (1.74+0.35)/1.05" | bc -l)
VOICE_END=$(echo "$DUR - 0.6" | bc -l)
C=$(rms_peak "$DRY" 0.4 "$CHIME_END"); V=$(rms_peak "$DRY" "$VOICE_START" "$VOICE_END")
printf '   chime %s dB, voice %s dB: chime %.1f dB under the voice\n' "$C" "$V" "$(echo "$V - ($C)" | bc -l)"
echo
echo "== segments:"
for mode in dry baked; do
  printf '   %-5s ' $mode; tr -d '\n' < "$T/$mode/v2b-languages.segment.json" | sed 's/  */ /g'; echo
done
if python3 -c 'import jsonschema' 2>/dev/null; then
  for mode in dry baked; do printf '   validate.py %s: ' $mode; python3 ../contracts/validate.py "$T/$mode"; done
fi
echo
echo "== playing the baked render: $T/baked/v2b-languages.wav"
scripts/play.sh "$T/baked/v2b-languages.wav"
echo "== dry render (the player adds the radio sound live): $DRY"
echo "== done. Remove with: rm -rf $T"
