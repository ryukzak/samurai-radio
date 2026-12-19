#!/bin/sh
# make demo-t3: one jingle of every kind from a repo: routine (intro, closing, station-id,
# time-check, weather), news / breaking (git-news), retro (day and week).
# Words by the signed-in Claude CLI unless OFFLINE=1. Weather (T3b): the weather in REPO (its
# GitHub CI via gh when origin is on GitHub). Throwaway RADIO_HOME; never touches the repo or the spool.
#   usage: demo_t3.sh BIN REPO [OFFLINE]
set -eu
BIN=$1
REPO=$2
OFFLINE=${3:-0}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-t3.XXXXXX")
S=$H/scripts
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
GH=$(git -C "$REPO" remote get-url origin 2>/dev/null | sed -n 's#^.*github\.com[:/]\([^/]*/[^/]*\)$#\1#p' | sed 's/\.git$//')
{
  echo "[writer]"
  echo "[[writer.repos]]"
  [ -n "$GH" ] && echo "github = \"$GH\""
  echo "paths = \"$REPO\""
} >"$H/config.toml"
off=""
[ "$OFFLINE" = 1 ] && off="--offline"
echo "out: $S   repo: $REPO   words: $([ -n "$off" ] && echo templates || echo claude)"
echo
for r in intro closing station-id time-check weather; do
  # shellcheck disable=SC2086
  "$BIN" --home "$H" routine "$r" --out-dir "$S" $off >>"$H/files.txt" || echo "  (routine $r: exit $?)"
done
# shellcheck disable=SC2086
"$BIN" --home "$H" git-news --repo "$REPO" --since 2d --max 2 --out-dir "$S" $off >>"$H/files.txt"
for p in day week; do
  # shellcheck disable=SC2086
  "$BIN" --home "$H" retro --period "$p" --repo "$REPO" --out-dir "$S" $off >>"$H/files.txt"
done
echo
python3 "$VALIDATE" "$S"
echo
printf '%-34s %-9s %-11s %s\n' ID KIND ROUTINE PRIORITY
while IFS= read -r f; do
  python3 -c 'import json,sys; v=json.load(open(sys.argv[1])); print("%-34s %-9s %-11s %s" % (v["id"], v["kind"], v.get("routine") or (v.get("covers") or {}).get("label",""), v["priority"]))' "$f"
done < "$H/files.txt"
echo
# shellcheck disable=SC2046
"$BIN" show $(cat "$H/files.txt")
