#!/bin/sh
# Points the samurai-radio formula in a tap checkout at a new release. When the
# release starts a new line, the formula of the old one is kept as
# samurai-radio@<line>, so `brew install ryukzak/tap/samurai-radio@0.0` still
# gets the last 0.0.x.
#
# Usage: scripts/bump-formula.sh <tap dir> <version> <sha256>
set -eu

[ $# -eq 3 ] || {
    echo "Usage: scripts/bump-formula.sh <tap dir> <version> <sha256>" >&2
    exit 1
}
formula="$1/Formula/samurai-radio.rb"
version=$2
sha=$3

echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || {
    echo "Not a version: $version" >&2
    exit 1
}
# Never publish a checksum that is not one, or the one of empty input (a failed download).
if ! echo "$sha" | grep -Eq '^[0-9a-f]{64}$' ||
    [ "$sha" = e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 ]; then
    echo "Not a sha256 of a tarball: $sha" >&2
    exit 1
fi

# A line is what users stay on: 0.1 before 1.0, as minors may break; 1 after.
line() {
    case $1 in
    0.*) echo "$1" | cut -d. -f1,2 ;;
    *) echo "$1" | cut -d. -f1 ;;
    esac
}

# A formula has no version line: the version is the url's tag.
old=$(sed -n 's|^  url ".*/archive/refs/tags/v\(.*\)\.tar\.gz"|\1|p' "$formula")
old_sha=$(sed -n 's/^  sha256 "\(.*\)"/\1/p' "$formula")
old_line=$(line "$old")

# A formula that was never released, with no checksum yet (or the all-zero
# placeholder), is not worth keeping.
# Homebrew's versioned formula: samurai-radio@0.0 is class SamuraiRadioAT00, keg-only,
# so it installs beside samurai-radio without conflicts.
if [ "$old_line" != "$(line "$version")" ] && echo "$old_sha" | grep -Eq '^[0-9a-f]{64}$' &&
    ! echo "$old_sha" | grep -Eq '^0+$'; then
    class="SamuraiRadioAT$(echo "$old_line" | tr -d .)"
    sed -e "s/^class SamuraiRadio < Formula/class $class < Formula/" \
        -e "/^  head \"/d" \
        -e "s/^  license \(.*\)/  license \1\\
\\
  keg_only :versioned_formula/" \
        "$formula" >"$1/Formula/samurai-radio@$old_line.rb"
    echo "Kept $old as samurai-radio@$old_line"
fi

sed -e "s|^  url \"\(.*\)/archive/refs/tags/v.*\.tar\.gz\"|  url \"\1/archive/refs/tags/v$version.tar.gz\"|" \
    -e "s/^  sha256 \".*\"/  sha256 \"$sha\"/" \
    "$formula" >"$formula.new"
mv "$formula.new" "$formula"
echo "samurai-radio is $version"
