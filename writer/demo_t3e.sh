#!/bin/sh
# make demo-t3e: a headline (`title`, at most 60 characters) on every jingle, for the player's
# rolling title line.
#   1. template words and headlines from every command on a throwaway repo (t3d_fixture.sh):
#      intro, closing, station id, time check, git-news, the restart news (--since-commit),
#      retro day and week, the repo weather (recorded CI runs);
#   2. a stub claude: the {text, title} reply, a messy title (cleaned), a reply without a title
#      and the older plain-text reply (both: the template headline);
#   3. polish (stub claude) with and without a title;
#   4. ONLINE=1: the real claude on this repo's last merges, and a real polish.
# Each script: id, title, the first 60 characters of its text. Never touches ~/.samurai-radio
# or the repo.
#   usage: demo_t3e.sh BIN NEWS_REPO [ONLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
NEWS_REPO=$2
ONLINE=${3:-0}
HERE=$(cd "$(dirname "$0")" && pwd)
VALIDATE=$HERE/../contracts/validate.py
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-t3e.XXXXXX")
R=$T/repo
export RADIO_WRITER_CLAUDE=/nonexistent/claude-offline

brief() { while read -r p; do "$BIN" show --brief "$p" | sed 's/^/   /'; done; }

echo "== 1. template headlines from every command (a throwaway repo at $R)"
BASE=$("$HERE/t3d_fixture.sh" "$T")
O=$T/scripts
W="--home $T/home --out-dir $O --offline --phrase-chance 0"
for c in "intro" "routine closing" "routine station-id" "routine time-check"; do
  echo "\$ radio-writer $c"
  # shellcheck disable=SC2086
  "$BIN" $c $W 2>/dev/null | brief
done
echo "\$ radio-writer git-news --since 1d --max 3"
# shellcheck disable=SC2086
"$BIN" git-news --repo "$R" --since 1d --max 3 $W 2>/dev/null | brief
echo "\$ radio-writer git-news --since-commit BASE --air-asap   (the restart roundup)"
"$BIN" --home "$T/home" git-news --repo "$R" --since-commit "$BASE" --air-asap --out-dir "$T/merged" \
  --offline --phrase-chance 0 2>/dev/null | brief
for p in day week; do
  echo "\$ radio-writer retro --period $p"
  # shellcheck disable=SC2086
  "$BIN" retro --period "$p" --repo "$R" $W 2>/dev/null | brief
done
mkdir -p "$T/weather-home"
printf '[writer]\nweather_window_hours = 6\n\n[[writer.repos]]\ngithub = "atomic-ehr/codegen"\n' \
  >"$T/weather-home/config.toml"
echo "\$ radio-writer routine weather   (recorded CI runs of atomic-ehr/codegen)"
"$BIN" --home "$T/weather-home" routine weather --out-dir "$O" --offline --now 2026-12-18T17:00:00Z \
  --weather-fixtures "$HERE/tests/data/repo-weather" 2>/dev/null | brief
python3 "$VALIDATE" "$O" "$T/merged"
echo

echo "== 2. claude's headline (a stub claude, canned replies; git-news --max 1)"
WORDS='Flash! This just in from the Samurai workshop ... the writer desk now puts the freshest news first. Back to the music!'
stub() {
  cat >"$T/claude-$1" <<EOF
#!/bin/sh
cat <<'JSON'
$2
JSON
EOF
  chmod +x "$T/claude-$1"
}
stub with '{"type":"result","is_error":false,"result":"{\"text\": \"'"$WORDS"'\", \"title\": \"Writer desk learns to put fresh news first\"}"}'
stub messy '{"type":"result","is_error":false,"result":"{\"text\": \"'"$WORDS"'\", \"title\": \"\\\"Flash! The writer desk learns, at long last, to put the freshest news first\\\" 🎙\"}"}'
stub without '{"type":"result","is_error":false,"result":"{\"text\": \"'"$WORDS"'\"}"}'
stub plain '{"type":"result","is_error":false,"result":"'"$WORDS"'"}'
for k in with messy without plain; do
  case $k in
    with) echo "   reply {text, title}:" ;;
    messy) echo "   reply with a messy title (quotes, emoji, 77 characters): cleaned and cut on a word" ;;
    without) echo "   reply {text} with no title: the template headline" ;;
    plain) echo "   the older plain-text reply: the template headline" ;;
  esac
  RADIO_WRITER_CLAUDE=$T/claude-$k "$BIN" --home "$T/home2" git-news --repo "$R" --since 1d --max 1 \
    --out-dir "$T/stub-$k" --phrase-chance 0 2>/dev/null | brief
  python3 "$VALIDATE" "$T/stub-$k" >/dev/null
done
echo

echo "== 3. polish (stub claude): the output JSON carries a title"
stub pwith '{"type":"result","is_error":false,"result":"{\"text\": \"Ladies and gentlemen ... Olga has finished the voice workshop today! Come and listen.\", \"notes\": \"period voice\", \"title\": \"Olga ships the voice workshop\"}"}'
stub pwithout '{"type":"result","is_error":false,"result":"{\"text\": \"Ladies and gentlemen ... Olga has finished the voice workshop today! Come and listen.\", \"notes\": \"period voice\"}"}'
for k in pwith pwithout; do
  echo "\$ radio-writer polish --kind news --text 'Olga finished the voice workshop today, come and listen.'   ($k)"
  RADIO_WRITER_CLAUDE=$T/claude-$k "$BIN" --home "$T/home3" polish --kind news \
    --text 'Olga finished the voice workshop today, come and listen.' | sed 's/^/   /'
done
echo

if [ "$ONLINE" = 1 ]; then
  unset RADIO_WRITER_CLAUDE
  M=$(git -C "$NEWS_REPO" rev-list --merges --first-parent -3 master | tail -1)
  echo "== 4. ONLINE: the real claude on this repo's last 3 merges (git-news --since-commit)"
  git -C "$NEWS_REPO" log --first-parent --merges --format='   %h %s' "$M^1..master"
  "$BIN" --home "$T/home4" git-news --repo "$NEWS_REPO" --since-commit "$M^1" --out-dir "$T/online" \
    2>/dev/null | brief
  python3 "$VALIDATE" "$T/online"
  echo "\$ radio-writer polish --kind news --text 'Ivan made the writer give every jingle a short headline for the player.'"
  "$BIN" --home "$T/home4" polish --kind news \
    --text 'Ivan made the writer give every jingle a short headline for the player.' | sed 's/^/   /'
else
  echo "== 4. (ONLINE=1 make demo-t3e: the real claude on this repo's last 3 merges, and a real polish)"
fi
echo
echo "files under $T"
