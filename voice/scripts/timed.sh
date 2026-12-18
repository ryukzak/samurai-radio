#!/bin/sh
# Run a radio-voice render under /usr/bin/time -l and append one row to $TIMINGS_CSV
# (default spike/timings.csv).
# Usage: scripts/timed.sh LABEL radio-voice-args...   (--stats is added automatically)
set -eu
cd "$(dirname "$0")/.."
LABEL=$1; shift
CSV=${TIMINGS_CSV:-spike/timings.csv}
mkdir -p spike/logs
LOG=spike/logs/$LABEL.log
STATS=spike/logs/$LABEL.json
[ -f "$CSV" ] || echo "date,label,model,mode,chunks,chars,audio_s,load_s,prompt_s,synth_s,wall_s,rtf_synth,rtf_wall,max_rss_mb,peak_footprint_mb" > "$CSV"

/usr/bin/time -l ./target/release/radio-voice "$@" --stats "$STATS" 2> "$LOG" || { cat "$LOG" >&2; exit 1; }
grep -E '^\s+\[|^wrote|^device' "$LOG" >&2 || true

j() { sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p" "$STATS"; }
wall=$(awk '/ real / {print $1}' "$LOG")
rss=$(awk '/maximum resident set size/ {printf "%.0f", $1/1048576}' "$LOG")
foot=$(awk '/peak memory footprint/ {printf "%.0f", $1/1048576}' "$LOG")
audio=$(j audio_s)
rtfw=$(awk -v w="$wall" -v a="$audio" 'BEGIN { if (a > 0) printf "%.3f", w/a; else print 0 }')
row="$(date -u +%Y-%m-%dT%H:%M:%SZ),$LABEL,$(j model),$(j mode),$(j chunks),$(j chars),$audio,$(j load_s),$(j prompt_s),$(j synth_s),$wall,$(j rtf),$rtfw,$rss,$foot"
echo "$row" >> "$CSV"
echo "timing: wall ${wall}s for ${audio}s audio (rtf_wall $rtfw), max RSS ${rss} MB, peak footprint ${foot} MB" >&2
