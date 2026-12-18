# Known CI issues (updated at C2, track/ci on master 76f904b, 2026-12-18)

**Nothing is failing.** `make ci` locally: `failed: 0, skipped: 0` (22 checks, all tools installed:
shellcheck 0.12.0, cargo-deny 0.22.3, actionlint, gitleaks). Nothing is `continue-on-error`.

| Check | player | writer | voice |
|---|---|---|---|
| `cargo fmt --check` | pass | pass | pass |
| `cargo clippy --all-targets -- -D warnings` | pass | pass | pass |
| build (release) | pass | pass | pass |
| test | pass (106, mpv silent) | pass (64 + offline runs validated) | pass (57; 2 real-model tests ignored without weights) |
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
- CI uses floating `stable`: a new clippy can add lints with no code change.
- voice: GitHub's macOS runners have no usable Metal GPU; the non-ignored tests do not touch it.
