# Writer track: checkpoint T3 "Jingle kinds in the writer"

Branch `track/writer`, merged with master at `297a327` (contracts: jingle kinds). The writer now writes
the four new kinds from contracts/README.md "Jingle kinds (v1, additive)": `routine` (with
`routine`), `news`, `breaking` and `retro` (with `covers`). It no longer writes `roundup` or
`station_id`. Nothing runs by itself: every new jingle is a manual command. The watch worker
still starts only by hand.

## Try it

```
cd writer && make demo-t3            # one jingle of every kind from the main repo, words by claude, real Open-Meteo weather
cd writer && make demo-t3-offline    # same with template words (no claude; weather still asks Open-Meteo)
```

The demo uses a throwaway `RADIO_HOME`. The weather defaults to Barcelona; to change it, set
`WEATHER_CITY=… WEATHER_LAT=… WEATHER_LON=…`.

## What was built

- **`radio-writer routine <intro|closing|station-id|time-check|weather> --out-dir DIR`** (`src/routine.rs`)
  writes kind `routine` with `routine` set to `intro`, `closing`, `station_id`, `time_check` or `weather`.
  The flags are the same as the other commands: `--offline`, `--languages`, `--phrase-chance`,
  plus `--now` (RFC 3339).
  - `intro` is the same text as before, now `routine/intro`. It keeps the id `station-intro` (the
    watch worker looks for that id) and priority 100, so it still opens the programme.
    `radio-writer intro` still works, because the player's studio calls it.
  - `closing` is the end-of-day sign-off. Its farewells follow the local part of the day. Evening
    (18:00 to 04:59): "Good night, ladies and gentlemen!" + "Спокойной ночи, друзья!" +
    "¡Buenas noches, amigos!". Afternoon: "Хорошего вечера, друзья!" / "¡Buenas tardes, amigos!".
    Morning: "Хорошего дня, друзья!" / "¡Que tengan un buen día!". Claude must copy these phrases
    exactly; if it doesn't, the template is used instead (same rule as the intro greetings).
  - `station-id` is a short ident (~6 s) that must contain "Samurai Radio".
  - `time-check`: "It's three o'clock at Health Samurai …". It uses the local time to the nearest
    five minutes and says it the old way ("half past three", "a quarter to four", "twelve noon",
    "midnight"). The words for the time must appear exactly. It expires after 20 minutes.
  - `weather` asks Open-Meteo for today: one GET, free, no key, 15 s timeout. It uses the settings
    `weather_city`, `weather_lat` and `weather_lon`. If lat or lon is empty or invalid, it prints
    "weather is not configured …", writes nothing and **exits 3**. Tests read a saved real reply
    from `tests/data/weather/open-meteo-barcelona.json` through a hidden `--weather-json FILE`
    flag, so they never touch the network. Claude must keep the city name exactly. It expires
    after 6 hours.
  - Ids are `routine-<what>-<local stamp>`: one per day for closing, one per hour for weather, one
    per minute for the rest. Priority is 20 (the contract's typical value). Source type is `station`.
- **news / breaking** (`src/news.rs`): a git event becomes `breaking` (priority 90) when its score is
  at least the new setting `breaking_score` (default 85). Otherwise it becomes `news` (priority 50).
  Before this, priority was simply the score. Roundups of small events are `news` / 50 and keep
  their `git-roundup-<hash>` id.
  To make releases breaking at the default threshold, tags now score 88 instead of 75. Merges
  score 90 or more, minus 1 per day of age, so a merge older than about a week becomes plain news.
  The watch worker passes the setting through, so it writes the same kinds.
- **`radio-writer retro --period day|week [--repo .] [--now T] --out-dir DIR`** (`src/retro.rs`)
  writes one `retro` script: priority 30, target 30 s, with
  `covers {from: local midnight (day) or Monday midnight (week), to: now, label: "today" | "this week"}`.
  It summarises the period:
  - counts by kind: merges, releases, commits on every branch, new branches, workbenches
  - up to four highlights: what each merge brought, which releases were marked
  - the people who committed, most commits first, with bots left out
  Claude writes the words, with the template as fallback. A team-language phrase is added at the
  usual `phrase_chance`, seeded by the id. A quiet period still gets a retro ("A quiet day in the
  Samurai workshop …").
  Ids are `retro-day-YYYYMMDD` and `retro-week-YYYY-wNN`. `created_at` is the real time, so a
  retro for a past `--now` does not expire before it airs. `sources` holds the summary plus the
  titles of the highlighted events.
- **Git reading change** (`src/gitlog.rs`): events are now cut off at `now` (`--until` on every log;
  branch, tag and worktree times must be ≤ now), so a retro for a past day doesn't count later
  work. New `Repo::authors(since, until)`.
- **Settings descriptor**: 20 keys, up from 14. The new ones:

  | Key | Type | Default | Notes |
  |---|---|---|---|
  | `breaking_score` | number 0–101 | 85 | 101 = never breaking |
  | `weather_city` | text | | |
  | `weather_lat` | text | empty | empty = not configured |
  | `weather_lon` | text | empty | empty = not configured |
  | `retro_daily_at` | text HH:MM | 17:30 | |
  | `retro_weekly_day` | choice mon..sun | fri | |

  The two `retro_*` keys are stored and validated only. Their help text says to run the command
  by hand, because there is no automation yet.

## How it was tested (real output)

`make test`, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` all pass.
The tests are offline: claude is pointed at a missing binary and there is no network.

New tests:
- `tests/t3.rs`
  - Every routine through the CLI at a fixed `--now 2026-12-18T21:00:00Z` with `TZ=UTC`: kind,
    `routine` value, id and priority; the evening closing in en/ru/es; "It's nine o'clock at
    Health Samurai"; `intro` still works.
  - Closing per part of the day, and English-only.
  - Weather: exit 3 and nothing written when the coordinates are missing or only half set. From
    the saved reply: "in Barcelona, a few clouds, 13 degrees Celsius, … high of 13 … low of 10".
  - Retro day and week on a throwaway repo with fixed dates and four authors plus a bot. A commit
    after `--now` and the bot are not counted. Checked: exact counts, highlights, people,
    `covers`, ids, the phrase at chance 1, and the quiet day.
- `tests/git_news.rs`: kinds and priorities follow `breaking_score` (merge/tag → breaking/90,
  the rest → news/50; at 101 everything is news; roundup → news/50). The schema check now
  allows `routine` and `covers`.
- Unit tests: spoken times, degrees and WMO codes, retro counts, week starts on Monday, the T3
  settings keys (clamping, bad values keep their defaults), and the farewells passing the phrase
  checker.

`contracts/validate.py` on the outputs: `target/test-t3/{routine,weather,retro}` (8 files, 0 errors);
`target/test-news` (intro + git-news + retro week, 5 files, 0 errors); `target/test-watch` (17, 0 errors).

Offline test output for the fixed-date repo (retro day at `--now 2026-12-18T17:30:00Z`, phrase chance 1):

```
--- retro-day-20261218 (retro, ~30.0 s) ---
And now, a look back at today on Samurai Radio! In the Samurai workshop: one merge into the main line, one release, three commits, and one new branch. ... The headlines: the voice track came in with announcer voice on Metal and version 0 point 2 point 0 was released. ... At the workbench: Carol Cruz and Alice Anders. A fine day's work! Back to the music.

Вперёд, команда!

--- routine-weather-20261218-14 (routine, ~12.0 s) ---
And now, the weather in Barcelona: a few clouds, 13 degrees Celsius, with a high of 13 degrees and a low of 10 degrees today. ... That's the weather on Samurai Radio. Back to the music!
```

### `make demo-t3`, real claude and real Open-Meteo, on this repo, 2026-12-18 14:35 CET

The demo wrote 9 scripts. Below is the summary and 8 of the scripts; the second breaking merge is
left out for length.

```
9 files checked, 0 errors

ID                                 KIND      ROUTINE     PRIORITY
station-intro                      routine   intro       100
routine-closing-20261218           routine   closing     20
routine-station-id-20261218-1435   routine   station_id  20
routine-time-check-20261218-1435   routine   time_check  20
routine-weather-20261218-14        routine   weather     20
git-merge-1092ba4a641c8554         breaking              90
git-merge-b41513fc1284095e         breaking              90
retro-day-20261218                 retro     today       30
retro-week-2026-w51                retro     this week   30

--- station-intro (routine, ~12.0 s) ---
Good afternoon, ladies and gentlemen! Добрый день, друзья! ¡Buenas tardes, amigos! This is Samurai Radio... bringing you the latest news straight from the Samurai workshop, where this very station is being built. Stay tuned!

--- routine-closing-20261218 (routine, ~14.0 s) ---
Good evening to you, ladies and gentlemen! Our heartfelt thanks for listening... the Samurai workshop is closing its doors for the day. Хорошего вечера, друзья! ¡Buenas tardes, amigos! This is Samurai Radio, signing off.

--- routine-station-id-20261218-1435 (routine, ~6.0 s) ---
This is Samurai Radio... broadcasting to you from the Health Samurai workshop!

--- routine-time-check-20261218-1435 (routine, ~6.0 s) ---
Ladies and gentlemen, it's twenty-five to three at Health Samurai... back to the music!

--- routine-weather-20261218-14 (routine, ~12.0 s) ---
Flash, ladies and gentlemen... Barcelona reports a few clouds and 13 degrees Celsius, with a high of 13 and a low of 10 today. And now... back to the music!

--- git-merge-1092ba4a641c8554 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... the player track joined the main line two hours ago, twelve changes strong! Our radio now plays, keeps a playlist, skips ahead on command, and picks up right where you left off. And now... back to the music!

--- retro-day-20261218 (retro, ~30.0 s) ---
And now, a look back at today in the Samurai workshop! Thirteen merges, one hundred thirty-one commits, five new branches and five new workbenches... a busy day indeed! Flash... the player now sports a brand new settings screen, a live radio effect, and a gentle fade when you pause. And the release crew delivered a proper install, with a Homebrew formula to boot. Our thanks to Aleksandr Penskoi! And now... back to the music.

--- retro-week-2026-w51 (retro, ~30.0 s) ---
And now, a look back at this week in the Samurai workshop! Thirteen merges, one hundred thirty-one commits, five new branches and five new workbenches... busy hands indeed. The player can now seek, keep a playlist and pick up where you left off, and a fresh new screen brings a timeline and a jingle studio. Our hearty thanks to Aleksandr Penskoi. And now, ladies and gentlemen... back to the music!
```

The repo's first commit is from today (2026-12-18 11:24 CET), so the day and week retros count the
same events. Both merges in the demo are breaking because they are a few hours old. `news`
shows up for roundups and for older merges (see the tests).

## Decisions needed

1. **Merge order.** The player and voice on master may not accept `routine`, `news` and `retro`
   yet. For example, the player's `jingles.rs` KINDS still lists only the four old kinds. Merge
   them first, or together with this.
2. **Intro priority 100**, not the contract's typical 20 for routine, so it still airs before
   queued news. Keep it, or let the player's schedule place the intro?
3. **Tags now score 88** (was 75), so releases are breaking at the default threshold, as the task
   asked. The help text for `min_score` says so too.
4. **Units:** the weather is in Celsius, said as "13 degrees Celsius". Add Fahrenheit for the
   period flavour?
5. **Automation** (`retro_daily_at`, `retro_weekly_day`, closing at end of day, time checks on the
   hour, weather a few times a day) is not built. It is manual first, as planned. Should it go in
   the watch worker, or in the player's scheduler, which would call these commands?
