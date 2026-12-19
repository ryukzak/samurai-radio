#!/bin/sh
# The P3b demo home (demo/p3b-home.sh) plus three text-only scripts from
# the contract fixtures for the voice queue (fx-001-breaking priority 90,
# fx-005-git-merge 80, fx-003-station-id 10; expiry moved to 2099).
#   demo/small-home.sh [--no-feed]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fixtures="$here/../../contracts/fixtures"
home=$(sh "$here/p3b-home.sh" "$@")
for f in fx-001-breaking fx-003-station-id fx-005-git-merge; do
  sed 's/"expires_at": "[^"]*"/"expires_at": "2099-01-01T00:00:00Z"/' \
    "$fixtures/scripts/$f.script.json" > "$home/scripts/$f.script.json.tmp"
  mv "$home/scripts/$f.script.json.tmp" "$home/scripts/$f.script.json"
done
echo "$home"
