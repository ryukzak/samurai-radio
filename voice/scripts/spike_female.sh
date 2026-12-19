#!/bin/sh
# VF round: an original female station voice, for a blind pick. Needs models-design + models-base.
#  1. design: texts/f{1,2,3}.desc x seeds 1,2 read texts/vf_take.txt (the male round's ident,
#     texts/s1_ident.txt, plus one short news line) -> $TAKES/F{n}_seed{s}.wav (1.7B VoiceDesign,
#     24 kHz dry).
#  2. reference: a take is also the clone reference, and the clone model has room for about 20 s
#     of it (a 22.8 s take overflowed its KV cache). A take up to MAX_REF_S (15 s) is the reference
#     as is, with the whole text as transcript. A longer one is cut at the pause after the ident
#     ("... Stay tuned, folks!"), found with silencedetect, and keeps the ident as transcript.
#  3. air test: the reference becomes a temporary station voice (station-T.wav + .txt) and
#     `radio-voice render` voices fx-007-news with it exactly as on air (0.6B Base clone, default
#     [voice] settings: chime, speed 1.05, baked am_1930s, -16 LUFS). station-B reads it too, as
#     the yardstick (ref_station-B_radio.wav, not part of the blind set).
#  4. blind set in $OUT (outside the repo): take_A..F.wav (raw takes, shuffled, padded to one
#     length), radio_A..F.wav (the same letter on air), all.wav / all_radio.wav (A..F, 1 s gaps),
#     README.md, .key.csv (the mapping; open only after picking) and .metrics.csv (duration,
#     ebur128 loudness, pitch per letter, measured on the unpadded files).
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
mkdir -p "$TAKES/logs" spike/logs
cargo build --release --example pitch -q
WORK=$(mktemp -d "${TMPDIR:-/tmp}/radio-vf.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM HUP
dur() { ffprobe -v error -show_entries format=duration -of csv=p=0 "$1"; }

# 1. design
for v in 1 2 3; do
  for seed in 1 2; do
    out=$TAKES/F${v}_seed${seed}.wav
    [ -f "$out" ] && { echo "have $out"; continue; }
    echo "== design F$v seed $seed" >&2
    TIMINGS_CSV=$TAKES/logs/design_takes.csv scripts/timed.sh "design_VF_F${v}_seed${seed}" design \
      --desc "$(cat texts/f$v.desc)" --text-file texts/vf_take.txt --split none --seed "$seed" --out "$out"
  done
done

# 2. reference per take: whole take, or the ident part of it.
ident_chars=$(wc -m < texts/s1_ident.txt)
all_chars=$(wc -m < texts/vf_take.txt)
for take in "$TAKES"/F?_seed?.wav; do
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
done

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
for take in "$TAKES"/F?_seed?.wav; do
  name=$(basename "$take" .wav)
  radio=$TAKES/${name}_radio.wav
  [ -f "$radio" ] && { echo "have $radio"; continue; }
  echo "== air test $name" >&2
  air "$TAKES/${name}_ref.wav" "$TAKES/${name}_ref.txt" "$radio"
done
[ -f "$TAKES/station-B_radio.wav" ] || air ref/station-B.wav ref/station-B.txt "$TAKES/station-B_radio.wav"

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
pitch() { ffmpeg -v error -nostdin -i "$1" -ac 1 -ar 16000 -f f32le - | "$PITCH"; }
TT=$(longest "$TAKES"/F?_seed?.wav)
TR=$(longest "$TAKES"/F?_seed?_radio.wav)
echo "letter,source_take,description,seed,ref,take_lead_ms" > "$OUT/.key.csv"
echo "file,duration_s,integrated_lufs,lra_lu,pitch_median_hz,pitch_p10_hz,pitch_p90_hz,voiced_pct" > "$OUT/.metrics.csv"
metrics() { echo "$1,$(dur "$2" | awk '{ printf "%.1f", $1 }'),$(lufs "$2"),$(pitch "$2")" >> "$OUT/.metrics.csv"; }
for take in "$TAKES"/F?_seed?.wav; do echo "$(rnd) $take"; done | sort -n | cut -d' ' -f2- > "$WORK/order"
i=0
while IFS= read -r take; do
  i=$((i + 1)); L=$(echo "A B C D E F" | cut -d' ' -f$i)
  name=$(basename "$take" .wav)
  lead=$(( 200 + $(rnd) % 801 ))
  pad "$take" "$OUT/take_$L.wav" "$lead" "$TT"
  pad "$TAKES/${name}_radio.wav" "$OUT/radio_$L.wav" 0 "$TR"
  v=$(echo "$name" | sed 's/^F\([0-9]\).*/\1/'); s=$(echo "$name" | sed 's/.*seed//')
  if cmp -s "$TAKES/${name}_ref.txt" texts/vf_take.txt; then r=whole; else r="cut $(dur "$TAKES/${name}_ref.wav" | awk '{ printf "%.1f s", $1 }')"; fi
  echo "$L,$name.wav,texts/f$v.desc,$s,$r,$lead" >> "$OUT/.key.csv"
  metrics "take_$L" "$take"
  metrics "radio_$L" "$TAKES/${name}_radio.wav"
done < "$WORK/order"
metrics station-B ref/station-B.wav
metrics station-B_radio "$TAKES/station-B_radio.wav"
cp "$TAKES/station-B_radio.wav" "$OUT/ref_station-B_radio.wav"
# all.wav / all_radio.wav: A..F with 1 s of silence between.
for kind in take radio; do
  args=""; filt=""; n=0
  for L in A B C D E F; do
    args="$args -i $OUT/${kind}_$L.wav -f lavfi -t 1 -i anullsrc=r=44100:cl=mono"
    filt="${filt}[$n:a][$((n + 1)):a]"; n=$((n + 2))
  done
  dst=$OUT/all.wav; [ "$kind" = radio ] && dst=$OUT/all_radio.wav
  # shellcheck disable=SC2086
  ffmpeg -hide_banner -loglevel error -nostdin -y $args -filter_complex "${filt}concat=n=$n:v=0:a=1" \
    -c:a pcm_s16le "$dst"
done
cat > "$OUT/README.md" <<EOT
# Female station voice, blind round (VF)

Six original voices (3 trait-only descriptions x 2 seeds, Qwen3-TTS 1.7B VoiceDesign), shuffled
into letters A..F. No real person's or character's voice is described, named or cloned.

Listen (all six raw takes, then all six as they would air):

    mpv --no-video $OUT/all.wav
    mpv --no-video $OUT/all_radio.wav

One letter: \`mpv --no-video $OUT/take_C.wav $OUT/radio_C.wav\`.
The male station voice on the same jingle, for comparison: \`mpv --no-video $OUT/ref_station-B_radio.wav\`.

- take_A..F.wav: the raw designed take (dry, 24 kHz source), padded to $TT s. Text:
  > $(cat texts/vf_take.txt)
- radio_A..F.wav: the same letter made station-ready: the station clone model (0.6B Base) with this
  take as its reference, reading the standard news jingle with the default settings (chime,
  speed 1.05, baked 1930s AM sound, -16 LUFS), padded to $TR s. Text:
  > $(sed -n 's/.*"text": "\(.*\)",$/\1/p' "$JINGLE")
- all.wav / all_radio.wav: A, B, C, D, E, F with 1 s of silence between.
- .key.csv (which description and seed each letter is) and .metrics.csv: open only after you pick.

Pick one or two letters (one could join B as the second station voice).
EOT
ls -la "$OUT"
