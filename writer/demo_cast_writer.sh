#!/bin/sh
# make demo-cast-writer (C2): the cast on the writer side (docs/cast-design.md).
#   Fake clock (Monday 11 Jan 2027, Europe/Amsterdam), a fake calendar (Standup 11:30-11:45),
#   template words (--no-llm: no claude, no gh), a throwaway RADIO_HOME (deleted on exit),
#   [writer] cast_emit = true, the default cast (Kenta Ikazuchi, Kaede Yūgure), the fixture's
#   "Cast workday" program (by_daypart: Morning show alternate from Kenta, Afternoon Kaede).
#   Silent: no audio. A stand-in player marks each written slot aired when its time comes.
#   1. the cast and the persona block       2. start the program: the speakers of the whole day
#   3. a morning, plan every 5 minutes       4. the rundown with speakers, hand-offs (→), duets
#   5. the words, who says them               6. H swap stand-in: --regenerate --keep-text
#   7. contracts/validate.py
#   ONLINE=1: one more fill by the real signed-in claude (a duet sign-off and a news slot).
#   usage: demo_cast_writer.sh BIN [ONLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
ONLINE=${2:-}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-cast.XXXXXX")
ROOT=$(cd "$(dirname "$0")/.." && pwd)
trap 'rm -rf "$H"' EXIT
trap 'exit 130' INT TERM
export TZ=Europe/Amsterdam RADIO_WRITER_FAKE_CALENDAR="$H/cal.json"
export RADIO_WRITER_CLAUDE=/nonexistent RADIO_WRITER_GH=/nonexistent
cd "$H"
mkdir -p "$H/inbox"
rw() { "$BIN" --home "$H" "$@"; }
DAY="$H/state/slots-2027-01-11.json"
cat >"$H/cal.json" <<'EOF'
{"access": "granted", "calendars": [{"id": "work", "title": "me@health-samurai.io"}],
 "events": [{"uid": "standup", "calendar": "work", "title": "Standup", "starts_at": "2027-01-11T10:30:00Z", "ends_at": "2027-01-11T10:45:00Z"}]}
EOF
{
	printf '[writer]\ncast_emit = true\nlanguages = "ru,es"\n\n'
	sed -n '/^\[station\]/,$p' "$ROOT/contracts/fixtures/config/cast.toml"
} >"$H/config.toml"
# The inbox: one story every 20 minutes through the morning.
python3 - "$H/inbox/items.json" <<'PYEOF'
import json, sys
stories = [("08:05", "HealthSamurai/codegen", "pr:633", "codegen 0.9 is out the door"),
           ("08:25", "HealthSamurai/sansara", "pr:4101", "sansara: the build is green again"),
           ("08:45", "HealthSamurai/fhirtone", "pr:88", "fhirtone learns the new date format"),
           ("09:05", "HealthSamurai/aidbox-docs", "pr:512", "aidbox docs: a fresh getting-started guide"),
           ("09:25", "HealthSamurai/formbox-renderer", "pr:77", "formbox renderer draws tables twice as fast"),
           ("09:45", "HealthSamurai/hyper-fhirchat", "pr:31", "fhirchat answers in Spanish now"),
           ("10:05", "HealthSamurai/sansara", "pr:4120", "sansara: a new search index"),
           ("10:25", "HealthSamurai/codegen", "pr:640", "codegen writes Kotlin types")]
items = [{"id": f"gh:{r}:{k}", "source": "github", "repo": r, "title": t, "facts": [],
          "at": f"2027-01-11T{at}:00Z", "score": 70, "state": "new", "used_in": []}
         for at, r, k, t in stories]
json.dump({"v": 1, "fetched_at": "2027-01-11T10:59:00Z", "feeds": [], "items": items},
          open(sys.argv[1], "w"), indent=1)
PYEOF
air() { # the stand-in player: written slots due by $1 air at their time
	python3 - "$DAY" "$1" <<'PYEOF'
import json, sys
p, now = sys.argv[1], sys.argv[2]
d = json.load(open(p))
for s in d["slots"]:
    if s["state"] in ("voicing", "ready") and s["at"] <= now:
        s["state"] = "aired"; s["aired_at"] = s["at"]; s["segment_id"] = s.get("script_id")
d["rev"] += 1
json.dump(d, open(p, "w"), indent=2)
PYEOF
}
words() { # every slot script of the day: time, who, the words (duets line by line)
	python3 - "$DAY" "$H/scripts" <<'PYEOF'
import json, sys, os, textwrap
d = json.load(open(sys.argv[1])); sd = sys.argv[2]
names = {"kenta": "Kenta Ikazuchi", "kaede": "Kaede Yūgure", "buster": "Kenta Ikazuchi", "viola": "Kaede Yūgure"}
for s in d["slots"]:
    sid = s.get("script_id")
    if not sid or not os.path.exists(f"{sd}/{sid}.script.json"): continue
    sc = json.load(open(f"{sd}/{sid}.script.json"))
    hm = s["id"][9:11] + ":" + s["id"][11:13]
    what = s.get("routine") or s["kind"]
    tail = f"  (hands off to {s['handoff_to'][9:11]}:{s['handoff_to'][11:13]})" if s.get("handoff_to") else ""
    print(f"    {hm} {what:<11} speaker={sc.get('speaker')} voice={sc.get('voice')}{tail}")
    lines = sc.get("lines") or [{"speaker": sc.get("speaker"), "text": sc["text"]}]
    for l in lines:
        w = textwrap.wrap(l["text"], 96)
        print(f"        {names.get(l['speaker'], l['speaker']) + ':':<14}{w[0]}")
        for x in w[1:]: print(f"        {'':<14}{x}")
PYEOF
}

echo "== throwaway home $H; fake clock Mon 11 Jan 2027 (+01:00); Standup 11:30-11:45 in the fake calendar"
echo
echo "== 1. the cast: [station] of config.toml (the fixture contracts/fixtures/config/cast.toml)"
 sed -n '/^\[station\]/,/^\[\[program\]\]/p' "$H/config.toml" | grep -E '^(id|name|voice|gender|hosts|handoff)' | sed 's/^/    /'
echo
echo "== 2. radio-writer program start \"Cast workday\" (09:00), then plan: the speaker of every slot (tentative until written)"
rw program start "Cast workday" --now 2027-01-11T08:00:00Z >/dev/null
rw plan --no-llm --no-refresh --ahead 1 --now 2027-01-11T07:30:00Z >/dev/null 2>&1
rw program rundown --date 2027-01-11 --now 2027-01-11T07:30:00Z | sed -n '/── Morning/,/── Lunch/p;/── Wrap-up/,$p' | sed 's/^/    /'
echo
echo "== 3. the morning: plan --no-llm every 5 minutes 09:00-12:00, the stand-in player airs what is due"
for m in $(seq 0 5 180); do
	now=$(python3 -c "import datetime as d; print((d.datetime(2027,1,11,8,0)+d.timedelta(minutes=$m)).strftime('%Y-%m-%dT%H:%M:00Z'))")
	air "$now"
	rw plan --no-llm --no-refresh --now "$now" 2>&1 | grep -E " -> voicing" | sed "s/^/    $(echo "$now" | cut -c12-16)Z /" | sed 's/ | script_id.*//'
done
echo
echo "== 4. the rundown at 12:00 (→ = hand-off, Ken+Kae = duet, • = pinned)"
rw program rundown --date 2027-01-11 --now 2027-01-11T11:00:00Z | sed -n '/── Morning/,/── Lunch/p' | sed 's/^/    /'
echo
echo "== 5. the words (templates; claude varies them, the facts and the hand-offs stay)"
words
echo
echo "== the persona block and the rundown block claude gets for the 12:15 news (stub claude logs the prompt)"
cat >"$H/claude" <<EOF
#!/bin/sh
{ for a in "\$@"; do printf '%s\n' "\$a"; done; cat; } >>"$H/claude.log"
exit 1
EOF
chmod +x "$H/claude"
RADIO_WRITER_CLAUDE="$H/claude" rw plan --no-refresh --slot 20270111-1215-news --regenerate --now 2027-01-11T11:10:00Z >/dev/null 2>&1 || true
sed -n '/^You are writing for/,/^NAMING/p' "$H/claude.log" | head -24 | sed 's/^/    /'
echo
echo "== 6. the studio swaps 12:15 to Kaede (player key H) on a user-edited slot: --regenerate --keep-text"
python3 - "$DAY" <<'PYEOF'
import json, sys
p = sys.argv[1]; d = json.load(open(p))
for s in d["slots"]:
    if s["id"] == "20270111-1215-news":
        s["speaker"] = "kaede"; s["speaker_pinned"] = True; s["locked"] = True
d["rev"] += 1; json.dump(d, open(p, "w"), indent=2)
PYEOF
rw plan --no-llm --no-refresh --slot 20270111-1215-news --regenerate --keep-text --now 2027-01-11T11:12:00Z 2>&1 | grep voicing | sed 's/^/    /'
f=$(python3 -c "import json,sys; print(next(s['script_id'] for s in json.load(open(sys.argv[1]))['slots'] if s['id'] == '20270111-1215-news'))" "$H/state/slots-2027-01-11.json")
f="$H/scripts/$f.script.json"
python3 -c "import json,sys; s=json.load(open('$f')); print('    ', s['id'], 'speaker', s['speaker'], 'voice', s['voice'], 'replaces', s['replaces']); print('     text kept:', s['text'][:90])"
if [ -n "$ONLINE" ]; then
	echo
	echo "== ONLINE: the real signed-in claude writes the 18:00 sign-off duet (JSON lines, checked)"
	unset RADIO_WRITER_CLAUDE
	rw plan --no-refresh --slot 20270111-1800-routine-sign_off --now 2027-01-11T16:50:00Z 2>&1 | grep -E "voicing|skipped" | sed 's/^/    /'
	f="$H/scripts/slot-20270111-1800-routine-sign_off.script.json"
	[ -f "$f" ] && python3 -c "
import json; s=json.load(open('$f')); print('     origin', s['origin'])
for l in s.get('lines') or [{'speaker': s.get('speaker'), 'text': s['text']}]: print('    ', l['speaker'] + ':', l['text'])"
fi
echo
echo "== 7. contracts/validate.py on state/ and scripts/"
python3 "$ROOT/contracts/validate.py" "$H/state" "$H/scripts" | sed 's/^/    /'
