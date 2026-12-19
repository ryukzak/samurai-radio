#!/bin/sh
# Builds a throwaway $RADIO_HOME for the programs demos (P3/P4) and prints
# its path.   demo/programs-home.sh [lead_seconds] [meeting_seconds]
# demo/slots-home.sh's library and silent music; a config.toml with the
# [schedule] clock off and one [[program]] ("Demo focus", the 2h focus
# preset) that starts by itself now (MANUAL); a day file with a meeting
# from the calendar (what the writer's calendar reader writes) starting on
# a whole minute at least `lead_seconds` (70) from now and lasting
# `meeting_seconds` (60): its reminder one minute before, its welcome back
# at its end, and a merge news that comes in 20 s into it. Every jingle is
# the library's station id. $H/meeting.env has the times (epoch seconds).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
lead=${1:-70}
len=${2:-60}
H=$(sh "$here/slots-home.sh" manual)
E=$(date +%s)
M=$(( (E + lead) / 60 * 60 + 60 ))
END=$(( M + len ))
utc() { date -u -r "$1" +%Y-%m-%dT%H:%M:%SZ; }
stamp() { date -r "$1" +%Y%m%d-%H%M; }
hm() { date -r "$1" +%H:%M; }
day=$(date +%Y-%m-%d)
tz=$(date +%z | sed 's/\(..\)$/:\1/')
cat > "$H/config.toml" <<TOML
[player]
air_mode = "manual"

[schedule]
enabled = false

[[program]]
name = "Demo focus"
preset = "focus-2h"
start = "$(hm "$E")"
length = "1h"
auto = true
mode = "manual"
meeting_fade_seconds = 4
TOML
B="$(stamp "$M")-meeting-5e1f0a2b"
LIB="library/lib-station-id-F"
slot() { # slot <id> <at epoch> <kind> <routine|-> <origin> <headline> <extra json>
  r=""; [ "$4" != - ] && r="\"routine\": \"$4\","
  cat <<J
    {"id": "$1", "at": "$(utc "$2")", "kind": "$3", $r "hardness": "hard", "origin": "$5",
     "state": "ready", "segment_id": "$LIB", "headline": "$6", "locked": false, "source_ids": [] $7}
J
}
uid=', "event_uid": "demo-sprint-review", "block_id": "'"$B"'"'
mkdir -p "$H/state"
cat > "$H/state/slots-$day.json" <<JSON
{
  "v": 1, "date": "$day", "tz": "$tz", "rev": 1,
  "blocks": [
    {"id": "$B", "type": "meeting", "starts_at": "$(utc "$M")", "ends_at": "$(utc "$END")",
     "action": "silence", "state": "upcoming", "title": "Sprint review", "event_uid": "demo-sprint-review"}
  ],
  "slots": [
$(slot "$(stamp $((M - 60)))-reminder-5e1f0a2b" $((M - 60)) routine meeting_before reminder "Sprint review in one minute" "$uid"),
$(slot "$(stamp $((M + 20)))-merge-7aa01c2" $((M + 20)) news - merge "Merged: program presets" ""),
$(slot "$(stamp "$END")-reminder-5e1f0a2b-after" "$END" routine meeting_after reminder "Welcome back, nice to see you again" "$uid")
  ]
}
JSON
printf 'E=%s\nM=%s\nEND=%s\n' "$E" "$M" "$END" > "$H/meeting.env"
echo "$H"
