# Samurai Radio — rules for agents

Samurai Radio is a local macOS radio station: music most of the time, short AI-written news
jingles read by an original 1930s AM-radio announcer voice. Plan:
https://claude.ai/artifact/W8G8ZNiARxsskbubKy6cHr

## Three tracks, joined only by files

| Folder    | Track         | Reads                    | Writes                     |
|-----------|---------------|--------------------------|----------------------------|
| `player/` | 1: TUI player | `segments/`              | `aired/`                   |
| `writer/` | 2: text       | sources, `aired/`, `drafts/`, `inbox/` | `scripts/`, `drafts/`, `inbox/` |
| `voice/`  | 3: voice      | `scripts/`               | `segments/` (+ audio)      |

`drafts/` and `inbox/` are writer-owned (draft.v1, inbox.v1): the player reads them only via
`radio-writer ... --json`; the voice never reads them.

Spool root: `$RADIO_HOME`, default `~/.samurai-radio/`. Formats: `contracts/*.schema.json` (v1).
Write files as `<name>.tmp` then rename, so readers never see half-written files.

## Rules

- Work only inside your track's folder. Never edit `contracts/` or another track: propose a
  contract change in your checkpoint report instead.
- Never import another track's code. Talk through spool files only.
- Test against `contracts/fixtures/`. Validate anything you write:
  `python3 contracts/validate.py <dir>` (a dev tool, not part of the product).
- No push, no merge to `master`. The user reviews and merges every milestone.
- ~79 GB free disk; 16 GB RAM is the real limit (TTS + local LLM). State the size before
  downloading anything over 1 GB, and delete what a spike no longer needs.
- All Rust. Each track is a standalone crate in its folder (own Cargo.toml and Cargo.lock; no
  root workspace, so branches never conflict). No Python anywhere in the product.
- No paid APIs. The writer's LLM is a LOCAL model by default (Qwen3-4B via `radio-writer llm-serve`,
  `[writer.llm] backend = "local"`). The signed-in Claude Code CLI (`claude -p ... --output-format json`) is
  optional (selectable, and the fallback when the local model is missing); the templates are the offline path.
- Voice: an ORIGINAL 1930s mid-Atlantic radio announcer voice, rendered locally in Rust (a Candle/Metal
  Qwen3-TTS port). Never clone a
  real person's or a character's voice.
- Every milestone ends with `make demo-<step>` (one command the user runs) and a checkpoint
  report: what was built, how it was tested (real output), decisions needed.
- Tests and demos that play audio must support a silent mode (mpv `--ao=null`) so they run unattended.
- The checkpoint report goes to `<track>/CHECKPOINT.md` (overwritten per milestone).
