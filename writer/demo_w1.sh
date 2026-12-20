#!/bin/sh
# Demo script: ls counts of our own files, $SINCE/$off word-split on purpose, pids read with $(cat).
# shellcheck disable=SC2012,SC2013,SC2086
# make demo-w1: the writer's ground fixes for the Writer desk.
#   1. a throwaway repo with a 5-day-old merge of 20 commits and a 2-hour-old merge of 2:
#      `git-news` picks the fresh one (retuned age penalty); run twice = TWO files (fresh ids,
#      never an overwrite); words by the real claude (OFFLINE=1: templates, labelled "offline");
#   2. a failing claude (a stub that says "Not logged in"): the template fallback, labelled with
#      the reason in the done JSON line, on stderr, and in the script's sources ("words: ...");
#   3. a cancelled run: a slow stub claude (and a grandchild) is running when the writer gets
#      SIGTERM: exit 2, {"event":"error","code":"cancelled"}, no file, no claude process left;
#   4. what the player's desk will call: `kinds --json`, `measure --json`, `measure --constants`.
# Never touches ~/.samurai-radio or the repo.
#   usage: demo_w1.sh BIN [OFFLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
OFFLINE=${2:-0}
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-w1.XXXXXX")
H=$T/home
OUT=$T/scripts
R=$T/repo
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
off=""
[ "$OFFLINE" = 1 ] && off="--offline"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME="Demo" \
  GIT_AUTHOR_EMAIL=demo@example.invalid GIT_COMMITTER_NAME="Demo" GIT_COMMITTER_EMAIL=demo@example.invalid
g() { git -C "$R" "$@"; }
at() { d=$(date -u -v-"$1" +%Y-%m-%dT%H:%M:%SZ); export GIT_AUTHOR_DATE="$d" GIT_COMMITTER_DATE="$d"; }
merge() { # merge NAME COMMITS AGO "what"
  at "$3"; g checkout -q -b "track/$1"
  i=0; while [ $i -lt "$2" ]; do echo $i >"$R/$1$i"; g add .; g commit -q -m "$1: step $i of $4"; i=$((i+1)); done
  g checkout -q master; g merge -q --no-ff -m "Merge track/$1: $4" "track/$1"
  unset GIT_AUTHOR_DATE GIT_COMMITTER_DATE
}
stub() { # stub NAME BODY: a fake claude
  mkdir -p "$T/bin"; printf '#!/bin/sh\n%s\n' "$2" >"$T/bin/$1"; chmod +x "$T/bin/$1"; echo "$T/bin/$1"
}

echo "== 1. git-news twice: two files, the fresh story first"
mkdir -p "$R"; g init -q -b master
echo hi >"$R/README"; g add README; at 6d; g commit -q -m "Station on air"; unset GIT_AUTHOR_DATE GIT_COMMITTER_DATE
merge voice 20 5d "the announcer renders on Metal"
merge player 2 2H "the seek bar and the resume button"
SINCE="--since 7d"   # the since_days setting (default 2) would leave the 5-day-old merge out
g log --oneline --first-parent --format='   %h %ad  %s' --date=relative master
for n in 1 2; do
  echo
  echo "\$ radio-writer git-news --repo REPO $SINCE --out-dir \$T/scripts --json-progress ${off}   # run $n"
  "$BIN" --home "$H" git-news --repo "$R" $SINCE --out-dir "$OUT" --json-progress $off
done
echo
echo "scripts in \$T/scripts ($(ls "$OUT" | wc -l | tr -d ' ')):"; ls "$OUT" | sed 's/^/   /'
"$BIN" show "$OUT"/*.script.json
python3 "$VALIDATE" "$OUT"

echo
echo "== 2. claude fails: the template, labelled with the reason"
FAIL=$(stub claude-fails 'echo "Not logged in (demo stub)" >&2; exit 1')
echo "\$ RADIO_WRITER_CLAUDE=<stub that fails> radio-writer git-news --repo REPO --out-dir \$T/scripts --json-progress"
RADIO_WRITER_CLAUDE=$FAIL "$BIN" --home "$H" git-news --repo "$R" --out-dir "$OUT" --json-progress
P=$(ls -t "$OUT"/*.script.json | head -1)
echo "its sources (the last one is the words note):"
python3 -c 'import json,sys; [print("   ", s) for s in json.load(open(sys.argv[1]))["sources"]]' "$P"
python3 "$VALIDATE" "$OUT"

echo
echo "== 3. SIGTERM while claude runs: exit 2, no file, no claude left"
C=$T/cancel; PIDS=$T/claude.pids
SLOW=$(stub claude-slow "sleep 300 & echo \$! >>'$PIDS'; echo \$\$ >>'$PIDS'; sleep 300")
RADIO_WRITER_CLAUDE=$SLOW "$BIN" --home "$H" git-news --repo "$R" --out-dir "$C" --json-progress &
W=$!
while [ "$(cat "$PIDS" 2>/dev/null | wc -l | tr -d ' ')" -lt 2 ]; do sleep 0.1; done
echo "   claude stub running: pids $(tr '\n' ' ' <"$PIDS")- sending SIGTERM to the writer ($W)"
kill -TERM "$W"
set +e; wait "$W"; code=$?; set -e
echo "   writer exit code: $code"
echo "   files in the out dir: $(ls "$C" 2>/dev/null | wc -l | tr -d ' ')"
sleep 0.3
left=0; for p in $(cat "$PIDS"); do kill -0 "$p" 2>/dev/null && left=$((left+1)); done
echo "   claude processes still alive: $left"
[ "$code" = 2 ] && [ "$left" = 0 ] && [ "$(ls "$C" 2>/dev/null | wc -l | tr -d ' ')" = 0 ] && echo "   OK"

echo
echo "== 4. for the desk"
echo "\$ radio-writer kinds --json"
"$BIN" --home "$H" kinds --json
printf 'Flash! Ladies and gentlemen, the seek bar has landed in the player, and the resume button with it. Back to the music!\n' >"$T/draft.txt"
echo "\$ radio-writer measure --json --text-file draft.txt --target-seconds 8"
"$BIN" measure --json --text-file "$T/draft.txt" --target-seconds 8
echo "\$ radio-writer measure --constants --json"
"$BIN" measure --constants --json
echo
echo "(throwaway files in $T)"
