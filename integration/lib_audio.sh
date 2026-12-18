# shellcheck shell=sh
# Shared by jingle.sh and demo_news.sh: station voice + original stings + 1930s AM radio sound.
ROOT=${ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
# Worktrees live in samurai-radio-wt/ next to the main checkout; from inside one, that is the parent.
case $(basename "$(dirname "$ROOT")") in
  samurai-radio-wt) WT=${RADIO_WT:-$(dirname "$ROOT")} ;;
  *) WT=${RADIO_WT:-$(dirname "$ROOT")/samurai-radio-wt} ;;
esac
pick() { for p in "$@"; do [ -x "$p" ] && { echo "$p"; return; }; done; echo "missing binary: $1 (build it: make -C voice build)" >&2; exit 1; }
VOICE_BIN=$(pick "$ROOT/voice/target/release/radio-voice" "$WT/voice/voice/target/release/radio-voice")
# Models and the blind takes live in the voice spike folder (gitignored): master's voice/ or the worktree.
# The voice model is not in git: use $RADIO_VOICE_MODELS, else the first place that has it.
if [ -z "${RADIO_VOICE_MODELS:-}" ] && [ ! -d "$ROOT/voice/models/0.6b-base" ]; then
  for _m in "$HOME/.samurai-radio/models" "$WT/voice/voice/models"; do
    [ -d "$_m/0.6b-base" ] && { RADIO_VOICE_MODELS=$_m; export RADIO_VOICE_MODELS; break; }
  done
fi
VDIR=$ROOT/voice; [ -f "$VDIR/spike/blind/.key.csv" ] || VDIR=$WT/voice/voice
V=${VOICE:-B}
SRC=$(awk -F, -v f="take_$V.wav" '$1 == f {print $2}' "$VDIR/spike/blind/.key.csv")
REF="$VDIR/spike/takes/$SRC"; REFTXT=$(cat "$VDIR/texts/s1_ident.txt")
[ -n "$SRC" ] && [ -f "$REF" ] || { echo "no voice take $V" >&2; exit 1; }
FF="ffmpeg -hide_banner -loglevel error -y"

# make_stings DIR: original stings (an ascending D-major vibraphone arpeggio; a telegraph flash) + a short gap.
make_stings() {
  [ -f "$1/chime.wav" ] && return 0; mkdir -p "$1"
  note() { echo "sine=f=$1:d=1.2,volume='exp(-3.2*t)':eval=frame,adelay=$2|$2"; }
  $FF -filter_complex "$(note 293.66 0)[a];$(note 369.99 180)[b];$(note 440 360)[c];$(note 587.33 540)[d];[a][b][c][d]amix=4:normalize=0,volume=0.5,atrim=0:2.0,aresample=44100,pan=mono|c0=c0" "$1/chime.wav"
  $FF -filter_complex "sine=f=1000:d=1.6,volume='if(lt(mod(t,0.2),0.08)*lt(t,0.6)+gt(t,0.8)*lt(mod(t-0.8,0.2),0.08),0.35,0)':eval=frame,aresample=44100,pan=mono|c0=c0" "$1/flash.wav"
  $FF -f lavfi -i anullsrc=r=44100:cl=mono -t 0.35 "$1/gap.wav"
}
join_wavs() { _jo=$1; shift; _ji=""; _jn=0; for _jf in "$@"; do _ji="$_ji -i $_jf"; _jn=$((_jn+1)); done
  # shellcheck disable=SC2086 # $FF and $_ji are flag lists: word splitting is intended (wav paths have no spaces).
  $FF $_ji -filter_complex "$(k=0; while [ $k -lt $_jn ]; do printf '[%s]aresample=44100,pan=mono|c0=c0[s%s];' "$k" "$k"; k=$((k+1)); done)$(k=0; while [ $k -lt $_jn ]; do printf '[s%s]' "$k"; k=$((k+1)); done)concat=n=$_jn:v=0:a=1" "$_jo"; }

# render_jingle TEXT STING(chime|flash|none) OUT.wav : voice + stings, then the AM radio chain.
render_jingle() {
  _rt=$1; _rs=$2; _ro=$3; w=$(dirname "$_ro")/.work; mkdir -p "$w"; make_stings "$w"
  "$VOICE_BIN" clone --ref "$REF" --ref-text "$REFTXT" --text "$_rt" --split sentence --seed 7 --out "$w/voice.wav" >"$w/voice.log" 2>&1 \
    || { echo "voice render failed:" >&2; tail -3 "$w/voice.log" >&2; return 1; }
  case $_rs in
    chime) join_wavs "$w/dry.wav" "$w/chime.wav" "$w/gap.wav" "$w/voice.wav" ;;
    flash) join_wavs "$w/dry.wav" "$w/flash.wav" "$w/gap.wav" "$w/voice.wav" "$w/gap.wav" "$w/chime.wav" ;;
    *)     join_wavs "$w/dry.wav" "$w/voice.wav" ;;
  esac
  "$VOICE_BIN" radio --tempo "${TEMPO:-1.05}" "$w/dry.wav" "$_ro" >/dev/null
}
play_wav() { if [ "${SILENT:-0}" = 1 ]; then mpv --ao=null --no-video --really-quiet "$1"; else afplay "$1"; fi; }
