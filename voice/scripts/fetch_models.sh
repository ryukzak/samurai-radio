#!/bin/sh
# Download Qwen3-TTS weights (Apache-2.0) into voice/models/, pinned to known revisions.
# Usage: scripts/fetch_models.sh design|base
# The 12 Hz speech tokenizer is identical in both repos (same LFS sha256), so it is stored once
# in models/speech_tokenizer/ and qwen3-tts finds it in the model dir's parent.
set -eu
cd "$(dirname "$0")/.."
MODELS=models
MIN_FREE_GB=5

case "${1:-}" in
  design) REPO=Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign; REV=5ecdb67327fd37bb2e042aab12ff7391903235d3; DIR=1.7b-voicedesign; NEED_MB=3840 ;;
  base)   REPO=Qwen/Qwen3-TTS-12Hz-0.6B-Base;        REV=5d83992436eae1d760afd27aff78a71d676296fc; DIR=0.6b-base;        NEED_MB=1835 ;;
  *) echo "usage: $0 design|base" >&2; exit 2 ;;
esac
[ -f "$MODELS/speech_tokenizer/model.safetensors" ] || NEED_MB=$((NEED_MB + 683))

free_mb() { df -m / | awk 'NR==2 {print $4}'; }
echo "disk before: $(df -h / | awk 'NR==2 {print $4}') free; this download: ~${NEED_MB} MB"
if [ $(( $(free_mb) - NEED_MB )) -lt $((MIN_FREE_GB * 1024)) ]; then
  echo "refusing: download would leave less than ${MIN_FREE_GB} GB free" >&2; exit 1
fi

get() { # repo-path dest
  url="https://huggingface.co/$REPO/resolve/$REV/$1"
  mkdir -p "$(dirname "$2")"
  if [ -s "$2" ]; then echo "have $2"; return; fi
  curl -fL --retry 3 -C - -o "$2.part" "$url"
  mv "$2.part" "$2"
}

for f in config.json generation_config.json merges.txt vocab.json tokenizer_config.json preprocessor_config.json model.safetensors; do
  get "$f" "$MODELS/$DIR/$f"
done
for f in config.json configuration.json preprocessor_config.json model.safetensors; do
  get "speech_tokenizer/$f" "$MODELS/speech_tokenizer/$f"
done
echo "sha256 (speech tokenizer, expect 836b7b35...):"
shasum -a 256 "$MODELS/speech_tokenizer/model.safetensors" | cut -c1-16
du -sh "$MODELS/$DIR" "$MODELS/speech_tokenizer"
echo "disk after: $(df -h / | awk 'NR==2 {print $4}') free"
