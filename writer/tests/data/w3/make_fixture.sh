#!/bin/sh
# W3 fixture: a repo "acme/codegen" with three local clones and recorded gh replies, all dated
# against NOW = 2026-12-18T14:30:00Z (pass --now to the writer).
#   origin/      master: a 5-day-old merge of 4 commits (track/old), tag v1.0.0 (3 h ago),
#                "Merge pull request #233" (2 h ago; its sha is PR #233's merge commit)
#   codegen-a/   a plain clone
#   codegen-b/   a clone with one more merge (track/local, 1 h ago) only there
#   gh/          the recorded gh JSON with @SHA_PR@ filled in; bin/gh the stub
#   home/config.toml  [[writer.repos]] github = "acme/codegen", paths = [origin, codegen-*]
# usage: make_fixture.sh DIR
set -eu
T=$1
HERE=$(cd "$(dirname "$0")" && pwd)
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
  GIT_AUTHOR_NAME="Alice Smith" GIT_AUTHOR_EMAIL=alice@example.invalid \
  GIT_COMMITTER_NAME="Alice Smith" GIT_COMMITTER_EMAIL=alice@example.invalid
at() { export GIT_AUTHOR_DATE="$1" GIT_COMMITTER_DATE="$1"; }
R=$T/origin
mkdir -p "$R" "$T/bin" "$T/gh" "$T/home"
g() { git -C "$R" "$@"; }
g init -q -b master
at 2026-12-08T10:00:00Z
echo hi >"$R/README"; g add .; g commit -qm "Station on air"
g checkout -qb track/old
for i in 1 2 3 4; do
  echo $i >"$R/old$i"; g add .
  # `git` itself, not the function g: bash (macOS /bin/sh) keeps assignments made before a
  # function call, dash does not, so Bob would author every later commit on macOS only.
  GIT_AUTHOR_NAME="Bob Jones" GIT_AUTHOR_EMAIL=bob@example.invalid git -C "$R" commit -qm "old: step $i"
done
at 2026-12-13T14:30:00Z
g checkout -q master; g merge -q --no-ff -m "Merge track/old: the old work" track/old
at 2026-12-18T11:30:00Z
g tag -a v1.0.0 -m "Quiet logs"
g checkout -qb feature/enums
at 2026-12-18T12:00:00Z
echo e >"$R/enums"; g add .; g commit -qm "ts: emit enums for bound value sets"
at 2026-12-18T12:30:00Z
g checkout -q master; g merge -q --no-ff -m "Merge pull request #233 from acme/feature/enums" feature/enums
SHA=$(g rev-parse HEAD)
git clone -q "$R" "$T/codegen-a"
git clone -q "$R" "$T/codegen-b"
B=$T/codegen-b
git -C "$B" checkout -qb track/local
at 2026-12-18T13:20:00Z
echo l >"$B/local"; git -C "$B" add .; git -C "$B" commit -qm "local: a tool only here"
at 2026-12-18T13:30:00Z
git -C "$B" checkout -q master
git -C "$B" merge -q --no-ff -m "Merge track/local: a tool only in this clone" track/local
for f in "$HERE"/*.json; do sed "s/@SHA_PR@/$SHA/g" "$f" >"$T/gh/$(basename "$f")"; done
cp "$HERE/gh" "$T/bin/gh"
echo "$SHA" >"$T/sha_pr"
cat >"$T/home/config.toml" <<CFG
[writer]
languages = ""

[[writer.repos]]
github = "acme/codegen"
paths = ["$R", "$T/codegen-*"]
CFG
