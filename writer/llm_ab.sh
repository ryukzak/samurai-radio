#!/bin/sh
# L3 (for the plan's L4 decision): the blind A/B kit. Ten cases (news, breaking, roundup, retro,
# routine closing, reminder, polish, a Russian phrase, a Spanish phrase, merge news), each written
# by the local model and by the signed-in claude, as they would air (the station's checks, numbers
# in words), voiced by the real voice (radio-voice render, station voice B), then shuffled per pair
# into $OUT/pair-NN-A.wav and -B.wav. Who is A is in $OUT/.key.csv (hidden); $OUT/README.md says how
# to listen and, below a line, the texts per letter. Nothing is played here.
# The work (scripts, renders) stays in $OUT/.work until the kit is made, so a second run resumes
# (renders done are not redone); FRESH=1 starts over with new words.
#   usage: llm_ab.sh WRITER_BIN VOICE_BIN [OUT]   (OUT default ~/.samurai-radio/llm-ab)
set -eu
W=$1; V=$2; OUT=${3:-$HOME/.samurai-radio/llm-ab}
WORK=$OUT/.work
[ "${FRESH:-0}" = 1 ] && rm -rf "$WORK"
H=$WORK/home; SC=$WORK/scripts; SEG=$WORK/seg
mkdir -p "$H/models" "$SEG"
[ -e "$H/models/llm" ] || ln -s "$HOME/.samurai-radio/models/llm" "$H/models/llm"
printf '[voice]\nvoice = "B"\n' >"$H/config.toml"
export RADIO_HOME="$H"

if [ ! -f "$WORK/ab-scripts.json" ]; then
  echo "== words: local:qwen3-4b and claude, 10 cases (a failed check is asked again, up to 3 times)"
  rm -rf "$SC"
  "$W" eval --ab-scripts "$SC" --backends local:qwen3-4b,claude --seeds 3
  mv "$SC/ab-scripts.json" "$WORK/ab-scripts.json"
else
  echo "== words: kept from the last run ($SC; FRESH=1 writes new ones)"
fi

echo "== voice: radio-voice render, station voice B (about half a minute each)"
for s in "$SC"/ab-*.script.json; do
  id=$(basename "$s" .script.json)
  if [ -f "$SEG/$id.wav" ]; then echo "  $id (done before)"; continue; fi
  t0=$(date +%s)
  "$V" render --out-dir "$SEG" "$s" >/dev/null 2>"$WORK/render.err" || { cat "$WORK/render.err"; exit 1; }
  echo "  $id $(($(date +%s) - t0)) s"
done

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
text() { python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["text"])' "$1"; }
python3 -c 'import json,sys; [print(x["case"]) for x in json.load(open(sys.argv[1])) if x["backend"] == "claude"]' \
  "$WORK/ab-scripts.json" >"$WORK/cases.txt"
n=0
while read -r case; do
  n=$((n + 1)); nn=$(printf '%02d' "$n")
  loc=ab-$case-0; cla=ab-$case-1
  [ -f "$SEG/$loc.wav" ] && [ -f "$SEG/$cla.wav" ] || { echo "missing audio for $case"; exit 1; }
  if [ $(($(od -An -N1 -tu1 /dev/urandom | tr -d ' ') % 2)) = 0 ]; then
    a=$loc; b=$cla; echo "$nn,$case,local,claude" >>"$key"
  else
    a=$cla; b=$loc; echo "$nn,$case,claude,local" >>"$key"
  fi
  cp "$SEG/$a.wav" "$OUT/pair-$nn-A.wav"; cp "$SEG/$b.wav" "$OUT/pair-$nn-B.wav"
  {
    echo "## Pair $nn ($case)"
    echo
    echo "**A:** $(text "$SC/$a.script.json")"
    echo
    echo "**B:** $(text "$SC/$b.script.json")"
    echo
  } >>"$OUT/README.md"
done <"$WORK/cases.txt"
chmod 600 "$key"
[ "$n" = 10 ] || { echo "only $n pairs"; exit 1; }
rm -rf "$WORK"
echo
echo "kit: $OUT ($(du -sh "$OUT" | cut -f1)); $n pairs; key hidden in $key"
echo "listen:  cd $OUT && mpv --no-video pair-*.wav"
