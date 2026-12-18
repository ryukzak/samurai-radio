# The station's environment, shared by radio.sh (`make radio`) and station.sh (`make station`).
# shellcheck shell=sh

# radio_env ROOT: RADIO_HOME (default ~/.samurai-radio) and its spool folders; the release binaries built
# in the checkout ROOT (RADIO_PLAYER_BIN, RADIO_WRITER_BIN, RADIO_VOICE_BIN) and PATH, so the TUI finds the
# writer and the voice (Settings tabs, Preview, studio buttons) without installing them; and the voice
# models: gitignored, so ROOT's own if present, else the voice worktree's.
radio_env() {
  RADIO_HOME="${RADIO_HOME:-$HOME/.samurai-radio}"; export RADIO_HOME
  mkdir -p "$RADIO_HOME/scripts" "$RADIO_HOME/segments/library" "$RADIO_HOME/aired" "$RADIO_HOME/config" \
    "$RADIO_HOME/logs"
  RADIO_PLAYER_BIN=$1/player/target/release/radio-player
  RADIO_WRITER_BIN=$1/writer/target/release/radio-writer
  RADIO_VOICE_BIN=$1/voice/target/release/radio-voice
  export RADIO_PLAYER_BIN RADIO_WRITER_BIN RADIO_VOICE_BIN
  PATH="$1/voice/target/release:$1/writer/target/release:$PATH"; export PATH
  # Only if that folder exists (ST-3): else leave it unset so the voice's own search ($RADIO_HOME/models, ...) runs.
  if [ -z "${RADIO_VOICE_MODELS:-}" ] && [ ! -d "$1/voice/models" ] \
    && [ -d "$(dirname "$1")/samurai-radio-wt/voice/voice/models" ]; then
    RADIO_VOICE_MODELS="$(dirname "$1")/samurai-radio-wt/voice/voice/models"; export RADIO_VOICE_MODELS
  fi
}

# build_crates ROOT CARGO_ARGS...: `cargo build --release CARGO_ARGS` in ROOT's player, writer and voice.
# CARGO (default cargo) may carry a prefix, e.g. CARGO="nice -n 10 cargo".
build_crates() {
  _br=$1; shift
  for _bc in writer voice player; do
    # shellcheck disable=SC2086 # CARGO may be a command with arguments
    (cd "$_br/$_bc" && ${CARGO:-cargo} build --release "$@") || return 1
  done
}
