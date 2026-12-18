# Samurai Radio — rules for agents

Samurai Radio is a local macOS radio station: music most of the time, short AI-written news
jingles read by an original 1930s AM-radio announcer voice. Plan:
https://claude.ai/artifact/W8G8ZNiARxsskbubKy6cHr

## Three tracks, joined only by files

| Folder    | Track         | Reads                    | Writes                     |
|-----------|---------------|--------------------------|----------------------------|
| `player/` | 1: TUI player | `segments/`              | `aired/`                   |
| `writer/` | 2: text       | sources, `aired/`        | `scripts/`                 |
| `voice/`  | 3: voice      | `scripts/`               | `segments/` (+ audio)      |

Spool root: `$RADIO_HOME`, default `~/.samurai-radio/`. Formats: `contracts/*.schema.json` (v1).
Write files as `<name>.tmp` then rename, so readers never see half-written files.

## Rules

- Work only inside your track's folder. Never edit `contracts/` or another track: propose a
  contract change in your checkpoint report instead.
- Never import another track's code. Talk through spool files only.
- Test against `contracts/fixtures/`. Validate anything you write:
  `python3 contracts/validate.py <dir>`.
- No push, no merge to `main`. The user reviews and merges every milestone.
- Disk is tight (~16 GB free): state the size before downloading anything over 1 GB, and delete
  what a spike no longer needs.
- No paid APIs. The writer's LLM is the signed-in Claude Code CLI: `claude -p ... --output-format json`.
- Voice: an ORIGINAL 1930s mid-Atlantic radio announcer voice, rendered locally. Never clone a
  real person's or a character's voice.
- Every milestone ends with `make demo-<step>` (one command the user runs) and a checkpoint
  report: what was built, how it was tested (real output), decisions needed.
