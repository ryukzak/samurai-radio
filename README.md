# Samurai Radio Station

> Great tunes, fresh news, a little office gossip, and unexpected surprises.
> The soundtrack to life at Health Samurai.
> Turn it up. Stay tuned.

Built in one day at the [Health Samurai Hackathon 2026](https://www.health-samurai.io/hackathon) by one
developer directing a team of Claude Code agents. The story is in [docs/HISTORY.md](docs/HISTORY.md); what comes next is in [docs/ROADMAP.md](docs/ROADMAP.md).

A local radio station for your Mac. Music plays most of the time; between tracks, short news
jingles are read by an original 1930s mid-Atlantic AM-radio announcer, with an old-time radio sound.
The news is written by an LLM from sources you choose (your local git history, GitHub activity,
a blog feed). Everything runs on your machine: the voice is rendered locally (Qwen3-TTS on
Candle/Metal, in Rust), and the words by default come from a local model too (Qwen3-4B). The Claude
Code CLI you are signed in to is optional; built-in templates work fully offline. No paid APIs.

The announcer voice is original: it was designed from a text description, not cloned from a real
person or a character. It greets the team in English, Russian and Spanish.

## The station

`make radio` opens one terminal UI, laid out for a 170 × 60 terminal (narrower terminals get a compact
layout):

- **Left: the timeline.** What played, what is playing (or paused), and what comes next: each jingle
  at its time with its text and voice state, then the music resuming, then the next episodes.
- **Right: the jingle studio.** Write a jingle from git news (`g`), an intro (`i`) or your own words
  (`w`), edit it, voice it (`v`), play it now or put it on the timeline (`t`).
- **Settings (`s`).** Tune the announcer (voice, speed, pauses, stings) and the radio sound (hiss,
  crackle, hum, band, saturation, echo, wow) by ear; the radio sound changes live, even mid-jingle.

The station is manual first: nothing airs unless you play or schedule it. The automatic station,
where news airs by itself, comes once the manual flow sounds right. See [docs/ABOUT.md](docs/ABOUT.md).

## Live station

`make station` is `make radio` that stays on air: it watches `master`, and when a merge lands it builds
the new version in the background while the music plays, then restarts the player with a short pause. On
the way back it airs the news about what was just merged. See
[integration/README.md](integration/README.md#live-station-g3-make-station).

## How it fits together

Three tracks, each a standalone Rust crate in its own folder. They never import each other's
code; they talk only through JSON files in a spool folder (`$RADIO_HOME`, default
`~/.samurai-radio/`). The file formats are versioned JSON Schemas in [`contracts/`](contracts/).

| Folder               | Track      | Reads                 | Writes                    |
|----------------------|------------|-----------------------|---------------------------|
| [`player/`](player/) | TUI player | `segments/`           | `aired/`                  |
| [`writer/`](writer/) | news text  | sources, `aired/`     | `scripts/`                |
| [`voice/`](voice/)   | voice      | `scripts/`            | `segments/` (+ audio)     |

Files are written as `<name>.tmp` and then renamed, so a reader never sees a half-written file.
[`integration/`](integration/) holds the shell glue that starts the station and joins the tracks.

## Requirements

- macOS on Apple Silicon (arm64). The voice uses Metal; the player is tested on macOS.
- [Rust](https://rustup.rs/) stable, 1.85 or newer (edition 2024).
- `mpv` and `ffmpeg`: `brew install mpv ffmpeg`.
- For the writer: the local model, by default (`radio-writer models download qwen3-4b`: Qwen3-4B
  GGUF, about 2.5 GB, into `~/.samurai-radio/models/llm/`). Optional: the
  [Claude Code CLI](https://docs.claude.com/en/docs/claude-code) (`claude`, signed in), used when
  chosen in `[writer.llm]` or when the local model is missing; with neither, the built-in templates
  write the news offline. Optional: `gh` (GitHub CLI, signed in) for GitHub news.
- Voice model weights (Apache-2.0, downloaded from Hugging Face, never committed):
  - `make -C voice models-base`: Qwen3-TTS 0.6B Base + speech tokenizer, about 2.5 GB.
    This is what the station uses to speak.
  - `make -C voice models-design`: Qwen3-TTS 1.7B VoiceDesign + speech tokenizer, about 4.5 GB.
    Only needed to design a new voice.

  The fetch script refuses to run if the download would leave less than 5 GB free.
- For development only: `python3` with `jsonschema` (`pip install jsonschema`) for
  `contracts/validate.py`.

## Install (Homebrew)

```sh
brew install ryukzak/tap/samurai-radio   # builds from source (Rust); Apple Silicon only
samurai-radio models                     # once: the voice model, ~2.5 GB, into ~/.samurai-radio/models
samurai-radio doctor                     # checks mpv, ffmpeg, claude, the model, the terminal size
samurai-radio                            # the station (same as `make radio`)
samurai-radio jingle [NAME|all|--text "..."]
```

Without Homebrew: `make install PREFIX=$HOME/.local` (and `make uninstall PREFIX=...`). See
[packaging/](packaging/) for the formula and the release steps.

## Release

From a clean master that matches origin: `scripts/release.sh <major|minor|patch|X.Y.Z>`. It runs
fmt, clippy and tests for the three crates, asks, then sets the version in `player/`, `writer/`
and `voice/` (`Cargo.toml` and `Cargo.lock`), commits "Release X.Y.Z", tags `vX.Y.Z` and pushes.
The tag starts `.github/workflows/release.yml`: it builds and installs the tag, creates the GitHub
release, and bumps the formula in ryukzak/homebrew-tap with `scripts/bump-formula.sh`. The first
release is `scripts/release.sh 0.0.1` (the version is already set, so it only tags and pushes).

## Run it (from a checkout)

```sh
make radio                         # the station: one TUI; starts background workers, stops them on quit
make jingle                        # list the predefined jingles
make jingle NAME=intro             # play one (NAME=all for all); SILENT=1 for no sound
make jingle TEXT="Extra, extra!"   # the announcer reads any text
make demo-news                     # intro + a news jingle from this repo's git history (OFFLINE=1: no LLM)
```

`VOICE=B|D` picks the announcer take. Each track also has its own `make demo-<step>` targets
(see each track's `Makefile` and `CHECKPOINT.md`).

## Development

```sh
make ci            # every CI check locally: fmt, clippy -D warnings, build, test, cargo-deny,
                   # contracts, shellcheck, actionlint, publishing hygiene, gitleaks
make ci-writer-nolocal  # the writer as GitHub's Linux runner builds it (no local model, no
                   # calendar); part of make ci and ci-writer on macOS
make ci-player     # one crate (also ci-writer, ci-voice, ci-contracts, ci-shell, ci-hygiene ...)
make validate      # validate contracts/fixtures against the schemas
```

CI runs the same checks on GitHub Actions ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)).
See [CONTRIBUTING.md](CONTRIBUTING.md) for how the tracks and contracts work, and
[ci/KNOWN_ISSUES.md](ci/KNOWN_ISSUES.md) for checks that currently fail.

## License

BSD 3-Clause, see [LICENSE](LICENSE). Music is streamed from its publisher
and never redistributed by this project. Model weights are downloaded by each user from Hugging
Face under their own license (Apache-2.0).
