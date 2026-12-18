#!/bin/sh
# Write the Homebrew formula for a release into a checkout of ryukzak/homebrew-tap.
#   packaging/bump-formula.sh TAP_DIR VERSION SHA256
# Takes packaging/homebrew/samurai-radio.rb (the source of truth), points its url at the
# v$VERSION tag tarball and fills in its sha256, and writes TAP_DIR/Formula/samurai-radio.rb.
# Used by .github/workflows/release.yml on each v* tag; also works by hand.
set -eu
[ $# -eq 3 ] || { echo "usage: $0 TAP_DIR VERSION SHA256" >&2; exit 2; }
tap=$1; version=$2; sha=$3
src=$(cd "$(dirname "$0")" && pwd)/homebrew/samurai-radio.rb
case $version in *[!0-9.]*|"") echo "bad version: $version" >&2; exit 2 ;; esac
printf '%s' "$sha" | grep -Eq '^[0-9a-f]{64}$' || { echo "bad sha256: $sha" >&2; exit 2; }
mkdir -p "$tap/Formula"
sed -e "s|/archive/refs/tags/v[0-9.]*\.tar\.gz\"|/archive/refs/tags/v$version.tar.gz\"|" \
    -e "s|^  sha256 \"[0-9a-f]*\"|  sha256 \"$sha\"|" \
    "$src" >"$tap/Formula/samurai-radio.rb.tmp"
if ! grep -q "v$version.tar.gz" "$tap/Formula/samurai-radio.rb.tmp" || ! grep -q "\"$sha\"" "$tap/Formula/samurai-radio.rb.tmp"; then
  echo "bump failed: url or sha256 line not found in $src" >&2; rm -f "$tap/Formula/samurai-radio.rb.tmp"; exit 1
fi
mv "$tap/Formula/samurai-radio.rb.tmp" "$tap/Formula/samurai-radio.rb"
echo "Formula/samurai-radio.rb -> $version ($sha)"
