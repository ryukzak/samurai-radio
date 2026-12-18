# Samurai Radio roadmap

What is on the air, what is being finished, and what comes next. For how the project got here, see
[HISTORY.md](HISTORY.md).

## On the air (in master)

- **Station:** `make station` plays Music For Programming, rebuilds itself on every merge into master,
  restarts without losing its place and airs the merge news about a minute later.
- **Studio TUI (170 × 60):** timeline with what played and what is next, jingle studio, workers' state,
  log, settings tabs, mouse support.
- **Writer:** news from local git across the configured repos (`[[writer.repos]]`), jingle kinds
  (routine, news, breaking, retro), names and "when" words in every story, repo and CI weather, Claude
  polish of hand-written drafts, a labelled template fallback when Claude is not available.
- **Voice:** an original 1930s announcer rendered locally (Qwen3-TTS on Candle/Metal), Russian and
  Spanish phrases, a sting per kind, automatic voicing of every new script.
- **Sound:** the radio break-in (static rises, music dips, voice cuts in), jingles a little louder than
  the music, live or baked AM sound.
- **Settings:** one `~/.samurai-radio/config.toml`, self-documented, reloaded every second.
- **Tooling:** contracts and validator, CI on GitHub Actions, an end-to-end test of
  merge → news on air, release scripts and a Homebrew formula (not published yet).

## Being finished now

| Item | What it gives |
| --- | --- |
| Stabilization pass | Bug hunt over master by area (TUI, airing, station, writer, tests/CI), fixes with regression tests |
| Music-stop hotfix | Preparing a jingle at the current position never stops the music; it airs once voiced |
| Rolling headline | One position line in NOW; while a jingle airs, its headline scrolls there |
| Small TUI fixes | Volume slider with drag, double-click a timeline row to play it, visible voicing queue |
| Timeline controls (P3d) | Generate, regenerate and move jingles right in the timeline; played-jingle marks; jingle times |

## Ready, waiting for the freeze to end

| Item | What it gives |
| --- | --- |
| Headlines | A short headline for every jingle (for the rolling line) |
| Calendar reminders | A reminder jingle 5 minutes before events from the work calendar only; private titles hidden |
| News inbox | All sources in one list: merges across repos, GitHub PRs and releases, CI red and green |
| Release 0.0.1 | `scripts/release.sh 0.0.1`, then the Homebrew tap formula points at it |

## Next: the Writer desk

A Writer tab in the TUI that makes writing jingles easy, from sources or by hand:

1. **Inbox:** every story worth a jingle with its score, age and whether it was already used or aired.
2. **Drafts:** tick stories and press `w`; Claude writes a draft that is never voiced until you send it.
3. **Editor:** a real editor with a live "~23 s of 20 s" length gauge and an "ask Claude" line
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
