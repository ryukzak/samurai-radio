#!/bin/sh
# make demo-install: install into a temp prefix, then run the installed `samurai-radio` from a
# folder outside the repo: --version, doctor, jingle (list), and one silent rendered jingle when
# the voice model is found. Removes the temp prefix at the end; leaves ~/.samurai-radio alone.
#   Env: RADIO_VOICE_MODELS (default: voice/models, the voice worktree's, else ~/.samurai-radio/models)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/samurai-radio-demo.XXXXXX")
trap 'rm -rf "$T"' EXIT
if [ -z "${RADIO_VOICE_MODELS:-}" ]; then # master checkout, a worktree, or the user's install
  for m in "$ROOT/voice/models" "$(dirname "$ROOT")/samurai-radio-wt/voice/voice/models" \
           "$(dirname "$ROOT")/voice/voice/models" "$HOME/.samurai-radio/models"; do
    [ -s "$m/0.6b-base/model.safetensors" ] && { RADIO_VOICE_MODELS=$m; break; }
  done
fi
export RADIO_HOME="$T/home"
[ -n "${RADIO_VOICE_MODELS:-}" ] && export RADIO_VOICE_MODELS
echo "== make install PREFIX=$T/prefix"
make -C "$ROOT" install PREFIX="$T/prefix" >"$T/install.log" 2>&1 || { tail -n 20 "$T/install.log"; exit 1; }
tail -n 1 "$T/install.log"
mkdir -p "$T/elsewhere"; cd "$T/elsewhere"
sr=$T/prefix/bin/samurai-radio
echo "== samurai-radio --version"; "$sr" --version
echo "== samurai-radio doctor"; "$sr" doctor || true
echo "== samurai-radio jingle"; "$sr" jingle
if [ -s "${RADIO_VOICE_MODELS:-/nonexistent}/0.6b-base/model.safetensors" ]; then
  echo "== SILENT=${SILENT:-0} samurai-radio jingle station-id (about a minute)"; "$sr" jingle station-id
else
  echo "== (no voice model found: skipping the rendered jingle; run: samurai-radio models)"
fi
echo "== make uninstall"; make -C "$ROOT" uninstall PREFIX="$T/prefix" >/dev/null && echo "uninstalled"
