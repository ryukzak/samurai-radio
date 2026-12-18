#!/bin/sh
# Design round: S1 x 3 trait-only descriptions x 2 seeds -> spike/takes/V{n}_seed{s}.wav
# Per-take timings go to the gitignored spike/logs/design_takes.csv: a take's length would
# give away the blind mapping. The tracked spike/timings.csv gets one aggregate row only.
set -eu
cd "$(dirname "$0")/.."
mkdir -p spike/takes spike/logs
PER_TAKE=spike/logs/design_takes.csv
rendered=0
for v in 1 2 3; do
  for seed in 1 2; do
    out=spike/takes/V${v}_seed${seed}.wav
    [ -f "$out" ] && { echo "have $out"; continue; }
    echo "== design V$v seed $seed" >&2
    TIMINGS_CSV=$PER_TAKE scripts/timed.sh "design_S1_V${v}_seed${seed}" design --desc "$(cat texts/v$v.desc)" \
      --text-file texts/s1_ident.txt --split none --seed "$seed" --out "$out"
    rendered=1
  done
done
[ "$rendered" = 1 ] || exit 0
# One row for the whole round (latest row per take): sums, ratios of sums, and peaks.
awk -F, -v date="$(date -u +%Y-%m-%dT%H:%M:%SZ)" '
  NR > 1 && $2 ~ /^design_S1_/ { row[$2] = $0 }
  END {
    for (k in row) {
      split(row[k], f, ","); n++; model = f[3]; mode = f[4]
      for (c = 5; c <= 11; c++) s[c] += f[c]
      if (f[14] > rss) rss = f[14]; if (f[15] > foot) foot = f[15]
    }
    printf "%s,design_S1_all_%d_takes_total,%s,%s,%d,%d,%.2f,%.2f,%.2f,%.2f,%.2f,%.3f,%.3f,%d,%d\n",
      date, n, model, mode, s[5], s[6], s[7], s[8], s[9], s[10], s[11], s[10] / s[7], s[11] / s[7], rss, foot
  }' "$PER_TAKE" >> spike/timings.csv
tail -1 spike/timings.csv
