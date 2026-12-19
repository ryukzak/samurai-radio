#!/bin/sh
# T3d fixture: a throwaway repo whose authors come in every shape the news must name.
#   usage: t3d_fixture.sh DIR      (creates DIR/repo, prints the base commit's sha)
# base commit (Ivan Petrov), and before it one commit by "Nino Beridze" (his real name, for the
# same-email rule); then 3 merges and a tag after the base:
#   track/player  Ivan Petrov x2; one commit Co-authored-by Anna Smith and by Claude (an AI)
#   track/voice   name = "nino.beridze@example.invalid" (email-only, same address as Nino Beridze),
#                 name = "maria.lopez@example.invalid" (email-only, no real name anywhere)
#   track/writer  "kenji_s" (a handle), "dependabot[bot]" (a bot), "old-handle <old@...>"
#                 (.mailmap maps it to Olga Ivanova)
#   tag v0.4.0    tagged by Ivan Petrov
# All addresses are example.invalid; dates are relative to now (merges 3 h, 2 h, 40 min ago).
set -eu
# ISO time N minutes ago (works with BSD date on macOS and GNU date on Linux CI).
ago() { date -u -d "@$(( $(date +%s) - $1 * 60 ))" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -r "$(( $(date +%s) - $1 * 60 ))" +%Y-%m-%dT%H:%M:%SZ; }
R=$1/repo
mkdir -p "$R"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
c() { # c "Name" email file "subject" MINUTES_AGO [body]
  d=$(ago "$5")
  echo "$4" >"$R/$3"
  git -C "$R" add "$3"
  GIT_AUTHOR_NAME="$1" GIT_AUTHOR_EMAIL="$2" GIT_COMMITTER_NAME="$1" GIT_COMMITTER_EMAIL="$2" \
    GIT_AUTHOR_DATE="$d" GIT_COMMITTER_DATE="$d" \
    git -C "$R" commit -q -m "$4" ${6:+-m "$6"}
}
m() { # m branch "what it brings" MINUTES_AGO  (merged by Ivan)
  d=$(ago "$3")
  git -C "$R" checkout -q master
  GIT_AUTHOR_NAME="Ivan Petrov" GIT_AUTHOR_EMAIL=ivan.petrov@example.invalid \
    GIT_COMMITTER_NAME="Ivan Petrov" GIT_COMMITTER_EMAIL=ivan.petrov@example.invalid \
    GIT_AUTHOR_DATE="$d" GIT_COMMITTER_DATE="$d" \
    git -C "$R" merge -q --no-ff -m "Merge $1: $2" "$1"
}
git -C "$R" init -q -b master
c "Nino Beridze" nino.beridze@example.invalid NOTES "docs: station notes" 3000
printf 'Olga Ivanova <olga@example.invalid> <old@example.invalid>\n' >"$R/.mailmap"
git -C "$R" add .mailmap
c "Ivan Petrov" ivan.petrov@example.invalid README "Station on air" 2000
BASE=$(git -C "$R" rev-parse HEAD)

git -C "$R" checkout -q -b track/player
c "Ivan Petrov" ivan.petrov@example.invalid seek.rs "player: seek with the arrow keys" 300
c "Ivan Petrov" ivan.petrov@example.invalid list.rs "player: a playlist panel" 250 \
  "Co-authored-by: Anna Smith <anna.smith@example.invalid>
Co-authored-by: Claude <noreply@anthropic.com>"
m track/player "seek and a playlist" 180

git -C "$R" checkout -q -b track/voice master
c "nino.beridze@example.invalid" nino.beridze@example.invalid metal.rs "voice: the announcer renders on Metal" 150
c "maria.lopez@example.invalid" maria.lopez@example.invalid warm.rs "voice: a warmer microphone" 140
m track/voice "the announcer on Metal" 120

git -C "$R" checkout -q -b track/writer master
c "kenji_s" kenji_s@example.invalid names.rs "writer: names in the news" 90
c "dependabot[bot]" 49699333+dependabot[bot]@users.noreply.github.com Cargo.lock "Bump serde from 1.0.1 to 1.0.2" 80
c "old-handle" old@example.invalid when.rs "writer: when-words for every story" 60
m track/writer "names in the news" 40

d=$(ago 30)
GIT_COMMITTER_NAME="Ivan Petrov" GIT_COMMITTER_EMAIL=ivan.petrov@example.invalid GIT_COMMITTER_DATE="$d" \
  git -C "$R" tag -a v0.4.0 -m "Names on air"
echo "$BASE"

