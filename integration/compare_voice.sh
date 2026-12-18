#!/bin/sh
# A/B the two voice pipelines on the same line, then play them: V1 (orchestrator stand-in: clone + stings +
# full ffmpeg am_1930s chain) and V2 (radio-voice render with your current $RADIO_HOME/config/voice.toml,
# baked so it is comparable). Change settings in the TUI (s > Voice), then run this again: no rebuild.
#   LINE="..." VOICE=B SILENT=1
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(dirname "$HERE"); export ROOT
# shellcheck source=integration/lib_audio.sh
. "$HERE/lib_audio.sh"
export RADIO_HOME="${RADIO_HOME:-$HOME/.samurai-radio}"
[ -d "$ROOT/voice/models" ] || export RADIO_VOICE_MODELS="${RADIO_VOICE_MODELS:-$WT/voice/voice/models}"
LINE=${LINE:-"Flash! This just in from the Samurai workshop: the player track has joined the main line, twelve changes strong! And now, back to the music!"}
OUT=$ROOT/integration/out/compare; rm -rf "$OUT"; mkdir -p "$OUT/v2"
echo "V1: rendering..."; render_jingle "$LINE" flash "$OUT/v1.wav"
python3 - "$OUT/s.script.json" "$LINE" <<'PY'
import json,sys
json.dump({"v":1,"id":"compare","kind":"breaking","priority":50,"created_at":"2026-12-18T12:00:00Z","expires_at":"2099-01-01T00:00:00Z","target_seconds":15,"text":sys.argv[2],"sources":[{"type":"station","title":"compare"}]},open(sys.argv[1],"w"))
PY
CFG=$RADIO_HOME/config/voice.toml; echo "V2: rendering with $( [ -f "$CFG" ] && tr '\n' ' ' < "$CFG" || echo defaults)"
TMPH=$(mktemp -d); mkdir -p "$TMPH/config"; [ -f "$CFG" ] && grep -v '^bake_effect' "$CFG" > "$TMPH/config/voice.toml"; echo "bake_effect = true" >> "$TMPH/config/voice.toml"
RADIO_HOME=$TMPH "$VOICE_BIN" render "$OUT/s.script.json" --out-dir "$OUT/v2" >/dev/null 2>&1
V2=$(find "$OUT/v2" -maxdepth 1 \( -name "*.wav" -o -name "*.m4a" \) | sort | head -1); rm -rf "$TMPH"
echo "-- V1"; play_wav "$OUT/v1.wav"; sleep 0.6; echo "-- V2"; play_wav "$V2"
echo "Files: $OUT/v1.wav  $V2"
