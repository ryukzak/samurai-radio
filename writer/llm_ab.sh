#!/bin/sh
# L3 (for the plan's L4 decision): the blind A/B kit. Ten cases (news, breaking, roundup, retro,
# routine closing, reminder, polish, a Russian phrase, a Spanish phrase, merge news), each written
# by the local model and by the signed-in claude, as they would air (the station's checks, numbers
# in words), voiced by the real voice (radio-voice render, station voice B), then shuffled per pair
# into $OUT/pair-NN-A.wav and -B.wav. Who is A is in $OUT/.key.csv (hidden); $OUT/README.md says how
# to listen and, below a line, the texts per letter. Nothing is played here.
#   usage: llm_ab.sh WRITER_BIN VOICE_BIN [OUT]   (OUT default ~/.samurai-radio/llm-ab)
set -eu
W=$1; V=$2; OUT=${3:-$HOME/.samurai-radio/llm-ab}
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-ab.XXXXXX")
trap 'rm -rf "$T"' EXIT INT TERM
H=$T/home
mkdir -p "$H/models" "$T/seg"
ln -s "$HOME/.samurai-radio/models/llm" "$H/models/llm"
printf '[voice]\nvoice = "B"\n' >"$H/config.toml"
export RADIO_HOME="$H"

echo "== words: local:qwen3-4b and claude, 10 cases (a failed check is asked again, up to 3 times)"
"$W" eval --ab-scripts "$T/scripts" --backends local:qwen3-4b,claude --seeds 3

echo "== voice: radio-voice render, station voice B (about a minute each)"
for s in "$T"/scripts/ab-*.json; do
  id=$(basename "$s" .json)
  t0=$(date +%s)
  "$V" render --out-dir "$T/seg" "$s" >/dev/null 2>"$T/render.err" || { cat "$T/render.err"; exit 1; }
  echo "  $id $(($(date +%s) - t0)) s"
done

mkdir -p "$OUT"
rm -f "$OUT"/pair-*.wav "$OUT/.key.csv" "$OUT/README.md"
key=$OUT/.key.csv
echo "pair,case,A,B" >"$key"
cat >"$OUT/README.md" <<EOF
# Samurai Radio: local model vs Claude, blind A/B

Ten pairs. In each pair one jingle was written by the local model (Qwen3-4B on this Mac) and one by
Claude; the same voice reads both. Which is which is random per pair, in \`.key.csv\` (do not open it
before you vote).

Listen (each file once, in order; the name is printed before it plays):

    cd $OUT && mpv --no-video pair-*.wav

For each pair note A or B (the one you would rather hear on air), or "same". Then open \`.key.csv\`.

Below the line: the texts. Read them after listening.

---

EOF
n=0
python3 -c 'import json,sys; [print(x["case"]) for x in json.load(open(sys.argv[1])) if x["backend"] == "claude"]' \
  "$T/scripts/ab-scripts.json" >"$T/cases.txt"
while read -r case; do
  n=$((n + 1)); nn=$(printf '%02d' "$n")
  loc=$T/seg/ab-$case-0.wav; cla=$T/seg/ab-$case-1.wav
  [ -f "$loc" ] && [ -f "$cla" ] || { echo "missing audio for $case"; exit 1; }
  if [ $(($(od -An -N1 -tu1 /dev/urandom | tr -d ' ') % 2)) = 0 ]; then
    a=$loc; b=$cla; echo "$nn,$case,local,claude" >>"$key"
  else
    a=$cla; b=$loc; echo "$nn,$case,claude,local" >>"$key"
  fi
  cp "$a" "$OUT/pair-$nn-A.wav"; cp "$b" "$OUT/pair-$nn-B.wav"
  text() { python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["text"])' "$1"; }
  {
    echo "## Pair $nn ($case)"
    echo
    echo "**A:** $(text "$T/scripts/$(basename "$a" .wav).json")"
    echo
    echo "**B:** $(text "$T/scripts/$(basename "$b" .wav).json")"
    echo
  } >>"$OUT/README.md"
done <"$T/cases.txt"
chmod 600 "$key"
echo
echo "kit: $OUT ($(du -sh "$OUT" | cut -f1)); $n pairs; key hidden in $key"
echo "listen:  cd $OUT && mpv --no-video pair-*.wav"
