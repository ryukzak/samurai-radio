#!/bin/sh
# make demo-install: install into a temp prefix, then run the installed `samurai-radio` from a
# folder outside the repo: --version, doctor, jingle (list), and one silent rendered jingle when
# the voice model is found. Removes the temp prefix at the end; leaves ~/.samurai-radio alone.
#   Env: RADIO_VOICE_MODELS (default: what the installed radio-voice finds: `radio-voice model-dir`)
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/samurai-radio-demo.XXXXXX")
trap 'rm -rf "$T"' EXIT
echo "== make install PREFIX=$T/prefix"
make -C "$ROOT" install PREFIX="$T/prefix" >"$T/install.log" 2>&1 || { tail -n 20 "$T/install.log"; exit 1; }
tail -n 1 "$T/install.log"
# The models the user already has (radio-voice's own lookup, before RADIO_HOME points at the temp home).
m=$("$T/prefix/libexec/samurai-radio/radio-voice" model-dir 2>/dev/null) && export RADIO_VOICE_MODELS="$m"
export RADIO_HOME="$T/home"
mkdir -p "$T/elsewhere"; cd "$T/elsewhere"
sr=$T/prefix/bin/samurai-radio
echo "== samurai-radio --version"; "$sr" --version
echo "== samurai-radio doctor"; "$sr" doctor || true
echo "== samurai-radio jingle"; "$sr" jingle
if [ -n "${RADIO_VOICE_MODELS:-}" ]; then
  echo "== SILENT=${SILENT:-0} samurai-radio jingle station-id (about a minute)"; "$sr" jingle station-id
else
  echo "== (no voice model found: skipping the rendered jingle; run: samurai-radio models)"
fi
echo "== make uninstall"; make -C "$ROOT" uninstall PREFIX="$T/prefix" >/dev/null && echo "uninstalled"
