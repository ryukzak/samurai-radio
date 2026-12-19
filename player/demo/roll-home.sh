#!/bin/sh
# Builds a throwaway $RADIO_HOME for the ROLL demo and prints its path:
# the P3 home (fixture segments, air mode auto, 1 min apart) with a
# writer-style "title" on fx-002 (a long one: it rolls) and fx-001 (short:
# it stands still). fx-003 has none: its first words roll instead.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
home=$(sh "$here/p3-home.sh" 1)
title() {
  f="$home/segments/$1.segment.json"
  sed "s/\"kind\"/\"title\": \"$2\", \"kind\"/" "$f" > "$f.tmp"
  mv "$f.tmp" "$f"
}
title fx-002-roundup "Round-up: three pull requests merged this morning, a flaky test fixed, Добрый вечер from the blog 📻"
title fx-001-breaking "Breaking: the build is green"
echo "$home"
