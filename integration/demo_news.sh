#!/bin/sh
# Integration demo (after the writer merge): local git history -> writer scripts -> station voice -> radio news.
# Env: VOICE=C|B|D (default C), SILENT=1, OFFLINE=1 (writer templates, no claude), REPO=path (default: this repo), WRITER_BIN=path
set -eu
# shellcheck source=integration/lib_audio.sh
. "$(cd "$(dirname "$0")" && pwd)/lib_audio.sh"
WRITER=${WRITER_BIN:-$(release_dir "$ROOT" writer)/radio-writer}
[ -x "$WRITER" ] || { echo "missing binary: $WRITER (build it: make -C writer build)" >&2; exit 1; }
OUT=$ROOT/integration/out/news; rm -rf "$OUT"; mkdir -p "$OUT/scripts"
OFF=""; [ "${OFFLINE:-0}" = 1 ] && OFF=--offline
echo "== 1. Writer: intro + news from the git history of ${REPO:-$ROOT}"
"$WRITER" intro --out-dir "$OUT/scripts" $OFF >/dev/null
"$WRITER" git-news --repo "${REPO:-$ROOT}" --since 7d --max 1 --out-dir "$OUT/scripts" $OFF >/dev/null
python3 "$ROOT/contracts/validate.py" "$OUT/scripts" | tail -1
for f in "$OUT"/scripts/*.script.json; do grep -q '"routine": "intro"\|"station_id"' "$f" && INTRO=$f || NEWS=$f; done
echo "INTRO: $(sed -n 's/^ *"text": "\(.*\)",*$/\1/p' "$INTRO")"; echo "NEWS:  $(sed -n 's/^ *"text": "\(.*\)",*$/\1/p' "$NEWS")"
echo "== 2. Voice $V + stings + 1930s AM sound (about a minute)"
jingle() { "$VOICE_BIN" jingle --script "$1" --sting "$2" --voice "$V" --tempo "${TEMPO:-1.05}" --out "$3" >/dev/null; }
jingle "$INTRO" chime "$OUT/intro.wav"
jingle "$NEWS" flash "$OUT/news.wav"
echo "== 3. On air"; play_wav "$OUT/intro.wav"; sleep 0.6; play_wav "$OUT/news.wav"
echo "Files: $OUT/intro.wav $OUT/news.wav"
