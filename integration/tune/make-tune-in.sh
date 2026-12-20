#!/bin/sh
# Generator of integration/tune/tune-in.ogg (a DEV tool, not run by the station): an ORIGINAL, fully
# synthesized "tuning the dial of an old AM radio" sound. Nothing sampled, no voice, no melody.
#   0-26 s  the dial moves (a damped swing past four other stations and ours): band-limited static, soft
#           crackle, heterodyne whistles whose pitch follows the dial (pitch = distance to a station, so the
#           high ones are the quiet ones), warbles where the hand jiggles the knob; the hiss narrows as it
#           closes in, the volume rises from -40 dB to full over ~24 s;
#   26-30 s locked: the whistle beats down to zero, a faint steady carrier hum, narrow hiss;
#   30-50 s the steady tail, loopable (every component is stationary or 10/20 s periodic here, so the
#           player loops 30-50 s seamlessly: see lib_tune.sh).
# Loudness: the tail is normalised to TARGET_LUFS (default -18 LUFS integrated, ebur128), true peak limited
# to about -6 dBFS; music on the station measures about -11 LUFS, the jingles -16 LUFS.
#   integration/tune/make-tune-in.sh [OUT.ogg]     (needs ffmpeg; deterministic: fixed noise seeds)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:-$HERE/tune-in.ogg}
TARGET_LUFS=${TARGET_LUFS:--18}
SR=24000; DUR=50
TMP=$(mktemp -d "${TMPDIR:-/tmp}/tunegen.XXXXXX"); trap 'rm -rf "$TMP"' EXIT

# Smoothstep between A and B of V (0 before A, 1 after B).
ss() { echo "(clip(($3-($1))/(($2)-($1)),0,1)*clip(($3-($1))/(($2)-($1)),0,1)*(3-2*clip(($3-($1))/(($2)-($1)),0,1)))"; }
# The dial offset from our station (0 = locked), in "kHz": a damped swing, settled by 26 s, plus a jiggle of
# the hand (the warbles) around 8, 15 and 21 s.
JIG="(0.07*sin(2*PI*5.3*t)*(exp(-pow((t-8)/1.2,2))+exp(-pow((t-15)/1.0,2))+0.6*exp(-pow((t-21)/0.9,2))))"
DIAL="((-9*exp(-t/9)*cos(2*PI*(t+0.4)/10.5)+$JIG)*(1-$(ss 17 26 t)))"
# Closeness to our station: 1 locked, 0 far.
NEAR="(1-$(ss 0 3 "abs($DIAL)"))"
# One station at OFFSET with STRENGTH: a sine whose pitch is 800 Hz per kHz of distance, loudest when close,
# silent from 2.2 kHz away (so it never whistles high and loud) and silent at zero beat (no DC).
# Phase accumulator in variable SLOT (aevalsrc keeps st()/ld() between samples).
st_whistle() {
  echo "$3*pow(1-$(ss 0 2.2 "abs(ld(9)-($1))"),2)*$(ss 0.04 0.25 "abs(ld(9)-($1))")*sin(2*PI*st($2,mod(ld($2)+800*abs(ld(9)-($1))/$SR,1)))"
}
WHISTLES="st(9,$DIAL);0.5*($(st_whistle 0 0 0.6)+$(st_whistle -6.4 1 0.7)+$(st_whistle -3.1 2 0.55)+$(st_whistle 2.6 3 0.6)+$(st_whistle 5.8 4 0.45))"
# Static: wide hiss fading toward the lock (and dipping while a station captures the receiver), a narrow band
# of hiss rising; a slow 10 s flutter in the tail.
WIDE_G="(0.9*(1-0.75*$(ss 16 28 t))*(1-0.5*$NEAR*(1-$(ss 22 26 t)))*(1+0.12*sin(2*PI*t/10)))"
NARROW_G="((0.25+0.55*$(ss 14 25 t))*(1+0.12*sin(2*PI*t/10)))"
# Crackle: sparse single-sample clicks, softened by filters below; fewer once locked.
CRACKLE="if(lt(random(1),0.0009-0.0007*$(ss 18 28 t)),(random(2)-0.5)*3,0)"
# The faint steady carrier once locked: a low hum (110 + 220 Hz, whole cycles in 10 s, so the loop is seamless).
CARRIER="$(ss 22 29 t)*(0.035*sin(2*PI*110*t)+0.018*sin(2*PI*220*t))"
# The volume ramp: -40 dB at 0 s to 0 dB at 24 s (linear in dB, eased at both ends), then held.
RAMP=${RAMP_EXPR:-}; [ -n "$RAMP" ] || RAMP="pow(10,(-40*(1-$(ss 0 24 t)))/20)"
# Before the lock the sweep is busier than the tail: trim it so the level does not overshoot the hold.
RAMP="($RAMP)*(0.6+0.4*$(ss 22 25 t))*(1-0.3*exp(-pow((t-21.5)/1.8,2)))"

graph="anoisesrc=c=pink:seed=1930:r=$SR:a=0.6,highpass=f=250,lowpass=f=3000,lowpass=f=3000,asetnsamples=n=128,volume=eval=frame:volume='$WIDE_G'[wide];\
anoisesrc=c=white:seed=1931:r=$SR:a=0.6,bandpass=f=850:width_type=q:w=1.6,bandpass=f=850:width_type=q:w=1.6,asetnsamples=n=128,volume=eval=frame:volume='$NARROW_G'[narrow];\
aevalsrc=exprs='$WHISTLES':s=$SR,lowpass=f=1800[whis];\
aevalsrc=exprs='$CRACKLE':s=$SR,highpass=f=500,lowpass=f=2200[crack];\
aevalsrc=exprs='$CARRIER':s=${SR}[car];\
[wide][narrow][whis][crack][car]amix=inputs=5:normalize=0,highpass=f=70,lowpass=f=3400,asetnsamples=n=128,volume=eval=frame:volume='$RAMP',atrim=0:${DUR}[out]"
ffmpeg -nostdin -hide_banner -loglevel error -y -filter_complex "$graph" -map '[out]' -c:a pcm_f32le "$TMP/raw.wav"
# Normalise: measure the tail (30-50 s) and apply one fixed gain, so the held part hits TARGET_LUFS.
tail_lufs=$(ffmpeg -nostdin -hide_banner -ss 30 -i "$TMP/raw.wav" -af ebur128=framelog=quiet -f null - 2>&1 \
  | sed -n 's/^ *I: *\(-*[0-9.]*\) LUFS/\1/p' | tail -n 1)
gain=$(echo "$TARGET_LUFS - ($tail_lufs)" | bc -l)
ffmpeg -nostdin -hide_banner -loglevel error -y -i "$TMP/raw.wav" \
  -af "volume=${gain}dB,alimiter=limit=0.45:attack=2:release=50:level=disabled:latency=1" -c:a pcm_f32le "$TMP/lim.wav"
# The loop seam: the last 0.5 s of the tail cross-fades into the 0.5 s just before the tail starts (29.5-30 s),
# so when the player jumps from 50 s back to 30 s the waveform continues without a step.
ffmpeg -nostdin -hide_banner -loglevel error -y -i "$TMP/lim.wav" -filter_complex \
  "[0]asplit=3[a][b][c];[a]atrim=0:$((DUR - 1)).5,asetpts=N/SR/TB[body];\
[b]atrim=$((DUR - 1)).5:$DUR,asetpts=N/SR/TB,afade=t=out:d=0.5:curve=qsin[end];\
[c]atrim=29.5:30,asetpts=N/SR/TB,afade=t=in:d=0.5:curve=qsin[pre];\
[end][pre]amix=inputs=2:normalize=0[seam];[body][seam]concat=n=2:v=0:a=1[out]" -map '[out]' \
  -c:a libopus -b:a 40k -ar $SR -ac 1 -map_metadata -1 -fflags +bitexact -flags:a +bitexact -serial_offset 1930 "$TMP/out.ogg"
mv "$TMP/out.ogg" "$OUT.tmp" && mv "$OUT.tmp" "$OUT"
echo "wrote $OUT ($(wc -c <"$OUT" | tr -d ' ') bytes; tail measured $tail_lufs LUFS raw, gain ${gain} dB, target $TARGET_LUFS LUFS)"
