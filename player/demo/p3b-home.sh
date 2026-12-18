#!/bin/sh
# Builds a throwaway $RADIO_HOME for the P3b demos and prints its path.
#   demo/p3b-home.sh [--no-feed]
# segments/library/: the jingle library, made from the contract fixtures
#   (lib-news-flash-F and lib-roundup-F are dry speech marked
#   "effect": "am_1930s"; lib-station-id-F plays as is). Listed in the
#   studio, never deletable, never aired on its own.
# segments/: fx-002-roundup waits there like a freshly voiced segment. The
#   player is in manual mode (the default), so it is listed and never airs
#   unless you pick it.
# The feed cache and resume point are copied from ~/.samurai-radio (unless
# --no-feed), so the music starts where you left it without refetching.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fixtures="$here/../../contracts/fixtures"
home=$(mktemp -d "${TMPDIR:-/tmp}/radio-p3b.XXXXXX")
lib="$home/segments/library"
mkdir -p "$lib" "$home/scripts" "$home/config"
put() { # put <fixture id> <new id> <dir> <effect: yes|no>
  cp "$fixtures/segments/$1.m4a" "$3/$2.m4a"
  if [ "$4" = yes ]; then fx='"effect": "am_1930s", "transcript"'; else fx='"transcript"'; fi
  sed -e "s/\"$1\"/\"$2\"/g" -e "s/$1\.m4a/$2.m4a/" -e "s/\"transcript\"/$fx/" \
    -e 's/"expires_at": "[^"]*"/"expires_at": "2099-01-01T00:00:00Z"/' \
    "$fixtures/segments/$1.segment.json" > "$3/$2.segment.json.tmp"
  mv "$3/$2.segment.json.tmp" "$3/$2.segment.json"
}
put fx-001-breaking lib-news-flash-F "$lib" yes
put fx-002-roundup lib-roundup-F "$lib" yes
put fx-003-station-id lib-station-id-F "$lib" no
put fx-002-roundup fx-002-roundup "$home/segments" yes
if [ "${1:-}" != "--no-feed" ]; then
  for f in cache/mfp.json state/player.json; do
    if [ -f "$HOME/.samurai-radio/$f" ]; then
      mkdir -p "$home/$(dirname "$f")"
      cp "$HOME/.samurai-radio/$f" "$home/$f"
    fi
  done
fi
echo "$home"
