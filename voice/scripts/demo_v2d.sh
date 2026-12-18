#!/bin/sh
# V2d demo: jingle kinds. The worker on a throwaway $RADIO_HOME renders fx-006 (routine intro),
# fx-007 (news), fx-008 (retro, today) and fx-001 (breaking) plus a closing routine; prints each
# segment's kind/routine/covers and length, validates them, and plays them in air order.
# SILENT=1: decode through mpv --ao=null instead of playing.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
FX=../contracts/fixtures/scripts
RADIO_HOME=$(mktemp -d "${TMPDIR:-/tmp}/radio-v2d.XXXXXX")
export RADIO_HOME
mkdir -p "$RADIO_HOME/scripts"
for f in fx-001-breaking fx-006-routine-intro fx-007-news fx-008-retro-day; do
  cp "$FX/$f.script.json" "$RADIO_HOME/scripts/"
done
# A closing routine, made from fx-006 (gets the longer closing_outro_silence).
sed -e 's/"intro"/"closing"/' -e 's/fx-006-routine-intro/demo-routine-closing/' \
    -e 's/"text": ".*"/"text": "That is all for today, ladies and gentlemen. Samurai Radio signing off. Good night!"/' \
    "$FX/fx-006-routine-intro.script.json" > "$RADIO_HOME/scripts/demo-routine-closing.script.json"
echo "== RADIO_HOME=$RADIO_HOME"
echo "== sting settings (descriptor defaults; change them in the TUI, group 'Stings'):"
$BIN settings --schema | python3 -c 'import json,sys
for s in json.load(sys.stdin)["settings"]:
    if s["key"] == "stings" or s["key"].startswith("sting_") or s["key"] == "closing_outro_silence":
        print("   %s = %s" % (s["key"], json.dumps(s["default"])))'
echo
echo "== radio-voice watch --exit-when-idle"
$BIN watch --exit-when-idle 2>&1 | grep -v '^\s*\[' | tee "$RADIO_HOME/watch.log"
echo
echo "== segments (id: kind routine covers, seconds):"
for f in "$RADIO_HOME"/segments/*.segment.json; do
  python3 -c 'import json,sys; s=json.load(open(sys.argv[1])); print("   %-22s kind=%-8s routine=%-8s covers=%-6s %5.2f s" % (s["id"], s["kind"], s.get("routine","-"), (s.get("covers") or {}).get("label","-"), s["duration_seconds"]))' "$f"
done
if python3 -c 'import jsonschema' 2>/dev/null; then
  echo "== contracts/validate.py (dev tool):"
  python3 ../contracts/validate.py "$RADIO_HOME/segments"
fi
for id in fx-006-routine-intro fx-001-breaking fx-007-news fx-008-retro-day demo-routine-closing; do
  echo "== play $id"
  scripts/play.sh "$RADIO_HOME/segments/$id.wav"
done
echo "== done. Remove with: rm -rf $RADIO_HOME"
