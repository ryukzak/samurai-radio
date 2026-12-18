#!/bin/sh
# V2 demo: the voice worker on a throwaway $RADIO_HOME.
# fx-001/fx-002/fx-005 get rendered (highest priority first), fx-004 (expired) is skipped.
# SILENT=1: decode through mpv --ao=null instead of playing.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
FX=../contracts/fixtures/scripts
RADIO_HOME=$(mktemp -d "${TMPDIR:-/tmp}/radio-v2.XXXXXX")
export RADIO_HOME
mkdir -p "$RADIO_HOME/scripts"
for f in fx-001-breaking fx-002-roundup fx-004-expired fx-005-git-merge; do
  cp "$FX/$f.script.json" "$RADIO_HOME/scripts/"
done
echo "== RADIO_HOME=$RADIO_HOME"
echo "== scripts/ (id, kind, priority, expires_at):"
for f in "$RADIO_HOME"/scripts/*.script.json; do
  grep -E '"(id|kind|priority|expires_at)"' "$f" | tr -d ' ",' | paste -sd' ' -
done
$BIN settings --schema > "$RADIO_HOME/voice.settings.json"
echo
echo "== radio-voice watch --exit-when-idle (log also in $RADIO_HOME/watch.log)"
$BIN watch --exit-when-idle 2>&1 | grep -v '^\s*\[' | tee "$RADIO_HOME/watch.log"
echo
echo "== segments/:"
# shellcheck disable=SC2012 # a human-readable listing for the demo, not parsed
ls -l "$RADIO_HOME/segments" | sed 1d
echo
echo "== fx-004 (expired):"
grep 'fx-004' "$RADIO_HOME/watch.log" || true
[ ! -e "$RADIO_HOME/segments/fx-004-expired.segment.json" ] && echo "   no fx-004 segment: OK"
echo
echo "== status/voice.status.json:"
cat "$RADIO_HOME/status/voice.status.json"; echo
if python3 -c 'import jsonschema' 2>/dev/null; then
  echo "== contracts/validate.py (dev tool):"
  python3 ../contracts/validate.py "$RADIO_HOME"
fi
SEG=$RADIO_HOME/segments/fx-001-breaking.wav
echo
echo "== fx-001 (breaking: flash, voice, chime) as written (dry; the player adds the radio sound live): $SEG"
scripts/play.sh "$SEG"
$BIN radio "$SEG" "$RADIO_HOME/fx-001-on-air.wav"
echo "== the same through the voice's own am_1930s chain (roughly what the player will do): $RADIO_HOME/fx-001-on-air.wav"
scripts/play.sh "$RADIO_HOME/fx-001-on-air.wav"
echo "== done. Remove with: rm -rf $RADIO_HOME"
