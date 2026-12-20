#!/bin/sh
# make demo-programs-writer (P2): programs on the writer side (docs/rundown-design.md Part A).
#   Fake clock (Friday 8 Jan 2027, Europe/Amsterdam), a fake calendar (the Sprint review
#   14:00-14:45 and a private meeting 16:30-16:50 whose title is never read), template words
#   (--no-llm: no claude, no gh), a throwaway RADIO_HOME (deleted on exit). Silent: no audio.
#   1. the programs (presets)          2. one preset as a commented [[program]] table
#   3. start the Workday: the rundown   4. the meeting moves: cancelled + remade
#   5. plan through the afternoon       6. talk cap: three long merges in one hour; the words
#   7. contracts/validate.py            8. stop: the [schedule] clock comes back
#   usage: demo_programs_writer.sh BIN
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-programs.XXXXXX")
ROOT=$(cd "$(dirname "$0")/.." && pwd)
trap 'rm -rf "$H"' EXIT
trap 'exit 130' INT TERM
export TZ=Europe/Amsterdam RADIO_WRITER_FAKE_CALENDAR="$H/cal.json"
export RADIO_WRITER_CLAUDE=/nonexistent RADIO_WRITER_GH=/nonexistent
cd "$H"
mkdir -p "$H/inbox"
rw() { "$BIN" --home "$H" "$@"; }
DAY="$H/state/slots-2027-01-08.json"
cal() {
	cat >"$H/cal.json" <<EOF
{"access": "granted", "calendars": [{"id": "work", "title": "me@health-samurai.io"}],
 "events": [
  {"uid": "sprint", "calendar": "work", "title": "Sprint review", "starts_at": "$1", "ends_at": "$2", "location": "Kyoto room"},
  {"uid": "doc", "calendar": "work", "title": "Doctor (private)", "starts_at": "2027-01-08T15:30:00Z", "ends_at": "2027-01-08T15:50:00Z"}]}
EOF
}
say() { # the words of a slot's script
	f="$H/scripts/slot-$1.script.json"
	[ -f "$f" ] && printf '    %-34s %s\n' "$1" "$(grep '"text"' "$f" | sed 's/^ *"text": "//; s/",$//')"
}

echo "== throwaway home $H; fake clock Fri 8 Jan 2027 (+01:00); fake calendar:"
echo "   Sprint review 14:00-14:45 (Kyoto room), Doctor (private) 16:30-16:50 (deny word: read as \"a meeting\")"
cal 2027-01-08T13:00:00Z 2027-01-08T13:45:00Z
echo
echo "== 1. radio-writer program list"
rw program list --now 2027-01-08T07:00:00Z | sed 's/^/    /'
echo
echo "== 2. radio-writer program show \"2h focus\" --toml   (self-documenting: copy into config.toml and edit)"
rw program show "2h focus" --toml | sed 's/^/    /'
echo
echo "== 3. radio-writer program start Workday   (at 09:00), then plan"
rw program start Workday --now 2027-01-08T08:00:00Z | sed 's/^/    /'
rw plan --no-llm --no-refresh --now 2027-01-08T08:00:00Z 2>&1 | grep -E "voicing|done" | sed 's/^/    /'
echo
echo "== 4. 10:00: the Sprint review moves to 15:30-16:00; plan (the watch runs plan every minute)"
cal 2027-01-08T14:30:00Z 2027-01-08T15:00:00Z
rw plan --no-llm --no-refresh --now 2027-01-08T09:00:00Z >/dev/null 2>&1
rw program rundown --date 2027-01-08 --now 2027-01-08T09:00:00Z | sed -n '/Afternoon/,/Wrap-up/p' | sed 's/^/    /'
echo
echo "== 5. plan --no-llm through the afternoon"
for t in 12:50=13:50 14:20=15:20 14:50=15:50 15:20=16:20 15:45=16:45; do
	n=$(rw plan --no-llm --no-refresh --now "2027-01-08T${t%%=*}:00Z" 2>&1 | tail -1)
	echo "    ${t#*=}  $n"
done
echo
echo "== 6. talk cap (4 min/h): two breaking bulletins of 65 s at 17:05 and 17:20, the 17:00 station id"
echo "   aired (8 s), the 17:15 news ready but not aired yet (15 s); at 17:20 the end-of-week retro (90 s)"
echo "   would make 4:03: the news that has not aired yet makes room; the 17:45 news no longer fits"
python3 - "$DAY" <<'PYEOF'
import json, sys
p = sys.argv[1]; d = json.load(open(p))
for i, m in enumerate(["05", "20"]):
    d["slots"].append({"id": f"20270108-17{m}-breaking-{i}", "at": f"2027-01-08T16:{m}:00Z", "kind": "breaking",
                       "hardness": "hard", "origin": "breaking", "state": "voicing", "script_id": f"breaking-{i}",
                       "locked": False, "source_ids": [], "seconds": 65})
d["slots"].sort(key=lambda s: (s["at"], s["id"])); d["rev"] += 1
json.dump(d, open(p, "w"), indent=2)
PYEOF
echo '{"v":1,"fetched_at":"2027-01-08T15:58:00Z","feeds":[],"items":[{"id":"gh:HealthSamurai/codegen:release:v0.9.0","source":"github","repo":"HealthSamurai/codegen","title":"codegen 0.9 released","facts":[],"at":"2027-01-08T15:50:00Z","score":80,"state":"new","used_in":[]}]}' >"$H/inbox/items.json"
printf '[[writer.repos]]\npaths = ["%s"]\n' "$ROOT" >"$H/config.toml"
rw plan --no-llm --no-refresh --now 2027-01-08T15:59:00Z 2>&1 | grep -E "(1700|1715).*voicing" | sed 's/^/    16:59 /'
# The player (stand-in): the station id aired at 17:00.
sed -i '' '/"id": "20270108-1700-routine-time_check"/,/"source_ids"/ s/"state": "voicing",/"state": "aired", "aired_at": "2027-01-08T16:00:05Z",/' "$DAY"
rw plan --no-llm --no-refresh --now 2027-01-08T16:21:00Z 2>&1 | grep -E "1730.*(voicing|skipped)" | sed 's/^/    17:21 /'
rw program rundown --date 2027-01-08 --now 2027-01-08T16:21:00Z | sed -n '/── Wrap-up/,$p' | sed 's/^/    /'
echo
echo "== the words (templates; claude varies them, the facts stay)"
for id in $(grep -o '"slot-20270108-[^"]*"' "$DAY" | tr -d '"' | sed 's/^slot-//' | sort -u); do say "$id"; done
echo "   the hidden title in the day file or a script: $(grep -rl 'Doctor\|private' "$H/state" "$H/scripts" | wc -l | tr -d ' ') file(s)"
echo
echo "== 7. contracts/validate.py on state/ and scripts/"
python3 "$ROOT/contracts/validate.py" "$H/state" "$H/scripts" | sed 's/^/    /'
echo
echo "== 8. 17:40: radio-writer program stop (the sign-off leaves the rundown; the [schedule] clock is back)"
rw program stop --now 2027-01-08T16:40:00Z | sed 's/^/    /'
rw program rundown --date 2027-01-08 --now 2027-01-08T16:40:00Z | sed -n '1,2p;/Wrap-up/,$p' | sed 's/^/    /'
