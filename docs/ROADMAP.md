# Samurai Radio roadmap

What is on the air, what is being finished, and what comes next. For how the project got here, see
[HISTORY.md](HISTORY.md).

## On the air (in master)

- **Station:** `make station` plays Music For Programming, rebuilds itself on every merge into master,
  restarts without losing its place and airs the merge news about a minute later.
- **Studio TUI (170 × 60):** timeline with what played and what is next, jingle studio, workers' state,
  log, settings tabs, mouse support.
- **Writer:** news from local git across the configured repos (`[[writer.repos]]`), jingle kinds
  (routine, news, breaking, retro), names and "when" words in every story, repo and CI weather, LLM
  polish of hand-written drafts. Words by a local model by default (Qwen3-4B), the signed-in Claude
  CLI as an option and the fallback, and labelled offline templates when neither is available.
- **Voice:** an original 1930s announcer rendered locally (Qwen3-TTS on Candle/Metal), Russian and
  Spanish phrases, a sting per kind, automatic voicing of every new script.
- **Sound:** the radio break-in (static rises, music dips, voice cuts in), jingles a little louder than
  the music, live or baked AM sound.
- **Settings:** one `~/.samurai-radio/config.toml`, self-documented, reloaded every second.
- **Tooling:** contracts and validator, CI on GitHub Actions, an end-to-end test of
  merge → news on air, release scripts and a Homebrew formula (v0.0.1).

## Released

**v0.0.1** (tagged 2026-12-18 on `4ddebbf`): `scripts/release.sh 0.0.1`, and the Homebrew tap formula
points at it. Since the first roadmap these went into master as well:

| Item | What it gives |
| --- | --- |
| Stabilization pass | 25 fixes from a bug hunt over master by area (TUI, airing, station, writer, tests/CI), each with a regression test |
| Music-stop hotfix | Preparing a jingle at the current position never stops the music; it airs once voiced |
| Rolling headline | One position line in NOW; while a jingle airs, its headline scrolls there |
| Small TUI fixes | Volume slider with drag, double-click a timeline row to play it, visible voicing queue |
| Timeline controls (P3d) | Generate, regenerate and move jingles right in the timeline; played-jingle marks; jingle times |
| Headlines | A short headline for every jingle (for the rolling line) |
| Calendar reminders | A reminder jingle 5 minutes before events from the work calendar only; private titles hidden |
| News inbox | All sources in one list: merges across repos, GitHub PRs and releases, CI red and green |

## Being done now: refactor, then a local LLM

No behaviour change in the refactor; each phase is checked against goldens and snapshots.

| Item | What it gives |
| --- | --- |
| Safety net and flake fixes (R0, R1) | Player and writer goldens, TUI snapshots, g3 and e2e in CI, deterministic tests instead of loosened timings |
| Housekeeping (R2) | Dead code and broken spike targets removed, test files named by feature, this roadmap and `ci/KNOWN_ISSUES.md` brought up to date |
| Writer (R3-R5) | An `Llm` seam with Claude behind it, one place for prompts and scripts, `main.rs` split into commands |
| Player (R6-R9) | Smaller modules, the studio and views split, the airing state as one state machine |
| Voice and config (R10, R11) | The jingle library rendered in Rust (no Python in the product), one atomic-write helper per crate |
| Local LLM (L0-L4) | The writer on a local model (mistral.rs, Qwen3-4B) with Claude and the templates as fallbacks; the default from L4 on, after an eval and a blind A/B |

## Next: the Writer desk

A Writer tab in the TUI that makes writing jingles easy, from sources or by hand:

1. **Inbox:** every story worth a jingle with its score, age and whether it was already used or aired
   (the writer side is in master: `radio-writer sources`; the TUI tab is next).
2. **Drafts:** tick stories and press `w`; the writer's LLM (the local model by default) writes a draft that is
   never voiced until you send it.
3. **Editor:** a real editor with a live "~23 s of 20 s" length gauge and a polish (ask) line
   ("shorter", "more 1930s", "add the author").
4. **Send to air:** pick a break on the timeline; a new version replaces the old one once it is voiced.
5. **Versions:** compare, regenerate with a note, restore.

## Later

- **A second voice:** an original 1930s lady announcer, chosen in a blind vote, and jingles that mix
  both voices (alternating, by kind, and two-voice dialogues).
- **News policy:** how often news airs, how missed jingles fold into the next one.
- **More sources:** the company blog, more calendars, daily and weekly retrospectives on air.
- **Automatic mode:** a station that schedules its own jingles (today only merge news airs by itself;
  everything else waits for a person).
- **Smoother edges:** the next episode fading in after a between-tracks jingle, refreshing "twenty
  minutes ago" when a jingle airs later than it was written.
