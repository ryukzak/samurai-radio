#!/bin/sh
# make demo-t3c: the merge news after a station restart, and polishing a hand-written jingle.
#   1. a throwaway repo gets 4 merges (yesterday, 90 min, 20 min ago, now) and a release tag after
#      a base commit (the script says when each happened); `git-news
#      --since-commit <base> --air-asap` writes ONE roundup (more than 3 items) with air_asap;
#   2. the same run again writes nothing (already announced); one more merge = one new script;
#      an unknown commit exits 3 (W1: 2 = cancelled);
#   3. `polish`: a rough draft rewritten by claude in the announcer's style, with an instruction;
#      then an existing script (--json-in). OFFLINE=1: a stub claude that shows the call shape
#      (and exit 4 with no claude at all).
# Never touches ~/.samurai-radio or the repo.
#   usage: demo_t3c.sh BIN [OFFLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
OFFLINE=${2:-0}
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-t3c.XXXXXX")
H=$T/home
OUT=$T/scripts
R=$T/repo
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
FX=$(cd "$(dirname "$0")/.." && pwd)/contracts/fixtures/scripts/fx-010-redeploy-news.script.json
off=""
[ "$OFFLINE" = 1 ] && off="--offline"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME="Demo" \
  GIT_AUTHOR_EMAIL=demo@example.invalid GIT_COMMITTER_NAME="Demo" GIT_COMMITTER_EMAIL=demo@example.invalid
g() { git -C "$R" "$@"; }
merge() { # merge NAME "what it brings" "a commit subject" [MINUTES_AGO]
  if [ -n "${4:-}" ]; then
    d=$(date -u -v-"$4"M +%Y-%m-%dT%H:%M:%SZ); export GIT_AUTHOR_DATE="$d" GIT_COMMITTER_DATE="$d"
  fi
  g checkout -q -b "track/$1"; echo "$3" >"$R/$1"; g add "$1"; g commit -q -m "$1: $3"
  g checkout -q master; g merge -q --no-ff -m "Merge track/$1: $2" "track/$1"
  unset GIT_AUTHOR_DATE GIT_COMMITTER_DATE
}

echo "== 1. a station repo at $R: base commit, then 4 merges (26 h, 90 min, 20 min ago, now) and a tag"
echo "   (every jingle says WHEN: relative under relative_hours = 4, else the time of day or the day)"
mkdir -p "$R"; g init -q -b master
echo hi >"$R/README"; g add README; d=$(date -u -v-27H +%Y-%m-%dT%H:%M:%SZ)
GIT_AUTHOR_DATE="$d" GIT_COMMITTER_DATE="$d" g commit -q -m "Station on air"
BASE=$(g rev-parse HEAD)
merge player "seek, playlist and resume" "mpv seek and a playlist panel" 1560
merge voice "the announcer renders on Metal" "Qwen3-TTS port runs on the GPU" 90
merge writer "merge news after a restart" "git-news --since-commit" 20
merge integration "the live station restarts on merge" "station supervisor"
g tag -a v0.3.0 -m "Live station"
g log --oneline --first-parent master | sed 's/^/   /'
echo
echo "\$ radio-writer git-news --repo REPO --since-commit $(printf '%.9s' "$BASE") --air-asap --out-dir \$H/scripts ${off}"
"$BIN" --home "$H" git-news --repo "$R" --since-commit "$BASE" --air-asap --out-dir "$OUT" $off
echo
"$BIN" show "$OUT"/*.script.json
echo "the file:"; cat "$OUT"/*.script.json
python3 "$VALIDATE" "$OUT"
echo

echo "== 2. the same range again (a second restart without new merges): nothing new"
"$BIN" --home "$H" git-news --repo "$R" --since-commit "$BASE" --air-asap --out-dir "$OUT" $off
# shellcheck disable=SC2012  # demo count, file names are ours
echo "scripts: $(ls "$OUT" | wc -l | tr -d ' ')"
echo
echo "one more merge, then a restart: only the new one is written"
merge docs "the about page" "docs: ABOUT and HISTORY"
"$BIN" --home "$H" git-news --repo "$R" --since-commit "$BASE" --air-asap --out-dir "$OUT" $off | while read -r p; do
  "$BIN" show "$p"
done
python3 "$VALIDATE" "$OUT"
echo
echo "an unknown commit:"
set +e
"$BIN" --home "$H" git-news --repo "$R" --since-commit 0123456789abcdef --air-asap --out-dir "$OUT" $off
echo "exit code $?"
set -e
echo

echo "== 3. polish a hand-written draft"
DRAFT="hey everyone, Anna shipped the new player today. 3 panels now and resume finally works. docs: https://github.com/ryukzak/samurai-radio . Отличная работа!"
echo "draft: $DRAFT"
if [ "$OFFLINE" = 1 ]; then
  echo "(OFFLINE=1: a stub claude stands in; it shows the call shape, not real words)"
  mkdir -p "$T/stub"
  cat >"$T/stub/claude" <<'SH'
#!/bin/sh
printf '%s' '{"type":"result","is_error":false,"result":"{\"text\": \"(stub) Ladies and gentlemen ... Anna has shipped the new player: three panels, and resume works! Docs at https://github.com/ryukzak/samurai-radio ... Отличная работа!\", \"notes\": \"(stub) period style\"}"}'
SH
  chmod +x "$T/stub/claude"
  export RADIO_WRITER_CLAUDE="$T/stub/claude"
elif ! command -v claude >/dev/null 2>&1; then
  echo "claude is not on PATH: polish skipped (it has no template fallback). Try OFFLINE=1."
  exit 0
fi
echo
echo "\$ radio-writer polish --kind news --text \"\$DRAFT\" --instruction \"make it funnier\" --language ru,es"
"$BIN" --home "$H" polish --kind news --text "$DRAFT" --instruction "make it funnier" --language ru,es
echo
echo "\$ radio-writer polish --json-in fx-010-redeploy-news.script.json --instruction \"shorter, more dramatic\" --target-seconds 10"
"$BIN" --home "$H" polish --json-in "$FX" --instruction "shorter, more dramatic" --target-seconds 10
echo
echo "no claude at all:"
set +e
RADIO_WRITER_CLAUDE=/nonexistent/claude "$BIN" --home "$H" polish --kind news --text "$DRAFT"
echo "exit code $?"
set -e
echo
echo "done. throwaway files: $T"
