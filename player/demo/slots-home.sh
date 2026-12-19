#!/bin/sh
# Builds a throwaway $RADIO_HOME for the slot demos (S3) and prints its path.
#   demo/slots-home.sh [manual|auto]
# The P3b library (demo/p3b-home.sh --no-feed), 10 minutes of silent music
# (music.wav, ffmpeg), and a config.toml whose [schedule] clock runs every
# day, all day, with two soft slots in the next minutes: news at the next
# minute and a time check at the one after (2-minute windows), so they air
# while you watch. [player] air_mode is the argument (default manual).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mode=${1:-manual}
home=$(sh "$here/p3b-home.sh" --no-feed)
# fx-002 waits in segments/ in the P3b demos; here the slots are the show.
rm -f "$home/segments/fx-002-roundup.segment.json" "$home/segments/fx-002-roundup.m4a"
m=$(date +%M | sed 's/^0//')
m1=$(printf '%02d' $(( (m + 1) % 60 )))
m2=$(printf '%02d' $(( (m + 2) % 60 )))
cat > "$home/config.toml" <<TOML
[player]
air_mode = "$mode"

[schedule]
hours = "00:00-24:00"
days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
lead_minutes = 10

[[schedule.clock]]
at = "$m1"
kind = "news"
window_minutes = 2

[[schedule.clock]]
at = "$m2"
kind = "routine"
routine = "time_check"
window_minutes = 2
label = "station id + time"
TOML
ffmpeg -loglevel error -f lavfi -i anullsrc=r=8000:cl=mono -t 600 "$home/music.wav"
echo "$home"
