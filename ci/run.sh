#!/usr/bin/env bash
# Local mirror of .github/workflows/ci.yml. Runs every check, prints PASS/FAIL/SKIP per check,
# and exits 1 if anything FAILED. A SKIP means a tool is missing locally (install it, or drop
# the binary into .tools/bin/); STRICT=1 turns SKIPs into failures.
#
#   ci/run.sh                 everything
#   ci/run.sh player          one crate: fmt, clippy, build, test, deny (writer: + writer-nolocal)
#   ci/run.sh writer-nolocal  the writer as Linux builds it (no local model, no calendar), macOS only
#   ci/run.sh integration     the station end to end: g3 (make demo-g3), tune-in, e2e (make demo-e2e), silent
#   ci/run.sh contracts|shell|actions|hygiene|secrets
#
# Full logs: .ci-logs/<check>.log (gitignored).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT" || exit 2
export PATH="$ROOT/.tools/bin:$PATH"
LOGS="$ROOT/.ci-logs"
mkdir -p "$LOGS"
CRATES="player writer voice"
RESULTS=""
FAILED=0
SKIPPED=0

have() { command -v "$1" >/dev/null 2>&1; }

record() { # name status
  RESULTS="${RESULTS}$(printf '%-16s %s' "$1" "$2")
"
}

# run <name> <cmd...>: run a check, log its output, record PASS/FAIL.
run() {
  name=$1; shift
  log="$LOGS/$(echo "$name" | tr ':/' '__').log"
  printf '==> %-16s ' "$name"
  start=$(date +%s)
  if "$@" >"$log" 2>&1; then
    echo "PASS ($(($(date +%s) - start))s)"
    record "$name" PASS
  else
    echo "FAIL ($(($(date +%s) - start))s), last lines of $log:"
    tail -n 25 "$log" | sed 's/^/      /'
    record "$name" FAIL
    FAILED=$((FAILED + 1))
  fi
}

skip() { # name reason
  printf '==> %-16s SKIP (%s)\n' "$1" "$2"
  record "$1" "SKIP ($2)"
  SKIPPED=$((SKIPPED + 1))
}

# shellcheck disable=SC2329 # invoked indirectly, through run()
crate_test() {
  case $1 in
    # writer's make test also runs the binary offline and validates its output with contracts/validate.py.
    writer) make -C writer test ;;
    # Needs ffmpeg. The real-model tests load the TTS model only with RADIO_VOICE_REAL_TESTS=1
    # (make -C voice test-real); here build.rs marks them #[ignore], also where the weights exist.
    voice) (cd voice && cargo test --locked --release) ;;
    # Integration tests drive a real mpv, always with --ao null (silent).
    player) (cd player && cargo test --locked) ;;
  esac
}

# shellcheck disable=SC2329 # invoked indirectly, through run()
writer_nolocal_check() {
  # Linux (GitHub CI) compiles out both macOS-only features: local-llm (mistral.rs on Metal) and
  # calendar (EventKit). --no-default-features builds the same code on the Mac, so tests and
  # clippy that only pass with the local model show up here, not first on GitHub. Own target dir,
  # so it never invalidates the main writer/target cache.
  _nolocal="$ROOT/writer/target/nolocal"
  (cd writer &&
    CARGO_TARGET_DIR="$_nolocal" cargo clippy --locked --all-targets --no-default-features -- -D warnings &&
    CARGO_TARGET_DIR="$_nolocal" cargo test --locked --no-default-features)
}

writer_nolocal() {
  # On Linux the default build already is this build (GitHub's writer jobs run on ubuntu).
  if [ "$(uname)" = Darwin ]; then run "writer-nolocal" writer_nolocal_check
  else skip "writer-nolocal" "not macOS: the default build already has no local model"; fi
}

crate() {
  c=$1
  run "fmt:$c" sh -c "cd $c && cargo fmt --check -- --color=never"
  run "clippy:$c" sh -c "cd $c && cargo clippy --locked --all-targets -- -D warnings"
  run "build:$c" sh -c "cd $c && cargo build --locked --release"
  if [ "$c" = player ] && ! have mpv; then skip "test:$c" "mpv missing"
  elif [ "$c" = voice ] && ! have ffmpeg; then skip "test:$c" "ffmpeg missing"
  else run "test:$c" crate_test "$c"; fi
  if have cargo-deny; then
    run "deny:$c" cargo deny --config deny.toml --manifest-path "$c/Cargo.toml" check
  else
    skip "deny:$c" "cargo-deny missing"
  fi
  if [ "$c" = writer ]; then writer_nolocal; fi
}

# shellcheck disable=SC2329 # invoked indirectly, through run()
e2e() {
  # The checkout's own writer (not the main checkout's, the script's default for demos).
  (cd writer && cargo build --locked --release -q) || return 1
  # shellcheck source=integration/lib_env.sh
  . integration/lib_env.sh
  E2E_WRITER="$(release_dir "$ROOT" writer)/radio-writer" SILENT=1 integration/tests/e2e_merge_news.sh
}

# The station end to end: g3 (station.sh against fake binaries), the tune-in test, and e2e (a merge becomes news on
# the air: station.sh, the real player and writer, a stub voice; mpv silent).
integration() {
  run "g3" env SILENT=1 integration/tests/g3_test.sh
  # The tune-in during the build at start (station.sh, a slow fake build, the real mpv with --ao=null).
  if have mpv; then run "tunein" env SILENT=1 integration/tests/tunein_test.sh; else skip "tunein" "mpv missing"; fi
  if ! have mpv; then skip "e2e" "mpv missing"
  elif ! have ffmpeg; then skip "e2e" "ffmpeg missing"
  else run "e2e" e2e; fi
}

contracts() {
  run "contracts" python3 contracts/validate.py
  run "schemas" python3 ci/check_schemas.py
}

shell_scripts() { git ls-files '*.sh'; }

# shellcheck disable=SC2329 # invoked indirectly, through run()
shell_syntax() {
  rc=0
  for f in $(shell_scripts); do
    case $(head -n 1 "$f") in
      *bash*) bash -n "$f" || rc=1 ;;
      *) sh -n "$f" || rc=1 ;;
    esac
  done
  return "$rc"
}

shell() {
  run "sh-syntax" shell_syntax
  # shellcheck disable=SC2046
  if have shellcheck; then run "shellcheck" shellcheck $(shell_scripts); else skip "shellcheck" "shellcheck missing"; fi
}

actions() {
  if have actionlint; then run "actionlint" actionlint; else skip "actionlint" "actionlint missing"; fi
}

hygiene() { run "hygiene" ci/hygiene.sh; }

secrets() {
  if have gitleaks; then
    run "gitleaks" gitleaks git --config .gitleaks.toml --redact --no-banner .
  else
    skip "gitleaks" "gitleaks missing; ci/hygiene.sh still greps for common token formats"
  fi
}

TARGETS=${*:-all}
for t in $TARGETS; do
  case $t in
    all) for c in $CRATES; do crate "$c"; done; integration; contracts; shell; actions; hygiene; secrets ;;
    player|writer|voice) crate "$t" ;;
    writer-nolocal) writer_nolocal ;;
    integration) integration ;;
    contracts) contracts ;;
    shell) shell ;;
    actions) actions ;;
    hygiene) hygiene ;;
    secrets) secrets ;;
    *) echo "unknown target: $t" >&2; exit 2 ;;
  esac
done

echo
echo "---- summary ----"
printf '%s' "$RESULTS"
echo "failed: $FAILED, skipped: $SKIPPED (logs in .ci-logs/)"
if [ "$FAILED" -gt 0 ]; then exit 1; fi
if [ "${STRICT:-0}" = 1 ] && [ "$SKIPPED" -gt 0 ]; then echo "STRICT=1: skips count as failures"; exit 1; fi
exit 0
