# Known CI issues (updated at the stabilization pass, track/stable, 2026-12-18)

**Nothing is failing locally.** `make ci` on track/stable: `failed: 0, skipped: 0` (22 checks;
player 159 tests, writer 145, voice 72 + 2 ignored without weights). GitHub CI on master was red
from 14:18 to 7a8f7fe: shellcheck findings in three demo scripts (CI-2), BSD-only `date -v` in
writer/t3d_fixture.sh on ubuntu (CI-3, fixed by 7a8f7fe) and `cargo fmt` in writer/src/people.rs
(CI-4). All three are fixed on track/stable. Nothing is `continue-on-error`.

**Parity gap (CI-7):** GitHub runs the writer's tests on `ubuntu-latest`; `ci/run.sh` runs them
on the host (macOS). A shell fixture that uses BSD-only or GNU-only flags (`date -v`, `date -d`,
`sed -i ''`, `stat -f`) passes locally and fails on GitHub. Write fixtures that work with both
(see `ago()` in writer/t3d_fixture.sh), or try them on Linux before merging.

| Check | player | writer | voice |
|---|---|---|---|
| `cargo fmt --check` | pass | pass | pass |
| `cargo clippy --all-targets -- -D warnings` | pass | pass | pass |
| build (release) | pass | pass | pass |
| test | pass (159, mpv silent) | pass (145 + offline runs validated) | pass (72; 2 real-model tests ignored without weights) |
| `cargo deny` advisories | pass | pass | pass (with documented ignores) |
| `cargo deny` bans/licenses/sources | pass | pass | pass |
| shellcheck (27 tracked `*.sh`), actionlint, hygiene, gitleaks, contracts | pass | | |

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

- **voice real-model test is stale** (voice track, outside CI scope): with weights present
  (`RADIO_VOICE_MODELS` set or `voice/models/`), `tests/render_fixture.rs:47`
  `renders_station_id_fixture_with_the_real_model` fails: `assert_eq!(seg["effect"], "am_1930s")`
  gets `Null`. Since eee248c the default is a baked radio sound, so the segment no longer carries an
  `effect` for the player to apply. The test should expect the baked default (or set
  `bake_effect = false`). CI and `make ci` without weights mark it `#[ignore]`, so it does not show.
- rusqlite 0.44's default features add `sqlite-wasm-rs` / `rsqlite-vfs` to writer's lockfile; they
  build only for wasm targets (not compiled on macOS/Linux). `default-features = false,
  features = ["bundled"]` would drop them if writer does not need the statement cache.
- Unmaintained transitive crates (`paste` via candle, `fxhash` via inquire): `unmaintained =
  "workspace"` reports only direct deps, so they do not fail.
- Duplicate versions: `multiple-versions = "warn"`.
- The toolchain is pinned (rust-toolchain.toml, 1.100.1; CI installs the same version, ci/hygiene.sh
  checks they agree). Homebrew's rust ignores the file: a newer local clippy can still add lints.
- voice: GitHub's macOS runners have no usable Metal GPU; the non-ignored tests do not touch it.
- player p3 `airs_by_priority_with_the_live_effect_and_fades` (CI-5) and p2
  `resumes_the_saved_episode_a_little_early_and_saves_on_exit` (CI-6) failed once each under load;
  both are made robust on track/stable (search for the volume line; a 6 s budget). Watch them.
