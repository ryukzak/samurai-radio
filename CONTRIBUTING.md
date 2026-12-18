# Contributing to Samurai Radio

## Tracks

The project is three independent tracks, each a standalone Rust crate with its own `Cargo.toml`
and `Cargo.lock` (there is no Cargo workspace, so branches for different tracks never conflict):

- `player/`: the terminal UI and audio playback (mpv). Reads `segments/`, writes `aired/`.
- `writer/`: turns sources (git history, GitHub, blog feeds) into short radio scripts using the
  `claude` CLI. Reads sources and `aired/`, writes `scripts/`.
- `voice/`: renders scripts into the announcer's voice (Qwen3-TTS on Candle/Metal) with the
  1930s AM radio sound. Reads `scripts/`, writes `segments/`.

Rules:

- A change stays inside one track's folder. Do not import another track's code; tracks talk only
  through spool files under `$RADIO_HOME` (default `~/.samurai-radio/`).
- Write every spool file as `<name>.tmp`, then rename it.
- `integration/` is the shell glue that joins tracks through their CLIs. Repo-level files
  (`.github/`, `ci/`, root `Makefile`, `deny.toml`) belong to the CI track.
- Rust only in the product. Python appears only in dev tools (`contracts/validate.py`,
  `ci/check_schemas.py`).
- Tests and demos that play audio must have a silent mode (mpv `--ao=null`) so they run unattended.
- The voice is an original 1930s announcer voice. Never clone a real person's or a character's voice.

## Contracts

`contracts/*.schema.json` (JSON Schema draft 2020-12, currently v1) define every file that crosses
a track boundary. `contracts/fixtures/` has samples; test against them, and validate whatever your
track writes:

```sh
python3 contracts/validate.py <dir>     # needs: pip install jsonschema
```

A contract change needs the maintainer's approval, bumps the schema version, and comes in its own
change, never mixed with a track's code.

## Before you push

```sh
make ci
```

It runs the same checks as GitHub Actions and prints PASS / FAIL / SKIP per check:

| Check | Command (per crate where it applies) |
|---|---|
| format | `cargo fmt --check` |
| lint | `cargo clippy --locked --all-targets -- -D warnings` |
| build | `cargo build --locked --release` |
| test | `player`: `cargo test` (needs mpv, silent); `writer`: `make test` (offline, needs git + python3 jsonschema); `voice`: `cargo test --release` (needs ffmpeg; the real-model test is ignored without weights) |
| dependencies | `cargo deny check --config deny.toml` (licenses, advisories, bans, sources) |
| contracts | `python3 ci/check_schemas.py` and `python3 contracts/validate.py` |
| shell | `shellcheck` on every tracked `*.sh` |
| workflows | `actionlint` |
| hygiene | `ci/hygiene.sh`: no files over 5 MB (also in history), no weights / `.env` / keys, no token-shaped strings |
| secrets | `gitleaks git` over the full history |

A check whose tool is missing locally is reported as SKIP; install the tool (`brew install
shellcheck actionlint cargo-deny gitleaks`) or put its binary in `.tools/bin/` (gitignored).
`STRICT=1 make ci` treats SKIPs as failures. Logs of each check are in `.ci-logs/`.

Run one part with `make ci-player`, `make ci-writer`, `make ci-voice`, `make ci-contracts`,
`make ci-shell`, `make ci-actions`, `make ci-hygiene` or `make ci-secrets`.

## Dependencies

`deny.toml` allows only the licenses the dependency graph actually uses. Adding a dependency with
a new license, a new git source or a known advisory fails `cargo deny`; extend `deny.toml` in the
same change with a comment that says why.

## Commits and milestones

Small commits on a branch per track; the maintainer reviews and merges each milestone. Each
milestone ends with a `make demo-<step>` target and a `<track>/CHECKPOINT.md` report.
