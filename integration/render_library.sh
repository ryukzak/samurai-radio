#!/bin/sh
# Render each predefined jingle into $RADIO_HOME/segments/library/<name>.segment.json + .wav (segment v1).
set -eu
# shellcheck source=integration/lib_audio.sh
. "$(cd "$(dirname "$0")" && pwd)/lib_audio.sh"
LIB=$RADIO_HOME/segments/library; mkdir -p "$LIB"
for f in "$ROOT"/integration/jingles/*.txt; do
  n=$(basename "$f" .txt); id="lib-$n-$V"; seg=$LIB/$id.segment.json
  [ -f "$seg" ] && [ "$seg" -nt "$f" ] && continue
  s=$(sed -n 's/^# sting: *//p' "$f" | head -1); t=$(grep -v '^#' "$f")
  echo "rendering $n"; render_jingle "$t" "${s:-chime}" "$LIB/$id.wav.tmp.wav"; mv "$LIB/$id.wav.tmp.wav" "$LIB/$id.wav"
  d=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$LIB/$id.wav")
  kind=station_id; [ "$s" = flash ] && kind=breaking
  python3 - "$seg" "$id" "$kind" "$d" "$t" <<'PY'
import json,sys,os
seg,i,k,d,t=sys.argv[1:]
o={"v":1,"id":i,"script_id":i,"kind":k,"priority":0,"expires_at":"2099-01-01T00:00:00Z","audio":i+".wav",
   "duration_seconds":round(float(d),2),"loudness_lufs":-16,"transcript":t}
open(seg+".tmp","w").write(json.dumps(o,indent=2)); os.replace(seg+".tmp",seg)
PY
done
echo "library ready"
