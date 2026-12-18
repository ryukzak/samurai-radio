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
  RADIO_PLAYER_BIN=$(release_dir "$1" player)/radio-player
  RADIO_WRITER_BIN=$(release_dir "$1" writer)/radio-writer
  RADIO_VOICE_BIN=$(release_dir "$1" voice)/radio-voice
  export RADIO_PLAYER_BIN RADIO_WRITER_BIN RADIO_VOICE_BIN
  PATH="$(release_dir "$1" voice):$(release_dir "$1" writer):$PATH"; export PATH
  # Only if that folder exists (ST-3): else leave it unset so the voice's own search ($RADIO_HOME/models, ...) runs.
  if [ -z "${RADIO_VOICE_MODELS:-}" ] && [ ! -d "$1/voice/models" ] \
    && [ -d "$(dirname "$1")/samurai-radio-wt/voice/voice/models" ]; then
    RADIO_VOICE_MODELS="$(dirname "$1")/samurai-radio-wt/voice/voice/models"; export RADIO_VOICE_MODELS
  fi
}

# release_dir ROOT CRATE: where `cargo build --release` in ROOT/CRATE puts its binaries: CARGO_TARGET_DIR if set
# (relative to the crate, as cargo takes it), else the crate's own target/ (CI-8).
release_dir() {
  case ${CARGO_TARGET_DIR:-} in
    "") echo "$1/$2/target/release" ;;
    /*) echo "$CARGO_TARGET_DIR/release" ;;
    *) echo "$1/$2/$CARGO_TARGET_DIR/release" ;;
  esac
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
