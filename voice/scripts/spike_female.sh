#!/bin/sh
# VF rounds: an original female station voice, for a blind pick. Needs models-design + models-base.
#  1. design: texts/f<N>.desc for N in $VF_VOICES (default 1 2 3), VF_PER_VOICE takes each
#     (default 2, seeds 1, 2, ...), read texts/vf_take.txt (the male round's ident,
#     texts/s1_ident.txt, plus one short news line) -> $TAKES/F<N>_seed<S>.wav (1.7B VoiceDesign,
#     24 kHz dry). With VF_MAX_PITCH set (Hz), a take whose median pitch is above it (or under
#     VF_MIN_PITCH, default 0: a take so low it reads as a man's voice), whose pitch range
#     (p90 - p10) is under VF_MIN_RANGE Hz (default 0: a monotone take), that clips
#     (a run of samples flat at the peak) or that runs away (over VF_MAX_TAKE_S, default 22 s) is
#     moved to $TAKES/rejected/ and the next seed is tried, up to seed VF_MAX_SEED (default 9);
#     each rejection is a row of $TAKES/logs/rejected.csv and of $OUT/.rejected.csv.
#  2. reference: a take is also the clone reference, and the clone model has room for about 20 s
#     of it (a 22.8 s take overflowed its KV cache). A take up to MAX_REF_S (15 s) is the reference
#     as is, with the whole text as transcript. A longer one is cut at the pause after the ident
#     ("... Stay tuned, folks!"), found with silencedetect, and keeps the ident as transcript.
#  3. air test: the reference becomes a temporary station voice (station-T.wav + .txt) and
#     `radio-voice render` voices fx-007-news with it exactly as on air (0.6B Base clone, default
#     [voice] settings: chime, speed 1.05, baked am_1930s, -16 LUFS). station-B reads it too, as
#     the yardstick (ref_station-B_radio.wav, not part of the blind set).
#  4. blind set in $OUT (outside the repo): take_A...wav (raw takes, shuffled, padded to one
#     length), radio_A...wav (the same letter on air), all.wav / all_radio.wav (all letters, 1 s
#     gaps), README.md, .key.csv (the mapping; open only after picking) and .metrics.csv (duration,
#     ebur128 loudness, pitch per letter, measured on the unpadded files). VF_PREV="DIR:L L"
#     copies letters of an earlier round as prev_<L>.wav / prev_radio_<L>.wav for comparison.
#  5. loudness (VF_NORM=1): every radio_* / prev_radio_* is gained to station-B's on-air
#     loudness (ref_station-B_radio.wav, measured, within 0.5 LU), every take_* / prev_* to
#     VF_TAKE_LUFS (default -18), with a -1 dBFS limiter only if the gain would clip.
# Round 1: `make spike-female`. Round 2: `make spike-female-2` (f4..f7, pitch gate 250 Hz).
# Round 3: `make spike-female-3` (f8..f11, pitch gate 140..260 Hz, range >= 70 Hz, loudness matched).
# Male round 1: `make spike-male` (VF_PREFIX=M: texts/m1..m4.desc -> M<N>_seed<S>.wav, pitch gate
# 85..180 Hz, range >= 50 Hz). Its extra knobs:
#  - VF_INCLUDE_B=1: the current voice B is one more blind letter. Its take is a dry 0.6B clone of
#    ref/station-B.wav reading the same take text (B has no designed take of it); its reference is
#    ref/station-B.wav as is; it airs like every other letter. ref_station-B_radio.wav is then NOT
#    copied into the blind set (it would give B away); it stays the loudness yardstick in $TAKES.
#  - VF_DUET=1: ref_station-G_radio.wav (Viola, voice G, on the same jingle) and duet_<L>.wav per
#    letter: texts/vm_duet.script.json, one line by the letter (speaker buster) then one by Viola
#    (voice G), rendered by `radio-voice render` exactly like a cast dialogue on air.
#  - VF_TITLE: the README heading.
# Takes already rendered are kept; delete $TAKES to redo them.
set -eu
cd "$(dirname "$0")/.."
HOME_DIR=${RADIO_HOME:-$HOME/.samurai-radio}
BIN=./target/release/radio-voice
PITCH=./target/release/examples/pitch
TAKES=${VF_TAKES:-$HOME_DIR/vf-takes}
OUT=${VF_OUT:-$HOME_DIR/vf-blind}
JINGLE=../contracts/fixtures/scripts/fx-007-news.script.json
MAX_REF_S=15
VOICES=${VF_VOICES:-1 2 3}
PER_VOICE=${VF_PER_VOICE:-2}
MAX_PITCH=${VF_MAX_PITCH:-}
MIN_PITCH=${VF_MIN_PITCH:-0}
MIN_RANGE=${VF_MIN_RANGE:-0}
NORM=${VF_NORM:-0}
TAKE_LUFS=${VF_TAKE_LUFS:--18}
MAX_SEED=${VF_MAX_SEED:-9}
MAX_TAKE_S=${VF_MAX_TAKE_S:-22}
ROUND=${VF_ROUND:-VF}
P=${VF_PREFIX:-F}                                   # take names P<N>_seed<S>.wav
DP=$(echo "$P" | tr '[:upper:]' '[:lower:]')        # descriptions texts/<p><N>.desc
TITLE=${VF_TITLE:-Female station voice}
INCLUDE_B=${VF_INCLUDE_B:-0}
DUET=${VF_DUET:-0}
DUET_SCRIPT=texts/vm_duet.script.json
mkdir -p "$TAKES/logs" spike/logs
cargo build --release --example pitch -q
WORK=$(mktemp -d "${TMPDIR:-/tmp}/radio-vf.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM HUP
dur() { ffprobe -v error -show_entries format=duration -of csv=p=0 "$1" < /dev/null; }
pitch() { ffmpeg -v error -nostdin -i "$1" -ac 1 -ar 16000 -f f32le - | "$PITCH"; }
# flat_runs WAV: how many runs of samples sit flat at the peak (astats "Flat factor" > 0 = clipping).
flat() { ffmpeg -hide_banner -nostdin -i "$1" -af astats=measure_overall=Flat_factor:measure_perchannel=none -f null - 2>&1 |
  awk '/Flat factor/ { f = $NF } END { print f + 0 }'; }
# reject TAKE WHY: why a take fails the gate, or nothing when it passes.
reject() {
  [ -n "$MAX_PITCH" ] || return 0
  d=$(dur "$1"); pp=$(pitch "$1"); ff=$(flat "$1")
  p=$(echo "$pp" | cut -d, -f1); rg=$(echo "$pp" | awk -F, '{ print $3 - $2 }')
  awk -v p="$p" -v m="$MAX_PITCH" -v lo="$MIN_PITCH" -v rg="$rg" -v mr="$MIN_RANGE" -v ff="$ff" -v d="$d" -v md="$MAX_TAKE_S" 'BEGIN {
    if (p > m) printf "median pitch %d Hz > %d", p, m
    else if (p < lo) printf "median pitch %d Hz < %d", p, lo
    else if (rg < mr) printf "monotone: pitch range %d Hz < %d", rg, mr
    else if (ff > 0) printf "clips (flat factor %s)", ff
    else if (d > md) printf "runaway %.1f s > %d s", d, md }'
}

# 1. design: PER_VOICE accepted takes per description, next seed on a rejection.
mkdir -p "$TAKES/rejected"
REJ=$TAKES/logs/rejected.csv
[ -f "$REJ" ] || echo "take,description,seed,reason" > "$REJ"
: > "$WORK/takes"
for v in $VOICES; do
  got=0; seed=0
  while [ "$got" -lt "$PER_VOICE" ]; do
    seed=$((seed + 1))
    [ "$seed" -le "$MAX_SEED" ] || { echo "${P}$v: only $got takes pass the gate by seed $MAX_SEED" >&2; exit 1; }
    out=$TAKES/${P}${v}_seed${seed}.wav
    [ -f "$TAKES/rejected/${P}${v}_seed${seed}.wav" ] && continue
    if [ -f "$out" ]; then
      echo "have $out" >&2
    else
      echo "== design ${P}$v seed $seed" >&2
      TIMINGS_CSV=$TAKES/logs/design_takes.csv scripts/timed.sh "design_${ROUND}_${P}${v}_seed${seed}" design \
        --desc "$(cat "texts/${DP}$v.desc")" --text-file texts/vf_take.txt --split none --seed "$seed" --out "$out"
    fi
    why=$(reject "$out")
    if [ -n "$why" ]; then
      echo "${P}$v seed $seed REJECTED: $why; next seed" >&2
      mv "$out" "$TAKES/rejected/"
      for x in ref.wav ref.txt radio.wav; do
        [ -f "$TAKES/${P}${v}_seed${seed}_$x" ] && mv "$TAKES/${P}${v}_seed${seed}_$x" "$TAKES/rejected/"
      done
      echo "${P}${v}_seed${seed}.wav,texts/${DP}$v.desc,$seed,$why" >> "$REJ"
      continue
    fi
    echo "$out" >> "$WORK/takes"; got=$((got + 1))
  done
done
# The current voice B as one more letter (not gated: it is what airs today).
if [ "$INCLUDE_B" = 1 ]; then
  if [ ! -f "$TAKES/station-B.wav" ]; then
    echo "== take for the current voice B (dry clone of ref/station-B.wav, take text)" >&2
    "$BIN" clone --ref ref/station-B.wav --ref-text "$(cat ref/station-B.txt)" \
      --text-file texts/vf_take.txt --split none --seed 1 --out "$TAKES/station-B.wav" \
      2> "$TAKES/logs/clone_station-B.log" < /dev/null || { cat "$TAKES/logs/clone_station-B.log" >&2; exit 1; }
  fi
  cp ref/station-B.wav "$TAKES/station-B_ref.wav"; cp ref/station-B.txt "$TAKES/station-B_ref.txt"
  echo "$TAKES/station-B.wav" >> "$WORK/takes"
fi

# 2. reference per take: whole take, or the ident part of it.
ident_chars=$(wc -m < texts/s1_ident.txt)
all_chars=$(wc -m < texts/vf_take.txt)
while IFS= read -r take; do
  name=$(basename "$take" .wav)
  ref=$TAKES/${name}_ref.wav
  [ -f "$ref" ] && continue
  d=$(dur "$take")
  if awk -v d="$d" -v m="$MAX_REF_S" 'BEGIN { exit !(d <= m) }'; then
    cp "$take" "$ref"; cp texts/vf_take.txt "$TAKES/${name}_ref.txt"
    echo "$name: ${d}s, whole take is the reference" >&2
  else
    # The pause (>= 0.2 s) whose middle lies nearest to where the ident should end by length.
    want=$(awk -v d="$d" -v a="$ident_chars" -v b="$all_chars" 'BEGIN { print d * a / b }')
    cut=$(ffmpeg -hide_banner -nostdin -i "$take" -af silencedetect=noise=-35dB:d=0.2 -f null - 2>&1 |
      awk -v w="$want" '/silence_start/ { s = $NF } /silence_end/ { m = (s + $5) / 2; e = m - w; if (e < 0) e = -e;
        if (best == "" || e < best) { best = e; at = m } } END { print at }')
    [ -n "$cut" ] || { echo "$name: no pause found to cut the ident at" >&2; exit 1; }
    ffmpeg -hide_banner -loglevel error -nostdin -y -i "$take" -t "$cut" -c:a pcm_s16le "$ref"
    cp texts/s1_ident.txt "$TAKES/${name}_ref.txt"
    echo "$name: ${d}s, over ${MAX_REF_S}s: reference cut at ${cut}s (expected ~${want}s), ident transcript" >&2
  fi
done < "$WORK/takes"

# 3. air test through the real render path
air() { # REF_WAV REF_TXT DEST
  ref=$WORK/ref; home=$WORK/home
  rm -rf "$ref" "$home"; mkdir -p "$ref" "$home/seg"
  cp "$1" "$ref/station-T.wav"; cp "$2" "$ref/station-T.txt"
  printf '[voice]\nvoice = "T"\n' > "$home/config.toml"
  log=$TAKES/logs/air_$(basename "$3" .wav).log
  RADIO_VOICE_REF=$ref RADIO_HOME=$home "$BIN" render "$JINGLE" --out-dir "$home/seg" 2> "$log" ||
    { cat "$log" >&2; exit 1; }
  mv "$home/seg/fx-007-news.wav" "$3"
}
while IFS= read -r take; do
  name=$(basename "$take" .wav)
  radio=$TAKES/${name}_radio.wav
  [ -f "$radio" ] && { echo "have $radio"; continue; }
  echo "== air test $name" >&2
  air "$TAKES/${name}_ref.wav" "$TAKES/${name}_ref.txt" "$radio" < /dev/null
done < "$WORK/takes"
[ -f "$TAKES/station-B_radio.wav" ] || air ref/station-B.wav ref/station-B.txt "$TAKES/station-B_radio.wav"

# 3b. Viola on the same jingle, and the duet check: the letter (speaker buster, voice T), then
# Viola (voice G), one segment through the cast line renderer (per-line speed, level, gap, baked).
if [ "$DUET" = 1 ]; then
  [ -f "$TAKES/station-G_radio.wav" ] || air ref/station-G.wav ref/station-G.txt "$TAKES/station-G_radio.wav" < /dev/null
  duet() { # REF_WAV REF_TXT DEST
    ref=$WORK/ref; home=$WORK/home
    rm -rf "$ref" "$home"; mkdir -p "$ref" "$home/seg"
    cp "$1" "$ref/station-T.wav"; cp "$2" "$ref/station-T.txt"
    cp ref/station-G.wav ref/station-G.txt "$ref/"
    printf '[voice]\nvoice = "T"\n' > "$home/config.toml"
    log=$TAKES/logs/duet_$(basename "$3" .wav).log
    RADIO_VOICE_REF=$ref RADIO_HOME=$home "$BIN" render "$DUET_SCRIPT" --out-dir "$home/seg" 2> "$log" ||
      { cat "$log" >&2; exit 1; }
    mv "$home/seg/vm-duet.wav" "$3"
  }
  while IFS= read -r take; do
    name=$(basename "$take" .wav)
    d=$TAKES/${name}_duet.wav
    [ -f "$d" ] && { echo "have $d"; continue; }
    echo "== duet $name + Viola" >&2
    duet "$TAKES/${name}_ref.wav" "$TAKES/${name}_ref.txt" "$d" < /dev/null
  done < "$WORK/takes"
fi

# 4. blind set
rm -rf "$OUT"; mkdir -p "$OUT"
rnd() { od -An -N4 -tu4 /dev/urandom | tr -d ' '; }
longest() { for t in "$@"; do dur "$t"; done | sort -n | tail -1 | awk '{ print int($1 + 1) + 1 }'; }
# pad SRC DST LEAD_MS TOTAL_S: lead silence, then fill to TOTAL seconds, 44.1 kHz mono s16.
pad() {
  ffmpeg -hide_banner -loglevel error -nostdin -y -i "$1" \
    -af "adelay=$3:all=1,apad=whole_dur=$4,atrim=end=$4" -ar 44100 -ac 1 -c:a pcm_s16le -f wav "$2"
}
lufs() { ffmpeg -hide_banner -nostdin -i "$1" -af ebur128 -f null - 2>&1 | awk '/^ *I:/ { i = $2 } /^ *LRA:/ { l = $2 } END { print i "," l }'; }
# norm WAV TARGET_LUFS: gain WAV in place to TARGET (within 0.5 LU, up to 3 passes); a -1 dBFS
# limiter only when the gained peak would pass it.
norm() {
  [ "$NORM" = 1 ] || return 0
  for _ in 1 2 3; do
    li=$(lufs "$1" | cut -d, -f1)
    g=$(awk -v i="$li" -v t="$2" 'BEGIN { printf "%.2f", t - i }')
    awk -v g="$g" 'BEGIN { exit !(g <= 0.5 && g >= -0.5) }' && return 0
    pk=$(ffmpeg -hide_banner -nostdin -i "$1" -af volumedetect -f null - 2>&1 | awk '/max_volume/ { print $5 }')
    lim=""; awk -v p="$pk" -v g="$g" 'BEGIN { exit !(p + g > -1) }' && lim=",alimiter=limit=0.891:level=0"
    ffmpeg -hide_banner -loglevel error -nostdin -y -i "$1" -af "volume=${g}dB$lim" -c:a pcm_s16le "$WORK/norm.wav"
    mv "$WORK/norm.wav" "$1"
  done
  li=$(lufs "$1" | cut -d, -f1)
  awk -v i="$li" -v t="$2" 'BEGIN { d = t - i; exit !(d <= 0.5 && d >= -0.5) }' ||
    { echo "norm: $1 at $li LUFS, target $2" >&2; exit 1; }
}
RADIO_LUFS=$(lufs "$TAKES/station-B_radio.wav" | cut -d, -f1)
# shellcheck disable=SC2046
TT=$(longest $(cat "$WORK/takes"))
# shellcheck disable=SC2046
TR=$(longest $(sed 's/\.wav$/_radio.wav/' "$WORK/takes"))
echo "letter,source_take,description,seed,ref,take_lead_ms" > "$OUT/.key.csv"
echo "file,duration_s,integrated_lufs,lra_lu,pitch_median_hz,pitch_p10_hz,pitch_p90_hz,voiced_pct,pitch_range_hz,out_lufs" > "$OUT/.metrics.csv"
# metrics NAME SOURCE [OUT]: measured on the unpadded source; out_lufs on the file as delivered.
metrics() {
  pp=$(pitch "$2"); o=$(lufs "${3:-$2}" | cut -d, -f1)
  echo "$1,$(dur "$2" | awk '{ printf "%.1f", $1 }'),$(lufs "$2"),$pp,$(echo "$pp" | awk -F, '{ print $3 - $2 }'),$o" >> "$OUT/.metrics.csv"
}
while IFS= read -r take; do echo "$(rnd) $take"; done < "$WORK/takes" | sort -n | cut -d' ' -f2- > "$WORK/order"
N=$(wc -l < "$WORK/takes" | tr -d ' ')
LETTERS=$(echo ABCDEFGHIJKLMNOPQRSTUVWXYZ | cut -c1-"$N" | sed 's/./& /g; s/ $//')
LAST=$(echo "$LETTERS" | awk '{ print $NF }')
i=0
while IFS= read -r take; do
  i=$((i + 1)); L=$(echo "$LETTERS" | cut -d' ' -f$i)
  name=$(basename "$take" .wav)
  lead=$(( 200 + $(rnd) % 801 ))
  pad "$take" "$OUT/take_$L.wav" "$lead" "$TT"; norm "$OUT/take_$L.wav" "$TAKE_LUFS"
  pad "$TAKES/${name}_radio.wav" "$OUT/radio_$L.wav" 0 "$TR"; norm "$OUT/radio_$L.wav" "$RADIO_LUFS"
  if [ "$name" = station-B ]; then
    echo "$L,station-B.wav (CURRENT voice B: dry 0.6B clone of ref/station-B.wav reading the take text),ref/station-B.wav (texts/v1.desc seed 2),-,ref/station-B.wav as is,$lead" >> "$OUT/.key.csv"
  else
    v=$(echo "$name" | sed "s/^${P}\([0-9]*\)_.*/\1/"); s=$(echo "$name" | sed 's/.*seed//')
    if cmp -s "$TAKES/${name}_ref.txt" texts/vf_take.txt; then r=whole; else r="cut $(dur "$TAKES/${name}_ref.wav" | awk '{ printf "%.1f s", $1 }')"; fi
    echo "$L,$name.wav,texts/${DP}$v.desc,$s,$r,$lead" >> "$OUT/.key.csv"
  fi
  if [ "$DUET" = 1 ]; then
    ffmpeg -hide_banner -loglevel error -nostdin -y -i "$TAKES/${name}_duet.wav" -ar 44100 -ac 1 \
      -c:a pcm_s16le "$OUT/duet_$L.wav"
    norm "$OUT/duet_$L.wav" "$RADIO_LUFS"
    metrics "duet_$L" "$TAKES/${name}_duet.wav" "$OUT/duet_$L.wav"
  fi
  metrics "take_$L" "$take" "$OUT/take_$L.wav"
  metrics "radio_$L" "$TAKES/${name}_radio.wav" "$OUT/radio_$L.wav"
done < "$WORK/order"
metrics station-B ref/station-B.wav
if [ "$INCLUDE_B" != 1 ]; then
  cp "$TAKES/station-B_radio.wav" "$OUT/ref_station-B_radio.wav"
  metrics station-B_radio "$TAKES/station-B_radio.wav" "$OUT/ref_station-B_radio.wav"
fi
KINDS="take radio"
if [ "$DUET" = 1 ]; then
  ffmpeg -hide_banner -loglevel error -nostdin -y -i "$TAKES/station-G_radio.wav" -ar 44100 -ac 1 \
    -c:a pcm_s16le "$OUT/ref_station-G_radio.wav"
  norm "$OUT/ref_station-G_radio.wav" "$RADIO_LUFS"
  metrics station-G_radio "$TAKES/station-G_radio.wav" "$OUT/ref_station-G_radio.wav"
  KINDS="take radio duet"
fi
# all.wav / all_radio.wav (/ all_duet.wav): every letter in order, 1 s of silence between.
for kind in $KINDS; do
  args=""; filt=""; n=0
  for L in $LETTERS; do
    args="$args -i $OUT/${kind}_$L.wav -f lavfi -t 1 -i anullsrc=r=44100:cl=mono"
    filt="${filt}[$n:a][$((n + 1)):a]"; n=$((n + 2))
  done
  dst=$OUT/all_$kind.wav; [ "$kind" = take ] && dst=$OUT/all.wav
  # shellcheck disable=SC2086
  ffmpeg -hide_banner -loglevel error -nostdin -y $args -filter_complex "${filt}concat=n=$n:v=0:a=1" \
    -c:a pcm_s16le "$dst"
done
{ echo "take,description,seed,reason"
  tail -n +2 "$REJ" | grep -E "^${P}($(echo "$VOICES" | tr ' ' '|'))_" || true; } > "$OUT/.rejected.csv"
PREV_NOTE=""
if [ -n "${VF_PREV:-}" ]; then
  pdir=${VF_PREV%%:*}
  for L in ${VF_PREV#*:}; do
    cp "$pdir/take_$L.wav" "$OUT/prev_$L.wav"; cp "$pdir/radio_$L.wav" "$OUT/prev_radio_$L.wav"
    norm "$OUT/prev_$L.wav" "$TAKE_LUFS"; norm "$OUT/prev_radio_$L.wav" "$RADIO_LUFS"
    metrics "prev_$L" "$OUT/prev_$L.wav"; metrics "prev_radio_$L" "$OUT/prev_radio_$L.wav"
  done
  PREV_NOTE="
The previous round's letters $(echo "${VF_PREV#*:}" | sed 's/ /, /g') (from $pdir) are here for comparison, not
part of this blind set: prev_<L>.wav (raw take) and prev_radio_<L>.wav (on air), e.g.
\`mpv --no-video $OUT/prev_$(echo "${VF_PREV#*:}" | awk '{ print $1 }').wav $OUT/prev_radio_$(echo "${VF_PREV#*:}" | awk '{ print $1 }').wav\`."
fi
NV=$(echo "$VOICES" | wc -w | tr -d ' ')
RANGE="A..$LAST"; LIST=$(echo "$LETTERS" | sed 's/ /, /g')
GATE=""
[ -n "$MAX_PITCH" ] && GATE="
Takes were kept only with a median pitch from $MIN_PITCH to $MAX_PITCH Hz$([ "$MIN_RANGE" -gt 0 ] && echo ", a pitch range (p90 - p10) of at least $MIN_RANGE Hz (not monotone)"), no clipping and no runaway;
the seeds that failed were re-rendered with the next seed (listed in .rejected.csv)."
if [ "$INCLUDE_B" != 1 ]; then
cat > "$OUT/README.md" <<EOT
# $TITLE, blind round ($ROUND)

$N original voices ($NV trait-only descriptions x $PER_VOICE seeds, Qwen3-TTS 1.7B VoiceDesign), shuffled
into letters $RANGE. No real person's or character's voice is described, named or cloned.$GATE

Listen (all $N raw takes, then all $N as they would air):

    mpv --no-video $OUT/all.wav
    mpv --no-video $OUT/all_radio.wav

One letter: \`mpv --no-video $OUT/take_C.wav $OUT/radio_C.wav\`.
The male station voice on the same jingle, for comparison: \`mpv --no-video $OUT/ref_station-B_radio.wav\`.
$PREV_NOTE

- take_$RANGE.wav: the raw designed take (dry, 24 kHz source), padded to $TT s. Text:
  > $(cat texts/vf_take.txt)
- radio_$RANGE.wav: the same letter made station-ready: the station clone model (0.6B Base) with this
  take as its reference, reading the standard news jingle with the default settings (chime,
  speed 1.05, baked 1930s AM sound, -16 LUFS), padded to $TR s. Text:
  > $(sed -n 's/.*"text": "\(.*\)",$/\1/p' "$JINGLE")
- all.wav / all_radio.wav: $LIST with 1 s of silence between.$([ "$NORM" = 1 ] && printf '\n- loudness: every radio_* and prev_radio_* plays at the loudness of station-B on air\n  (ref_station-B_radio.wav, %s LUFS, within 0.5 LU); every take_* and prev_* at %s LUFS.' "$RADIO_LUFS" "$TAKE_LUFS")
- .key.csv (which description and seed each letter is), .metrics.csv and .rejected.csv: open only
  after you pick.

Pick one or two letters (one could join station-B as the second station voice).
EOT
else
JT=$(sed -n 's/.*"text": "\(.*\)",$/\1/p' "$JINGLE")
cat > "$OUT/README.md" <<EOT
# $TITLE, blind round ($ROUND)

$N voices shuffled into letters $RANGE: $((N - 1)) new original voices ($NV trait-only descriptions x
$PER_VOICE seeds, Qwen3-TTS 1.7B VoiceDesign) and the station's CURRENT male voice, rendered through
the same steps, so you can keep it if nothing beats it. Which letter is which is in .key.csv: open it
only after you pick. No real person's or character's voice is described, named or cloned.$GATE

Listen, in this order:

    mpv --no-video $OUT/all.wav          # raw takes $LIST
    mpv --no-video $OUT/all_radio.wav    # the same letters as they would air
    mpv --no-video $OUT/all_duet.wav     # each letter, then Viola answers
    mpv --no-video $OUT/ref_station-G_radio.wav   # Viola alone on the same jingle

One letter, all three files (here C):

    mpv --no-video $OUT/take_C.wav $OUT/radio_C.wav $OUT/duet_C.wav

A letter next to Viola on the same jingle (here C):

    mpv --no-video $OUT/radio_C.wav $OUT/ref_station-G_radio.wav

What the files are:

- take_$RANGE.wav: the raw take (dry, 24 kHz source), padded to $TT s, at $TAKE_LUFS LUFS. Text:
  > $(cat texts/vf_take.txt)
- radio_$RANGE.wav: the same letter made station-ready: the station clone model (0.6B Base) with this
  take as its reference, reading the standard news jingle with the default settings (chime,
  speed 1.05, baked 1930s AM sound), padded to $TR s. Text:
  > $JT
- duet_$RANGE.wav: a two-line exchange as it would air, the letter as the announcer, then Viola
  (voice G), through the station's own two-voice line renderer (each speaker at their cast speed,
  levels matched, a short natural gap, baked 1930s AM sound). Text:
  > $(sed -n '/"lines"/,/]/s/.*"text": "\(.*\)"$/\1/p' "$DUET_SCRIPT" | paste -sd'|' - | sed 's/|/ \/ /')
- ref_station-G_radio.wav: Viola (voice G) reading the standard news jingle, for comparison.
- all.wav / all_radio.wav / all_duet.wav: $LIST with 1 s of silence between.
- loudness: every radio_*, duet_* and ref_station-G_radio.wav plays at the station's on-air
  loudness ($RADIO_LUFS LUFS, within 0.5 LU); every take_* at $TAKE_LUFS LUFS.
- .key.csv (which description and seed each letter is, and which is the current voice),
  .metrics.csv and .rejected.csv: open only after you pick.

Pick one letter for the announcer (or two: a first and a second choice).
EOT
fi
ls -la "$OUT"
