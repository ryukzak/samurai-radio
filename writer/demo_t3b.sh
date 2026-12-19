#!/bin/sh
# make demo-t3b: one config.toml, live (writer part) + the weather in the repos.
#   1. an old-style throwaway home (writer.toml, config/writer.toml, config/player.toml,
#      config/voice.toml) is migrated into a self-documented config.toml;
#   2. the watch worker reloads it within a second: in-place edit, a bad edit (reported, last
#      good values kept), fixed again;
#   3. the weather in the repos it lists, from gh (CI, pull requests) and the main repo's git.
# Never touches ~/.samurai-radio or the repo.
#   usage: demo_t3b.sh BIN REPO [OFFLINE] [WINDOW_HOURS]
set -eu
BIN=$1
REPO=$2
OFFLINE=${3:-0}
WINDOW=${4:-6}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-t3b.XXXXXX")
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
# CAL: this demo is about config reload; never ask macOS for the real calendar.
export RADIO_WRITER_FAKE_CALENDAR=off
off=""
[ "$OFFLINE" = 1 ] && off="--offline"

echo "== 1. migration: an old-style home at $H"
mkdir -p "$H/config"
cat >"$H/writer.toml" <<TOML
version = 1
[github]
orgs = ["HealthSamurai"]
repos = ["HealthSamurai/sansara", "atomic-ehr/codegen", "ryukzak/samurai-radio"]
[blog]
enabled = false
TOML
cat >"$H/config/writer.toml" <<TOML
repos = "$REPO"
max_per_hour = 4
languages = "es"
TOML
printf 'hiss = 0.55\n' >"$H/config/player.toml"
printf 'speed = 1.1\n' >"$H/config/voice.toml"
"$BIN" --home "$H" config
echo
echo "files now:"; (cd "$H" && ls -1 writer.toml* config.toml config/)
echo
echo "config.toml, the [writer] part:"
awk '/^\[writer\]/{p=1} /^# Copied from config\/voice|^\[voice\]/{p=0} p' "$H/config.toml" | sed 's/^/  | /'
echo

echo "== 2. live reload: radio-writer watch (offline words, scan every hour)"
"$BIN" --home "$H" watch --offline --interval 3600 >/dev/null 2>"$H/watch.log" &
PID=$!
trap 'kill -TERM $PID 2>/dev/null || true' INT TERM EXIT
sleep 2
st() { "$BIN" --home "$H" status | sed 's/ (updated .*//'; }
echo "  status: $(st)"
# An editor that writes in place.
perl -0pi -e 's/max_per_hour = 4/max_per_hour = 2/' "$H/config.toml"
sleep 1.5
echo "  edited in place: max_per_hour = 2"
echo "  status: $(st)"
# A bad edit: the worker says so and keeps the last good settings.
perl -0pi -e 's/max_per_hour = 2/max_per_hour = "lots"/' "$H/config.toml"
sleep 1.5
echo "  bad edit: max_per_hour = \"lots\""
echo "  status: $(st)"
perl -0pi -e 's/max_per_hour = "lots"/max_per_hour = 3/' "$H/config.toml"
sleep 1.5
echo "  fixed: max_per_hour = 3"
echo "  status: $(st)"
kill -TERM "$PID"; wait "$PID" || true
trap - INT TERM EXIT
echo "  worker log (config lines):"
grep -E 'config.toml|created' "$H/watch.log" | sed 's/^/    /'
echo

echo "== 3. the weather in the repos (last $WINDOW h; words: $([ -n "$off" ] && echo templates || echo claude))"
# shellcheck disable=SC2086
f=$("$BIN" --home "$H" routine weather --out-dir "$H/scripts" --window-hours "$WINDOW" $off)
python3 "$VALIDATE" "$H/scripts"
"$BIN" show "$f"
