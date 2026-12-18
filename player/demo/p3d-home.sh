#!/bin/sh
# Builds a throwaway $RADIO_HOME for the P3d demo and prints its path:
# demo/p3b-home.sh (library, fx-002 waiting, your feed cache) plus
#   config.toml: the contract fixture (hand-written comments, [player]
#     hiss = 0.55, [[writer.repos]], [writer.sources.*], [voice]);
#   aired/: the station-id fixture, aired 12 minutes ago, and a news
#     jingle skipped at 0:06 four minutes ago (past rows in the timeline,
#     ✓ aired marks in the studio).
# Never touches ~/.samurai-radio (it only copies the feed cache from it).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fixtures="$here/../../contracts/fixtures"
home=$(sh "$here/p3b-home.sh" "$@")
cp "$fixtures/config/config.toml" "$home/config.toml.tmp"
mv "$home/config.toml.tmp" "$home/config.toml"
mkdir -p "$home/aired"
ago() { date -u -v-"$1"M +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "-$1 min" +%Y-%m-%dT%H:%M:%SZ; }
sed "s/\"aired_at\": \"[^\"]*\"/\"aired_at\": \"$(ago 12)\"/" \
  "$fixtures/aired/fx-003-station-id.aired.json" > "$home/aired/fx-003-station-id.aired.json.tmp"
mv "$home/aired/fx-003-station-id.aired.json.tmp" "$home/aired/fx-003-station-id.aired.json"
cat > "$home/aired/fx-002-roundup.aired.json.tmp" <<JSON
{ "v": 1, "id": "fx-002-roundup", "script_id": "fx-002-roundup", "kind": "roundup",
  "aired_at": "$(ago 4)", "played_seconds": 6.0, "completed": false,
  "transcript": "Good afternoon, listeners! Here is your Samurai Radio roundup." }
JSON
mv "$home/aired/fx-002-roundup.aired.json.tmp" "$home/aired/fx-002-roundup.aired.json"
echo "$home"
