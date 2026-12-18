#!/bin/sh
# make demo-t2b: run `radio-writer watch` on a repo for ~2 minutes against a throwaway RADIO_HOME,
# with real words from the signed-in Claude CLI. It never commits or changes the repo: it only
# prints the worker's status lines while it runs, then the scripts it wrote.
#   usage: demo_t2b.sh BIN REPO [SECONDS]
set -eu
BIN=$1
REPO=$2
SECS=${3:-120}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-t2b.XXXXXX")
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
# CAL: this demo is about git; never ask macOS for the real calendar.
export RADIO_WRITER_FAKE_CALENDAR=off

"$BIN" --home "$H" watch --repo "$REPO" --interval 30 >"$H/written.txt" 2>"$H/watch.log" &
PID=$!
trap 'kill -TERM $PID 2>/dev/null || true' INT TERM EXIT

echo "RADIO_HOME=$H"
echo "watching $REPO for $SECS s, scan every 30 s, words by claude"
echo
echo "status lines (every 5 s, when they change):"
last=""
t=0
while [ "$t" -lt "$SECS" ]; do
  sleep 5
  t=$((t + 5))
  line=$("$BIN" --home "$H" status 2>/dev/null | sed 's/ (updated .*//' || true)
  # Drop the ticking "last scan N s ago" when comparing, so an idle worker prints once per scan.
  key=$(printf '%s' "$line" | sed 's/, last scan [0-9]* s ago//')
  if [ "$key" != "$last" ]; then
    printf '  [%3ss] %s\n' "$t" "$line"
    last=$key
  fi
done

kill -TERM "$PID"
wait "$PID" || true
trap - INT TERM EXIT
printf '  [stop] %s\n' "$("$BIN" --home "$H" status)"
echo
echo "worker log:"
sed 's/^/  /' "$H/watch.log"
echo
python3 "$VALIDATE" "$H"
echo
n=$(wc -l <"$H/written.txt" | tr -d ' ')
echo "$n script(s) written to $H/scripts:"
echo
if [ "$n" -gt 0 ]; then
  # shellcheck disable=SC2046
  "$BIN" show $(cat "$H/written.txt")
fi
