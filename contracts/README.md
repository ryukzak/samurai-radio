# Contracts v1

- `script.v1.schema.json` — writer → voice, `scripts/<id>.script.json`
- `segment.v1.schema.json` — voice → player, `segments/<id>.segment.json` + `segments/<audio>`
- `aired.v1.schema.json` — player → writer, `aired/<id>.aired.json`

`fixtures/` holds samples for standalone tests. `fx-004-expired` has `expires_at` in the past and
must never air. Fixture audio is placeholder macOS `say` output, not the station voice.

Validate: `python3 contracts/validate.py [DIR ...]` (needs `jsonschema`).
A contract change needs the user's approval and bumps `v`.

Reserved, not contracts: `state/` holds each track's private state (`state/player.json`, `state/player-schedule.json`, `state/writer/`); `cache/` likewise. A track writes only its own entries there.

## Jingle kinds (v1, additive)

| kind | What it is | `routine` / `covers` | Typical priority | Typical sting | When it airs |
|---|---|---|---|---|---|
| `routine` | Station furniture | `routine`: intro, closing, station_id, weather (repo + CI weather), time_check, reminder (+ `event`: a calendar event about to start) | 20 | chime | Fixed moments: intro at start, closing at the end of the day, station id and time checks now and then, weather a few times a day |
| `news` | One or a few fresh items | | 50 | chime | Between tracks, within the gap and hourly cap |
| `breaking` | Urgent news | | 90 | flash | First; may skip the minimum gap (player setting) |
| `retro` | A look back at a day or week | `covers`: from, to, label | 30 | chime | End of day / end of week |

Older values stay valid in v1 and mean: `roundup` and `aside` = `news`, `station_id` = `routine` with
`routine: station_id`. Readers must accept all seven values; writers should emit the four new ones
once the readers on master accept them.

## Settings (v1)

All settings live in ONE file: `$RADIO_HOME/config.toml`, with one table per track:

```toml
[player]          # keys from `radio-player settings --schema`
hiss = 0.55

[writer]          # keys from `radio-writer settings --schema`
languages = "ru,es"

# The repos the news comes from: one entry per repo. `github` gives GitHub news (merged PRs, releases,
# first contributions); `paths` (one folder or a list, globs allowed: a repo often has several clones and worktrees) gives local git news (worktrees, branches, commits, merges). Either or both.
[[writer.repos]]
github = "HealthSamurai/sansara"
paths = ["~/src/sansara", "~/src/sansara-*"]   # every local clone; globs allowed

[[writer.repos]]
github = "atomic-ehr/codegen"

[[writer.repos]]
github = "ryukzak/samurai-radio"
paths = ["~/src/samurai-radio", "~/src/samurai-radio-wt/*"]

[writer.sources]  # the rest of the old top-level writer.toml: orgs to watch for new repos, events, filters, blog
orgs = ["HealthSamurai"]

[voice]           # keys from `radio-voice settings --schema`
speed = 1.05
```

```

- Each track prints a descriptor with `<binary> settings --schema` (`settings.v1.schema.json`); the TUI
  draws a generic form from it. A key that is absent means the track's default.
- The file is meant to be edited by hand too (any editor). Writers (the TUI, `radio-writer setup`) change only
  their own keys, keep comments, key order and the other tables (format-preserving edit), and save with
  tmp + rename.
- Every running program re-reads `config.toml` once a second (mtime/size check) and applies changed values
  without a restart. A file that does not parse, or a value of the wrong type or out of range, is reported
  (TUI log / worker status) and the last good values stay in force; unknown keys are ignored with a warning.
- Self-documenting by default: every key in the file has a comment above it, made from the track's
  descriptor: `# <label>: <help> (<range/choices>, default <default>)`. When the file is created (or
  migrated), each table lists every setting of that track: changed ones as live lines, the rest as
  commented-out defaults (`# speed = 1.05`), each with its comment. When the TUI sets a key that has no
  comment yet, it adds one; it never rewrites a comment the user edited.
- Migration: when `config.toml` does not exist, the first program to start creates it from the old
  `config/<track>.toml` files and the top-level `writer.toml`: its `github.repos` and the old `[writer] repos` paths become `[[writer.repos]]` entries (a local folder whose `origin` remote is on GitHub is joined with that repo's entry), the other tables go under `[writer.sources]`, then renames those to
  `*.migrated`. Fixture: `fixtures/settings/voice.settings.json`, `fixtures/config/config.toml`.

Live radio effect: a segment may set `"effect": "am_1930s"`, meaning its audio is dry speech and the
player applies the 1930s radio chain live (mpv lavfi), using the "Radio sound" group of `[player]` in `config.toml`
(hiss, crackle, hum, band, saturation, echo, wow/flutter). Changes are heard immediately.

## Live station: restart on merge (G3)

- `make station` runs a supervisor around the player TUI. It watches `master`; when it moves, it builds the
  three crates in the background (the music keeps playing), then asks the player to restart.
- Restart request: the supervisor writes `$RADIO_HOME/control/restart.json`
  (`{"v":1,"reason":"merge","commit":"<sha>","requested_at":"<date-time>"}`, tmp + rename). The player checks
  for it every second, saves its state (episode and position), fades out, deletes the file and exits with
  code 75. The supervisor starts the new build; the player resumes where it stopped and fades in.
- Merge news: the supervisor keeps `$RADIO_HOME/state/station.json` (`last_commit`, `last_start`). On every
  start where `master` moved since `last_commit`, it asks the writer for news about the merges in between
  (`radio-writer git-news --since-commit <last_commit> --air-asap`), and the voice renders them as usual.
  Scripts and segments with `"air_asap": true` air as soon as they are voiced, even in manual mode.
  This is the one automatic airing in manual mode, approved by the user.

## Jingle library (on demand)

`segments/library/<id>.segment.json` (+ its audio beside it) are predefined jingles. They never air
automatically: the player lists them in its Jingles panel and airs one only when the user picks it.
Same segment v1 format; `expires_at` far in the future.

## Worker status (v1)

Each background worker (writer watch, voice watch) rewrites `$RADIO_HOME/status/<track>.status.json`
(`status.v1.schema.json`) at least every 30 s; the TUI's Station panel reads them. Older than 90 s = stale.
