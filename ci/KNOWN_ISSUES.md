# Known CI issues (first written at R2 housekeeping, 2026-12-18; review sweep 2026-12-23)

`make ci` runs the same checks as GitHub CI (fmt, clippy `-D warnings`, build, test and
cargo-deny per crate; writer-nolocal on macOS; g3, tune-in and e2e; contracts; shellcheck;
actionlint; hygiene; gitleaks). Nothing is `continue-on-error`. The test counts move with every
milestone: see the latest run, not this file. The voice's 2 real-model tests are always ignored
unless `RADIO_VOICE_REAL_TESTS=1` (`make -C voice test-real`), also where the weights exist.

**Timing flakes (history).** CI was red in 7 of the 10 runs before `f4f321a`, all from tests that
race the clock or the machine, not from product bugs. They were first fixed by loosening
assertions; R1 (merged with R0, `31828bf`) made them deterministic (readiness waits, a fake `gh`
through `RADIO_WRITER_GH`, per-process tmp names, fixed time zones):

| Test (file renamed in R2) | What failed on CI | Fixed for now by |
|---|---|---|
| writer `tests/sources.rs` (was w3.rs), the no-gh case | GitHub runners have a real `gh`, so "not installed" became "not signed in" | `83e4d8e` accepts both; R1: a fake `RADIO_WRITER_GH` |
| player `tests/e2e_restart_pty.rs`, SIGTERM | a slow runner quits before the stream starts, so no history file | `f4f321a` no longer requires the history file; R1: a readiness wait |
| player `tests/airing.rs` (was p3.rs) `airs_by_priority_with_the_live_effect_and_fades` (CI-5) | ramp and volume lines under load | searches for the volume line, wider budget |
| writer `tests/config_weather.rs` (was t3b.rs) `concurrent_first_starts_create_the_file_once` | the fixed `<file>.tmp` name lets two processes clobber each other | R10: a per-process tmp name (a real race fix) |
| writer `tests/names.rs` (was t3d.rs) fixture | BSD-only `date -v` on ubuntu (CI-3) | `ago()` in writer/t3d_fixture.sh works with both |

**In CI since R0:** the g3 station test (`make demo-g3`), the tune-in test and the end-to-end
merge-news test (`make demo-e2e`) run in the `integration` job, and the toolchain is pinned
(rust-toolchain.toml).

**Parity gap (CI-7):** GitHub runs the writer's tests on `ubuntu-latest`; `ci/run.sh` runs them
on the host (macOS). A shell fixture that uses BSD-only or GNU-only flags (`date -v`, `date -d`,
`sed -i ''`, `stat -f`) passes locally and fails on GitHub. Write fixtures that work with both
(see `ago()` in writer/t3d_fixture.sh), or try them on Linux before merging.
Feature parity is covered since 2026-12-21: on macOS `make ci` also runs `writer-nolocal`, the
writer's clippy + tests with `--no-default-features` (Linux compiles out `local-llm` and
`calendar`), which reproduces the three `tests/llm_default.rs` failures of 2026-12-20.

| Check | player | writer | voice |
|---|---|---|---|
| `cargo fmt --check` | pass | pass | pass |
| `cargo clippy --all-targets -- -D warnings` | pass | pass | pass |
| build (release) | pass | pass | pass |
| test | pass (mpv silent) | pass (offline runs validated) | pass (segments validated with jsonschema; 2 real-model tests ignored unless `RADIO_VOICE_REAL_TESTS=1`) |
| `cargo deny` advisories | pass | pass | pass (with documented ignores) |
| `cargo deny` bans/licenses/sources | pass | pass | pass |
| shellcheck (tracked `*.sh`), actionlint, hygiene, gitleaks, contracts | pass | | |

## Documented advisory ignores (`deny.toml` `[advisories] ignore`)

Each entry has the RUSTSEC id and a reason in `deny.toml`. Re-check them whenever a dependency moves.

| RUSTSEC id | Crate | Where | Why ignored | Drop when |
|---|---|---|---|---|
| RUSTSEC-2026-0543 | chrono 0.4.46 | direct dep of player, writer, voice (and feed-rs in writer) | "unmaintained" notice, not a vulnerability; "no safe upgrade". Ignored by decision (user, 2026-12-18: "ok for now, just ignore"); no replacement planned. | the notice turns into a real vulnerability, or the user asks to replace chrono |
| RUSTSEC-2026-0367, -0368, -0369, -0429, -0545, -0546, -0547, -0548 | zip 7.4.0 | voice only, via candle-core 0.9.2 (`zip = "^7.2.0"`; 7.4.0 is already the newest compatible, `cargo update -p zip` changes nothing) | All are in zip extraction/decoding of archives. candle uses zip only to read `.npz`/`.pth` (pickle) files; voice/ and qwen3-tts-rs load safetensors only (grep: no npz/pickle/pth use) and never open or unzip untrusted archives. | candle-core requires a fixed zip (candle 0.11.x exists; moving voice to it is a voice-track change) |

cargo-deny prints `advisory-not-detected` warnings for player and writer: the config is shared and
the zip ids only occur in voice. Harmless (warnings).

Fixed rather than ignored: RUSTSEC-2026-0459 (CVE-2026-119375, SQLite < 3.54.0 page-cache read
via a crafted `-wal` file) in writer: rusqlite 0.32 -> 0.44 (libsqlite3-sys 0.41.0, bundled
SQLite 3.55.0); no code change needed, `make test` passes.

## Not failing, but watch

- rusqlite 0.44's default features add `sqlite-wasm-rs` / `rsqlite-vfs` to writer's lockfile; they
  build only for wasm targets (not compiled on macOS/Linux). `default-features = false,
  features = ["bundled"]` would drop them if writer does not need the statement cache.
- Unmaintained transitive crates (`paste` via candle, `fxhash` via inquire): `unmaintained =
  "workspace"` reports only direct deps, so they do not fail.
- Duplicate versions: `multiple-versions = "warn"`.
- The toolchain is pinned (rust-toolchain.toml, 1.100.1; CI installs the same version, ci/hygiene.sh
  checks they agree). Homebrew's rust ignores the file: a newer local clippy can still add lints.
- voice: GitHub's macOS runners have no usable Metal GPU; the non-ignored tests do not touch it.
- player `tests/seek_resume.rs` (was p2.rs) `resumes_the_saved_episode_a_little_early_and_saves_on_exit`
  (CI-6) failed once under load; made robust with a 6 s budget.
