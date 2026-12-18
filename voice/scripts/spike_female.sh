#!/bin/sh
# VF round: an original female station voice, for a blind pick.
#  1. design: texts/f{1,2,3}.desc x seeds 1,2 read texts/s1_ident.txt (the male round's ident)
#     -> spike/takes-f/F{n}_seed{s}.wav (1.7B VoiceDesign, 24 kHz dry). Per-take timings go to the
#     gitignored spike/logs/design_f_takes.csv (a take's length would give away the key).
#     A take is also the clone reference, so it must stay short: the clone model's KV cache has
#     256 frames (20.5 s) of room for the reference, and a 22.8 s take failed (see CHECKPOINT VF).
#     Takes over MAX_REF_S (15 s) are reported.
#  2. air test: each take becomes a temporary station reference (station-<L>.wav + .txt) and
#     `radio-voice render` voices fx-007-news with it exactly as on air (0.6B Base clone, default
#     settings: chime, speed 1.05, baked am_1930s, -16 LUFS) -> spike/takes-f/F{n}_seed{s}_radio.wav
#  3. blind set: spike/blind-f/take_A..F.wav (dry takes, shuffled, all padded to one length),
#     radio_A..F.wav (the same letter's air test, padded to one length), all.wav (A..F, 1 s gaps),
#     all_radio.wav, .key.csv (the mapping; open only after scoring).
# Takes already rendered are kept; rm -rf spike/takes-f to redo them.
set -eu
cd "$(dirname "$0")/.."
BIN=./target/release/radio-voice
TAKES=spike/takes-f
OUT=spike/blind-f
mkdir -p "$TAKES" spike/logs
WORK=$(mktemp -d "${TMPDIR:-/tmp}/radio-vf.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM HUP

# 1. design
for v in 1 2 3; do
  for seed in 1 2; do
    out=$TAKES/F${v}_seed${seed}.wav
    [ -f "$out" ] && { echo "have $out"; continue; }
    echo "== design F$v seed $seed" >&2
    TIMINGS_CSV=spike/logs/design_f_takes.csv scripts/timed.sh "design_VF_F${v}_seed${seed}" design \
      --desc "$(cat texts/f$v.desc)" --text-file texts/s1_ident.txt --split none --seed "$seed" --out "$out"
  done
done

MAX_REF_S=15
for take in "$TAKES"/F?_seed?.wav; do
  ffprobe -v error -show_entries format=duration -of csv=p=0 "$take" |
    awk -v t="$take" -v m="$MAX_REF_S" '$1 > m { printf "WARNING: %s is %.1f s, over %d s: too long for a reference\n", t, $1, m }' >&2
done

# 2. air test through the real render path
for take in "$TAKES"/F?_seed?.wav; do
  name=$(basename "$take" .wav)
  radio=$TAKES/${name}_radio.wav
  [ -f "$radio" ] && { echo "have $radio"; continue; }
  echo "== air test $name" >&2
  ref=$WORK/ref; home=$WORK/home
  rm -rf "$ref" "$home"; mkdir -p "$ref" "$home/config" "$home/seg"
  cp "$take" "$ref/station-T.wav"; cp texts/s1_ident.txt "$ref/station-T.txt"
  echo 'voice = "T"' > "$home/config/voice.toml"
  t0=$(date +%s)
  RADIO_VOICE_REF=$ref RADIO_HOME=$home "$BIN" render ../contracts/fixtures/scripts/fx-007-news.script.json \
    --out-dir "$home/seg" 2> "spike/logs/air_VF_$name.log" || { cat "spike/logs/air_VF_$name.log" >&2; exit 1; }
  echo "$name,$(( $(date +%s) - t0 ))" >> spike/logs/air_f_takes.csv
  cp "$home/seg/fx-007-news.segment.json" "$TAKES/${name}_radio.segment.json"
  mv "$home/seg/fx-007-news.wav" "$radio"
done

# 3. blind set
rm -rf "$OUT"; mkdir -p "$OUT"
rnd() { od -An -N4 -tu4 /dev/urandom | tr -d ' '; }
dur() { ffprobe -v error -show_entries format=duration -of csv=p=0 "$1"; }
longest() { for t in "$@"; do dur "$t"; done | sort -n | tail -1 | awk '{ print int($1 + 1) + 1 }'; }
# pad SRC DST LEAD_MS TOTAL_S: lead silence, then fill to TOTAL seconds, 44.1 kHz mono s16.
pad() {
  ffmpeg -hide_banner -loglevel error -nostdin -y -i "$1" \
    -af "adelay=$3:all=1,apad=whole_dur=$4,atrim=end=$4" -ar 44100 -ac 1 -c:a pcm_s16le -f wav "$2"
}
TT=$(longest "$TAKES"/F?_seed?.wav)
TR=$(longest "$TAKES"/F?_seed?_radio.wav)
echo "letter,source_take,description,seed,take_lead_ms,take_total_s,radio_total_s" > "$OUT/.key.csv"
for take in "$TAKES"/F?_seed?.wav; do echo "$(rnd) $take"; done | sort -n | cut -d' ' -f2- > "$WORK/order"
i=0
while IFS= read -r take; do
  i=$((i + 1)); L=$(echo "A B C D E F" | cut -d' ' -f$i)
  name=$(basename "$take" .wav)
  lead=$(( 200 + $(rnd) % 801 ))
  pad "$take" "$OUT/take_$L.wav" "$lead" "$TT"
  pad "$TAKES/${name}_radio.wav" "$OUT/radio_$L.wav" 0 "$TR"
  v=$(echo "$name" | sed 's/^F\([0-9]\).*/\1/'); s=$(echo "$name" | sed 's/.*seed//')
  echo "$L,$name.wav,texts/f$v.desc,$s,$lead,$TT,$TR" >> "$OUT/.key.csv"
done < "$WORK/order"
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

Order in all.wav: A, B, C, D, E, F (each take padded to $TT s, then 1 s of silence).
Order in all_radio.wav: A, B, C, D, E, F (each padded to $TR s, then 1 s of silence).

- take_A..F.wav: the six dry designed takes reading the station ident, shuffled.
- radio_A..F.wav: the same letter cloned by the station model and voiced as it will air
  (fx-007 news, chime, speed 1.05, baked 1930s sound, -16 LUFS).
- .key.csv: which description and seed each letter is. Open it only after you pick.

Listen: \`make listen-female\` (SILENT=1 for no sound). Pick one or two letters.
EOT
ls -la "$OUT"
