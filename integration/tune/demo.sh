#!/bin/sh
# `make demo-tunein`: the tune-in sound the station plays while it builds at start.
#   1. writes a 35 s preview (ramp, hold, 2 s fade-out) to $RADIO_HOME/tune-in-demo/tune-in-preview.wav;
#   2. measures it (ebur128): the held part vs the station's music and jingles;
#   3. plays it for real through lib_tune.sh, the same code as `make station`: a stand-in player comes up
#      at 33 s, the tune hands over (2 s fade-out) and stops; checks that no mpv is left.
# SILENT=1: mpv --ao=null (no sound, same timing). TUNE_VOLUME overrides the volume (default: yours).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
FILE=$HERE/tune-in.ogg
RADIO_HOME=${RADIO_HOME:-$HOME/.samurai-radio}; export RADIO_HOME
OUT=$RADIO_HOME/tune-in-demo
PREVIEW=$OUT/tune-in-preview.wav
READY_AT=${READY_AT:-33}
mkdir -p "$OUT"
command -v ffmpeg >/dev/null || { echo "demo-tunein: needs ffmpeg" >&2; exit 1; }
command -v mpv >/dev/null || { echo "demo-tunein: needs mpv" >&2; exit 1; }

# 1. The preview: what a 33 s build sounds like, then the 2 s handover fade.
ffmpeg -nostdin -hide_banner -loglevel error -y -i "$FILE" \
  -af "atrim=0:35,afade=t=out:st=33:d=2" -ar 44100 -c:a pcm_s16le -f wav "$PREVIEW.tmp"
mv "$PREVIEW.tmp" "$PREVIEW"
echo "== preview: $PREVIEW ($(ffprobe -v error -show_entries format=duration -of csv=p=0 "$PREVIEW" | cut -c1-5) s)"

# 2. Loudness (EBU R128). The music and jingle levels are the station's: an MFP episode measures about
# -11 LUFS, the jingle library is normalised to -16 LUFS; all of it plays at the same mpv volume.
lufs() {
  ffmpeg -nostdin -hide_banner -ss "$1" -t "$2" -i "$FILE" -af ebur128=peak=true:framelog=quiet -f null - 2>&1 \
    | awk '/I:/{i=$2} /Peak:/{p=$2} END{printf "%s LUFS, true peak %s dBFS", i, p}'
}
echo "== loudness (ebur128):"
echo "   held part (30-50 s, the loop):  $(lufs 30 20)"
echo "   dial sweep (12-26 s):          $(lufs 12 14)"
echo "   first 8 s (starts near silent): $(lufs 0 8)"
echo "   station music: about -11 LUFS (MFP episode 80, measured), jingles -16 LUFS"

# 3. Live, through the station's own code. A throwaway RADIO_HOME for the stand-in player's lock; the volume
# is the listener's (from the real home) unless TUNE_VOLUME is set.
# shellcheck source=integration/lib_tune.sh
. "$HERE/../lib_tune.sh"
TUNE_VOLUME=$(tune_volume)
T=$(mktemp -d "${TMPDIR:-/tmp}/tunedemo.XXXXXX")
RADIO_HOME=$T/home; mkdir -p "$RADIO_HOME/state" "$RADIO_HOME/logs"
FAKE_PID=""
# shellcheck disable=SC2329 # invoked through the trap
bye() { tune_stop; [ -z "$FAKE_PID" ] || tune_kill_tree "$FAKE_PID"; rm -rf "$T"; }
trap bye EXIT
trap 'exit 130' INT TERM
mkdir -p "$T/bin"
# The stand-in player: takes the lock (writes its pid) and starts its "mpv", like radio-player does.
cat >"$T/bin/mpv" <<'EOF'
#!/bin/sh
while :; do sleep 1; done
EOF
cat >"$T/bin/radio-player" <<EOF
#!/bin/sh
exec 2>/dev/null
printf '%s' \$\$ >"$RADIO_HOME/state/player.lock"
"$T/bin/mpv" & c=\$!
trap 'kill \$c 2>/dev/null; exit 0' TERM INT EXIT
while :; do sleep 1; done
EOF
chmod +x "$T/bin/mpv" "$T/bin/radio-player"
TUNE_GRACE=0 # read by lib_tune.sh: the stand-in player is up at once
export TUNE_GRACE
echo "== playing the tune-in$([ "${SILENT:-0}" = 1 ] && echo ' (SILENT=1: --ao=null)') at volume $TUNE_VOLUME; the player comes up at ${READY_AT} s"
t0=$(date +%s)
tune_start "$FILE"
[ -n "$TUNE_PID" ] || { echo "demo-tunein: the tune did not start (see $RADIO_HOME/logs/tune-in.log)" >&2; exit 1; }
while [ $(($(date +%s) - t0)) -lt "$READY_AT" ]; do
  kill -0 "$TUNE_PID" 2>/dev/null || { echo "FAIL: the tune stopped before the player came up" >&2; exit 1; }
  printf '\r   %2d s' $(($(date +%s) - t0)); sleep 1
done
echo
"$T/bin/radio-player" & FAKE_PID=$!
up=$(date +%s)
while kill -0 "$TUNE_PID" 2>/dev/null; do
  [ $(($(date +%s) - up)) -lt 10 ] || { echo "FAIL: the tune did not stop within 10 s of the player" >&2; exit 1; }
  sleep 0.1
done
echo "   player up at $((up - t0)) s; the tune faded out and stopped $(($(date +%s) - up)) s later"
wait "$TUNE_WATCH_PID" 2>/dev/null || true
sed 's/^/   log: /' "$RADIO_HOME/logs/tune-in.log"
{ tune_kill_tree "$FAKE_PID"; wait "$FAKE_PID"; } 2>/dev/null || true; FAKE_PID=""
if pgrep -f "$FILE" >/dev/null; then echo "FAIL: an mpv playing the tune is still running" >&2; exit 1; fi
echo "PASS: tune-in played, handed over in ~2 s, no mpv left. Listen again: afplay $PREVIEW"
