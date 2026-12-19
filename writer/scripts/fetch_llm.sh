#!/bin/sh
# L1: download the local writer model (GGUF) into $RADIO_HOME/models/llm/, pinned to a known
# revision and checked by sha256. Usage: scripts/fetch_llm.sh [qwen3-1.7b]
# Refuses when the download would leave less than MIN_FREE_GB free.
set -eu
HOME_DIR="${RADIO_HOME:-$HOME/.samurai-radio}"
DEST="$HOME_DIR/models/llm"
MIN_FREE_GB=10

case "${1:-qwen3-1.7b}" in
  qwen3-1.7b)
    REPO=Qwen/Qwen3-1.7B-GGUF
    REV=90862c4b9d2787eaed51d12237eafdfe7c5f6077
    FILE=Qwen3-1.7B-Q8_0.gguf
    SHA=061b54daade076b5d3362dac252678d17da8c68f07560be70818cace6590cb1a
    BYTES=1834426016 ;;
  *) echo "usage: $0 [qwen3-1.7b]" >&2; exit 2 ;;
esac

out="$DEST/$FILE"
mkdir -p "$DEST"
if [ -s "$out" ] && [ "$(shasum -a 256 "$out" | cut -d' ' -f1)" = "$SHA" ]; then
  echo "have $out (sha256 ok)"; exit 0
fi
need_mb=$((BYTES / 1048576))
free_mb() { df -m "$DEST" | awk 'NR==2 {print $4}'; }
echo "disk before: $(df -h "$DEST" | awk 'NR==2 {print $4}') free; this download: $FILE, ${need_mb} MB ($REPO@${REV%"${REV#????????}"})"
if [ $(( $(free_mb) - need_mb )) -lt $((MIN_FREE_GB * 1024)) ]; then
  echo "refusing: the download would leave less than ${MIN_FREE_GB} GB free" >&2; exit 1
fi
curl -fL --retry 3 -C - -o "$out.part" "https://huggingface.co/$REPO/resolve/$REV/$FILE"
got="$(shasum -a 256 "$out.part" | cut -d' ' -f1)"
if [ "$got" != "$SHA" ]; then
  echo "sha256 mismatch: got $got, want $SHA (kept $out.part)" >&2; exit 1
fi
mv "$out.part" "$out"
echo "ok $out ($(du -h "$out" | cut -f1)); sha256 $SHA"
echo "disk after: $(df -h "$DEST" | awk 'NR==2 {print $4}') free"
