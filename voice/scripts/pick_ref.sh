#!/bin/sh
# Promote a blind take (by letter) to the announcer reference: spike/ref/announcer.{wav,txt}.
set -eu
cd "$(dirname "$0")/.."
L=${1:?usage: pick_ref.sh LETTER}
src=$(awk -F, -v f="take_$L.wav" '$1 == f {print $2}' spike/blind/.key.csv)
[ -n "$src" ] || src=$(awk -F, -v p="take_${L}_" 'index($1, p) == 1 {print $2}' spike/blind/.key.csv)
[ -n "$src" ] || { echo "no take $L in spike/blind/.key.csv" >&2; exit 1; }
mkdir -p spike/ref
cp "spike/takes/$src" spike/ref/announcer.wav
cp texts/s1_ident.txt spike/ref/announcer.txt
echo "take_$L is now the announcer reference (spike/ref/announcer.wav)"
