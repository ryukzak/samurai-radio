#!/bin/sh
# make demo-l4: the local model is the default writer (L4).
#   1. the resolution table, as `radio-writer doctor` says it (throwaway homes): nothing set ->
#      local (then claude, if signed in); use_claude = true -> claude; use_claude = false ->
#      templates; [writer.llm] backend = claude / template wins over the old switch;
#   2. ONE REAL local run: one news script about NEWS_REPO with no backend configured; prints the
#      backend used (origin, model), the headline, the words and the time taken, and the
#      llm-serve child's peak RSS (its own getrusage, RADIO_WRITER_LLM_STATS); claude is pointed at
#      /nonexistent so only the local model can write;
#   3. llm-serve is short-lived: run on its own with --idle-secs 5 and stdin held open, it answers
#      one request, then exits after 5 s idle (`/usr/bin/time -l`: wall time, peak RSS);
#   4. a missing model ($RADIO_HOME without models): with a stub signed-in `claude` on PATH ->
#      claude writes; with none -> templates; each with its one fallback line (no real claude);
#   5. contracts/validate.py over every script written.
# No voice, nothing plays. Throwaway dirs (removed on exit); the model is read from
# ~/.samurai-radio/models/llm/ (radio-writer models download qwen3-4b, 2.33 GiB).
#   usage: demo_l4.sh WRITER_BIN NEWS_REPO
set -eu
W=$1
REPO=$2
HERE=$(cd "$(dirname "$0")" && pwd)
VALIDATE=$HERE/../contracts/validate.py
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-l4.XXXXXX")
trap 'rm -rf "$T"' EXIT INT TERM
unset RADIO_WRITER_BACKEND RADIO_WRITER_CLAUDE
export RADIO_WRITER_GH=/nonexistent/gh RADIO_WRITER_FAKE_CALENDAR=off
MODELS=${RADIO_HOME:-$HOME/.samurai-radio}/models/llm
if [ ! -s "$MODELS/Qwen3-4B-Instruct-2507-Q4_K_M.gguf" ]; then
  echo "no local model in $MODELS: run $W models download qwen3-4b (2.33 GiB)" >&2
  exit 1
fi

home() { mkdir -p "$T/$1"; printf '%b' "$2" >"$T/$1/config.toml"; echo "$T/$1"; }
words_by() { "$W" --home "$1" doctor 2>/dev/null | grep "words by" | sed 's/^ *ok *words by *//'; }

echo "== 1. who writes the words (radio-writer doctor, throwaway homes)"
printf '   %-48s %s\n' "nothing set" "$(words_by "$(home unset '')")"
printf '   %-48s %s\n' "[writer] use_claude = true" "$(words_by "$(home uc-true '[writer]\nuse_claude = true\n')")"
printf '   %-48s %s\n' "[writer] use_claude = false" "$(words_by "$(home uc-false '[writer]\nuse_claude = false\n')")"
printf '   %-48s %s\n' "[writer.llm] backend = \"claude\"" "$(words_by "$(home b-claude '[writer.llm]\nbackend = "claude"\n')")"
printf '   %-48s %s\n' "backend = \"template\" + use_claude = true" "$(words_by "$(home b-tpl '[writer]\nuse_claude = true\n[writer.llm]\nbackend = "template"\n')")"
printf '   %-48s %s\n' "backend = \"local\", fallback = [\"template\"]" "$(words_by "$(home b-loc '[writer.llm]\nbackend = "local"\nfallback = ["template"]\n')")"

echo
echo "== 2. one REAL local run: git-news on $(basename "$REPO"), no backend configured"
H=$(home real '[writer]\nlanguages = "ru, es"\n')
RADIO_WRITER_CLAUDE=/nonexistent/claude RADIO_WRITER_LLM_STATS=1 \
  "$W" --home "$H" git-news --repo "$REPO" --since 7d --max 1 --out-dir "$T/real-out" --json \
  >"$T/real.jsonl" 2>"$T/real.err" || { cat "$T/real.err" >&2; exit 1; }
S=$(tail -n 1 "$T/real.jsonl" | jq -r '.script // .scripts[0]')
jq -r '"   backend used: \(.origin) (model \(.model // "-"))"' "$S"
tail -n 1 "$T/real.jsonl" | jq -r '"   fallback: \(.fallback_reason // "none")\n   time taken: \(.elapsed_ms / 1000) s (the whole command: collect, model start and load, reply, checks, write)"'
jq -r '"   headline: \(.title)\n   words:\n\(.text | split("\n") | map("     " + .) | join("\n"))"' "$S"
grep -E "^local-llm: (loaded|reply)" "$T/real.err" | sed 's/^/   /'
echo "   llm-serve still running after the command: $(pgrep -f 'radio-writer llm-serve' >/dev/null && echo yes || echo no)"

echo
echo "== 3. llm-serve is short-lived: one request, stdin held open, --idle-secs 5"
ASK=$(jq -cn '{shape: "words", system: "You write one short 1930s radio news line. Reply as JSON {\"text\", \"title\"}.",
  prompt: "The player track shipped a new volume knob this morning.", model: "", max_tokens: 120, temperature: 0.7}')
{ echo "$ASK"; sleep 20; } | RADIO_WRITER_LLM_STATS=1 /usr/bin/time -l "$W" llm-serve --idle-secs 5 \
  >"$T/serve.out" 2>"$T/serve.err" &
SP=$!
wait "$SP" 2>/dev/null || true
jq -r '"   reply ok: \(.ok); words: \(.text | fromjson? | .text // "?")"' "$T/serve.out" | head -n 1
grep -E "llm-serve exits" "$T/serve.err" | sed 's/^/   /'
awk '/real/ {printf "   wall time %s s (the request, then 5 s idle; stdin stayed open for 20 s)\n", $1}
     /maximum resident set size/ {printf "   peak RSS %.0f MB (llm-serve, /usr/bin/time -l)\n", $1/1048576}' "$T/serve.err"

echo
echo "== 4. the model missing (RADIO_HOME without models)"
mkdir -p "$T/bin-in" "$T/bin-none"
cat >"$T/bin-in/claude" <<'EOF'
#!/bin/sh
# stub: a signed-in claude that answers one canned bulletin (never the real CLI)
if [ "$1" = auth ]; then echo '{"loggedIn": true}'; exit 0; fi
echo '{"type":"result","is_error":false,"result":"{\"text\": \"Flash! The station news desk reports a quiet afternoon on the main branch. Back to the music!\", \"title\": \"A quiet afternoon\"}"}'
EOF
chmod +x "$T/bin-in/claude"
for v in bin-in bin-none; do
  case $v in bin-in) what="a signed-in claude on PATH (stub)" ;; *) what="no claude on PATH" ;; esac
  echo "-- $what"
  M=$(home "miss-$v" '[writer]\nlanguages = ""\n')
  RADIO_HOME=$M PATH="$T/$v:/usr/bin:/bin" "$W" --home "$M" git-news --repo "$REPO" --since 7d --max 1 \
    --out-dir "$T/miss-out" --json >"$T/miss.jsonl" 2>"$T/miss.err" || { cat "$T/miss.err" >&2; exit 1; }
  grep "^radio-writer: local model missing" "$T/miss.err" | sed "s|$T|\$T|g; s/^/   /"
  tail -n 1 "$T/miss.jsonl" | jq -r '"   origin: \(.origin)"'
done

echo
echo "== 5. validate"
python3 "$VALIDATE" "$T/real-out" "$T/miss-out"
