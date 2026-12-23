# Samurai Radio Station

> Great tunes, fresh news, a little office gossip, and unexpected surprises.
> The soundtrack to life at Health Samurai.
> Turn it up. Stay tuned.

**Your own radio station, running on your Mac.** Music plays all day. A few times an hour, two
1930s-style radio hosts cut in with short news about *your* work: what was merged, which CI run went
red, the meeting in ten minutes, how the day went. Everything is written and voiced on your machine:
no cloud, no paid APIs, no account.

Built at the [Health Samurai Hackathon 2026](https://www.health-samurai.io/hackathon) by one developer
directing a team of Claude Code agents. The story is in [docs/HISTORY.md](docs/HISTORY.md); what
comes next is in [docs/ROADMAP.md](docs/ROADMAP.md).

![The day view: the rundown of a Friday workday, the story of a merge news item in DETAIL, and the log](docs/screenshots/day-view.svg)

## Why you'll like it

- **News about your day, read on air.** The station follows your git repos, GitHub pull requests
  and CI, and your calendar. "PR #9177 merged", "main is still red: Smoke failed", "WG SDK in ten
  minutes", "here is what happened today": each becomes a 15–20 second bulletin between tracks.
- **Two hosts with a voice of their own.** Hattori Hanzō, an excited newsreel barker, and Gogo
  Yubari, warm and dry-humored. They hand over to each other and banter. Their voices are
  original: designed from a text description and generated locally, never cloned from a real
  person or a character. They speak English, Russian and Spanish.
- **It runs by itself.** Pick a program (a 2 h focus block, a half day, a 6 h stretch, a full
  workday) and the station plans the rundown: sign-on, news every 15, 30 or 60 minutes, time checks,
  a closing retro. Each jingle is written and voiced about ten minutes before it airs.
- **It respects your meetings.** Before a meeting a reminder airs; during it the station goes quiet
  and the music fades out; after it, the music comes back. "Maybe" meetings are only mentioned.
- **Breaking news, when it matters.** One key airs the latest from the repo you are working in. When
  the station itself is updated, it announces what changed.
- **Old-time radio sound.** Band-limited AM tone, hiss, crackle, hum, tube saturation and a little
  wow, tuned by ear while a jingle plays.
- **Rewind the day.** Missed a bulletin? Drag the day bar back and hear what aired, music included.
- **Private by design.** The words come from a local model (Qwen3-4B), the voice from a local TTS
  (Qwen3-TTS on the Mac GPU, in Rust). The signed-in Claude Code CLI is optional; built-in templates
  work fully offline.

## The day view

`make station` opens one terminal UI (best at 170 × 60):

- **Header:** a rolling line of the day's headlines, the program's time bar from start to end (what
  played, and the jingles and meetings still to come), and a small mixer (all, music, jingles, mute).
- **Rundown:** the whole program at a glance: each jingle at its time with its state (empty,
  writing, voicing, ready, aired, skipped and why), meetings, and the music in between with how long
  it lasts.
- **Detail:** pick any row to see the whole story of a jingle, from what the writer read (commits,
  PRs, the calendar, any problem such as no calendar access) to the words, the voice and when it
  aired. Play it again, write it again, edit it, move it, or drop it.
- **Program editor:** extend the program by an hour, change how often the news airs, or hand the rest
  of the day to the other host. A preview shows what will change before you apply it.

  ![The program editor: one more hour pending, with its preview](docs/screenshots/program-editor.svg)

- **Music:** pick the next episode, build a playlist, skip a minute ahead with `[` and `]`.

  ![Music: the song on air, the playlist and every episode](docs/screenshots/music.svg)

- **One log:** the player, the writer and the voice in one list, kept for two days.
- **`?` shows every key.**

  ![The keys panel](docs/screenshots/help.svg)

  The screenshots are the player's own screen, drawn from an invented day: `make -C player screenshots`.

## Live station

`make station` stays on air. When a new build of the station lands, it rebuilds in the background
while the music plays, restarts in a moment, and tells you what changed on air. It also manages
memory on smaller Macs: both models load only when needed and let go again. The voice unloads its
model after an idle time, or at once when a render leaves it over its memory limit; on a 16 GB Mac the
writer's local model leaves right after each reply, and its process quits at once when memory runs
low (for example while the voice renders). The player holds writer jobs while the voice is recording
or still has its model loaded (breaking news never waits), and only one writer model runs on the
machine at a time. They can still overlap for a moment. See [integration/README.md](integration/README.md#live-station-g3-make-station).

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
- [Rust](https://rustup.rs/): the toolchain pinned in `rust-toolchain.toml` (rustup picks it up;
  CI and releases use it). The code needs at least 1.88 (edition 2024 and let-chains).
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
samurai-radio doctor                     # checks mpv, ffmpeg, the models, the station voice, the terminal size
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
make station                       # the live station: one TUI, stays on air
make radio                         # the same TUI without the live rebuilds
make jingle                        # list the predefined jingles
make jingle NAME=intro             # play one (NAME=all for all); SILENT=1 for no sound
make jingle TEXT="Extra, extra!"   # the announcer reads any text
make demo-news                     # intro + a news jingle from this repo's git history (OFFLINE=1: no LLM)
```

`VOICE=<name>` picks the station voice of the jingles: C (the default), B, D or G. Each track also has its own `make demo-<step>` targets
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
