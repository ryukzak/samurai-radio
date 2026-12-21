# shellcheck shell=sh
# Shared by jingle.sh and demo_news.sh: the voice binary of this checkout and playback. Rendering
# (station voice + original stings + 1930s AM sound) is `radio-voice jingle` / `radio-voice library`;
# the voice model is found by radio-voice itself (`radio-voice model-dir`).
ROOT=${ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
# shellcheck source=integration/lib_env.sh
. "$ROOT/integration/lib_env.sh"
VOICE_BIN=$(release_dir "$ROOT" voice)/radio-voice
[ -x "$VOICE_BIN" ] || { echo "missing binary: $VOICE_BIN (build it: make -C voice build)" >&2; exit 1; }
# The station's default voice (radio-voice's voices::DEFAULT) unless VOICE is set.
V=${VOICE:-C}

# render_jingle TEXT STING(chime|flash|none) OUT.wav : voice + stings, then the AM radio chain.
render_jingle() {
  "$VOICE_BIN" jingle --text "$1" --sting "$2" --voice "$V" --tempo "${TEMPO:-1.05}" --out "$3" >/dev/null
}
play_wav() { if [ "${SILENT:-0}" = 1 ]; then mpv --ao=null --no-video --really-quiet "$1"; else afplay "$1"; fi; }
