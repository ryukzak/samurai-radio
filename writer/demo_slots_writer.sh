#!/bin/sh
# make demo-slots-writer (S2): `radio-writer plan` fills the day's program-clock slots.
#   Fake clock (Friday 18 Dec 2026, 15:31 in Europe/Amsterdam), the contract's inbox fixture,
#   template words (--no-llm: no claude, no gh), a throwaway RADIO_HOME (deleted on exit).
#   1. the plan before (--dry-run: writes nothing)   2. the plan run (--json-progress)
#   3. again: nothing new, the file is byte-identical  4. the player misses 15:45: its stories
#   fold into 16:15   5. lock + regenerate (-r2)   6. merge news near 17:15: news_gap
#   7. contracts/validate.py on state/ and scripts/   8. one slot script
#   CLAUDE=1: step 2 with words by the signed-in claude (or the [writer.llm] backend).
#   usage: demo_slots_writer.sh BIN [CLAUDE]
set -eu
BIN=$1
CLAUDE=${2:-0}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-slots.XXXXXX")
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VALIDATE=$ROOT/contracts/validate.py
trap 'rm -rf "$H"' EXIT
trap 'exit 130' INT TERM
export TZ=Europe/Amsterdam
cd "$H" # not a git repo: no repo weather unless config.toml names repos
mkdir -p "$H/inbox"
cp "$ROOT/contracts/fixtures/inbox/items.json" "$ROOT/contracts/fixtures/inbox/state.json" "$H/inbox/"
DAY="$H/state/slots-2026-12-18.json"
plan() { "$BIN" --home "$H" plan --no-refresh "$@"; }
llm="--no-llm"
[ "$CLAUDE" = 1 ] && llm=""

# The whole day as the planner sees it at 08:00 (every slot: its state, or what it would do).
day() {
	echo "  -- the day file: rev $(grep '"rev"' "$DAY" | tr -dc 0-9), $(grep -c '"id"' "$DAY") slots"
	plan --no-llm --now "$1" --dry-run --date 2026-12-18 2>/dev/null | sed -n "/$2/,/$3/p" | sed 's/^/    /'
}

echo "== throwaway home $H, fake clock: Fri 18 Dec 2026 15:31 (+01:00)"
echo "   inbox: $(grep -c '"id":' "$H/inbox/items.json") items (contracts/fixtures/inbox/; one archived in state.json: never news)"
echo
echo "== 1. radio-writer plan --dry-run (the 45 min lead: 15:30 .. 16:16); writes nothing"
plan --no-llm --now 2026-12-18T14:31:00Z --dry-run 2>/dev/null | sed 's/^/    /'
echo "   files in the home after the dry run: $(find "$H" -type f | wc -l | tr -d ' ') (the inbox only)"
echo
echo "== 2. radio-writer plan $llm --json-progress"
plan $llm --now 2026-12-18T14:31:00Z --json-progress 2>/dev/null | sed 's/^/    /'
day 2026-12-18T14:31:00Z "^15:30" "^16:30"
echo
echo "== 3. the same run again: nothing new"
before=$(shasum "$DAY")
plan --no-llm --now 2026-12-18T14:31:00Z 2>&1 | tail -1 | sed 's/^/    /'
[ "$before" = "$(shasum "$DAY")" ] && echo "    day file byte-identical (no rev bump), scripts: $(find "$H/scripts" -type f | wc -l | tr -d ' ')"
echo
echo "== 4. the player (stand-in) marks 15:45 missed; at 16:01 the 16:15 news takes its stories"
sed -i '' '/"id": "20261218-1545-news"/,/"source_ids"/ s/"state": "voicing",/"state": "missed", "reason": "late",/' "$DAY"
plan --no-llm --now 2026-12-18T15:01:00Z 2>&1 | grep -E "1615|done" | sed 's/^/    /'
grep -A20 '"id": "20261218-1615-news"' "$DAY" | grep -E '"(state|note|script_id)"' | sed 's/^/    /'
echo
echo "== 5. the user locks 16:00 (time check) and asks for a new version: --slot ... --regenerate"
sed -i '' '/"id": "20261218-1600-routine-time_check"/,/"locked"/ s/"locked": false/"locked": true/' "$DAY"
plan --no-llm --now 2026-12-18T15:01:00Z 2>&1 | tail -1 | sed 's/^/    plain run: /'
plan --no-llm --now 2026-12-18T15:01:00Z --slot 20261218-1600-routine-time_check --regenerate 2>&1 | grep -E "voicing" | sed 's/^/    /'
grep '"replaces"' "$H/scripts/slot-20261218-1600-routine-time_check-r2.script.json" | sed 's/^/    r2 /'
echo
echo "== 6. merge news voiced for 17:24 (the player adds it): 17:15 news has no point 10 min away"
sed -i '' 's/  "slots": \[/  "slots": [\
    {"id": "20261218-1724-merge-4ddebbf", "at": "2026-12-18T16:24:00Z", "kind": "news", "hardness": "hard", "origin": "merge", "state": "voicing", "script_id": "git-merge-4ddebbf", "locked": false, "source_ids": []},/' "$DAY"
echo '{"v":1,"fetched_at":"2026-12-18T16:30:00Z","feeds":[],"items":[{"id":"gh:HealthSamurai/codegen:release:v0.9.0","source":"github","repo":"HealthSamurai/codegen","title":"codegen 0.9 released","facts":[],"at":"2026-12-18T16:20:00Z","score":80,"state":"new","used_in":[]}]}' >"$H/inbox/items.json"
plan --no-llm --now 2026-12-18T16:25:00Z 2>&1 | grep -E "1715|1745|done" | sed 's/^/    /'
echo
echo "== 7. contracts/validate.py on state/ and scripts/"
python3 "$VALIDATE" "$H/state" "$H/scripts" | sed 's/^/    /'
echo
echo "== 8. one slot script: scripts/slot-20261218-1545-news.script.json (air_hint at the slot)"
sed 's/^/    /' "$H/scripts/slot-20261218-1545-news.script.json"
