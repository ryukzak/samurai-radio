#!/bin/sh
# make demo-t2c: intro + three news scripts from a repo with words by the signed-in Claude CLI,
# greeting the team's languages and ending news with a short phrase in one of them.
#   usage: demo_t2c.sh BIN REPO [LANGUAGES] [PHRASE_CHANCE]
set -eu
BIN=$1
REPO=$2
LANGS=${3:-ru,es}
CHANCE=${4:-1}
H=$(mktemp -d "${TMPDIR:-/tmp}/radio-t2c.XXXXXX")
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py

echo "out: $H/scripts   languages: $LANGS   phrase chance: $CHANCE   words: claude"
echo
"$BIN" --home "$H" intro --out-dir "$H/scripts" --languages "$LANGS" >"$H/files.txt"
"$BIN" --home "$H" git-news --repo "$REPO" --since 30d --max 3 --out-dir "$H/scripts" \
  --languages "$LANGS" --phrase-chance "$CHANCE" >>"$H/files.txt"
echo
python3 "$VALIDATE" "$H/scripts"
echo
# shellcheck disable=SC2046
"$BIN" show $(cat "$H/files.txt")
