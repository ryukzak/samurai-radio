#!/bin/sh
# S3 unattended demo: the player on the program clock, headless and silent
# (mpv --ao=null), with the stand-in writer (examples/fake_slot_writer,
# `plan`) and the stand-in voice (demo/fake-bin/radio-voice render). A
# throwaway RADIO_HOME (demo/slots-home.sh auto): two soft slots in the next
# two minutes. Run from player/ after `cargo build --release --examples`.
set -eu
H=$(sh demo/slots-home.sh auto)
export RADIO_HOME="$H"
FW=./target/release/examples/fake_slot_writer
echo "== RADIO_HOME=$H; the clock in config.toml [schedule] (every day, all day):"
grep -E '^(at|kind|routine|window_minutes) =' "$H/config.toml" | tr '\n' ' ' | sed 's/at = /\n  at = /g'; echo
echo "== 1. the writer fills the slots due in the next 5 min (radio-writer plan --ahead 5, stand-in)"
FAKE_PLAN_SLEEP=0.2 $FW plan --ahead 5 --json-progress | sed 's/^/  /'
echo "== 2. the voice voices their scripts (stand-in radio-voice render)"
for s in "$H"/scripts/slot-*.script.json; do
  FAKE_VOICE_SLEEP=0.1 demo/fake-bin/radio-voice render "$s" --out-dir "$H/segments" 2>/dev/null | sed "s|$H|\$RADIO_HOME|; s/^/  voiced: /"
done
$FW show
now_s=$(date +%S | sed 's/^0//')
secs=$(( 60 - now_s + 60 + 50 ))
echo "== 3. the player, AUTO, headless, silent, for $secs s: the slots air in their windows (over the music: no track end)"
./target/release/radio-player --headless --ao null --url "$H/music.wav" --seconds "$secs" > "$H/events.jsonl" || true
grep -E '"event":"(slot|duck|on_air|aired)"' "$H/events.jsonl" | grep -v '"state":"missed"' \
  | sed -E 's/"t":[0-9.]+,?//; s/"(file|music_volume|static_volume|priority|effect)":("[^"]*"|[0-9.null]+),?//g' | cut -c1-170 | sed 's/^/  /'
echo "  ($(grep -c '"state":"missed"' "$H/events.jsonl") slots of the day before now went missed (late) on start)"
echo "== 4. the day file after"
$FW show
echo "== 5. contracts/validate.py on what was written"
python3 ../contracts/validate.py "$H/state" "$H/scripts" "$H/segments" "$H/aired"
aired=0
for f in "$H"/aired/*slot-*; do [ -e "$f" ] && aired=$((aired + 1)); done
echo "slot airings in aired/: $aired (want 2)"
rm -rf "$H"
[ "$aired" -eq 2 ]
