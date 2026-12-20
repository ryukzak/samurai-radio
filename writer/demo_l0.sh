#!/bin/sh
# Demo script: ls counts of our own files.
# shellcheck disable=SC2012
# make demo-l0 (R3/L0): the writer's LLM seam and its [writer.llm] config. Words come from a
# chain of backends (claude, local) and the template comes last; the old `use_claude` still works.
#   1. default config: words by claude (a stub claude that logs every call), as today;
#   2. backend = "template" with RADIO_WRITER_CLAUDE=/bin/false: templates labelled with the
#      reason, and a logging stub proves nothing calls out; polish refuses (exit 4);
#   3. the old `use_claude = false`: the same templates, its old reason;
#   4. backend = "local" with a missing model file: alone = the template with its reason; with
#      fallback = ["claude"] = words by claude;
#   5. a failing claude (/bin/false) with the default config: the template, reason as today;
#   6. the self-documented [writer.llm] section and its descriptor keys (settings --schema).
# Every script written is checked by contracts/validate.py. Offline, silent, a throwaway
# RADIO_HOME; never touches ~/.samurai-radio. ONLINE=1: one more intro by the real claude.
#   usage: demo_l0.sh BIN [ONLINE]
set -eu
# L4: the local model is the default writer now; this demo shows the claude path (with stubs).
export RADIO_WRITER_BACKEND="${RADIO_WRITER_BACKEND:-claude}"
BIN=$1
ONLINE=${2:-0}
T=$(mktemp -d "${TMPDIR:-/tmp}/radio-l0.XXXXXX")
H=$T/home
OUT=$T/scripts
LOG=$T/claude-calls
VALIDATE=$(cd "$(dirname "$0")/.." && pwd)/contracts/validate.py
mkdir -p "$H" "$OUT" "$LOG" "$T/bin"
# The stub claude: logs each call, replies {"text", "title"} like the real one.
STUB=$T/bin/claude
cat >"$T/reply.json" <<'EOF'
{"type":"result","is_error":false,"result":"{\"text\": \"Good evening, ladies and gentlemen! This is Samurai Radio, live from the Samurai workshop ... the latest news is on its way. Stay tuned!\", \"title\": \"Samurai Radio opens the evening\"}"}
EOF
cat >"$STUB" <<EOF
#!/bin/sh
n=\$(ls "$LOG" | wc -l | tr -d ' ')
echo "\$@" > "$LOG/call-\$n"
cat "$T/reply.json"
EOF
chmod +x "$STUB"
calls() { ls "$LOG" | wc -l | tr -d ' '; }
cfg() { printf '%s\n' "$@" >"$H/config.toml"; }
intro() { # intro LABEL: one intro script, then its origin, reason and title
  before=$(calls)
  d=$("$BIN" --home "$H" intro --out-dir "$OUT" --json 2>"$T/err" | tail -1)
  echo "$d" | python3 -c 'import json,sys; d=json.load(sys.stdin); print("   origin: %s | fallback_reason: %s | title: %s" % (d.get("origin"), d.get("fallback_reason"), d.get("title")))'
  echo "   claude calls: $(( $(calls) - before ))"
}

echo "== 1. default config ([writer.llm] not set): words by claude, as today"
cfg "[writer]" "languages = \"\""
echo "\$ RADIO_WRITER_CLAUDE=<logging stub> radio-writer intro --json"
RADIO_WRITER_CLAUDE=$STUB intro

echo
echo "== 2. [writer.llm] backend = \"template\": templates, nothing calls out"
cfg "[writer]" "languages = \"\"" "" "[writer.llm]" "backend = \"template\""
echo "\$ RADIO_WRITER_CLAUDE=/bin/false radio-writer intro --json"
RADIO_WRITER_CLAUDE=/bin/false intro
echo "   (had it been called, the reason would be the failure of /bin/false, as in part 5)"
echo "\$ RADIO_WRITER_CLAUDE=<logging stub> radio-writer intro --json"
RADIO_WRITER_CLAUDE=$STUB intro
echo "\$ RADIO_WRITER_CLAUDE=<logging stub> radio-writer polish --kind news --text 'Ivan shipped it.' --json"
before=$(calls)
set +e
RADIO_WRITER_CLAUDE=$STUB "$BIN" --home "$H" polish --kind news --text "Ivan shipped it." --json >"$T/polish" 2>/dev/null
code=$?
set -e
tail -1 "$T/polish" | sed "s|$T|\$T|; s/^/   /"
echo "   exit $code; claude calls: $(( $(calls) - before ))"

echo
echo "== 3. the old switch: [writer] use_claude = false (no [writer.llm] backend)"
cfg "[writer]" "languages = \"\"" "use_claude = false"
RADIO_WRITER_CLAUDE=$STUB intro

echo
echo "== 4. backend = \"local\" without its model (L1: make demo-l1 runs the model)"
cfg "[writer]" "languages = \"\"" "" "[writer.llm]" "backend = \"local\"" "model = \"$T/none.gguf\""
echo "-- alone: the template, with the local backend's reason"
RADIO_WRITER_CLAUDE=$STUB intro
cfg "[writer]" "languages = \"\"" "" "[writer.llm]" "backend = \"local\"" "model = \"$T/none.gguf\"" "fallback = [\"claude\"]"
echo "-- with fallback = [\"claude\"]: claude writes the words"
RADIO_WRITER_CLAUDE=$STUB intro

echo
echo "== 5. default config, claude fails (RADIO_WRITER_CLAUDE=/bin/false): the template, as today"
cfg "[writer]" "languages = \"\""
RADIO_WRITER_CLAUDE=/bin/false intro

echo
echo "== 6. the [writer.llm] section a fresh config.toml gets (self-documented)"
rm -f "$H/config.toml"
"$BIN" --home "$H" config >/dev/null 2>&1 || true
sed -n '/^# Who writes the words/,/^$/p' "$H/config.toml" | sed 's/^/   /'
echo "descriptor keys (settings --schema):"
"$BIN" settings --schema | python3 -c 'import json,sys; d=json.load(sys.stdin); print("   " + ", ".join(s["key"] + (" [" + "|".join(s["choices"]) + "]" if s.get("choices") else "") for s in d["settings"] if s["key"].startswith("llm.") or s["key"] == "use_claude"))'

if [ "$ONLINE" = 1 ]; then
  echo
  echo "== ONLINE: the real claude, default config"
  cfg "[writer]" "languages = \"\""
  intro
fi

echo
echo "scripts written: $(ls "$OUT" | wc -l | tr -d ' ')"
python3 "$VALIDATE" "$OUT"
rm -rf "$T"
