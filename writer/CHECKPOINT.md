# Writer track: checkpoint T3b "One config.toml, live" (writer part) + "Weather in the repos"

Branch `track/writer`, merged with master at `6f3df9b`. Code commit `6932d1f`. Only `writer/` changed.
The writer now reads `$RADIO_HOME/config.toml` (contracts/README.md "Settings (v1)") instead of
`writer.toml` and `config/writer.toml`. The weather report is now about the repos, not the sky.

## Try it

```
cd writer && make demo-t3b             # migration, live reload, the repo weather (claude words, real gh)
cd writer && make demo-t3b OFFLINE=1   # same with template words (gh is still asked for CI)
```

The demo uses a throwaway `RADIO_HOME`. It never touches `~/.samurai-radio` or the repo.

## ACTION NEEDED: your config.toml has a typo on line 1

`~/.samurai-radio/config.toml` starts with a stray `r` before the first `#`
(`r# Samurai Radio settings: ...`). Because of it, the file does not parse:

```
$ radio-writer --home ~/.samurai-radio config
~/.samurai-radio/config.toml: config.toml does not parse: line 1, column 2: expected `.`, `=`
```

Delete that `r`. I did not change your file. With the `r` removed (I checked a scratch copy), the
writer reads it with one warning:

```
warning: writer.sources.filters.excluded_allow_bot_releases: unknown key, ignored
repos (4):
  HealthSamurai/sansara        GitHub news, CI weather + local git news (12 clones)
  atomic-ehr/codegen           GitHub news, CI weather + local git news (1 clone)
  ryukzak/wtf                  GitHub news, CI weather + local git news (1 clone)
  ryukzak/samurai-radio        GitHub news, CI weather + local git news (9 clones)
sources: orgs [HealthSamurai], blog on
weather window 6 h, languages ru,es
```

`excluded_allow_bot_releases = true` looks like two lines that got merged: `excluded_repos = []` and
`allow_bot_releases = true`. Both are defaults, so you can delete the line or split it.

## What was built

### config.toml: reading (`src/cfgfile.rs`, `src/settings.rs`)

- **`[writer]`** holds the flat settings from the descriptor.
  - A missing key means the default.
  - An unknown key gives a warning, and so do old `weather_*` keys.
  - A wrong type, an out-of-range value or bad TOML is an error. The program keeps its last good
    values and reports the line and column, e.g.
    `config.toml does not parse: line 1, column 2: …`.
  - The range check uses the worker's hard limits, which are wider than the TUI form. For
    example, `interval_seconds` accepts 1 to 86400, because the tests use 1 s.
- **`[[writer.repos]]`** lists the repos, each with an optional `github = "owner/name"` and an
  optional `paths`.
  - `paths` is one folder or a list. `~` and globs are expanded. A glob only matches git
    checkouts, so `~/src/sansara-*` skips a `sansara-notes` folder.
  - Clones are de-duplicated by their real path. The same commit seen in several clones counts
    once (by event id for news, by hash for the weather).
  - `github` feeds the GitHub collectors (`collect`, `preview`, `dump-fixtures`) and the CI
    weather. `paths` feeds local git news (`watch`) and the weather's commit counts.
  - The old `[writer] repos = "a, b"` still works, with a warning.
- **`[writer.sources.*]`** replaces the old top-level writer.toml: `github`, `events`, `filters`,
  `blog` and `collect`. Unknown keys give warnings. `[writer.sources.github] repos` still works,
  with a warning.
- **`radio-writer config`** is new. It prints the file's status and its warnings. For each repo it
  shows the paths, every clone the paths expand to (`git` or `NOT A GIT REPO`, plus its origin)
  and the news it gives.

### Live reload

- `ConfigWatch` checks the file's mtime and size at most once a second. The watch worker applies
  every change live.
- A bad edit puts this at the front of the worker's status:
  `config.toml: <error> (keeping the last good settings); …`. It also goes to the worker log.
  Fixing the file clears it.
- One-shot commands read the file once at start.

### Migration

The first writer command that finds no config.toml creates one from `writer.toml` and
`config/writer.toml`:

- The header comment is the one from the contract fixture.
- `[writer]` lists every setting, each under its descriptor comment:
  `# <label>: <help> (<range>, default <d>).` Changed values are live lines. The rest are
  commented-out defaults. Old values that are invalid are dropped.
- `github.repos` and the old paths become `[[writer.repos]]`. A path joins a repo's entry when its
  `origin` remote points at that repo. Otherwise it gets its own paths-only entry.
- The other tables go under `[writer.sources]`.
- `[player]` and `[voice]` are copied as they are from `config/player.toml` and
  `config/voice.toml`, under the comment "radio-<track> owns this table". Those two files are left
  in place.
- The writer's old files are renamed to `*.migrated`.

Safety rules:

- **Race-safe:** the finished file is hard-linked into place, which fails if the file already
  exists, so the first program wins and the others just read its file. A test starts 8 threads at
  once, 5 times, and checks for exactly one creator and no leftover tmp files.
- **An existing config.toml is never rewritten.** If it has no `[writer]` table (another program
  created it) and the old writer files still exist, the writer section is appended once. Your
  real file has `[writer]`, so nothing happens to it and your old files stay where they are.

### Writing (`radio-writer setup`)

- The wizard now saves `[writer.sources.*]` and `[[writer.repos]]` with toml_edit:
  - only keys that changed are written
  - comments, key order and the other tables stay as they were
  - repo entries that are still listed keep their tables and comments
  - saved with tmp + rename, and only if nobody changed the file in the meantime
- After you pick repos, it scans `~/src` two levels deep (`--src-dir`, `--no-local`) for checkouts
  whose origin is one of them, and offers the new ones (all checked; `--yes` takes them all).
- If you deselect a GitHub repo that has local paths, its paths stay as a paths-only entry.

### Weather in the repos (`src/weather.rs`, `radio-writer routine weather`)

Open-Meteo is gone: the network code, the recorded reply, and the `weather_city`, `weather_lat`
and `weather_lon` settings. The new setting is `weather_window_hours` (default 6, range 1 to 48).
`--window-hours` overrides it.

Data per repo, over the window:

- **CI** (`gh run list`): all green is sunny. A workflow whose latest run on a branch is red is a
  storm. Flaky runs (one commit both red and green, or green only on a re-run) are scattered
  showers, and so are red runs that cleared up.
- **Pull requests** (`gh pr list --state all`): merged PRs mean the pressure is rising. Five or
  more open PRs is a front moving in.
- **Local git** (every clone, `git log --all`, collapsed by hash): commits are the wind (a light
  breeze, a gentle breeze, a stiff wind, a gale). Reverts and merge conflicts are lightning.
- A repo with none of these is calm seas in its harbour.
- A local merge "Merge pull request #41 …" and GitHub's PR #41 count as one merged PR.

How it runs:

- Without `gh`, or for a repo `gh` cannot see, the report says "no CI reports" and goes on.
- With no repos configured, the command uses the git repo it runs in. With none, it exits 3.
- Claude writes the words, with the template as fallback. Every repo name must appear verbatim.
- The script is `routine/weather`, priority 20, id `routine-weather-YYYYMMDD-HH`, and expires
  after 3 h. There is one `sources` entry per repo: `github` when gh data was used, else `git`.
- Repos are ordered storms first, calm last. Calm repos share one sentence.

### T3 verifier minors

- **Retro labels.** A retro for a past `--now` day now has `covers.label` "on Friday" and is
  spoken as "a look back at Friday". Weeks are "this week", "last week" or "the week of
  November 30".
- **No empty summary.** A quiet retro's source title is "… summary: a quiet period, no commits",
  never "summary: ".
- **No "Flash" in routine or retro.** Every routine and retro prompt now ends with "Do not open
  with "Flash" or "This just in": this is not news." If claude still opens with "Flash!", it is
  removed and the next word is capitalised (`news::no_flash`). "Flashing lights …" is left alone.

## How it was tested (real output)

`make test`: all 91 tests pass (lib 39; t3b 9; watch 6; t3 3; git_news 5; llm 2; offline 18;
preview 9), and contracts/validate.py finds 0 errors in every output dir.
`ci/run.sh writer`: fmt, clippy -D warnings, build, test, cargo-deny: PASS. `ci/run.sh shell`
and `ci/run.sh hygiene` also pass. The new dependencies are `toml_edit` 0.22 (already in the lock
through `toml`) and `glob` 0.3.

New tests in `tests/t3b.rs`, offline: no claude, no gh, no network.

- **Migration from fixture files** (writer.toml + config/writer.toml with a bad `phrase_chance`
  + player/voice). Checks:
  - every descriptor key is in the file, under a comment that starts with its label and contains
    "default"
  - exactly `max_per_hour` and `languages` are live, and the bad value is not carried over
  - a clone with origin `git@github.com:HealthSamurai/hyper-fhir-studio.git` joined its entry
  - the other folder became a paths-only entry
  - the sources moved, and `[player]`/`[voice]` were copied
  - `*.migrated` renames happened, and a second run changes nothing
- **Concurrency:** 8 threads × 5 rounds, exactly one creator. An existing file stays byte for
  byte the same. A player-made file without `[writer]` gets the section appended, once. A fresh
  home gets a file of commented defaults.
- **Reload:**
  - an in-place same-size write and a rename are both picked up in ≤ 1.3 s
  - four bad edits (wrong type, out of range, broken TOML, bad `github`) each keep the old
    values and give a "keeping the last good settings" note
  - fixing the file applies it, and an unknown key is only a warning
- **Wizard save** on the contract fixture: a clone under `src/` is found by its origin and offered
  for `atomic-ehr/codegen`. Checks:
  - orgs, blog and the repos are written
  - `[player]` and `[voice]` are byte-identical
  - the hand-written comments, including the trailing `# every local clone; globs allowed`, are
    still there
  - a repo that is no longer chosen keeps its paths
  - saving again reports 0 changes
- **Repo weather** from recorded `gh` JSON (`tests/data/repo-weather/`) and a git repo built with
  fixed dates. The repo has two clones (one matched by a glob) and a non-repo folder. The test
  checks the whole template text and the sources:

  > And now the weather in the repos! A storm front over codegen: two red builds since eleven
  > o'clock. A front is moving in: six pull requests open. Sunny skies over sansara, eleven green
  > builds and a gentle breeze of commits. Pressure is rising with two merged pull requests.
  > Lightning on the horizon: one revert! Calm seas at the wtf harbour. That's the weather in the
  > repos on Samurai Radio. Back to the music!

  Here the local merge of PR #41 and GitHub's #41 count once (2 merged, not 3), and the 7 commits
  are counted once across the two clones. A 2-hour window turns codegen calm.
- **Exit 3** when there are no repos and no git repo.
- **Watch tests** now write `config.toml` `[writer]` (including the rename reload).
- **The T3 retro test** no longer depends on today's date.

`make demo-t3b` (real claude, real gh, this machine; `$H` = the throwaway home):

```
== 1. migration: an old-style home at $H
created $H/config.toml from the old settings ($H/config/writer.toml -> $H/config/writer.toml.migrated, $H/writer.toml -> $H/writer.toml.migrated)
$H/config.toml: ok
repos (3):
  HealthSamurai/sansara        GitHub news, CI weather
  atomic-ehr/codegen           GitHub news, CI weather
  ryukzak/samurai-radio        GitHub news, CI weather + local git news (1 clone)
    paths: /Users/samurai/src/samurai-radio
      git ~/src/samurai-radio, origin ryukzak/samurai-radio
config.toml, the [writer] part:
  | [writer]
  | # Look back: Events older than this are never news (1 to 30 days, default 2).
  | # since_days = 2
  | ...
  | # Most jingles per hour: Rate limit on news scripts (the station intro does not count). Extra news waits for the next hour (1 to 30, default 6).
  | max_per_hour = 4
  | ...
  | # Repo weather looks back: The weather in the repos (CI, pull requests, commits) covers this many hours: green builds are sunny, red ones storms (1 to 48 h, default 6).
  | # weather_window_hours = 6

== 2. live reload: radio-writer watch (offline words, scan every hour)
  status: idle     watching 1 repo, 37 events today, 0/4 scripts this hour, last scan 1 s ago
  edited in place: max_per_hour = 2
  status: idle     watching 1 repo, 37 events today, 0/2 scripts this hour, last scan 2 s ago
  bad edit: max_per_hour = "lots"
  status: idle     config.toml: writer.max_per_hour: want a number, got string (keeping the last good settings); watching 1 repo, 37 events today, 0/2 scripts this hour, last scan 4 s ago
  fixed: max_per_hour = 3
  status: idle     watching 1 repo, 37 events today, 0/3 scripts this hour, last scan 5 s ago

== 3. the weather in the repos (last 6 h; words: claude)
  samurai-radio      sky: scattered showers, 2 green builds, 3 red builds, 157 commits, 19 merged, 0 pull requests open, 0 opened
  sansara            sky: fair, 0 green builds, 0 red builds, 0 commits, 1 merged, 18 pull requests open, 6 opened
  codegen            sky: calm, 0 green builds, 0 red builds, 0 commits, 2 pull requests open, 0 opened
--- routine-weather-20261218-15 (routine, ~19.0 s) ---
And now the weather in the repos... Over samurai-radio, scattered showers: two green builds, three red, a wind of 157 commits, and 19 merges lifting the pressure. sansara stays fair, with 18 pull requests open, a front moving in. codegen lies calm in harbour. Back to the music!
```

The same run over your real repo list (a scratch copy of your config.toml with the `r` removed;
12 sansara clones and 9 samurai-radio worktrees collapsed), words by claude, valid script:

> And now the weather in the repos... samurai-radio sees scattered showers, two green builds,
> three red, a gale of 157 commits and 19 merges raising pressure. sansara stays fair, one commit,
> one merge, 18 open pull requests rolling in. codegen and wtf... calm seas. Back to the music!

## Decisions needed

1. **Fix line 1 of your config.toml** (see above). Until then every writer command reports the
   parse error and uses the defaults (one-shot commands) or its last good settings (watch).
2. **The player TUI still writes `config/writer.toml`.** The writer no longer reads that file, so
   TUI edits of writer settings have no effect until the player's CFG part lands. That part writes
   `[writer]` in config.toml and needs a repos list editor. `radio-writer config` shows what the
   editor needs per repo; a `--json` form for the TUI would be a small follow-up.
3. **Contract tweak (proposal):** in a migration, each program renames only its own old files and
   copies the others' tables as they are. Today the writer leaves `config/player.toml` and
   `config/voice.toml` in place, because those programs own them. The README says "renames those
   to *.migrated" without saying who renames what.
4. **Descriptor `live` flags** are still `false`, but the watch worker now applies every change
   within a second. Should they become `true`?
5. **Range check:** the file is checked against the worker's hard limits (e.g. interval 1 to 86400
   s), not the TUI form's (10 to 3600). Should the file be held to the form's ranges instead?
6. **Local merge vs GitHub PR as one story** is only done in the weather. The watch worker reads
   local git only, and collect/preview read GitHub only, so no single news pipeline sees both yet.
7. **Nothing runs on a schedule:** the weather (like the other routines) is a manual
   `radio-writer routine weather`. The watch worker does not schedule it.
