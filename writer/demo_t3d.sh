#!/bin/sh
# make demo-t3d: names in the news.
#   1. a throwaway repo (t3d_fixture.sh) whose authors come in every shape: a real name, an
#      email-only name (with and without a real name for the same address elsewhere), a handle,
#      a Co-authored-by person and an AI co-author, a bot, a .mailmap entry; `people` shows who
#      each story credits (first names; no emails, no bots, no AI);
#   2. three single stories and the restart roundup, template words: each names its people once,
#      the roundup names three "and friends";
#   3. [writer.people] in config.toml: an alias and a never_name;
#   4. what claude is told (a stub claude records the prompt);
#   5. ONLINE=1: one real claude run on this repo's own last merge.
# Never touches ~/.samurai-radio or the repo.
#   usage: demo_t3d.sh BIN NEWS_REPO [ONLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
NEWS_REPO=$2
ONLINE=${3:-0}
HERE=$(cd "$(dirname "$0")" && pwd)
VALIDATE=$HERE/../contracts/validate.py
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-t3d.XXXXXX")
R=$T/repo
export RADIO_WRITER_CLAUDE=/nonexistent/claude-offline

echo "== 1. a station repo at $R: who wrote what (git log, author names as git has them)"
BASE=$("$HERE/t3d_fixture.sh" "$T")
GIT_CONFIG_GLOBAL=/dev/null git -C "$R" log --format='   %h %<(28,trunc)%an %s' "$BASE^..master"
echo "   .mailmap: $(cat "$R/.mailmap" | sed 's/<[^>]*>/<...>/g')"
echo "   trailers on 'player: a playlist panel':"
GIT_CONFIG_GLOBAL=/dev/null git -C "$R" log -1 --format='%(trailers:key=Co-authored-by,valueonly)' \
  --grep='playlist panel' | sed '/^$/d; s/<[^>]*>/<...>/; s/^/     /'
echo
echo "\$ radio-writer people --repo REPO --since-commit $(printf '%.9s' "$BASE") --offline"
"$BIN" --home "$T/home" people --repo "$R" --since-commit "$BASE" --offline | sed 's/^/   /'
echo

echo "== 2a. three single stories (git-news --since 1d --max 3, template words)"
"$BIN" --home "$T/home" git-news --repo "$R" --since 1d --max 3 --out-dir "$T/singles" --offline \
  --phrase-chance 0 2>/dev/null | while read -r p; do "$BIN" show "$p"; done
python3 "$VALIDATE" "$T/singles"
echo
echo "== 2b. the restart roundup (git-news --since-commit BASE --air-asap, template words)"
"$BIN" --home "$T/home" git-news --repo "$R" --since-commit "$BASE" --air-asap --out-dir "$T/merged" \
  --offline --phrase-chance 0 2>/dev/null | while read -r p; do "$BIN" show "$p"; done
python3 "$VALIDATE" "$T/merged"
echo

echo "== 3. [writer.people] in config.toml"
mkdir -p "$T/home3"
cat >"$T/home3/config.toml" <<'EOF'
[writer]

[writer.people]
aliases = { kenji_s = "Ken" }
never_name = ["maria.lopez@example.invalid"]
EOF
sed 's/^/   /' "$T/home3/config.toml"
"$BIN" --home "$T/home3" people --repo "$R" --since-commit "$BASE" --offline | sed 's/^/   /'
"$BIN" --home "$T/home3" git-news --repo "$R" --since 1d --max 2 --out-dir "$T/aliased" --offline \
  --phrase-chance 0 2>/dev/null | while read -r p; do "$BIN" show "$p"; done
python3 "$VALIDATE" "$T/aliased"
echo

echo "== 4. what claude is told (a stub claude records the prompt; its reply is canned)"
cat >"$T/claude" <<EOF
#!/bin/sh
for a in "\$@"; do printf '%s\n' "\$a"; done >> '$T/prompt.log'
printf '%s' '{"type":"result","is_error":false,"result":"Flash! Olga and Kenji taught the writer to name names."}'
EOF
chmod +x "$T/claude"
RADIO_WRITER_CLAUDE=$T/claude "$BIN" --home "$T/home4" git-news --repo "$R" --since 1d --max 1 \
  --out-dir "$T/stub1" --phrase-chance 0 >/dev/null 2>&1
echo "   single story:"
grep -E '^(Event:|Who did it)' "$T/prompt.log" | sed 's/^/     /'
: >"$T/prompt.log"
RADIO_WRITER_CLAUDE=$T/claude "$BIN" --home "$T/home4" git-news --repo "$R" --since-commit "$BASE" \
  --out-dir "$T/stub2" --phrase-chance 0 >/dev/null 2>&1
echo "   roundup:"
grep -E '^(- |The main contributors)' "$T/prompt.log" | sed 's/^/     /'
echo

if [ "$ONLINE" = 1 ]; then
  unset RADIO_WRITER_CLAUDE
  M=$(git -C "$NEWS_REPO" rev-list --merges -1 master)
  echo "== 5. ONLINE: the real claude on this repo's own last merge"
  echo "   $(git -C "$NEWS_REPO" log -1 --format='%h %s' "$M")"
  echo "\$ radio-writer people --repo NEWS_REPO --since-commit $(printf '%.9s' "$M")^1"
  "$BIN" --home "$T/home5" people --repo "$NEWS_REPO" --since-commit "$M^1" | sed 's/^/   /'
  echo "\$ radio-writer git-news --repo NEWS_REPO --since-commit $(printf '%.9s' "$M")^1 --out-dir \$T/online"
  "$BIN" --home "$T/home5" git-news --repo "$NEWS_REPO" --since-commit "$M^1" --out-dir "$T/online" \
    | while read -r p; do "$BIN" show "$p"; done
  python3 "$VALIDATE" "$T/online"
else
  echo "== 5. (ONLINE=1 make demo-t3d: one real claude run on this repo's own last merge)"
fi
echo
echo "files under $T"
