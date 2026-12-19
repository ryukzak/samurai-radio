#!/bin/sh
# Programs (P3/P4) unattended demo: the real player, headless and silent
# (mpv --ao=null), on a live clock, MANUAL, in a throwaway RADIO_HOME
# (demo/programs-home.sh): the "Demo focus" program starts by itself, a
# one-minute meeting begins in 1-2 minutes. The music fades out and pauses,
# the merge news that comes in waits, the welcome back airs at the end, the
# music resumes where it paused, then the merge news. Run from player/
# after `cargo build --release --examples`.
set -eu
H=$(sh demo/programs-home.sh 70 60)
export RADIO_HOME="$H"
# shellcheck source=/dev/null
. "$H/meeting.env"
FW=./target/release/examples/fake_slot_writer
at() { date -r "$1" +%H:%M:%S; }
secs=$(( END + 40 - E ))
echo "== RADIO_HOME=$H"
echo "== the meeting (from the calendar): Sprint review $(at "$M")-$(at "$END"), silence"
echo "   reminder $(at $((M - 60))) · merge news comes in $(at $((M + 20))) · welcome back $(at "$END")"
$FW show
echo "== the player, MANUAL, headless, silent, for $secs s"
./target/release/radio-player --headless --ao null --url "$H/music.wav" --seconds "$secs" > "$H/events.jsonl" || true
grep -E '"event":"(program_start|meeting_silence|meeting_paused|meeting_end|meeting_over|on_air|aired|volume)"' "$H/events.jsonl" \
  | sed -E 's/"(file|static_volume|priority|effect|between_tracks|scheduled|kind|played_seconds|completed|reason|ends_at|until)":("[^"]*"|[0-9.a-z]+),?//g' \
  | sed 's/,}/}/' | cut -c1-150 | sed 's/^/  /'
echo "== the day file after"
$FW show
echo "== contracts/validate.py on what was written"
python3 ../contracts/validate.py "$H/state" "$H/aired"
ok=1
pos() { grep "\"event\":\"$1\"" "$H/events.jsonl" | sed -E 's/.*"position":([0-9.]+).*/\1/' | cut -c1-6; }
t_of() { grep "$1" "$H/events.jsonl" | head -1 | sed -E 's/.*"t":([0-9.]+).*/\1/'; }
echo "music paused at $(pos meeting_paused) s, came back at $(pos meeting_over) s (the same: it was paused)"
[ "$(pos meeting_paused)" = "$(pos meeting_over)" ] || { echo "FAIL: the position moved"; ok=0; }
grep -q '"event":"program_start"' "$H/events.jsonl" || { echo "FAIL: the program did not start"; ok=0; }
n=$(grep -c '"event":"aired"' "$H/events.jsonl" || true)
echo "jingles aired: $n (want 3: the reminder before, the welcome back, then the merge news)"
[ "$n" -eq 3 ] || ok=0
aired_in=$(awk -v a="$(t_of '"event":"meeting_paused"')" -v b="$(t_of '"event":"meeting_end"')" \
  -F'"t":' '/"event":"on_air"/ { split($2, x, /[,}]/); if (x[1] > a && x[1] < b) n++ } END { print n + 0 }' "$H/events.jsonl")
echo "jingles on air during the silence: $aired_in (want 0)"
[ "$aired_in" -eq 0 ] || ok=0
case "$H" in
  */radio-p3b.*) rm -rf "${H:?}" ;;
esac
if [ "$ok" -eq 1 ]; then echo "PASS"; else echo "FAIL"; exit 1; fi
