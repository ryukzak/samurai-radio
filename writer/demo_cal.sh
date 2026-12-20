#!/bin/sh
# make demo-cal: calendar reminders (CAL).
#   default: a FAKE work calendar (silent, offline, deterministic): the coming meetings and which
#            get a reminder, `reminder --next` twice (written once), the watch worker writing the
#            due reminders once, then a meeting moves and its old reminder is retracted.
#   REAL=1:  the REAL work calendar (macOS Calendar, [writer.calendar] match = health-samurai.io):
#            the next meetings, then one reminder script for the next one (words by claude;
#            OFFLINE=1: template words). Asks macOS for calendar access once if never asked.
# Always a throwaway RADIO_HOME (deleted on exit): never touches ~/.samurai-radio.
#   usage: demo_cal.sh BIN [REAL] [OFFLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
REAL=${2:-0}
OFFLINE=${3:-0}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-cal.XXXXXX")
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
RW="$BIN --home $H"
pid=""
# The throwaway home goes when the demo ends (also on Ctrl-C), with the watch worker if running.
trap '[ -n "$pid" ] && kill -TERM "$pid" 2>/dev/null; rm -rf "$H"' EXIT
trap 'exit 130' INT TERM

show_script() {
	f=$1
	echo "  --- $(basename "$f")"
	sed 's/^/    /' "$f"
}

if [ "$REAL" = 1 ]; then
	off=""
	[ "$OFFLINE" = 1 ] && off="--offline"
	echo "== REAL work calendar, throwaway home $H"
	echo
	echo "== 1. radio-writer calendar --all (what is coming, and which meetings get a reminder)"
	$RW calendar --all
	echo
	echo "== 2. radio-writer calendar --json (for the studio's desk inbox)"
	$RW calendar --json
	echo
	echo "== 3. radio-writer reminder --next $off (one script for the next meeting, written now)"
	if out=$($RW reminder --next $off); then
		show_script "$out"
		echo
		echo "== validate.py"
		python3 "$VALIDATE" "$H/scripts"
	else
		echo "  (no reminder written: see the line above)"
	fi
	exit 0
fi

export RADIO_WRITER_FAKE_CALENDAR="$H/fake-calendar.json"
export RADIO_WRITER_CLAUDE=/nonexistent/claude
# Anchor on the last 5-minute mark, so the meetings start on the clock like real ones.
t=$(($(date +%s) / 300 * 300))
now=$(date -u -r "$t" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "@$t" +%Y-%m-%dT%H:%M:%SZ)
cat >"$RADIO_WRITER_FAKE_CALENDAR" <<JSON
{ "anchor": "$now",
  "calendars": [
    {"id": "work", "title": "someone@health-samurai.io", "account": "Google"},
    {"id": "home", "title": "Personal", "account": "iCloud"}
  ],
  "events": [
    {"uid": "standup@google.com", "calendar": "work", "title": "Daily stand-up",
     "starts_in_minutes": 10, "minutes": 15, "location": "Kyoto"},
    {"uid": "doc@google.com", "calendar": "work", "title": "Doctor visit",
     "starts_in_minutes": 15, "minutes": 30, "location": "Main street 5, Valencia"},
    {"uid": "demo@google.com", "calendar": "work", "title": "Xmas Hackathon | Demo",
     "starts_in_minutes": 90, "minutes": 120, "url": "https://meet.google.com/abc-defg-hij"},
    {"uid": "off@google.com", "calendar": "work", "title": "Day off",
     "starts_in_minutes": 0, "minutes": 1440, "all_day": true},
    {"uid": "nope@google.com", "calendar": "work", "title": "Optional sync",
     "starts_in_minutes": 40, "declined": true},
    {"uid": "focus@google.com", "calendar": "work", "title": "Focus time",
     "starts_in_minutes": 60, "availability": "free"},
    {"uid": "gym@icloud.com", "calendar": "home", "title": "Gym", "starts_in_minutes": 10}
  ] }
JSON
cat >"$H/config.toml" <<TOML
[writer]
intro_on_start = false
interval_seconds = 3600

[writer.calendar]
poll_seconds = 1
TOML
mkdir -p "$H/repo"
git -C "$H/repo" init -q
git -C "$H/repo" -c user.name=demo -c user.email=demo@example.invalid commit -q --allow-empty -m start

echo "== FAKE work calendar (offline, silent), throwaway home $H"
echo "   calendars: someone@health-samurai.io (matches), Personal (never read)"
echo
echo "== 1. radio-writer calendar --all"
$RW calendar --all
echo
echo "== 2. radio-writer calendar --json (first event)"
$RW calendar --json | sed -n '1,/^    },/p' | sed 's/^/  /'
echo
echo "== 3. radio-writer reminder --next --offline, twice"
p=$($RW reminder --next --offline)
show_script "$p"
$RW reminder --next --offline >/dev/null
echo
echo "== 4. the watch worker (poll every second): writes the other due reminder once"
$RW watch --offline --repo "$H/repo" >/dev/null 2>"$H/watch.log" &
pid=$!
sleep 4
echo "   ... the stand-up moves 40 minutes later in the calendar"
sed 's/"starts_in_minutes": 10, "minutes": 15/"starts_in_minutes": 50, "minutes": 15/' \
	"$RADIO_WRITER_FAKE_CALENDAR" >"$H/f.tmp" && mv "$H/f.tmp" "$RADIO_WRITER_FAKE_CALENDAR"
sleep 3
kill -TERM $pid
wait $pid 2>/dev/null || true
pid=""
grep -E 'calendar|wrote' "$H/watch.log" | sed 's/^/  /'
echo
echo "== 5. the spool: scripts/ now"
for f in "$H"/scripts/*.script.json; do
	show_script "$f"
done
echo
echo "== 6. radio-writer calendar (state of each reminder)"
$RW calendar
echo
echo "== validate.py"
python3 "$VALIDATE" "$H/scripts"
