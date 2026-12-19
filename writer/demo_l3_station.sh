#!/bin/sh
# L3: a full-station run with the local model writing the words while the real voice renders,
# silent (mpv --ao=null), measuring memory pressure. Throwaway RADIO_HOME (models linked from
# ~/.samurai-radio/models); a throwaway git repo gets a merge every GAP s, so the writer's watch
# worker asks the local model (in its llm-serve child) while radio-voice watch renders the last
# one and the player airs them over a test tone.
#   usage: demo_l3_station.sh WRITER_BIN VOICE_BIN PLAYER_BIN [SECONDS] [MERGES] [GAP] [IDLE]
# BACKEND=template: the same run with template words (the baseline: voice and player only).
# Prints a memory timeline (every 10 s), then: peak phys_footprint per process, the child's load/unload,
# memory free % (memory_pressure), swap used, swapins/swapouts and pageouts during the run, the
# scripts (origin, model), the segments, what aired, and validate.py on the spool.
set -eu
W=$1; V=$2; P=$3
SECS=${4:-420}; MERGES=${5:-5}; GAP=${6:-45}; IDLE=${7:-60}
BACKEND=${BACKEND:-local}
HERE=$(cd "$(dirname "$0")" && pwd)
VALIDATE=$HERE/../contracts/validate.py
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-l3.XXXXXX")
H=$T/home; R=$T/repo; M=$T/mem.tsv
mkdir -p "$H/scripts" "$H/segments" "$H/aired" "$H/logs" "$H/models"
ln -s "$HOME/.samurai-radio/models/llm" "$H/models/llm"
export RADIO_HOME="$H" RADIO_WRITER_FAKE_CALENDAR=off RADIO_WRITER_LLM_STATS=1
PIDS=""
cleanup() {
  for p in $PIDS; do kill -TERM "$p" 2>/dev/null || true; done
  sleep 2
  for p in $PIDS; do kill -KILL "$p" 2>/dev/null || true; done
  if [ "${KEEP:-0}" = 1 ]; then echo "kept: $T"; else rm -rf "$T"; fi
}
trap cleanup EXIT INT TERM

cat >"$H/config.toml" <<EOF
[writer]
interval_seconds = 15
max_per_hour = 30
roundup_min_events = 99
phrase_chance = 0.5
languages = ["ru", "es"]

[writer.llm]
backend = "$BACKEND"
fallback = []
idle_unload_secs = $IDLE
EOF

g() { git -C "$R" -c user.name="Ada Lovelace" -c user.email=ada@example.invalid -c commit.gpgsign=false "$@"; }
mkdir -p "$R"; g init -q -b master; echo "# demo" >"$R/README.md"; g add -A; g commit -qm "initial"
TRACKS="player writer voice studio desk"
merge() {
  n=$1; tr=$(echo "$TRACKS" | cut -d' ' -f$(( (n - 1) % 5 + 1 )))
  g checkout -qb "track/$tr-$n"
  echo "change $n" >>"$R/$tr.txt"; g add -A; g commit -qm "$tr: version 0.$n.1 adds feature $n with 3 fixes"
  g checkout -q master; g merge -q --no-ff -m "Merge track/$tr-$n: $tr feature $n" "track/$tr-$n"
}

ffmpeg -loglevel error -f lavfi -i "sine=frequency=220:duration=$((SECS + 120))" -ac 2 -b:a 64k "$T/music.mp3"

swap_mb() { sysctl -n vm.swapusage | sed -n 's/.*used = \([0-9.]*\)M.*/\1/p'; }
vm() { vm_stat | awk -v k="$1" -F: '$1 == k { gsub(/[ .]/, "", $2); print $2 }'; }
free_pct() { memory_pressure -Q 2>/dev/null | sed -n 's/.*percentage: \([0-9]*\)%.*/\1/p'; }
# phys_footprint in MB (RSS misses the Metal buffers of the model and the voice).
fp() {
  [ -n "$1" ] || return 0
  footprint -p "$1" 2>/dev/null | awk '/phys_footprint:/ {
    v = $2; u = $3; if (u == "KB") v /= 1024; else if (u == "GB") v *= 1024; else if (u == "B") v /= 1048576
    printf "%d", v; exit }' || true
}
child_of() { pgrep -P "$1" -f "llm-serve" 2>/dev/null | head -n 1 || true; }
SWAP0=$(swap_mb); SI0=$(vm Swapins); SO0=$(vm Swapouts); PO0=$(vm Pageouts)
echo "words by $BACKEND; RADIO_HOME=$H; repo $R; $SECS s, $MERGES merges every $GAP s, idle unload $IDLE s"
echo "before: memory free $(free_pct)%, swap used ${SWAP0} MB (other work on this Mac counts too)"

"$P" --headless --seconds "$SECS" --url "$T/music.mp3" --ao null >"$T/player.out" 2>"$T/player.err" &
PP=$!; PIDS="$PIDS $PP"
"$V" watch >"$T/voice.out" 2>"$T/voice.err" &
VP=$!; PIDS="$PIDS $VP"
"$W" watch --repo "$R" >"$T/written.txt" 2>"$T/writer.err" &
WP=$!; PIDS="$PIDS $WP"

printf 't\tfree%%\tswapMB\twriterMB\tchildMB\tvoiceMB\tplayerMB\tscripts\tsegments\n' >"$M"
T0=$(date +%s); t=0; next=20; n=0; shown=-10
echo
echo "   t  free%  swapMB  writer  llm-child  voice  scripts segments"
while [ "$t" -lt "$SECS" ]; do
  if [ "$n" -lt "$MERGES" ] && [ "$t" -ge "$next" ]; then
    n=$((n + 1)); merge "$n"; next=$((next + GAP))
  fi
  c=$(child_of "$WP")
  ns=$(find "$H/scripts" -name '*.json' | wc -l | tr -d ' ')
  ng=$(find "$H/segments" -maxdepth 1 -name '*.segment.json' | wc -l | tr -d ' ')
  line=$(printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s' "$t" "$(free_pct)" "$(swap_mb)" "$(fp "$WP")" \
    "$(fp "$c")" "$(fp "$VP")" "$(fp "$PP")" "$ns" "$ng")
  echo "$line" >>"$M"
  if [ "$t" -ge $((shown + 10)) ]; then
    shown=$t
    echo "$line" | awk -F'\t' '{ printf "%4s  %5s  %6s  %6s  %9s  %5s  %7s %8s\n", $1, $2, $3, $4, ($5 == "" ? "-" : $5), $6, $8, $9 }'
  fi
  sleep 2; t=$(($(date +%s) - T0))
done

SWAP1=$(swap_mb); SI1=$(vm Swapins); SO1=$(vm Swapouts); PO1=$(vm Pageouts)
echo
echo "== memory"
awk -F'\t' 'NR > 1 {
  if ($2 != "" && (minf == "" || $2 < minf)) minf = $2
  if ($4 > w) w = $4; if ($5 > c) c = $5; if ($6 > v) v = $6; if ($7 > p) p = $7
  if ($3 > s) s = $3
} END {
  printf "lowest memory free %s%%; peak footprint MB: writer %d, llm-serve child %d, voice %d, player %d; peak swap used %.0f MB\n", minf, w, c, v, p, s
}' "$M"
echo "swap used ${SWAP0} -> ${SWAP1} MB; during the run: swapins $((SI1 - SI0)), swapouts $((SO1 - SO0)), pageouts $((PO1 - PO0)) pages (16 KB)"
echo "child alive at the end: $([ -n "$(child_of "$WP")" ] && echo yes || echo 'no (unloaded after idle)')"
echo
echo "== local model (writer stderr, RADIO_WRITER_LLM_STATS)"
grep -iE "llm|load|tok/s|local" "$T/writer.err" | sed 's/^/  /' | tail -n 30 || true
echo
echo "== scripts (origin, model)"
for f in "$H"/scripts/*.json; do
  [ -f "$f" ] || continue
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print("  %-34s %-8s %-32s %s" % (d["id"][:34], d.get("origin"), d.get("model", "-"), d["text"][:110].replace("\n", " ")))' "$f"
done
echo
echo "== voice: $(find "$H/segments" -maxdepth 1 -name '*.segment.json' | wc -l | tr -d ' ') segment(s); player aired: $(find "$H/aired" -name '*.aired.json' | wc -l | tr -d ' ')"
grep -iE "error|panic" "$T/voice.err" | head -n 5 | sed 's/^/  voice: /' || true
echo
python3 "$VALIDATE" "$H"
if [ -n "${MEM_OUT:-}" ]; then cp "$M" "$MEM_OUT"; echo "memory timeline: $MEM_OUT"; fi
