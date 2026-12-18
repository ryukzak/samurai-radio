# CI track: checkpoint C1 "CI and publishing prep"

Branch `track/ci` (worktree `samurai-radio-wt/ci`), based on master 6f059ee. Nothing was pushed or
sent to GitHub. No product code (player/, writer/, voice/, contracts/) was changed.

Try it:

```sh
cd ~/src/samurai-radio-wt/ci && make demo-ci      # same as: make ci
```

Expected today: exit 1, with 2 FAILs (rustfmt in writer and voice, see below) and SKIPs for tools
that are not installed on this Mac.

## 1. What was built

- `.github/workflows/ci.yml`: on every push and pull request (all branches), manual dispatch, and
  weekly (Mondays) so new advisories surface. `permissions: contents: read`, concurrency group with
  cancel-in-progress, `persist-credentials: false`, per-job timeouts, action versions pinned to
  major tags (comment explains SHA pinning). Jobs:
  - `fmt (crate)`: `cargo fmt --check`, ubuntu, matrix player/writer/voice.
  - `clippy (crate)`: `cargo clippy --locked --all-targets -- -D warnings`; player and voice on
    macos-14, writer on ubuntu; Swatinem/rust-cache per crate.
  - `build + test (crate)`: `cargo build --locked --release`, then player `cargo test` on macos-14
    after `brew install mpv` (tests are silent, `--ao null`); writer `make test` on ubuntu with
    setup-python + `pip install jsonschema`, `fetch-depth: 0`; voice `cargo test --release` on
    macos-14 (Metal build, unit tests only, no weights).
  - `cargo-deny (crate)`: EmbarkStudios/cargo-deny-action, matrix crate x {advisories,
    "bans licenses sources"}, using the root `deny.toml`.
  - `contracts`: `ci/check_schemas.py` (each `*.schema.json` is a valid draft 2020-12 schema) and
    `contracts/validate.py` on the fixtures.
  - `shellcheck`: every tracked `*.sh` (13 scripts).
  - `actionlint`: `docker://rhysd/actionlint:1.7.12` (includes shellcheck for `run:` blocks).
  - `publishing hygiene`: `ci/hygiene.sh` (full history).
  - `secret scan`: `docker://ghcr.io/gitleaks/gitleaks:v8.30.1 git` over the full history (no
    gitleaks-action, so no org license needed).
  - `CI ok`: one aggregate check to require in branch protection.
- `deny.toml`: licenses limited to what the resolved graphs use (MIT, Apache-2.0, BSD-3-Clause,
  ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0), unknown registries/git denied, yanked denied,
  unmaintained only for direct deps, duplicates warn. The qwen3-tts-rs git source is allowed as a
  **documented exception** with a comment block pointing to ci/PUBLISHING.md (Cargo.toml says MIT,
  no LICENSE file in the repo; verified in the cargo checkout of rev 711ceee).
- `.gitleaks.toml`: default rules plus an allowlist for exactly one string, the fake `ghp_...`
  token in writer's redaction test.
- `ci/hygiene.sh`: fails on tracked files > 5 MB, history blobs > 5 MB, tracked weights
  (`*.safetensors`, `*.gguf`, `models/`, ...), `.env*`, keys, `.claude/settings.local.json`, and
  token-shaped strings (AWS, GitHub, Anthropic, OpenAI, Slack, Google, Hugging Face, private keys);
  warns on absolute `/Users/<name>/` paths. Tested on a throwaway repo: a 6 MB file, `.env` and
  `models/x.safetensors` were all caught (exit 1); the token regexes hit real-shaped samples and
  miss the writer's fake token.
- `ci/run.sh` + root Makefile: `make ci` (all), `make ci-player|ci-writer|ci-voice|ci-contracts|
  ci-shell|ci-actions|ci-hygiene|ci-secrets`, `make demo-ci`. PASS/FAIL/SKIP per check, a summary,
  logs in `.ci-logs/`; tools are looked up on PATH and in `.tools/bin/` (both gitignored);
  `STRICT=1` turns SKIPs into failures. Existing targets unchanged.
- Docs: root `README.md` (rewritten: what it is, tracks, requirements incl. model sizes, run
  commands), `CONTRIBUTING.md`, `ci/PUBLISHING.md` (decision checklist), `ci/KNOWN_ISSUES.md`.
  No LICENSE file (your decision).

## 2. Real local run (`make ci`, M2 Mac, 2026-12-18, 71 s wall)

```
==> fmt:player       PASS (0s)
==> clippy:player    PASS (0s)
==> build:player     PASS (10s)
==> test:player      PASS (47s)
==> deny:player      SKIP (cargo-deny missing)
==> fmt:writer       FAIL (0s), last lines of .../.ci-logs/fmt_writer.log:
==> clippy:writer    PASS (0s)
==> build:writer     PASS (0s)
==> test:writer      PASS (2s)
==> deny:writer      SKIP (cargo-deny missing)
==> fmt:voice        FAIL (1s), last lines of .../.ci-logs/fmt_voice.log:
==> clippy:voice     PASS (0s)
==> build:voice      PASS (10s)
==> test:voice       PASS (0s)
==> deny:voice       SKIP (cargo-deny missing)
==> contracts        PASS (1s)
==> schemas          PASS (0s)
==> sh-syntax        PASS (0s)
==> shellcheck       SKIP (shellcheck missing)
==> actionlint       SKIP (actionlint missing)
==> hygiene          PASS (0s)
==> gitleaks         SKIP (gitleaks missing; ci/hygiene.sh still greps for common token formats)
failed: 2, skipped: 6 (logs in .ci-logs/)
make: *** [ci] Error 1
```

(fmt-failure diff tails trimmed here.) Times are warm-cache; cold first runs earlier in the session:
clippy voice 26 s, `cargo test --release` voice 46 s. Test counts: player 86 passed (unit + silent
mpv integration), writer 28 passed + offline run "4 files checked, 0 errors", voice 21 passed.
`ci/hygiene.sh`: checks 1-4 ok; 5 warnings for `/Users/samurai/...` paths in
`docs/voice-research.md` and `writer/CHECKPOINT.md`. `check_schemas.py`: 5 schemas ok.
The workflow YAML parses (PyYAML), but actionlint has not run on it yet.

## 3. Known issues per crate (details: ci/KNOWN_ISSUES.md)

- **player**: all local checks pass.
- **writer**: `cargo fmt --check` FAILS (203 hunks in 21 files). cargo-deny licenses is expected to
  FAIL: `writer/Cargo.toml` has no `license` and no `publish = false`. Fix belongs to track/writer.
- **voice**: `cargo fmt --check` FAILS (28 hunks in 5 files). Fix belongs to track/voice.
- Track branches' current working trees fail fmt too (writer 284, voice 101 hunks).
- Not run locally: cargo-deny, shellcheck, actionlint, gitleaks. The first Actions run is the
  real check for those.

These failures are left failing, not `continue-on-error`: CI will be red until the writer and voice
tracks run `cargo fmt` (a one-line, behaviour-free fix each).

## 4. Decisions needed

1. **Tool install.** Downloading the four tool binaries into `.tools/bin/` (actionlint 2.2 MB,
   shellcheck 5.8 MB, cargo-deny 4.6 MB, gitleaks 7.9 MB; checksum-verified release assets) was
   blocked by the permission system in this session, so nothing was installed. Approve that, or
   run `brew install shellcheck actionlint cargo-deny gitleaks` yourself, then `make ci` turns the
   6 SKIPs into real results.
2. **rustfmt failures**: OK to have the writer and voice tracks run `cargo fmt` on their branches
   before their next merge (recommended), instead of marking fmt `continue-on-error`?
3. **writer Cargo.toml**: OK for track/writer to add `publish = false` (and `license` once chosen)?
4. **The publishing checklist** in ci/PUBLISHING.md: repo license; MFP RSS sample in player tests;
   fixture audio made with macOS `say`; qwen3-tts-rs license gap (ask upstream / accept / switch to
   `qwen_tts`); whether to commit our own announcer reference clip; HealthSamurai names, logins and
   author names in writer fixtures; local paths; CLAUDE.md and CHECKPOINT reports; visibility
   (macOS runners are free only for public repos) and owner.
5. **Supply-chain hardening** (optional): pin actions to commit SHAs and add Dependabot.
