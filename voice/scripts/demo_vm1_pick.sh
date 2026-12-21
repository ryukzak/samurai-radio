#!/bin/sh
# VM1 pick demo: Buster Hale in his new voice C (texts/m4.desc seed 2, the VM1 blind round pick).
# Renders, once, on a throwaway $RADIO_HOME with the default cast (no [station] table; buster ->
# station-C, speed 1.08; viola -> station-G) and the baked am_1930s sound:
#   - texts/cast/cast-dialogue: Buster / Viola / Buster, one segment,
#   - texts/cast/cast-buster: Buster alone.
# The audio goes to $OUT (default ~/.samurai-radio/cast-demo-c/) and is kept; later runs only play
# it (RENDER=1 renders again). Before rendering it checks that ref/station-C.* is byte-identical to
# the VM1 reference (vm-takes-1/M4_seed2_ref.*) and that no llm-serve is running, and afterwards that
# every buster line was voiced in C at 1.08. SILENT=1: decode with mpv --ao=null.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
OUT=${OUT:-$HOME/.samurai-radio/cast-demo-c}
VM_TAKES=${VM_TAKES:-$HOME/.samurai-radio/vm-takes-1}
mkdir -p "$OUT"

if [ "${RENDER:-0}" = 1 ] || [ ! -f "$OUT/dialogue.wav" ] || [ ! -f "$OUT/buster.wav" ]; then
  if [ -f "$VM_TAKES/M4_seed2_ref.wav" ]; then
    cmp ref/station-C.wav "$VM_TAKES/M4_seed2_ref.wav"
    cmp ref/station-C.txt "$VM_TAKES/M4_seed2_ref.txt"
    echo "== ref/station-C.wav + .txt are byte-identical to the VM1 reference M4_seed2_ref (letter C)"
  fi
  if pgrep -f llm-serve >/dev/null; then
    echo "llm-serve is running: stop it first (16 GB RAM)"; exit 1
  fi
  RADIO_HOME=$(mktemp -d "${TMPDIR:-/tmp}/radio-vm1c.XXXXXX")
  export RADIO_HOME
  mkdir -p "$RADIO_HOME/scripts"
  printf '[voice]\nbake_effect = true\n' > "$RADIO_HOME/config.toml"
  cp texts/cast/cast-dialogue.script.json texts/cast/cast-buster.script.json "$RADIO_HOME/scripts/"
  echo "== RADIO_HOME=$RADIO_HOME (no [station] table: the default cast)"
  echo "== radio-voice watch --exit-when-idle (about 1-2 min)"
  $BIN watch --exit-when-idle >"$RADIO_HOME/watch.log" 2>&1 || {
    echo "voice worker failed:"; tail -20 "$RADIO_HOME/watch.log"; exit 1; }
  grep -E 'voicing|rendered|note' "$RADIO_HOME/watch.log" | sed 's/^/   /'
  # every buster line of the dialogue in C at 1.08 (2 of them), and both segments say so
  n=$(grep -c '(buster, voice C, speed 1.08)' "$RADIO_HOME/watch.log" || true)
  if [ "$n" != 2 ] || grep '(buster, voice' "$RADIO_HOME/watch.log" | grep -vq 'voice C, speed 1.08'; then
    echo "a buster line was not voiced in C at 1.08"; exit 1
  fi
  for id in cast-dialogue cast-buster; do
    python3 -c 'import json,sys; s=json.load(open(sys.argv[1])); assert (s["speaker"], s["voice"]) == ("buster", "C"), s' \
      "$RADIO_HOME/segments/$id.segment.json"
  done
  echo "== buster -> station-C at 1.08 in the log and in both segments"
  cp "$RADIO_HOME/watch.log" "$OUT/watch.log"
  cp "$RADIO_HOME/segments/cast-dialogue.wav" "$OUT/dialogue.wav"
  cp "$RADIO_HOME/segments/cast-buster.wav" "$OUT/buster.wav"
  cp "$RADIO_HOME/segments/cast-dialogue.segment.json" "$OUT/dialogue.segment.json"
  cp "$RADIO_HOME/segments/cast-buster.segment.json" "$OUT/buster.segment.json"
  rm -rf "$RADIO_HOME"
fi

echo "== segments in $OUT:"
for f in "$OUT/dialogue.segment.json" "$OUT/buster.segment.json"; do
  python3 -c 'import json,sys
s=json.load(open(sys.argv[1]))
print("   %-14s speaker=%-7s voice=%-2s %5.2f s %s LUFS" % (s["id"], s.get("speaker","-"), s.get("voice","-"), s["duration_seconds"], s["loudness_lufs"]))
for l in s.get("lines", []):
    print("      %6.2f-%6.2f  %-7s (%s)  %s" % (l["start_seconds"], l["end_seconds"], l["speaker"], l["voice"], l["text"][:60]))' "$f"
done
for f in dialogue buster; do
  echo "== play $f ($OUT/$f.wav)"
  scripts/play.sh "$OUT/$f.wav"
done
