#!/bin/sh
# make demo-w3: the Writer desk's sources (inbox), offline by default.
#   1. a fixture repo "acme/codegen" with 3 clones and recorded gh replies (stub gh first on
#      PATH): `sources --refresh` = one inbox from git (merges/tags of every clone, de-duplicated),
#      GitHub (merged PRs, releases) and CI (folded per commit), scored with the parts;
#   2. `inbox mark` seen / archived, shown by `sources --cached`;
#   3. tick two items: `git-news --from` writes ONE script about exactly them (a stub claude
#      that logs its prompt), then the inbox shows them as used;
#   4. `regenerate --note shorter`: a NEW script (-v2, replaces the old id); the old file stays;
#   5. no gh: git only, the gh/ci feeds say why;
#   contracts/validate.py on inbox/ and scripts/.
# ONLINE=1: the real gh on YOUR config.toml repos (read-only: gh auth status / repo view /
# pr, release, run list), in a temp RADIO_HOME holding only a copy of config.toml; the top 15.
# Never touches ~/.samurai-radio or the repo.
#   usage: demo_w3.sh BIN [ONLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
ONLINE=${2:-0}
HERE=$(cd "$(dirname "$0")" && pwd)
VALIDATE=$(cd "$HERE/.." && pwd)/contracts/validate.py
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-w3.XXXXXX")

if [ "$ONLINE" = 1 ]; then
  SRC=${RADIO_HOME:-$HOME/.samurai-radio}/config.toml
  mkdir -p "$T/home"
  cp "$SRC" "$T/home/config.toml"
  echo "== ONLINE: the real gh on the repos of $SRC (copied to \$T/home; read-only gh calls)"
  echo "\$ radio-writer sources --refresh --limit 15"
  "$BIN" --home "$T/home" sources --refresh --limit 15
  echo
  echo "\$ radio-writer sources --cached --json --limit 1   # the top item as the desk gets it"
  "$BIN" --home "$T/home" sources --cached --json --limit 1 | tail -1 | cut -c1-900
  echo
  python3 "$VALIDATE" "$T/home/inbox"
  echo "temp home: $T/home (delete when done)"
  exit 0
fi

NOW=2026-12-18T14:30:00Z
sh "$HERE/tests/data/w3/make_fixture.sh" "$T" >/dev/null
export PATH="$T/bin:$PATH" GH_DATA="$T/gh" GH_LOG="$T/gh.log"
RW() { "$BIN" --home "$T/home" "$@"; }
# shellcheck disable=SC2016  # $@ belongs to the generated stub script
printf '#!/bin/sh\nfor a in "$@"; do printf "%%s\\n" "$a"; done > %s\ncat <<EOT\n{"type":"result","is_error":false,"result":"Flash! This just in from the Samurai workshop... the codegen test bench went red ten minutes ago, just as Alice brought her enums home. No blame, friends: a fix is on its way. And now, back to the music!"}\nEOT\n' "$T/prompt.txt" >"$T/bin/claude"
chmod +x "$T/bin/claude"
export RADIO_WRITER_CLAUDE="$T/bin/claude"

echo "== 1. one inbox from all repos: git (3 clones), GitHub, CI     (now = $NOW)"
echo "   config.toml: [[writer.repos]] github = \"acme/codegen\", paths = [origin, codegen-*]"
echo "\$ radio-writer sources --refresh --json   # progress lines, then done (cut)"
RW sources --refresh --json --now $NOW | cut -c1-160
echo
echo "\$ radio-writer sources --cached"
RW sources --cached --now $NOW
echo
echo "\$ radio-writer sources --cached --json --limit 1   # one item as the desk gets it"
RW sources --cached --json --limit 1 --now $NOW | tail -1 | python3 -c 'import json,sys; d=json.load(sys.stdin); print(json.dumps(d["items"][0], indent=1))'
echo
echo "gh calls (all read-only):"; sed 's/^/   /' "$T/gh.log" | sort -u

echo
echo "== 2. inbox mark: seen / archived (inbox/state.json)"
echo "\$ radio-writer inbox mark ci:acme/codegen:run:8000 --seen --json"
RW inbox mark ci:acme/codegen:run:8000 --seen --json
echo "\$ radio-writer inbox mark gh:acme/codegen:pr:234 --archived --json"
RW inbox mark gh:acme/codegen:pr:234 --archived --json
RW sources --cached --now $NOW | sed -n '/^INBOX/,$p'
python3 "$VALIDATE" "$T/home/inbox"

echo
echo "== 3. tick two items, write ONE script about exactly them"
SHA=$(cut -c1-7 "$T/sha_pr")
echo "\$ radio-writer git-news --from ci:acme/codegen:run:9001,git:acme/codegen:sha:$SHA --note \"no blame\" --out-dir \$H/scripts --json"
RW git-news --from "ci:acme/codegen:run:9001,git:acme/codegen:sha:$SHA" --note "no blame" \
  --out-dir "$T/home/scripts" --json --now $NOW | tail -1
S=$(find "$T/home/scripts" -maxdepth 1 -type f -exec basename {} \; | sort | head -1)
echo "the script ($S):"
sed 's/^/   /' "$T/home/scripts/$S"
echo "the prompt claude got (head):"
sed -n '/^Write a/,/^Turn the/p' "$T/prompt.txt" | sed 's/^/   | /'
echo "\$ radio-writer sources --cached   # used in"
RW sources --cached --now $NOW | sed -n '/^INBOX/,$p'

echo
echo "== 4. regenerate: a NEW script, the old one stays"
ID=${S%.script.json}
echo "\$ radio-writer regenerate $ID --note shorter --json"
RW regenerate "$ID" --note shorter --json --now 2026-12-18T15:00:00Z | tail -1
find "$T/home/scripts" -maxdepth 1 -type f -exec basename {} \; | sort | sed 's/^/   /'
grep -h '"replaces"' "$T/home/scripts"/*.script.json | sed 's/^/   /'
echo "the regenerate prompt (head):"; sed -n '/^Write a NEW/,/^Keep every/p' "$T/prompt.txt" | sed 's/^/   | /'
python3 "$VALIDATE" "$T/home/scripts" "$T/home/inbox"

echo
echo "== 5. no gh: git only, the feeds say why (a fresh home; RADIO_WRITER_GH points nowhere)"
mkdir -p "$T/home2"; cp "$T/home/config.toml" "$T/home2/"
RADIO_WRITER_GH="$T/no-such-gh" "$BIN" --home "$T/home2" sources --refresh --now $NOW
echo "(with an older cache, a failed feed keeps its last items and says it failed)"
rm -rf "$T"
