# Contracts v1

- `script.v1.schema.json` — writer → voice, `scripts/<id>.script.json`
- `segment.v1.schema.json` — voice → player, `segments/<id>.segment.json` + `segments/<audio>`
- `aired.v1.schema.json` — player → writer, `aired/<id>.aired.json`
- `draft.v1.schema.json` — writer only (writer desk), `drafts/<draft-id>/draft.json` + `drafts/<draft-id>/v<N>.json`
- `inbox.v1.schema.json` — writer only (writer desk), `inbox/items.json` + `inbox/state.json`
- `status.v1.schema.json` — each background worker → TUI, `status/<track>.status.json`
- `settings.v1.schema.json` — `<binary> settings --schema` descriptor
- `restart.v1.schema.json` — station supervisor → player, `control/restart.json`
- `station.v1.schema.json` — station supervisor (player reads), `state/station.json`
- `focus.v1.schema.json` — writer only, `state/focus.json` (the pinned breaking-news repo; see "Breaking news focus")
- `cast.v1.schema.json` — the station's speakers: `config.toml` [station] + [[station.speakers]] (writer, voice and player read; only a human writes)
- `slots.v1.schema.json` — program clock and programs (the RUNDOWN): `config.toml` [schedule] and [[program]] + day file `state/slots-YYYY-MM-DD.json` (writer and player, locked read-modify-write)

`fixtures/` holds samples for standalone tests. `fx-004-expired` has `expires_at` in the past and
must never air. Fixture audio is placeholder macOS `say` output, not the station voice.

Validate: `python3 contracts/validate.py [DIR ...]` (needs `jsonschema`). Self-test of the validator (broken
fixture copies must fail): `python3 contracts/selftest.py`.
A contract change needs the user's approval and bumps `v` (additive changes the user approved keep v1).

## Atomic writes (all tracks)

Every spool, state, control and status file is written to a temporary name in the SAME folder and then
renamed over the final name, so a reader sees the old file or the new one, never half of one. The temporary
name is per process and per write: `<name>.<pid>.<n>.tmp` (`n` a counter inside the process; shell scripts
use `<name>.$$.tmp`). Two writers (two threads, two processes, a TUI and a worker) then never share a tmp
file and never rename each other's half-written bytes. Readers skip every `*.tmp` file. Each crate keeps its
own small helper (no shared crate: tracks never import each other's code).

Reserved, not contracts: `state/` holds each track's private state (`state/player.json`, `state/player-schedule.json`, `state/writer/`); `cache/` likewise. A track writes only its own entries there; `state/station.json`, `state/slots-*.json` and `state/focus.json` are contract files (above).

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

## Writer desk (v1, additive)

Two writer-owned spool folders. Only the writer writes them; the player reads them only through
`radio-writer ... --json`; the voice never reads them.

- `drafts/<draft-id>/` (`draft.v1.schema.json`): `draft.json` (kind, title, langs, target, priority, expires,
  sources, `current` version, `auto`), `v<N>.json` (one immutable version: text, `origin`, `parent`,
  `instruction`, `note`, `fallback_reason`, words, `seconds_est`, `created_at`; `n` matches the file name),
  `working.txt` (autosave text, plain), `drafts/.trash/<draft-id>/` (deleted drafts, purged after
  `trash_days`). Draft ids `d-<MMDD>-<HHMM>-<slug>` (`-2`, `-3` on a clash); never reused. No status field:
  published = a script exists in `scripts/`, voiced = a segment exists, aired = an `aired/` record.
- `inbox/items.json` (`$defs/items_file`): the cache of `radio-writer sources --json` (feeds + items, stable
  item ids such as `ci:OWNER/NAME:run:8812`). `inbox/state.json` (`$defs/state_file`): seen/archived per item
  id; items not listed are new.

Publishing a draft version writes an ordinary `scripts/<draft-id>-v<N>.script.json` with the optional
fields below; the voice copies them into the segment unchanged (the player reads only `segments/`):

| field | meaning |
|---|---|
| `title` | Short human title; never read on air |
| `draft` | `{id, version}`: the draft version it was published from |
| `origin` | `claude`, `template`, `human`, `claude-polish`, `restore`, `auto`, `local`, `local-polish` (see "LLM origin" below) |
| `model` | Optional: the LLM that wrote the text (see "LLM origin" below) |
| `replaces` | Script id of an older version of the same jingle. The old one keeps its breaks until the new segment exists, then the breaks switch. A new version of an already aired jingle airs again at the chosen break |
| `air_hint` | `{mode: next\|at\|after\|pool, at?, after?}`: where the user asked it to air. Absent = pool |

`sources[].type` gains `ci`; `sources[]` gains optional `id` (inbox item id) and `repo`.

Segments also gain optional `created_at` (the script's `created_at`, copied by the voice: when the text was
generated) and `voiced_at` (when the audio was rendered). The player shows the generation time next to a
jingle: relative ("25 min ago") when under 4 hours, the clock time otherwise.

Strict readers (`additionalProperties: false`) reject the new fields, so the voice copy-through and the
player's segment reader must accept them in the same merge as this contract change.
Fixtures: `fixtures/drafts/`, `fixtures/inbox/`, `fixtures/scripts/fx-011-desk-v2.script.json`, and the
matching segment in `fixtures/pending/segments/` (validated, but outside `fixtures/segments/`, so player
tests that count the ready fixtures do not shift). It moves into `fixtures/segments/` in the player
milestone that reads and shows the desk fields (that milestone updates its fixture-count tests in the same
merge).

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

[writer.desk]     # the writer desk (TUI tab 2); all optional. Not yet in fixtures/config/config.toml:
                  # it joins the fixture with W2, when the writer's config parser accepts it.
                  # Layout to confirm with the user: the design said [desk] + refresh_minutes in [sources]
polish_timeout_s = 60   # polish ("ask" line) / draft generation timeout, then the template fallback (draft only)
queue_size = 4          # writer jobs run by the TUI at once; more wait in the queue
autosave_s = 5          # editor autosave to drafts/<id>/working.txt
trash_days = 30         # deleted drafts stay in drafts/.trash this long
refresh_minutes = 10    # background inbox refresh (sources --refresh)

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
- Restart request: the supervisor writes `$RADIO_HOME/control/restart.json` (`restart.v1.schema.json`:
  `{"v":1,"reason":"merge","commit":"<sha>","requested_at":"<date-time>"}`, tmp + rename; `reason` is
  `merge` today and readers accept any string; an unreadable file still counts as a request). The player checks
  for it every second, saves its state (episode and position), fades out, deletes the file and exits with
  code 75. The supervisor starts the new build; the player resumes where it stopped and fades in.
- Merge news: the supervisor keeps `$RADIO_HOME/state/station.json` (`station.v1.schema.json`: `last_commit`,
  `last_start`, and `news_since` while merge news is on its way; `v` optional, the file predates the schema).
  Only the supervisor writes it; the player reads it to show "merge news: writing / voicing". On every
  start where the branch on air (the main checkout's at start, usually `master`) moved since `last_commit`, it asks the writer for news about the merges in between
  (`radio-writer git-news --since-commit <last_commit> --air-asap-if-focus`; an older writer without that
  flag gets `--air-asap`), and the voice renders them as usual. The merges are `air_asap` only when the
  station's repo is the breaking-news focus (below); otherwise they are regular news (no `air_asap`, priority
  50, a `station` source says why). The rebuild and restart on a master move do not depend on the focus.
  Scripts and segments with `"air_asap": true` air as soon as they are voiced (after the current jingle).
  Until manual mode was removed (2026-12-22) this was its one automatic airing, approved by the user; the
  schemas' descriptions still say "even in manual mode".

## Breaking news focus (writer, v1 additive)

Regular news comes from every `[[writer.repos]]` entry (the program clock's news slots). Breaking news
(kind `breaking`, `"air_asap": true`: it breaks in at once) comes only from the FOCUS, the repo the user
works in now. `config.toml` `[writer.breaking]`:

- `mode = "focus"` (default): a pin wins (`radio-writer focus <path>` pins the entry holding that folder;
  `--for 2h` or `pin_hours` make it expire; `radio-writer focus --clear` goes back to auto). Auto: among the
  local clones of the entries (globs expanded, linked worktrees grouped under their entry), the one with the
  newest local git activity (mtime of its git dir's `HEAD`, `index`, `logs/HEAD`, and for a main checkout
  `refs/heads`, `refs/tags`; a worktree by its own git dir; fetches do not count) within
  `focus_window_minutes` (default 30). None active: no focus, nothing breaks in, all news is regular.
- `mode = "station_root"`: the station's own repo (the old behaviour; `$STATION_ROOT`, else the checkout the
  writer binary was built in). `mode = "off"`: nothing breaks in.
- What breaks in: a fresh merge into the focus repo's default branch or a tag (breaking_score), and an inbox
  item hinted `breaking` (a release, a red CI on the default branch) of the focus repo when the desk writes
  it without an explicit kind. The same from any other repo is downgraded to `news` with a `station` source
  "regular news, not breaking: <repo> is not the breaking-news repo; ...". An explicit kind (the desk's
  `--kind`, a slot's kind) is never changed.
- A story that broke in carries its inbox item id in `sources[].id`, so the news slots do not repeat it.
- The pin: `$RADIO_HOME/state/focus.json` (`focus.v1.schema.json`, writer-owned, tmp + rename; `--clear`
  removes it). Other tracks read the focus through `radio-writer focus --json` or the writer status's optional
  `breaking_focus` (`status.v1`: `line` "breaking news: samurai-radio (auto)", `how`
  auto|pinned|station_root|none|off, `mode`, `repo`, `clone`, `last_activity`, `expires_at`). The player's
  header could show `line`.

Fixtures: `fixtures/state/focus.json`; `fixtures/status/writer.status.json` (`breaking_focus`).

## Jingle library (on demand)

`segments/library/<id>.segment.json` (+ its audio beside it) are predefined jingles. They never air
automatically: the player lists them in its Jingles panel and airs one only when the user picks it.
Same segment v1 format; `expires_at` far in the future.

## Worker status (v1)

Each background worker (writer watch, voice watch) rewrites `$RADIO_HOME/status/<track>.status.json`
(`status.v1.schema.json`) at least every 30 s; the TUI's Station panel reads them. Older than 90 s = stale.

Additive (v1):
- `track` gains `station`: the `make station` supervisor writes `status/station.status.json` (until its
  script switches over it reports as `player`; both are valid).
- `queue_ids` (optional): the script ids waiting for this worker, in the order it will work on them; the first
  is next and `current` is not repeated. The TUI can show "voicing 2nd of 3" from it.
- `last_failure` (optional): `{id, reason, at}` of the worker's most recent failed item, kept until a later
  failure replaces it, so a failure is still visible after the worker goes back to `idle`.

Fixtures: `fixtures/status/voice.status.json`, `writer.status.json` (queue_ids + last_failure),
`station.status.json`; `fixtures/control/restart.json`; `fixtures/state/station.json`.

## LLM origin (v1, additive)

Scripts, segments and draft versions: `origin` gains `local` (written by a local LLM) and `local-polish` (a
human-accepted local-LLM edit), next to `claude` and `claude-polish`. A new optional `model` (string, e.g.
`qwen3-4b`, the default local model, or `claude-sonnet`) names the LLM; set it with the four LLM origins, leave it out otherwise.
Local output must never be labelled `claude`. The voice copies both fields into the segment unchanged.
Strict readers must accept the new values and field in the same merge that starts emitting them. Fixture:
`fixtures/pending/scripts/fx-012-local-news.script.json` + `fixtures/pending/segments/fx-012-local-news.segment.json`
(in `pending/`, so tests that iterate `fixtures/scripts/` or count `fixtures/segments/` do not shift; the
segment reuses the fx-011 placeholder audio).

## Writer LLM backend (`[writer.llm]`, no schema change)

Who writes the words is a writer setting, not a contract: the spool formats are the same whichever
backend wrote a script; only `origin` and `model` (above) say which one did.

- Default: **local**. A local model on this Mac (Qwen3-4B, GGUF on Metal, `qwen3-4b`; get it once with
  `radio-writer models download qwen3-4b`, about 2.5 GB into `$RADIO_HOME/models/llm/`), run in a short-lived
  `radio-writer llm-serve` child process that leaves memory when idle. Its output is `origin: local`
  (`local-polish` for an accepted desk edit) with `model` set, e.g. `qwen3-4b`.
- **claude** is optional: the signed-in Claude Code CLI (`claude -p ... --output-format json`), never a paid
  API. Selectable as the backend, and the default fallback.
- **template** is the offline path: the built-in templates, no model, no network (`--no-llm` in tests and demos).
- Fallback order by default: local, then claude, then the templates. A missing local model counts as a
  failure of that backend, so a fresh install without the model still gets claude, and a machine with
  neither still gets templates. The templates always come last. Every fallback is labelled honestly in
  `origin` (local output is never labelled `claude`).

```toml
[writer.llm]      # all optional; keys from `radio-writer settings --schema` (llm.*)
# backend = "local"        # local (default) | claude | template
# fallback = ["claude"]    # tried in order after the backend fails; the templates come last anyway
# model = ""               # local model name in $RADIO_HOME/models/llm/ or a .gguf path; empty = qwen3-4b
# timeout_secs = 90        # one reply; then the next backend
```

The old `[writer] use_claude = false` still means templates when `backend` is not set.

## Program clock and slots (v1, additive)

`slots.v1.schema.json`. The station runs on a program clock instead of a free timeline: a template of
slots in `config.toml` [schedule], expanded per day into `$RADIO_HOME/state/slots-YYYY-MM-DD.json` (local
date), which the writer fills ahead of time and the player airs. Approved by the user (2026-12-19, "replace
timeline by schedule with slots for jingles"). Design, CLI, TUI and test plan: `docs/rundown-design.md` (Part B; it was `docs/slots-design.md`).

**Config** (`$defs/clock_config`, the [schedule] table; absent = the default clock below):

```toml
[schedule]
enabled = true                  # false: no clock slots (one-offs still work)
hours = "09:00-18:00"           # hourly entries only inside these local hours
days = ["mon", "tue", "wed", "thu", "fri"]
lead_minutes = 45               # the writer fills slots due within this many minutes
news_min_gap_minutes = 10       # news >= 10 min apart (breaking and air-now exempt)
news_max_per_hour = 3           # news <= 3 in any 60 min (breaking and air-now exempt)

[[schedule.clock]]              # at = "MM": hourly; at = "HH:MM": daily (replaces an hourly entry at that minute)
at = "00"                       # kind: routine | news | breaking | retro; routine required iff kind = routine
kind = "routine"                # hardness: soft (default) | hard
routine = "time_check"          # window_minutes: soft slots air at the first track end in [at, at + window]
window_minutes = 10             # policy: always | if_news | if_due (default: if_news for news, else always)
# ... :15 news (if_news), :30 routine weather (if_due), :45 news (if_news), 17:30 retro "end of day"
```

**Day file** (`$defs/day_file`): `{v: 1, date, tz, rev, clock_hash, slots: [...]}`, slots sorted by `at`.
A slot: `id` (stable, `YYYYMMDD-HHMM-<kind>[-<routine>]`, one-offs `...-<origin>-<key>`; moving a slot
changes `at`, never `id`), `at` (UTC), `kind`, `routine?`, `hardness` (soft | hard), `window_minutes?`,
`policy?`, `origin` (clock | reminder | merge | breaking | user | migrated), `label?`, `state` (empty |
planned | writing | voicing | ready | aired | skipped | missed), `script_id?`, `segment_id?`, `headline?`,
`brief?` (the user's instruction to the writer), `locked`, `reason?` (required when skipped or missed),
`note?`, `source_ids[]` (inbox item ids it covers), `event_uid?`, `anchor?` (user slots tied to a track
boundary), `updated_at?`, `aired_at?`.

**Soft and hard.** Soft (all clock slots): airs between tracks, at the first track end inside
`[at, at + window_minutes]`; never cuts a song; window passed = `missed` (`late`). Hard (calendar reminders,
breaking news, merge news): airs at `at`, breaking in over the music, like today's timed rows.

**Who writes what.** Both programs write the same file, so every write is a locked read-modify-write:
take `flock(LOCK_EX)` on `slots-YYYY-MM-DD.json.lock` (same folder), re-read the file, change only your own
fields of the slots you mean, bump `rev`, set the slot's `updated_at`, write `<name>.<pid>.<n>.tmp` + rename,
unlock. The lock is never held across an LLM call or audio rendering (milliseconds only). Readers do not
lock. The voice does not read or write slots: it voices scripts as before.

| | writer (`radio-writer plan`, reminder, watch) | player (TUI / headless) |
|---|---|---|
| create the file / clock slots | yes (same expansion as the player) | yes (same expansion as the writer) |
| one-off slots | `reminder` (calendar), `breaking` (watch) | `merge` (it sees an `air_asap` segment), `user`, `migrated` |
| `state` | empty → planned → writing → voicing (with `script_id`); skipped (`nothing_new`, `nothing_changed`, `news_gap`, `news_cap`, `folded`, `off_hours`) | voicing → ready (with `segment_id`, when the segment whose `script_id` matches appears); ready → aired; → missed (`late`, `expired`); skipped (`user`, `news_gap`, `news_cap`); un-skip (→ empty) |
| `script_id`, `headline`, `source_ids`, `note` | yes, unless `locked` | only for a user edit (then `locked`) |
| `at`, `window_minutes`, `brief`, `locked`, `segment_id` | no | yes (move, edit, lock, pick a jingle) |
| delete a slot | never | only `user` and `migrated` slots (others are skipped instead) |

A `locked` slot is the user's: the writer never changes its `script_id`, `state`, `headline` or
`source_ids` (regenerate is an explicit request from the user, through the player). A writer that finds a
slot changed by someone else while it wrote (state no longer `writing`, or `locked`) discards its result.

**Expansion.** The first program that needs a day's file creates it from the clock (same input, same ids,
so a race only makes identical files). `clock_hash` records the [schedule] table used; when it changes,
the next writer adds future clock slots that are new, removes future clock slots that left the template
and are still `empty`, and skips (`superseded`) future ones that had work. Past slots never change.

**Scripts for slots.** The writer names them `slot-<slot id>` (`-r2`, `-r3` when regenerated); no new script
or segment fields: the day file's `script_id` and the segment's `script_id` are the link. Scripts may carry
`air_hint {mode: "at", at}` for humans; the player airs from the slot.

**One-off slots** live in the same day file with their own origin: a calendar reminder (`hard`, at the
reminder time, `event_uid`), breaking news (`hard`, at = when it was written), merge news (`hard`, at = when
the player saw the voiced `air_asap` segment + `asap_delay_seconds`), a user slot added in the TUI (soft or
hard, optionally `brief` or a picked `segment_id`).

**Compatibility.** Until the player milestone that reads slots lands, nothing changes: the player keeps
`state/player-schedule.json` and ignores day files, and the writer's `plan` command only writes day files and
scripts (the scripts air like any other jingle). The slots milestone of the player migrates
once: each entry of `player-schedule.json` becomes a `migrated` slot (`locked`, state ready,
`segment_id` = its jingle; `at` = its time; "after this track" and "before episode N" keep it as `anchor`;
a timed entry becomes `hard`), then renames the file `player-schedule.json.migrated`. `player-asap.json` stays
the player's private ledger of merge news already scheduled. `air_mode` (manual | auto, [player]) was the
switch between slots that wait as suggestions (manual) and ready slots that air by themselves (auto); manual
mode was removed from the TUI and `--help` on 2026-12-22, so ready slots air by themselves. Merge news airs as
before.

Fixtures: `fixtures/config/schedule.clock.json` (the default clock as JSON) and `fixtures/config/schedule.toml`
(the same as TOML; checked when Python has `tomllib`/`tomli`), `fixtures/state/slots-2026-12-18.json` (an
excerpt of a day: every state, every origin, a locked edit, a migrated anchor). `validate.py` also checks that
a day file's `date` matches its name, ids are unique and dated that day, and slots are sorted.

## Programs (rundown, v1 additive)

Approved by the user (2026-12-19: "RUNDOWN - nice for me. Let's design presets (2, 4, 6 hour programs, and
working day program)", then: Workday 09:00-18:00 with a quiet lunch, a talk cap of 3-5 min/hour, meetings from
the calendar planned as silence with an announcement 5 minutes before and a "nice to see you again" after).
Additive to `slots.v1.schema.json`; design, generation rules, TUI and test plan: `docs/rundown-design.md` Part A.

**Config**: `[[program]]` tables in `config.toml` (`$defs/program`, `$defs/programs_config`): `name`, `preset`
(focus-2h | half-day-4h | long-6h | workday), `auto`, `start` (now | HH:MM), `length` | `end`, `days`, `mode`,
`sign_on`, `sign_off`, `news_every` (0 | 15 | 30 | 60) or `news_at`, `news_style` (brief | roundup),
`top_of_hour`, `weather_every` or `weather_at`, `tease_at`, `end_with` (none | day_retro | week_retro_fri),
`end_with_at`, `after_end` (music | stop), `talk_cap_min_per_hour` (default 4), `merge_news`, `meetings`
(silence | remind | ignore), `meeting_before_minutes` (5), `meeting_after`, `meeting_fade_seconds`,
`meeting_join_gap_minutes`, `hosts`, `host`, `quiet` ([{from, to, label}]), `[[program.daypart]]` (name, from,
to, quiet, retro_at, + the per-part settings). Times: "HH:MM" local, "+H:MM" from the start, "-H:MM" before
the end. The four presets: `fixtures/config/programs.toml` (= `programs.json`); a user override example:
`fixtures/config/programs.user.toml`.

**Day file**: optional `program` (the one on air: name, preset, started_at, ends_at, stopped_at, started_by,
mode, hash, resolved dayparts) and `blocks[]` (meeting: planned silence, from the calendar, with `event_uid`
and the title only when it may be read; quiet: music only). Slots gain `program`, `daypart`, `block_id`,
`seconds`. Routines gain `sign_on`, `sign_off`, `tease`, `meeting_before`, `meeting_after` (also in script v1
and segment v1); meeting_before / meeting_after are hard `reminder`-origin slots tied to their block, and the
meeting_before keeps the calendar reminder's slot id. Reasons gain `meeting`, `quiet`, `talk_cap`.

**Ownership**: the writer makes meeting blocks and their before/after slots from the calendar and changes only
`upcoming`, unlocked blocks; the player moves blocks upcoming → active → done and applies the user's end now /
extend / cancel (`locked`). Program start / stop: the Programs picker (player); auto start: whoever is first
(same expansion).

**The rest of the running program** (v1 additive): the picker changes today's run only, never config.toml:
`ends_at` (+ / -), `news_every` (0 | 15 | 30 | 60, overriding the news grid of every part) and `host_override`
(a speaker id: hosts = one with that host; or `random`: hosts = random for the rest of the run). The player writes them into the day file's `program`; the writer
plans the clock slots and speakers by them and keeps them when it rewrites `program`. A new run starts without
them.

**Rollout**: today's player rejects unknown day-file fields and reasons, and today's writer drops unknown
fields when it rewrites the file, so the writer and player milestones must accept and keep `program`,
`blocks` and the new slot fields before anything writes them. Nothing writes them until a program is started.
The voice parses the five new routines as unknown (voices the script, does not copy `routine` to the segment)
until it learns them.

Fixtures: `fixtures/state/slots-2027-01-08.json` (a Friday Workday at 14:12 inside a meeting: quiet lunch done,
an active meeting holding a merge news, a hidden-title meeting later, a cancelled one, a talk_cap skip).
`validate.py` also checks: blocks sorted / unique / dated / not ending before they start, `block_id`, `daypart`
and `program` of slots exist in the file, dayparts in order; in config: unique names, at most one `auto`,
`auto` needs an HH:MM start, length or end present, dayparts in order.

## Cast: speakers, duets, hand-offs (v1, additive)

Asked by the user (2026-12-19): "Writer -- should know slots schedule and sex of the speaker. Also -- it will
be nice if speakers will have names and can pass microphone to each other." Design, rules, prompts, TUI and test
plan: `docs/cast-design.md`.

**Config** (`cast.v1.schema.json`, `$defs/station_config`): the `[station]` table of `config.toml`.
`[[station.speakers]]`: `id` (`^[a-z][a-z0-9_-]{0,31}$`), `name` (an ORIGINAL on-air name), `call?` (how the
other host addresses them; default the first word of `name`), `names?` ({ru = "..."}), `voice` (ref NAME:
`voice/ref/station-<NAME>`), `gender` (male | female: pronouns, ru/es grammatical gender), `style?` (persona
notes), `speed?`. Plus `hosts` (one | alternate, when no program is on air; default alternate), `host`, `duets`
(sign_on, sign_off, retro, roundup; default all four), `handoff` (true), `handoff_max_gap_minutes` (20),
`handoff_max_per_hour` (2). No `[station]` table = the default cast:

| id | name | voice | gender | style |
|---|---|---|---|---|
| kenta | Kenta Ikazuchi | C | male | excited, high-energy, a grinning showman |
| kaede | Kaede Yūgure | G | female | warm, husky, dry humor |

Samurai-style stage names on a 1930s-style radio show (original; no real person or character). Russian
forms: Кента Икадзути, Каэдэ Югурэ. The written name keeps the macron (`Yūgure`, shown on screen); every
spoken text (prompts, templates, scripts) spells it plain, `Yugure`, and the voice folds Latin macron vowels
before the TTS as a safety net. Hand-offs may now and then use the playful honorific ("Over to you,
Kaede-san!"); only the built-in hosts get it.

**Old ids** (renamed 2026-12-21): the first default cast was `buster` (Buster Hale) and `viola` (Viola
Brandt). Every reader maps `buster` -> `kenta` and `viola` -> `kaede` wherever an id is read (`[station]
host`, program / daypart `host`, slot `speaker` / `cohost`, script and segment `speaker` / `lines[].speaker`),
unless the cast itself defines a speaker with that id (a user's own `buster` stays theirs). Writers write
only the new ids. `validate.py` accepts both.

**Programs** (slots v1): `hosts` (one | alternate | by_daypart) and `host` existed; `host` is now a speaker id
(pattern), dayparts gain `hosts` (one | alternate, with program `hosts = by_daypart`), the day file's `program`
gains resolved `hosts` and `host`, and its `dayparts[]` gain `hosts`. Later (additive): `hosts = "random"`
(program, daypart and the resolved values): the writer draws each single-voice slot's speaker at random, any
order, seeded by the run (program name + `started_at`), so one run's sequence is fixed and a re-plan never
reshuffles it; pinned speakers and `host_override` win; duets as before.

**Slots** (day file): `speaker?` (who reads it; the lead of a duet), `cohost?` (the second voice of a duet,
needs `speaker`, differs from it), `speaker_pinned?` (the user chose it with `H`; the writer never changes
`speaker`/`cohost`), `handoff_to?` (a later slot id of the same file read by the other host: this slot's script
ends with "over to <call>"). The writer assigns `speaker`/`cohost` (except pinned) and sets `handoff_to`; the
player sets `speaker` + `speaker_pinned` on a swap. A speaker is final once the slot's script is written.

**Scripts and segments**: `speaker?` (id), `voice?` (the ref the writer resolved), `lines?` (2 to 4
`{speaker, text, voice?}`, at least two speakers; segments add `start_seconds`/`end_seconds` per line). With
`lines`, `speaker` = `lines[0].speaker` and `text` (`transcript`) = the line texts joined by `"\n\n"`. The voice
renders each line with its speaker's voice and joins them into one audio file; it copies `speaker`, `voice` and
`lines` (with times) into the segment.

**Rollout**: strict readers reject the new fields. Each reader must accept them in the same merge as it starts
reading them, and nothing writes them before all three readers accept them: the writer (C2) emits `speaker`,
`voice`, `lines` and the slot fields only when the voice (C3) and the player (C4) on master accept them (the
writer's `cast.emit` gate, docs/cast-design.md section 10). The presets in `fixtures/config/programs.toml` keep
`hosts = "one"` until the user decides (docs/cast-design.md D1).

Fixtures: `fixtures/config/cast.toml` (= `cast.json`, plus a by_daypart program),
`fixtures/pending/scripts/fx-013-handoff-news.script.json` (single voice, ends with a hand-off) and
`fx-014-retro-duet.script.json` (four lines), their segments in `fixtures/pending/segments/` (placeholder audio
fx-011), and `fixtures/pending/state/slots-2027-01-11.json` (a Monday Workday by_daypart: a duet sign-on, an
alternating morning, a hand-off from 09:45 to 10:00, a pinned slot, duet retro and sign-off). They live in
`pending/` so tests that count `fixtures/scripts/`, `fixtures/segments/` or `fixtures/state/` do not shift.
`validate.py` also checks: unique speaker ids and names, `host` refs are speakers (the default cast when the
file has no `[station]`), duets need two speakers, daypart `hosts` only with `by_daypart`, `cohost` differs from
`speaker`, `handoff_to` exists, is later and has the other speaker, lines join into `text`/`transcript`, have
two speakers and start with `speaker`, line times in order and inside the audio. `selftest.py` breaks each.
