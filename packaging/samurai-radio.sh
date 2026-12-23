#!/bin/sh
# samurai-radio: the installed entrance to Samurai Radio, a local 1930s AM radio station.
# Installed as <prefix>/bin/samurai-radio by `make install` (the Homebrew formula runs that).
#
#   samurai-radio                  open the station TUI (same as `make radio` in the repo)
#   samurai-radio radio [ARGS]     same, passing ARGS to radio-player
#   samurai-radio models           download the voice model (~2.5 GB) into $RADIO_VOICE_MODELS
#   samurai-radio jingle [NAME...|all|--text "..." [--sting chime|flash|none]]
#   samurai-radio doctor           check that everything the station needs is in place
#   samurai-radio --version
#
# Env: RADIO_HOME (default ~/.samurai-radio), RADIO_VOICE_MODELS (default $RADIO_HOME/models),
# RADIO_VOICE_REF (default <share>/ref), VOICE=<name> (station voice of the jingles: C (default), B, D,
# G, any station-<name>.wav in the ref folder), SILENT=1 (no sound: mpv --ao=null), FRESH=1 (re-render jingles),
# NO_RENDER=1 (radio: skip the jingle library), AUTO_VOICE=0 (radio: no voice worker), TEMPO=1.05.
set -eu
VERSION="@VERSION@"

# Where am I? Follow symlinks (Homebrew links bin/samurai-radio into $HOMEBREW_PREFIX/bin).
self=$0
case $self in */*) ;; *) self=$(command -v -- "$self") ;; esac
while [ -L "$self" ]; do
  link=$(readlink "$self")
  case $link in /*) self=$link ;; *) self=$(dirname "$self")/$link ;; esac
done
BIN_DIR=$(cd "$(dirname "$self")" && pwd)
PREFIX=$(dirname "$BIN_DIR")
SHARE=${SAMURAI_RADIO_SHARE:-$PREFIX/share/samurai-radio}
LIBEXEC=$PREFIX/libexec/samurai-radio

die() { echo "samurai-radio: $*" >&2; exit 1; }

# find_bin NAME: next to this script, then libexec/samurai-radio, then PATH.
find_bin() {
  for p in "$BIN_DIR/$1" "$LIBEXEC/$1"; do [ -x "$p" ] && { echo "$p"; return 0; }; done
  command -v "$1" 2>/dev/null || return 1
}

export RADIO_HOME="${RADIO_HOME:-$HOME/.samurai-radio}"
export RADIO_VOICE_MODELS="${RADIO_VOICE_MODELS:-$RADIO_HOME/models}"
export RADIO_VOICE_REF="${RADIO_VOICE_REF:-$SHARE/ref}"
PLAYER_BIN=$(find_bin radio-player || true)
RADIO_WRITER_BIN=${RADIO_WRITER_BIN:-$(find_bin radio-writer || true)}
RADIO_VOICE_BIN=${RADIO_VOICE_BIN:-$(find_bin radio-voice || true)}
export RADIO_WRITER_BIN RADIO_VOICE_BIN
VOICE_BIN=$RADIO_VOICE_BIN
[ -d "$LIBEXEC" ] && PATH="$LIBEXEC:$PATH" && export PATH

V=${VOICE:-C}
TEMPO=${TEMPO:-1.05}

# The voice model, found by radio-voice's own lookup (RADIO_VOICE_MODELS first).
models_present() {
  [ -n "$VOICE_BIN" ] && "$VOICE_BIN" model-dir >/dev/null 2>&1
}

# The station voice, the stings and the 1930s AM sound are all rendered by radio-voice
# (`library` for the jingle shelf, `jingle` for one); this only checks it is there.
need_voice() {
  [ -d "$SHARE/jingles" ] || die "data folder not found: $SHARE (set SAMURAI_RADIO_SHARE)"
  [ -n "$VOICE_BIN" ] || die "radio-voice not found (reinstall: make install)"
}

# play_wav FILE: afplay, or mpv with no audio output when SILENT=1 (unattended runs).
play_wav() {
  if [ "${SILENT:-0}" = 1 ]; then mpv --ao=null --no-video --really-quiet "$1"; else afplay "$1"; fi
}

usage() {
  sed -n '2,16p' "$self" | sed 's/^# \{0,1\}//'
}

# voice_loop OWNER (in the background): the voice worker, supervised like station.sh's. `radio-voice watch`
# voices every script the writer or the studio drops into scripts/; when it exits it is started again after a
# backoff (5 s, doubling to 60 s; back to 5 s after a run of a minute or more). When OWNER (this shell) is
# gone, the loop stops its worker and exits, so no worker is left behind.
voice_loop() {
  trap - EXIT INT TERM
  _back=5
  while kill -0 "$1" 2>/dev/null; do
    _t0=$(date +%s)
    "$VOICE_BIN" watch >>"$RADIO_HOME/logs/voice-watch.log" 2>&1 &
    _vp=$!
    while kill -0 "$_vp" 2>/dev/null; do
      if ! kill -0 "$1" 2>/dev/null; then kill "$_vp" 2>/dev/null; exit 0; fi
      sleep 1
    done
    _vc=0; wait "$_vp" || _vc=$?
    [ $(($(date +%s) - _t0)) -lt 60 ] || _back=5
    echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) samurai-radio: voice worker exited $_vc, restarting in ${_back}s" \
      >>"$RADIO_HOME/logs/voice-watch.log" 2>/dev/null || true
    sleep "$_back"
    _back=$((_back * 2)); [ "$_back" -le 60 ] || _back=60
  done
}

cmd_radio() {
  [ -n "$PLAYER_BIN" ] || die "radio-player not found (reinstall: make install)"
  mkdir -p "$RADIO_HOME/scripts" "$RADIO_HOME/segments/library" "$RADIO_HOME/aired" \
    "$RADIO_HOME/config" "$RADIO_HOME/logs"
  pids=""
  # Each worker and what it started (the loop's radio-voice): the children first, while they are still its.
  cleanup() {
    for p in $pids; do
      kids=$(pgrep -P "$p" 2>/dev/null || true)
      kill "$p" 2>/dev/null || true
      for k in $kids; do kill "$k" 2>/dev/null || true; done
    done
  }
  trap cleanup EXIT INT TERM
  # Background worker: the predefined jingles, rendered into segments/library/.
  if [ "${NO_RENDER:-0}" != 1 ]; then
    if models_present; then
      need_voice
      "$VOICE_BIN" library --jingles "$SHARE/jingles" --voice "$V" --tempo "$TEMPO" \
        >"$RADIO_HOME/logs/library.log" 2>&1 &
      pids="$pids $!"
    else
      echo "voice model missing in $RADIO_VOICE_MODELS: jingles are not rendered (run: samurai-radio models)" >&2
      sleep 1
    fi
  fi
  # Background worker: the voice, so the writer's news and the studio's scripts get voiced and go on air.
  if [ "${AUTO_VOICE:-1}" != 0 ] && models_present; then
    voice_loop "$$" &
    pids="$pids $!"
  fi
  "$PLAYER_BIN" "$@"
}

# Voice model fetch: the same pinned revisions and files as voice/scripts/fetch_models.sh (base).
MODEL_REPO=Qwen/Qwen3-TTS-12Hz-0.6B-Base
MODEL_REV=5d83992436eae1d760afd27aff78a71d676296fc
MODEL_FILES="config.json generation_config.json merges.txt vocab.json tokenizer_config.json preprocessor_config.json model.safetensors"
TOKENIZER_FILES="config.json configuration.json preprocessor_config.json model.safetensors"
cmd_models() {
  m=$RADIO_VOICE_MODELS; min_gb=${SAMURAI_RADIO_MIN_FREE_GB:-5}
  need=0
  [ -s "$m/0.6b-base/model.safetensors" ] || need=$((need + 1835))
  [ -s "$m/speech_tokenizer/model.safetensors" ] || need=$((need + 683))
  echo "Qwen3-TTS 0.6B Base + speech tokenizer (Apache-2.0, Hugging Face, revision ${MODEL_REV%"${MODEL_REV#???????}"})"
  echo "into: $m"
  echo "download size: ~$need MB (full set ~2.5 GB)"
  mkdir -p "$m"
  free_mb=$(df -m "$m" | awk 'NR==2 {print $4}')
  echo "disk free now: $((free_mb / 1024)) GB"
  if [ "$need" -gt 0 ] && [ $((free_mb - need)) -lt $((min_gb * 1024)) ]; then
    die "refusing: the download would leave less than $min_gb GB free"
  fi
  get() { # repo-path dest
    if [ -s "$2" ]; then echo "have $2"; return 0; fi
    mkdir -p "$(dirname "$2")"
    curl -fL --retry 3 -C - -o "$2.part" "https://huggingface.co/$MODEL_REPO/resolve/$MODEL_REV/$1"
    mv "$2.part" "$2"
  }
  for f in $MODEL_FILES; do get "$f" "$m/0.6b-base/$f"; done
  for f in $TOKENIZER_FILES; do get "speech_tokenizer/$f" "$m/speech_tokenizer/$f"; done
  du -sh "$m/0.6b-base" "$m/speech_tokenizer"
  echo "voice model ready. Try: samurai-radio jingle intro"
}

cmd_jingle() {
  need_voice
  j=$SHARE/jingles; out=$RADIO_HOME/cache/jingles; mkdir -p "$out"
  if [ $# -eq 0 ]; then
    echo "Jingles (voice $V). Play one: samurai-radio jingle NAME   or any text: samurai-radio jingle --text \"...\""
    for f in "$j"/*.txt; do
      n=$(basename "$f" .txt); printf "  %-14s %s...\n" "$n" "$(sed -n 2p "$f" | cut -c1-70)"
    done
    return 0
  fi
  models_present || die "voice model missing in $RADIO_VOICE_MODELS (run: samurai-radio models)"
  if [ "$1" = --text ]; then
    [ $# -ge 2 ] || die "usage: samurai-radio jingle --text \"...\" [--sting chime|flash|none]"
    t=$2; s=chime; [ "${3:-}" = --sting ] && s=${4:-chime}
    o=$out/custom.wav
    echo "rendering custom jingle (about a minute)..."
    "$VOICE_BIN" jingle --text "$t" --sting "$s" --voice "$V" --tempo "$TEMPO" --out "$o" >/dev/null
    echo "on air: $t"; play_wav "$o"; echo "file: $o"; return 0
  fi
  if [ "$1" = all ]; then set --; for f in "$j"/*.txt; do set -- "$@" "$(basename "$f" .txt)"; done; fi
  for n in "$@"; do
    f=$j/$n.txt; [ -f "$f" ] || die "no jingle '$n' (list them: samurai-radio jingle)"
    o=$out/$n-$V.wav
    if [ "${FRESH:-0}" = 1 ] || [ ! -f "$o" ] || [ "$f" -nt "$o" ]; then
      echo "rendering $n (about a minute)..."
      "$VOICE_BIN" jingle --file "$f" --voice "$V" --tempo "$TEMPO" --out "$o" >/dev/null
    fi
    echo "on air [$n]: $(grep -v '^#' "$f")"; play_wav "$o"; echo "file: $o"
  done
}

cmd_doctor() {
  bad=0
  ok() { printf '  ok    %-18s %s\n' "$1" "$2"; }
  warn() { printf '  warn  %-18s %s\n' "$1" "$2"; }
  fail() { printf '  FAIL  %-18s %s\n' "$1" "$2"; bad=1; }
  echo "samurai-radio $VERSION doctor"
  for b in radio-player radio-writer radio-voice; do
    case $b in radio-player) p=$PLAYER_BIN ;; radio-writer) p=$RADIO_WRITER_BIN ;; *) p=$RADIO_VOICE_BIN ;; esac
    if [ -n "$p" ] && [ -x "$p" ]; then ok "$b" "$p"; else fail "$b" "not found (make install)"; fi
  done
  for t in mpv ffmpeg ffprobe; do
    if p=$(command -v "$t"); then ok "$t" "$p"; else fail "$t" "missing: brew install mpv ffmpeg"; fi
  done
  # The writer's words: its local model by default ([writer.llm] backend = "local"); the signed-in Claude
  # Code CLI is optional (a choice, and the fallback while the local model is missing); else templates.
  llm=$(find "$RADIO_HOME/models/llm" -name '*.gguf' 2>/dev/null | head -n 1)
  if [ -n "$llm" ]; then ok "writer model" "$llm (the writer's default, local)"
  else warn "writer model" "missing: radio-writer models download qwen3-4b (~2.3 GB; until then Claude CLI if signed in, else templates)"; fi
  c=${RADIO_WRITER_CLAUDE:-claude}
  if p=$(command -v "$c"); then ok "claude" "$p (optional: run 'claude' once to sign in)"
  else ok "claude" "not installed (optional: the writer uses its local model)"; fi
  if [ -d "$SHARE/jingles" ] && [ -d "$SHARE/ref" ]; then ok "data" "$SHARE"; else fail "data" "missing: $SHARE"; fi
  if [ -f "$RADIO_VOICE_REF/station-$V.wav" ] && [ -f "$RADIO_VOICE_REF/station-$V.txt" ]; then
    ok "station voice" "$V in $RADIO_VOICE_REF"
  else
    fail "station voice" "missing: $RADIO_VOICE_REF/station-$V.wav + .txt"
  fi
  if models_present; then ok "voice model" "$("$VOICE_BIN" model-dir)"
  else warn "voice model" "missing in $RADIO_VOICE_MODELS: run 'samurai-radio models' (~2.5 GB)"; fi
  ok "RADIO_HOME" "$RADIO_HOME"
  size=$( (stty size </dev/tty) 2>/dev/null || true)
  if [ -n "$size" ]; then
    rows=${size% *}; cols=${size#* }
    if [ "$cols" -ge 170 ] && [ "$rows" -ge 60 ]; then ok "terminal" "${cols}x${rows}"
    else warn "terminal" "${cols}x${rows}: the TUI is laid out for 170x60 (smaller gets a compact layout)"; fi
  else
    warn "terminal" "no tty: the TUI is laid out for 170x60"
  fi
  if [ "$bad" = 0 ]; then echo "ready: run 'samurai-radio'"; else echo "not ready: fix the FAIL lines above"; fi
  return "$bad"
}

case ${1:-radio} in
  radio) [ $# -gt 0 ] && shift; cmd_radio "$@" ;;
  models) shift; cmd_models ;;
  jingle|jingles) shift; cmd_jingle "$@" ;;
  doctor) cmd_doctor ;;
  -V|--version|version) echo "samurai-radio $VERSION" ;;
  -h|--help|help) usage ;;
  *) usage >&2; exit 2 ;;
esac
