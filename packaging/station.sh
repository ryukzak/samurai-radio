# Samurai Radio, installed helpers: the station voice, original stings and the 1930s AM sound.
# Sourced by the `samurai-radio` launcher (installed as share/samurai-radio/lib/station.sh).
# A self-contained port of integration/lib_audio.sh + render_library.sh that needs no repo
# checkout and no python: the voice reference comes from $RADIO_VOICE_REF/station-$V.{wav,txt}.
# Expects: VOICE_BIN (radio-voice), RADIO_HOME, RADIO_VOICE_REF, SHARE (data dir).
# shellcheck shell=sh

V=${VOICE:-B}

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }

# station_ref: sets REF and REFTXT for voice $V, or fails with a hint.
station_ref() {
  REF=$RADIO_VOICE_REF/station-$V.wav
  if [ ! -f "$REF" ] || [ ! -f "$RADIO_VOICE_REF/station-$V.txt" ]; then
    echo "no station voice '$V' in $RADIO_VOICE_REF (VOICE=B or D)" >&2; return 1
  fi
  REFTXT=$(cat "$RADIO_VOICE_REF/station-$V.txt")
}

# make_stings DIR: original stings (an ascending D-major vibraphone arpeggio; a telegraph flash) + a short gap.
make_stings() {
  [ -f "$1/chime.wav" ] && [ -f "$1/flash.wav" ] && [ -f "$1/gap.wav" ] && return 0
  mkdir -p "$1"
  note() { echo "sine=f=$1:d=1.2,volume='exp(-3.2*t)':eval=frame,adelay=$2|$2"; }
  ff -filter_complex "$(note 293.66 0)[a];$(note 369.99 180)[b];$(note 440 360)[c];$(note 587.33 540)[d];[a][b][c][d]amix=4:normalize=0,volume=0.5,atrim=0:2.0,aresample=44100,pan=mono|c0=c0" "$1/chime.wav"
  ff -filter_complex "sine=f=1000:d=1.6,volume='if(lt(mod(t,0.2),0.08)*lt(t,0.6)+gt(t,0.8)*lt(mod(t-0.8,0.2),0.08),0.35,0)':eval=frame,aresample=44100,pan=mono|c0=c0" "$1/flash.wav"
  ff -f lavfi -i anullsrc=r=44100:cl=mono -t 0.35 "$1/gap.wav"
}

# join_wavs OUT IN...: concatenate mono WAVs at 44.1 kHz (paths may contain spaces).
join_wavs() {
  _jo=$1; shift; _jn=$#; _jf=""; _k=0
  while [ "$_k" -lt "$_jn" ]; do _jf="${_jf}[$_k]aresample=44100,pan=mono|c0=c0[s$_k];"; _k=$((_k + 1)); done
  _k=0
  while [ "$_k" -lt "$_jn" ]; do _jf="${_jf}[s$_k]"; _k=$((_k + 1)); done
  for _ji in "$@"; do set -- "$@" -i "$_ji"; shift; done
  ff "$@" -filter_complex "${_jf}concat=n=$_jn:v=0:a=1" "$_jo"
}

# render_jingle TEXT STING(chime|flash|none) OUT.wav : station voice + stings, then the AM radio chain.
render_jingle() {
  _rt=$1; _rs=$2; _ro=$3; _w=$(dirname "$_ro")/.work; mkdir -p "$_w"
  station_ref || return 1
  make_stings "$_w"
  "$VOICE_BIN" clone --ref "$REF" --ref-text "$REFTXT" --text "$_rt" --split sentence --seed 7 \
    --out "$_w/voice.wav" >"$_w/voice.log" 2>&1 \
    || { echo "voice render failed (log: $_w/voice.log):" >&2; tail -n 5 "$_w/voice.log" >&2; return 1; }
  case $_rs in
    chime) join_wavs "$_w/dry.wav" "$_w/chime.wav" "$_w/gap.wav" "$_w/voice.wav" ;;
    flash) join_wavs "$_w/dry.wav" "$_w/flash.wav" "$_w/gap.wav" "$_w/voice.wav" "$_w/gap.wav" "$_w/chime.wav" ;;
    *)     join_wavs "$_w/dry.wav" "$_w/voice.wav" ;;
  esac
  "$VOICE_BIN" radio --tempo "${TEMPO:-1.05}" "$_w/dry.wav" "$_ro" >/dev/null
}

# play_wav FILE: afplay, or mpv with no audio output when SILENT=1 (unattended runs).
play_wav() {
  if [ "${SILENT:-0}" = 1 ]; then mpv --ao=null --no-video --really-quiet "$1"; else afplay "$1"; fi
}

# jingle_parts FILE: sets STING and TEXT from a jingles/*.txt file (first line "# sting: ...").
jingle_parts() {
  STING=$(sed -n 's/^# sting: *//p' "$1" | head -n 1); STING=${STING:-chime}
  TEXT=$(grep -v '^#' "$1")
}

json_str() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | tr '\n' ' '; }

# render_library: each jingle -> $RADIO_HOME/segments/library/lib-<name>-<V>.segment.json + .wav
# (segment v1), skipped when already newer than its text. The player's library shelf reads these.
render_library() {
  _lib=$RADIO_HOME/segments/library; mkdir -p "$_lib"
  for _f in "$SHARE"/jingles/*.txt; do
    _n=$(basename "$_f" .txt); _id=lib-$_n-$V; _seg=$_lib/$_id.segment.json
    [ -f "$_seg" ] && [ "$_seg" -nt "$_f" ] && continue
    jingle_parts "$_f"
    echo "rendering $_n"
    render_jingle "$TEXT" "$STING" "$_lib/$_id.tmp.wav" || return 1
    mv "$_lib/$_id.tmp.wav" "$_lib/$_id.wav"
    _d=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$_lib/$_id.wav")
    _kind=station_id; [ "$STING" = flash ] && _kind=breaking
    printf '{\n  "v": 1,\n  "id": "%s",\n  "script_id": "%s",\n  "kind": "%s",\n  "priority": 0,\n  "expires_at": "2099-01-01T00:00:00Z",\n  "audio": "%s.wav",\n  "duration_seconds": %.2f,\n  "loudness_lufs": -16,\n  "transcript": "%s"\n}\n' \
      "$_id" "$_id" "$_kind" "$_id" "$_d" "$(json_str "$TEXT")" >"$_seg.tmp"
    mv "$_seg.tmp" "$_seg"
  done
  echo "library ready"
}
