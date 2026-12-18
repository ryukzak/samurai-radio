#!/bin/sh
# Builds a throwaway $RADIO_HOME for the P3 demos and prints its path.
#   demo/p3-home.sh [min_gap_minutes]   (with it: air_mode = "auto" too)
# segments/: the contract fixtures, with fx-001 (breaking) and fx-002
# (roundup) marked "effect": "am_1930s" so the player adds the radio sound
# live; fx-004 has expired and must never air. The feed cache and resume
# point are copied from ~/.samurai-radio when there, so the music starts
# where you left it without refetching. A fake voice binary (demo only)
# answers `settings --schema` with the voice fixture and `preview` with a
# fixture clip, so the Voice tab and its preview can be tried.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
fixtures="$here/../../contracts/fixtures"
home=$(mktemp -d "${TMPDIR:-/tmp}/radio-p3.XXXXXX")
mkdir -p "$home/segments" "$home/config" "$home/bin"
for id in fx-001-breaking fx-002-roundup fx-003-station-id fx-004-expired; do
  cp "$fixtures/segments/$id.m4a" "$home/segments/"
  case $id in
    fx-001-breaking|fx-002-roundup)
      sed 's/"transcript"/"effect": "am_1930s", "transcript"/' \
        "$fixtures/segments/$id.segment.json" > "$home/segments/$id.segment.json.tmp" ;;
    *) cp "$fixtures/segments/$id.segment.json" "$home/segments/$id.segment.json.tmp" ;;
  esac
  mv "$home/segments/$id.segment.json.tmp" "$home/segments/$id.segment.json"
done
if [ -n "${1:-}" ]; then
  # P3 shows automatic airing: since P3b the default is manual.
  printf '[player]\nair_mode = "auto"\nmin_gap_minutes = %s\n' "$1" > "$home/config.toml"
fi
for f in cache/mfp.json state/player.json; do
  if [ -f "$HOME/.samurai-radio/$f" ]; then
    mkdir -p "$home/$(dirname "$f")"
    cp "$HOME/.samurai-radio/$f" "$home/$f"
  fi
done
cat > "$home/bin/radio-voice" <<VOICE
#!/bin/sh
case "\$1" in
  settings) cat "$fixtures/settings/voice.settings.json" ;;
  preview) sleep 1; echo "$fixtures/segments/fx-003-station-id.m4a" ;;
  *) echo "fake radio-voice (demo): settings --schema | preview" >&2; exit 2 ;;
esac
VOICE
chmod +x "$home/bin/radio-voice"
echo "$home"
