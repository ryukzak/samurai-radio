#!/bin/sh
# V2e demo: the voice reads [voice] from ONE $RADIO_HOME/config.toml (contracts "Settings (v1)").
#  1. migration: old config/voice.toml + config/player.toml + writer.toml -> a self-documenting
#     config.toml (old files renamed *.migrated);
#  2. race: four programs start at once on another home -> exactly one config.toml;
#  3. live: `radio-voice watch` picks up an in-place edit and a rename-over edit within ~1 s,
#     reports a broken edit in its status file and keeps the last good values, then renders a
#     jingle with the new settings.
# Everything runs on throwaway homes; your ~/.samurai-radio is never touched.
# SILENT=1: decode the jingle through mpv --ao=null instead of playing it.
set -eu
cd "$(dirname "$0")/.."
BIN=$PWD/target/release/radio-voice
DATA=$PWD/tests/data/migrate
RADIO_HOME=$(mktemp -d "${TMPDIR:-/tmp}/radio-v2e.XXXXXX")
export RADIO_HOME
CFG=$RADIO_HOME/config.toml

echo "== 1. migration  (RADIO_HOME=$RADIO_HOME)"
mkdir -p "$RADIO_HOME/config"
cp "$DATA/config/player.toml" "$DATA/config/voice.toml" "$RADIO_HOME/config/"
printf 'languages = "ru,es"\n' > "$RADIO_HOME/config/writer.toml"
cp "$DATA/writer.toml" "$RADIO_HOME/writer.toml"
echo "-- old config/voice.toml:"; sed 's/^/   /' "$RADIO_HOME/config/voice.toml"
echo "-- radio-voice settings:"
$BIN settings 2>&1 | sed 's/^/   /'
echo "-- files now:"; (cd "$RADIO_HOME" && ls config.toml writer.toml* config/) | sed 's/^/   /'
echo "-- config.toml:"; sed 's/^/   | /' "$CFG"

echo
echo "== 2. race: four programs migrate the same home at once"
H2=$(mktemp -d "${TMPDIR:-/tmp}/radio-v2e-race.XXXXXX")
mkdir -p "$H2/config"; printf 'speed = 1.1\n' > "$H2/config/voice.toml"
for i in 1 2 3 4; do RADIO_HOME=$H2 $BIN settings > "$H2/out$i.txt" 2>&1 & done
wait
grep -h "created\|another program" "$H2"/out*.txt | sed 's/^/   /'
echo "   speed seen by each: $(grep -h 'speed:' "$H2"/out*.txt | tr -d ' ,' | tr '\n' ' ')"
# shellcheck disable=SC2010,SC2012  # demo listing, file names are ours
echo "   files: $(cd "$H2" && ls | grep -v '^out' | tr '\n' ' ') config/: $(ls "$H2/config" | tr '\n' ' ')"
rm -rf "$H2"

echo
echo "== 3. live reload in radio-voice watch (loading the model first)"
LOG=$RADIO_HOME/watch.log
STATUS=$RADIO_HOME/status/voice.status.json
$BIN watch --poll-ms 500 > "$LOG" 2>&1 &
WATCH=$!
trap 'kill $WATCH 2>/dev/null || true' EXIT INT TERM
until grep -q "config (" "$LOG"; do sleep 0.2; kill -0 $WATCH || { cat "$LOG"; exit 1; }; done
grep "config (" "$LOG" | sed 's/^/   /'
# Wait until the log grows a line matching $1 (at most 3 s); print it with the delay.
waitlog() {
  t0=$(python3 -c 'import time; print(time.time())')
  n=0
  until tail -n +"$MARK" "$LOG" | grep -q "$1"; do
    sleep 0.05; n=$((n+1)); [ $n -lt 60 ] || { echo "   (not seen in 3 s)"; return 0; }
  done
  dt=$(python3 -c "import time; print('%.2f' % (time.time()-$t0))")
  tail -n +"$MARK" "$LOG" | grep "$1" | tail -1 | sed "s/^/   [+${dt} s] /"
}
mark() { MARK=$(($(wc -l < "$LOG") + 1)); }
status() { python3 -c 'import json,sys; print("   status:", json.load(open(sys.argv[1]))["message"])' "$STATUS"; }

echo "-- edit in place (like vim/nano): speed = 1.2 -> 0.9"
mark; sed 's/^speed = 1.2$/speed = 0.9/' "$CFG" > "$CFG.new"; cat "$CFG.new" > "$CFG"; rm "$CFG.new"
waitlog "config reloaded"
echo "-- write a new file and rename it over (like VS Code / the TUI): # stings = true -> stings = false"
mark; sed 's/^# stings = true$/stings = false/' "$CFG" > "$CFG.tmp"; mv "$CFG.tmp" "$CFG"
waitlog "config reloaded"; sleep 0.3; status
echo "-- a broken edit: 'speed = = 1.1'"
mark; cp "$CFG" "$RADIO_HOME/good.toml"; sed 's/^speed = 0.9$/speed = = 1.1/' "$RADIO_HOME/good.toml" > "$CFG"
waitlog "config: "; sleep 0.3; status
echo "-- a value out of range: speed = 7 (the other keys still apply)"
mark; sed -e 's/^speed = 0.9$/speed = 7/' -e 's/^voice = "D"$/voice = "B"/' "$RADIO_HOME/good.toml" > "$CFG"
waitlog "out of range"; waitlog "config reloaded"; sleep 0.3; status
echo "-- fixed: speed = 1.15"
mark; sed -e 's/^speed = 0.9$/speed = 1.15/' -e 's/^voice = "D"$/voice = "B"/' "$RADIO_HOME/good.toml" > "$CFG"
waitlog "config reloaded"; sleep 0.3; status

echo "-- a script arrives: rendered with voice B, speed 1.15, stings off"
mark; mkdir -p "$RADIO_HOME/scripts"
cp ../contracts/fixtures/scripts/fx-006-routine-intro.script.json "$RADIO_HOME/scripts/"
until grep -q "wrote .*fx-006\|FAILED" "$LOG"; do sleep 0.5; done
tail -n +"$MARK" "$LOG" | grep -v '^\s*\[' | sed 's/^/   /'
kill $WATCH; wait $WATCH 2>/dev/null || true
if python3 -c 'import jsonschema' 2>/dev/null; then
  echo "== contracts/validate.py (dev tool):"
  python3 ../contracts/validate.py "$RADIO_HOME/segments" "$RADIO_HOME/status"
fi
echo "== play fx-006"
scripts/play.sh "$RADIO_HOME/segments/fx-006-routine-intro.wav"
echo "== done. Remove with: rm -rf $RADIO_HOME"
