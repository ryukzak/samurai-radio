#!/bin/sh
# Publishing hygiene for tracked files (and history), run locally by ci/run.sh and in CI.
#   1. no tracked file larger than MAX_MB (default 5)
#   2. no blob larger than MAX_MB anywhere in the history of HISTORY_REF (default HEAD)
#   3. no tracked model weights, .env files, private keys or local Claude settings
#   4. no strings shaped like real API tokens (AWS, GitHub, Anthropic, OpenAI, Slack, Google,
#      Hugging Face, private keys). The patterns match the real token lengths, so the obviously
#      fake test token in writer/tests is not a hit. gitleaks (CI job "secrets") is the full scan.
#   5. warnings only: absolute home-directory paths (/Users/<name>/) in tracked files.
#   6. the Rust toolchain pin: every `toolchain:` in .github/workflows is rust-toolchain.toml's channel.
# Exit 1 on any finding in 1-4 and 6.
set -eu
cd "$(dirname "$0")/.."
MAX_MB=${MAX_MB:-5}
MAX_BYTES=$((MAX_MB * 1024 * 1024))
HISTORY_REF=${HISTORY_REF:-HEAD}
rc=0

echo "1. tracked files > ${MAX_MB} MB"
big=$(git ls-files -s | awk -F'\t' '{split($1, a, " "); print a[2] " " $2}' \
  | git cat-file --batch-check='%(objectsize) %(rest)' \
  | awk -v max="$MAX_BYTES" '$1 > max')
if [ -n "$big" ]; then echo "$big" | sed 's/^/   FAIL /'; rc=1; else echo "   ok"; fi

echo "2. blobs > ${MAX_MB} MB in the history of $HISTORY_REF"
if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
  echo "   WARN shallow clone: history check covers only the fetched commits"
fi
hist=$(git rev-list --objects "$HISTORY_REF" \
  | git cat-file --batch-check='%(objecttype) %(objectsize) %(rest)' \
  | awk -v max="$MAX_BYTES" '$1 == "blob" && $2 > max {print $2 " " $3}')
if [ -n "$hist" ]; then echo "$hist" | sed 's/^/   FAIL /'; rc=1; else echo "   ok"; fi

echo "3. forbidden tracked files (weights, env, keys, local settings)"
bad=$(git ls-files | grep -Ei \
  '(\.(safetensors|gguf|ggml|onnx|pt|pth|ckpt|h5|npz|mlmodel|pem|p12|key)$|(^|/)\.env($|\.)|(^|/)id_(rsa|ed25519|ecdsa)$|(^|/)credentials\.json$|(^|/)\.claude/settings\.local\.json$|(^|/)models/)' \
  || true)
if [ -n "$bad" ]; then echo "$bad" | sed 's/^/   FAIL /'; rc=1; else echo "   ok"; fi

echo "4. token-shaped strings"
pattern='AKIA[0-9A-Z]{16}|gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{82}|sk-ant-[A-Za-z0-9_-]{32,}|sk-(proj-)?[A-Za-z0-9]{48}|xox[abprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{35}|hf_[A-Za-z0-9]{34}|-----BEGIN [A-Z ]*PRIVATE KEY-----'
hits=$(git grep -nIE "$pattern" -- . ':!ci/hygiene.sh' || true)
if [ -n "$hits" ]; then echo "$hits" | sed 's/^/   FAIL /'; rc=1; else echo "   ok"; fi

echo "5. absolute home paths (warning only)"
homes=$(git grep -nIE '/Users/[a-z][a-z0-9_-]*/|/home/[a-z][a-z0-9_-]*/' -- . ':!ci/*' | cut -c1-160 || true)
if [ -n "$homes" ]; then echo "$homes" | sed 's/^/   WARN /'; else echo "   ok"; fi

echo "6. toolchain pin (rust-toolchain.toml = .github/workflows toolchain:)"
pin=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
off=$(grep -n 'toolchain:' .github/workflows/*.yml | grep -v "toolchain: \"$pin\"" || true)
if [ -z "$pin" ]; then echo "   FAIL no channel in rust-toolchain.toml"; rc=1
elif [ -n "$off" ]; then echo "$off" | sed "s/^/   FAIL (pin $pin) /"; rc=1
else echo "   ok ($pin)"; fi

exit $rc
