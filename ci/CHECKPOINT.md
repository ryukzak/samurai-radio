# CI track: checkpoint C2 "CI green, honestly"

Branch `track/ci`, master 76f904b merged in (fast-forward). Not pushed, not merged.

Try it:

```sh
cd ~/src/samurai-radio-wt/ci && make demo-ci      # same as: make ci
```

Expected: exit 0, `failed: 0, skipped: 0`.

## C2.1 What changed (4 commits)

- `798650b` **shellcheck clean** (`git ls-files '*.sh' | xargs shellcheck` exits 0, 27 scripts):
  - real fixes: `export VAR=${...}` quoted in `integration/radio.sh` and `compare_voice.sh`
    (unquoted `export` splits in some `/bin/sh`s); `export X="$(...)"` split so a failing command
    is not masked (SC2155); `printf` with variables in the format string -> `printf '[%s]...' "$k"`
    in `lib_audio.sh`; `"$DIR"/*.wav`, `"$letters"`, `return "$rc"` quoting; `jingle.sh all` uses a
    glob instead of `ls` word splitting; `compare_voice.sh` uses `find` instead of parsing `ls`.
  - `lib_audio.sh` gets `# shellcheck shell=sh` (sourced, no shebang); the four scripts that source
    it get `# shellcheck source=integration/lib_audio.sh`, so its variables are checked too.
  - targeted disables with reasons: SC2086 on `$FF $_ji` (flag lists, splitting intended, keeps
    `/bin/sh` compatibility), SC2329 on `crate_test`/`shell_syntax` in `ci/run.sh` (called through
    `run`), SC2012 on a human-readable `ls -l` in `voice/scripts/demo_v2.sh`.
- `9e0ae35` **writer: rusqlite 0.32 -> 0.44** (newest; bundles SQLite 3.55.0, fixes
  RUSTSEC-2026-0459 / CVE-2026-119375). No code change; `make test` passes.
- `2cba1b1` **deny.toml advisory ignores**, each with id + reason: chrono unmaintained
  (RUSTSEC-2026-0543); eight zip CVEs via candle-core (extraction paths we never use; drop when
  candle moves to a fixed zip). `cargo update -p zip` was tried first: 7.4.0 is already the newest
  that candle-core 0.9.2 allows. Details: ci/KNOWN_ISSUES.md.
- `363de45` `integration/lib_audio.sh`: from inside a worktree (`samurai-radio-wt/<track>`) it
  looked for `samurai-radio-wt/samurai-radio-wt/voice` and `make jingle` died in awk; now it uses
  the parent. `RADIO_WT` still overrides.

## C2.2 How it was tested (real output)

Scripts still work after the shellcheck changes (from this worktree, models from the voice
worktree via `RADIO_VOICE_MODELS`):

- `SILENT=1 make jingle` lists the 6 jingles; `SILENT=1 FRESH=1 make jingle NAME=station-id`
  rendered and played (mpv `--ao=null`) in 39 s; `SILENT=1 integration/jingle.sh all` rendered and
  played all 6 (`news-flash` exercises the 6-input `join_wavs`: 13.6 s wav).
- `sh -n` on every tracked script: ok. `ci/hygiene.sh`: exit 0.
- `cargo deny --config deny.toml --manifest-path <c>/Cargo.toml check`: player, writer, voice all
  `advisories ok, bans ok, licenses ok, sources ok`.

`make ci` (clean env, no `RADIO_VOICE_MODELS`, like GitHub):

```
fmt:player       PASS
clippy:player    PASS
build:player     PASS
test:player      PASS
deny:player      PASS
fmt:writer       PASS
clippy:writer    PASS
build:writer     PASS
test:writer      PASS
deny:writer      PASS
fmt:voice        PASS
clippy:voice     PASS
build:voice      PASS
test:voice       PASS
deny:voice       PASS
contracts        PASS
schemas          PASS
sh-syntax        PASS
shellcheck       PASS
actionlint       PASS
hygiene          PASS
gitleaks         PASS
failed: 0, skipped: 0 (logs in .ci-logs/)
```

Tests: player 106 passed; writer 64 passed + validate.py on its offline output; voice 57 passed,
2 real-model tests ignored (no weights).

## C2.3 Decisions needed

1. **voice real-model test is stale** (voice track): with weights present,
   `renders_station_id_fixture_with_the_real_model` fails (`effect` is now `Null`, test expects
   `"am_1930s"`) since eee248c made the baked sound the default. The first `make ci` run here had
   `RADIO_VOICE_MODELS` exported and showed it (`failed: 1`). Ask track/voice to update the test.
2. **chrono replacement**: keep the ignore, or schedule moving the three crates to `jiff`/`time`?
3. **candle 0.9 -> 0.11** in voice would likely drop the zip ignores; a voice-track change
   (qwen3-tts-rs pins candle too).

---

# (previous) CI track: checkpoint C1 "CI and publishing prep"

Branch `track/ci` (worktree `samurai-radio-wt/ci`), rebased onto master e262f4e (master moved
during this work: V2 and T2b merged). Nothing was pushed or sent to GitHub. No product code
(player/, writer/, voice/, contracts/, integration/) was changed.

Try it:

```sh
cd ~/src/samurai-radio-wt/ci && make demo-ci      # same as: make ci
```

Expected today: exit 1, with 3 FAILs (rustfmt in writer and voice, clippy in voice) and 6 SKIPs
for tools that are not installed on this Mac.

## 1. What was built

- `.github/workflows/ci.yml`: on every push and pull request (all branches), manual dispatch, and
  weekly (Mondays) so new advisories surface. `permissions: contents: read`, concurrency group with
  cancel-in-progress, `persist-credentials: false`, per-job timeouts, actions pinned to major tags
  (a comment explains SHA pinning). Jobs:
  - `fmt (crate)`: `cargo fmt --check`, ubuntu, matrix player/writer/voice.
  - `clippy (crate)`: `cargo clippy --locked --all-targets -- -D warnings`; player and voice on
    macos-latest, writer on ubuntu; Swatinem/rust-cache per crate.
  - `build + test (crate)`: `cargo build --locked --release`, then: player `cargo test` on macos-latest
    after `brew install mpv` (silent, `--ao null`); writer `make test` on ubuntu with setup-python +
    `pip install jsonschema` and `fetch-depth: 0`; voice `cargo test --release` on macos-latest after
    `brew install ffmpeg` (Metal build; the real-model test is `#[ignore]` without weights).
  - `cargo-deny (crate)`: EmbarkStudios/cargo-deny-action, matrix crate x {advisories,
    "bans licenses sources"}, root `deny.toml`.
  - `contracts`: `ci/check_schemas.py` (each `*.schema.json` is a valid draft 2020-12 schema) and
    `contracts/validate.py` on the fixtures.
  - `shellcheck`: every tracked `*.sh` (17 scripts).
  - `actionlint`: `docker://rhysd/actionlint:1.7.12` (also shellchecks `run:` blocks).
  - `publishing hygiene`: `ci/hygiene.sh` over the full history.
  - `secret scan`: `docker://ghcr.io/gitleaks/gitleaks:v8.30.1 git` over the full history (the
    container, not gitleaks-action, so no license is needed for an org).
  - `CI ok`: one aggregate check to require in branch protection.
- `deny.toml`: only the licenses the resolved graphs use (MIT, Apache-2.0, BSD-3-Clause, ISC, Zlib,
  Unicode-3.0, CDLA-Permissive-2.0); unknown registries and git sources denied; yanked denied;
  unmaintained only for direct deps; duplicates warn. The qwen3-tts-rs git source is allowed as a
  **documented exception** (comment block + ci/PUBLISHING.md): its Cargo.toml and README say MIT,
  but the repo has no LICENSE file (verified in the cargo checkout of rev 711ceee).
- `.gitleaks.toml`: default rules plus an allowlist for exactly one string, the fake `ghp_...`
  token in writer's redaction test.
- `ci/hygiene.sh`: fails on tracked files > 5 MB, history blobs > 5 MB, tracked weights
  (`*.safetensors`, `*.gguf`, `models/`, ...), `.env*`, keys, `.claude/settings.local.json`, and
  token-shaped strings (AWS, GitHub, Anthropic, OpenAI, Slack, Google, Hugging Face, private
  keys); warns on absolute `/Users/<name>/` paths. Tested on a throwaway repo: a 6 MB file, `.env`
  and `models/x.safetensors` were all caught (exit 1); the token regexes hit real-shaped samples
  and miss the writer's fake token.
- `ci/run.sh` + root Makefile: `make ci`, `make ci-player|ci-writer|ci-voice|ci-contracts|ci-shell|
  ci-actions|ci-hygiene|ci-secrets`, `make demo-ci`. PASS/FAIL/SKIP per check, a summary, full logs
  in `.ci-logs/`; tools come from PATH or `.tools/bin/` (both gitignored); `STRICT=1` turns SKIPs
  into failures. Existing targets unchanged.
- Docs: root `README.md` (rewritten: what it is, tracks, requirements incl. model sizes, run
  commands), `CONTRIBUTING.md`, `ci/PUBLISHING.md` (decision checklist), `ci/KNOWN_ISSUES.md`.
  No LICENSE file (your decision).

## 2. Real local run (`make ci` on track/ci at master e262f4e, M2 Mac, 92 s wall, warm cache)

```
==> fmt:player       PASS (1s)
==> clippy:player    PASS (1s)
==> build:player     PASS (0s)
==> test:player      PASS (49s)
==> deny:player      SKIP (cargo-deny missing)
==> fmt:writer       FAIL (0s), last lines of .../.ci-logs/fmt_writer.log:
==> clippy:writer    PASS (1s)
==> build:writer     PASS (0s)
==> test:writer      PASS (11s)
==> deny:writer      SKIP (cargo-deny missing)
==> fmt:voice        FAIL (1s), last lines of .../.ci-logs/fmt_voice.log:
==> clippy:voice     FAIL (1s), last lines of .../.ci-logs/clippy_voice.log:
==> build:voice      PASS (11s)
==> test:voice       PASS (15s)
==> deny:voice       SKIP (cargo-deny missing)
==> contracts        PASS (0s)
==> schemas          PASS (1s)
==> sh-syntax        PASS (0s)
==> shellcheck       SKIP (shellcheck missing)
==> actionlint       SKIP (actionlint missing)
==> hygiene          PASS (0s)
==> gitleaks         SKIP (gitleaks missing; ci/hygiene.sh still greps for common token formats)
failed: 3, skipped: 6 (logs in .ci-logs/)
make: *** [ci] Error 1
```

(Diff tails under each FAIL trimmed here; they are in ci/KNOWN_ISSUES.md.) Tests: player 86
passed (unit + silent mpv integration); writer 38 passed, plus the offline runs checked by
validate.py ("4 files checked, 0 errors", "9 files checked, 0 errors"); voice 43 passed, 1 ignored
(real-model test, no weights in this worktree). `check_schemas.py`: 5 schemas ok. Hygiene: checks
1-4 ok, 5 warnings for `/Users/samurai/...` paths in `docs/voice-research.md` and
`writer/CHECKPOINT.md`. The workflow YAML parses (PyYAML); actionlint has not run on it yet.

Before the rebase (master 6f059ee) the same run had 2 FAILs: voice clippy passed then; its two
clippy errors came with V2.

## 3. Known issues per crate (details: ci/KNOWN_ISSUES.md)

- **player**: all local checks pass.
- **writer**: `cargo fmt --check` FAILS (284 hunks, 25 files). cargo-deny licenses expected to FAIL:
  `writer/Cargo.toml` has no `license` and no `publish = false`.
- **voice**: `cargo fmt --check` FAILS (98 hunks, 13 files). `clippy -D warnings` FAILS with 2 errors
  (`src/render.rs:95` `.last()` -> `.next_back()`; `src/watch.rs:104` -> `matches!`).
- Not run locally: cargo-deny, shellcheck, actionlint, gitleaks. The first Actions run is the real
  check for those.

All are left failing, not `continue-on-error`: CI stays red until writer and voice run `cargo fmt`
and voice applies the two clippy suggestions (no behaviour change in any of them).

## 4. Decisions needed

1. **Tool install.** Downloading the four tool binaries into `.tools/bin/` (actionlint 2.2 MB,
   shellcheck 5.8 MB, cargo-deny 4.6 MB, gitleaks 7.9 MB; checksum-verified GitHub release assets)
   was blocked by the permission system in this session, so nothing was installed. Approve that, or
   run `brew install shellcheck actionlint cargo-deny gitleaks` yourself; `make ci` then turns the
   6 SKIPs into real results.
2. **fmt/clippy fixes**: have the writer and voice tracks run `cargo fmt` (and voice the two
   clippy fixes) on their branches before their next merge? Recommended over `continue-on-error`.
3. **writer Cargo.toml**: OK for track/writer to add `publish = false` (and `license` once chosen)?
4. **Toolchain**: CI uses floating `stable`, so a new Rust release can add clippy lints and turn CI
   red with no code change. Keep floating (catches it early), or pin (e.g. a `rust-toolchain.toml`
   per crate, which is the tracks' files, or a fixed version in the workflow)?
5. **Publishing checklist** (ci/PUBLISHING.md): repo license; MFP RSS sample in player tests;
   fixture audio made with macOS `say`; qwen3-tts-rs license gap (ask upstream / accept / switch to
   `qwen_tts`); publishing our own announcer reference clips (`voice/ref/*.wav`); HealthSamurai
   names, logins and author names in writer fixtures and docs; local paths; CLAUDE.md and the
   CHECKPOINT reports; visibility (macOS runners are free only for public repos) and owner.
6. **Supply-chain hardening** (optional): pin actions to commit SHAs and add Dependabot.
