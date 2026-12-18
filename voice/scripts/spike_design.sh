#!/bin/sh
# Design round: S1 x 3 trait-only descriptions x 2 seeds -> spike/takes/V{n}_seed{s}.wav
set -eu
cd "$(dirname "$0")/.."
mkdir -p spike/takes
for v in 1 2 3; do
  for seed in 1 2; do
    out=spike/takes/V${v}_seed${seed}.wav
    [ -f "$out" ] && { echo "have $out"; continue; }
    echo "== design V$v seed $seed" >&2
    scripts/timed.sh "design_S1_V${v}_seed${seed}" design --desc "$(cat texts/v$v.desc)" \
      --text-file texts/s1_ident.txt --split none --seed "$seed" --out "$out"
  done
done
