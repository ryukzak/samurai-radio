#!/bin/sh
# V2c demo: fewer Spanish false alarms. Prints the language picked for English news lines with
# Spanish-looking names, the writer's Spanish and Russian phrases, and one mixed line (no model).
# Then renders the mixed line baked and plays it. SILENT=1: decode through mpv --ao=null.
# NO_RENDER=1: language check only.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
check() { # expected text
  got=$($BIN split --split none --text "$2" | awk -F' \\| ' '{print $2}' | tr -d ' ')
  if [ "$got" = "$1" ]; then r=ok; else r="WRONG, want $1:"; FAIL=1; fi
  printf "   %-3s %-4s %s\n" "$got" "$r" "$2"
}
FAIL=0
echo "== English lines with Spanish-looking names (V2b called these es):"
check en "Con Edison and Una Corp report earnings today."
check en "The ES module loader and Y combinator met."
check en "El Niño returns this winter."
check en "Los Angeles traffic is heavy."
echo
echo "== the writer's phrases:"
for s in "¡Ánimo, equipo!" "¡Buen trabajo, amigos!" "Sigan así, equipo." \
         "Que tengan un buen día, amigos." "¡Buenas noches, amigos!"; do check es "$s"; done
for s in "Добрый вечер, друзья!" "Вперёд, команда!" "Отличная работа, друзья!"; do check ru "$s"; done
LINE=${LINE:-"El Niño returns this winter, says Con Edison. ¡Ánimo, equipo! Вперёд, команда! Back to the music."}
echo
echo "== mixed line, per sentence (language = auto):"
$BIN split --text "$LINE" | sed 's/^/   /'
[ "$FAIL" = 0 ] || { echo "== language check FAILED"; exit 1; }
[ "${NO_RENDER:-0}" = 1 ] && { echo "== language check ok (NO_RENDER=1: no audio)"; exit 0; }
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-v2c.XXXXXX")
mkdir -p "$T/config"
echo "bake_effect = true" > "$T/config/voice.toml"
cat > "$T/v2c-mixed.script.json" <<JSON
{"v":1,"id":"v2c-mixed","kind":"aside","priority":10,
 "created_at":"2026-12-18T10:00:00Z","expires_at":"2099-01-01T00:00:00Z","target_seconds":12,
 "text":"$LINE"}
JSON
echo
echo "== render baked into $T:"
RADIO_HOME=$T $BIN render "$T/v2c-mixed.script.json" --out-dir "$T/out" 2>&1 | grep -E '^\s*\[|rendered' | sed 's/^ */   /'
if python3 -c 'import jsonschema' 2>/dev/null; then
  printf '   validate.py: '; python3 ../contracts/validate.py "$T/out"
fi
echo "== playing: $T/out/v2c-mixed.wav"
scripts/play.sh "$T/out/v2c-mixed.wav"
echo "== done. Remove with: rm -rf $T"
