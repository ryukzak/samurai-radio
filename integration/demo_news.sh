#!/bin/sh
# Integration demo (after the writer merge): local git history -> writer scripts -> station voice -> radio news.
# Env: VOICE=B|D, SILENT=1, OFFLINE=1 (writer templates, no claude), REPO=path (default: this repo), WRITER_BIN=path
set -eu
# shellcheck source=integration/lib_audio.sh
. "$(cd "$(dirname "$0")" && pwd)/lib_audio.sh"
WRITER=${WRITER_BIN:-}; [ -n "$WRITER" ] || WRITER=$(pick "$ROOT/writer/target/release/radio-writer" "$WT/writer/writer/target/release/radio-writer")
OUT=$ROOT/integration/out/news; rm -rf "$OUT"; mkdir -p "$OUT/scripts"
OFF=""; [ "${OFFLINE:-0}" = 1 ] && OFF=--offline
echo "== 1. Writer: intro + news from the git history of ${REPO:-$ROOT}"
"$WRITER" intro --out-dir "$OUT/scripts" $OFF >/dev/null
"$WRITER" git-news --repo "${REPO:-$ROOT}" --since 7d --max 1 --out-dir "$OUT/scripts" $OFF >/dev/null
python3 "$ROOT/contracts/validate.py" "$OUT/scripts" | tail -1
text() { python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["text"])' "$1"; }
for f in "$OUT"/scripts/*.script.json; do grep -q '"station_id"' "$f" && INTRO=$f || NEWS=$f; done
echo "INTRO: $(text "$INTRO")"; echo "NEWS:  $(text "$NEWS")"
echo "== 2. Voice $V + stings + 1930s AM sound (about a minute)"
render_jingle "$(text "$INTRO")" chime "$OUT/intro.wav"
render_jingle "$(text "$NEWS")" flash "$OUT/news.wav"
echo "== 3. On air"; play_wav "$OUT/intro.wav"; sleep 0.6; play_wav "$OUT/news.wav"
echo "Files: $OUT/intro.wav $OUT/news.wav"
