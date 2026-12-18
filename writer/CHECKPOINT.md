# Writer track: checkpoint W3 "Sources for the Writer desk"

Branch `track/writer-w3`, based on `track/writer` (W1 + T3d). Only `writer/` changed. It makes no
contract change: it writes `inbox.v1` (already on master) and the optional script fields from
Step 0 (`title`, `replaces`, `sources[].id` / `repo`, type `ci`).
Design: writer_desk_design.md (C) mockups 1-2, (E) `sources` / `inbox mark` / `regenerate`,
(F)b inbox contract.

The new code is mostly in new files, so the merge with track/writer stays easy:
`src/sources/{mod,git,github,ci}.rs`, `src/inbox.rs`, `src/compose.rs`, `src/desk_cmds.rs` (the
CLI handlers), `tests/w3.rs`, `tests/data/w3/`, `demo_w3.sh`. Existing files got small hooks:
`main.rs` (+34 lines: 3 subcommands and a `--from` flatten on git-news), `lib.rs` (+7: 3 modules),
`Makefile` (+10: demo-w3, validate the W3 outputs). This file conflicts with track/writer's
CHECKPOINT.md by design, because each milestone overwrites it.

## Try it

```
cd writer && make demo-w3             # offline: fixture repo with 3 clones, recorded gh replies (stub gh), stub claude
cd writer && make demo-w3 ONLINE=1    # the real gh (read-only) on YOUR config.toml repos, temp RADIO_HOME, top 15
```

Neither touches `~/.samurai-radio` or the repo. ONLINE=1 copies `config.toml` into a temp home and
calls only `gh auth status`, `gh repo view`, and `gh pr|release|run list`.

## What was built

1. **`radio-writer sources [--json] [--cached|--refresh] [--since 7d] [--repo X]... [--kind git|gh|ci]... [--min-score N] [--limit 200] [--include-archived] [--offline]`**
   - One inbox from every `[[writer.repos]]` entry. Old `[writer] repos` paths count as path-only
     entries. With no repos at all, the git repo of the current directory is used.
   - **git**: merges on the default branch's first-parent line (the local branch and
     `origin/<default>`), plus tags, from **every clone** (globs work). Clones are read in
     parallel. A commit or tag found in several clones is one item. Its id uses the entry's
     label (`OWNER/NAME`, or the first path as written), never the clone's path, so it is the
     same from any clone.
   - **github** (gh): merged PRs (`gh pr list --state merged`) and releases (drafts skipped).
     Bot PRs get `bot: -25`.
   - **ci** (gh): `gh run list --branch <default>`, folded per commit:
     - A red streak is **one** item ("master red: CI failed", later "master still red: …,
       N commits in a row"). Its id is the streak's first commit, and the later red commits'
       ids go into `folded`.
     - The next green commit gives "green again after N red commits". After that the streak
       item gets `fixed: -25` and suggests `news`, no longer `breaking`.
     - A green commit that passed only on a retry gives "flaky".
     - Runs still in progress and runs on other branches are ignored.
   - **Folding**: a local merge and its GitHub PR (same merge commit) are one item, and so are a
     tag and its release. The GitHub item is kept and the git id goes into `folded`. A CI item
     names the PR or merge its commit came from (a fact).
   - **Stable ids**: `git:<repo>:sha:<7>`, `git:<repo>:tag:<name>`, `gh:<repo>:pr:<n>`,
     `gh:<repo>:release:<tag>`, `ci:<repo>:run:<lowest run id of the commit>`.
   - **Score with the breakdown** (`score_parts`; the score is their sum, clamped to 0..100):
     - `base`: red CI 60, release 55, tag 50, PR 45, merge 45, green again 40, flaky 30.
     - `size`: PR +1 per 100 changed lines, up to 8; merge +1 per 4 commits, up to 5.
     - `bot`: -25.
     - `fixed`: -25.
     - `fresh`: under 1 h +20, 3 h +15, 6 h +10, 24 h +5.
     - `age`: -1 per 6 h, down to -30, the same as W1's git-news.
     - `used`: -10 when used in a script, -20 when aired.

     fresh, age and used are recomputed at every read, so `--cached` scores as of now.
   - Each item also has `kind_hint` (breaking for red main and fresh releases/tags, else news),
     `seconds_hint`, `facts`, `body` (≤ 4 KB, goes into the prompt), `url`, `author` (a name or
     login, never an email), `at` (the age is computed from it) and `dedupe_key`.
   - **Feed health**: one entry per source and repo with `ok`, `fetched_at`, `new` (ids not in
     the previous cache) and `error`. Each feed fails on its own. A feed that fails on a refresh
     keeps its last items, and its health says it failed.
   - **No gh**: the github and ci feeds report `gh not installed` or `gh not signed in`, and the
     inbox is git-only. With `--offline` they report `offline`.
   - **Cache**: a refresh writes `$RADIO_HOME/inbox/items.json` (inbox.v1, `.tmp` + rename).
     `--cached` answers from it at once (state and used_in are re-read from the files). With no
     cache it returns `"cache":"missing"` and no items.
   - With neither flag, the cache is used while it is under 10 minutes old; otherwise the command
     refreshes.
   - A refresh fetches at least 7 days. `--since` only filters what is shown. Archived items are
     hidden unless `--include-archived` is given.
2. **used_in / aired**: every script in `$RADIO_HOME/scripts` that cites the item (or an id folded
   into it) through `sources[].id` gives `{"draft": <script.draft.id or script id>, "script": <id>,
   "aired_at": <newest aired/ record of that script, or null>}`. A W2 draft
   (`drafts/<id>/draft.json`) that was never published gives `script: null`. Segments have no
   `sources`, so "voiced" is for the player to read from `segments/`.
3. **`radio-writer inbox mark <id>... --seen|--archived|--new [--json]`** →
   `$RADIO_HOME/inbox/state.json` (inbox.v1 state_file). `--new` removes the entry. The write
   happens under a lock file, then `.tmp` + rename. Output: `{"event":"done","changed":N,"state":..,"ids":[..]}`.
4. **`git-news --from <id>[,<id>...]`** writes ONE script about exactly these items, in the
   given order.
   - An id that was folded into another item gives that item.
   - Overrides: `--kind routine|news|breaking|retro`, `--routine`, `--target-seconds`,
     `--title`, `--note` (passed to Claude: "The editor asks (follow it; it wins over anything
     above, length included)").
   - Defaults: kind = breaking if any item suggests it, else news. Length = the longest hint
     + 6 s per extra item, at most 45 s.
   - Script id: `<kind>-<MMDD>-<HHMM>-<slug>`, fresh (never overwrites).
   - `sources[]` = one entry per item `{type, title, id, repo, url}`, then the W1 words note.
     The title is the first item's ("… (+1 more)").
   - The prompt gives each item with its when-words (T3c clock), facts and details, the
     people's spoken names (T3d `[writer.people]` applied), the no-blame rule for red CI, and
     the note.
   - Template fallback: one plain sentence per item, labelled as in W1.
   - When an item is not in the cache, it refreshes once. Still missing: exit 3, `not_found`,
     nothing written.
5. **`radio-writer regenerate <script-id|path> [--note "shorter"] [--kind] [--routine] [--title] [--target-seconds] [--out-dir] [--offline] [--json]`**
   writes a NEW script and never overwrites.
   - The id is the next free `<base>-v<N>`: regenerating v1 twice gives v2, then v3.
   - It sets `replaces` = the old id, drops `draft` and `air_asap`, and keeps the other fields
     (`air_hint`, title, sources with their ids).
   - The prompt has the old text, the items (re-read from the cache by `sources[].id`), the
     note, the names ("keep every person's name, number and fact; invent none") and the time
     rule ("written half an hour ago …; it is now …: restate every time word as of now").
   - Template fallback: the items template, or the old text when the script has no items.
   - Unknown script: exit 3.

## How it was tested

- `make test` passed: 144 cargo tests (6 new in `tests/w3.rs`), plus `validate.py` with 0 errors
  over every output dir, including `target/test-w3/*/home/inbox` (items.json and state.json) and
  `target/test-w3/from/home/scripts`. `cargo fmt --check` and
  `cargo clippy --all-targets -- -D warnings` are clean.
- The `tests/w3.rs` fixture (`tests/data/w3/make_fixture.sh`) is a repo "acme/codegen" with 3
  clones (`origin`, `codegen-a`, `codegen-b`, which has one merge of its own). All dates are
  fixed against `--now 2026-12-18T14:30:00Z`, so the shas are reproducible. The recorded gh JSON
  sits behind a stub `gh` first on PATH (it logs every call), and stub claudes log their prompt.
  - **ids stable, clones de-duplicated, ordering**: the 7 expected items exactly. The 5-day-old
    merge in all 3 clones is one item, and the clone-only merge is there. PR #233 folds its git
    merge and the release folds its tag. The red CI streak is one breaking item with the later
    red commit folded in, and it names PR #233. Order: fresh red CI (80) first, the 5-day-old
    merge (26) last. Every score is the sum of its parts. A second refresh gives the same ids
    and `new: 0`, and `--cached` gives the same ids. The `--kind`, `--min-score`, `--repo` and
    `--since` filters work. Every gh call is read-only.
  - **CI folding** (unit, on `ci::items_from`): red, red (timed_out), then green gives "still red,
    2 in a row" (run 2, run 3 folded), "green again after 2", then "flaky" (attempt 2). Cancelled
    runs say nothing. The streak's id is the same before and after its second red commit. A
    streak that is over gets `fixed: -25` and suggests news.
  - **No gh**: without gh on PATH, the feeds say `gh not installed` and the inbox is git-only
    (4 items, unfolded). With gh signed out they say `gh not signed in`. Once gh is back, all 7
    items return.
  - **used_in from fixture scripts/aired**: a script citing the PR's folded git id, which aired
    once, gives `aired_at` and `used: -20`. A script citing the release that has not aired gives
    `aired_at: null` and `used: -10`.
  - **mark round trip**: seen twice gives `changed` 2, then 0. An archived item is hidden unless
    `--include-archived` is given. `--new` empties state.json. A missing state exits 64.
  - **--from writes exactly the ticked items**: the sources[] ids are exactly the 2 ticked ones,
    in order (the git id resolves to the PR item). The kind is breaking (red CI) at priority 90.
    The prompt holds both items, the note and "Alice", and none of the 5 unticked items. The
    inbox then shows both as used in that script. The kind, length and title overrides work. An
    unknown id exits 3 and writes nothing.
  - **regenerate never overwrites**: v2 replaces v1, v3 replaces v2, and v1's bytes are unchanged.
    Regenerating v1 again gives v4. The prompt carries the old text, the note, the names and the
    time rule. An unknown script exits 3.

### Real output: `make demo-w3 ONLINE=1` (the real gh on the user's 4 repos, read-only, temp home)

```
FEEDS
  git  HealthSamurai/sansara              ok, 2 new
  gh   HealthSamurai/sansara              ok, 27 new
  ci   HealthSamurai/sansara              ok, 0 new
  git  atomic-ehr/codegen                 ok, 6 new
  gh   atomic-ehr/codegen                 ok, 6 new
  ci   atomic-ehr/codegen                 ok, 0 new
  git  ryukzak/wtf                        ok, 4 new
  gh   ryukzak/wtf                        ok, 3 new
  ci   ryukzak/wtf                        ok, 2 new
  git  ryukzak/samurai-radio              ok, 29 new
  gh   ryukzak/samurai-radio              ok, 0 new
  ci   ryukzak/samurai-radio              ok, 3 new
INBOX (15 items)
  score src  repo                     title                                                         age  state
     80 ci   samurai-radio            master still red: CI failed, 6 commits in a row               12m  ● new
     66 git  samurai-radio            merge track/writer: T3d names in the news (verified)          10m  ● new
     66 git  samurai-radio            merge desk: g never overwrites, newer news first, labelle…    15m  ● new
     66 git  samurai-radio            merge track/contracts: Writer desk step 0 (drafts/, inbox…    44m  ● new
     66 git  samurai-radio            merge track/writer: T3c merge news since last start, poli…    53m  ● new
     65 git  samurai-radio            merge track/player-asap: E2E test merge -> restart -> mer…     0m  ● new
     65 git  samurai-radio            merge track/player-gain: jingles 6 dB louder than the mus…    15m  ● new
     65 git  samurai-radio            merge E2E: takes the station's restart request (fade, res…    15m  ● new
     65 git  samurai-radio            merge track/voice: V-a copy-through of desk fields + crea…    44m  ● new
     63 gh   sansara                  PR #9127 merged: [#9102] Run bulk $export on the async-ap…     3h  ● new
     62 git  samurai-radio            merge track/player: P3c mouse, quieter noise defaults, br…     1h  ● new
     62 git  samurai-radio            merge track/player: P3b new 170x60 TUI, timeline + jingle…     2h  ● new
     62 git  samurai-radio            merge track/release: samurai-radio command, make install,…     2h  ● new
     61 git  samurai-radio            merge track/player-fx: PFX radio break-in transition (ver…     1h  ● new
     61 git  samurai-radio            merge track/station: G3 make station supervisor (restart …     1h  ● new
top: ci:ryukzak/samurai-radio:run:50313709887 (score 80 = base +60 fresh +20)
1 files checked, 0 errors                      (inbox/items.json, 71 items in all)
```

The refresh took about 2.5 s offline and about 15 s with gh across 4 repos (sansara has 12
clones). The top item is real: **samurai-radio's master CI has been red for 6 commits**. An
earlier red streak ended green, so its item now has `fixed: -25` and is out of the top 15.

Then one real Claude call per command, in the same temp home:

```
$ radio-writer git-news --from ci:ryukzak/samurai-radio:run:50313709887,gh:HealthSamurai/sansara:pr:9127 --out-dir $H/scripts --json
{"event":"done","origin":"claude","fallback_reason":null,"from":[...both ids...],"id":"breaking-1218-1637-master-still-red",...}   (8.1 s)
  Flash! Just a few minutes ago the main line of Samurai Radio stayed red... the checks failed again, six changes in a
  row, the latest adding settings that reload live within a second. And this just in from Sansara... nearly four hours
  ago Andrey has done it again! Bulk exports now queue instead of being refused, and survive a restart. Back to the music!
  sources[].id: ci:ryukzak/samurai-radio:run:50313709887, gh:HealthSamurai/sansara:pr:9127, (words note)

$ radio-writer regenerate breaking-1218-1637-master-still-red --note "shorter, and no exclamation marks" --json
  -> breaking-1218-1637-master-still-red-v2 ... then again from v1 -> -v3 (v2 taken), replaces = the v1 id; v1 unchanged
  v3 (59 words, was 62): Good afternoon, listeners. Just a few minutes ago our main line went red yet again... six changes
  running, the newest bringing settings that reload live within a second. From Sansara, about four hours ago, Andrey saw
  to it that bulk exports wait in line rather than being turned away, and carry on after a restart. And the music resumes.
3 files checked, 0 errors
```

The offline `make demo-w3` output (fixture, all 5 steps) is reproducible: its shas are fixed. It
shows the table above for acme/codegen, the full JSON of the top item, the 5 read-only gh calls,
the mark states, the script with `sources[].id`, the prompt, "✎ used in" in the inbox, v1 + v2
with `replaces`, and the no-gh feed errors.

## What the player desk (P1) calls

All commands take `--home "$RADIO_HOME"`. Read stdout as JSON lines until `done` or `error`
(the W1 protocol). Exit codes: 0 ok, 1 error, 2 cancelled (SIGTERM), 3 not found, 64 usage.

```
radio-writer sources --cached --json                       # instant: draw the inbox
radio-writer sources --refresh --json                      # background (r): progress lines, then done; SIGTERM cancels
radio-writer sources --cached --json --kind ci --repo codegen --since 1d --min-score 50 --include-archived
radio-writer inbox mark <id>... --seen|--archived|--new --json
radio-writer git-news --from <id>,<id> [--kind breaking] [--routine reminder] [--target-seconds 20] [--title T] [--note "..."] --out-dir "$RADIO_HOME/scripts" --json
radio-writer regenerate <script-id> [--note "shorter"] [--kind ..] [--target-seconds N] --json
```

`sources` done line (items and feeds are exactly inbox.v1 `$defs/item` / `$defs/feed`):

```json
{"event":"done","fetched_at":"2026-12-18T14:30:00Z","cached":true,"cache":"<home>/inbox/items.json","total":7,"shown":7,
 "feeds":[{"source":"git","name":"acme/codegen","ok":true,"fetched_at":"2026-12-18T14:30:00Z","new":4,"error":null},
          {"source":"github","name":"acme/codegen","ok":false,"fetched_at":null,"new":0,"error":"gh not signed in"}],
 "items":[{"id":"ci:acme/codegen:run:9001","source":"ci","repo":"acme/codegen",
           "title":"master still red: CI failed, 2 commits in a row",
           "facts":["commit fa05393 \"Merge pull request #233 from acme/feature/enums\" on master","failed: CI",
                    "also red: commit eeeeeee \"ts: try the fix\" (CI failed)","the commit is PR #233 merged: TS: emit enums for bound value sets"],
           "url":"https://github.com/acme/codegen/actions/runs/9010","at":"2026-12-18T14:20:00Z",
           "score":80,"score_parts":{"age":0,"base":60,"fresh":20,"used":0},
           "kind_hint":"breaking","seconds_hint":15,"dedupe_key":"sha:fa05393","folded":["ci:acme/codegen:run:9010"],
           "state":"new","used_in":[]}, ...],
 "elapsed_ms":3}
```

- **Age column**: `now - at`. **Score tooltip**: `score_parts` (the CLI's human form is
  `80 = base +60 fresh +20`). **State column**: `used_in` with an `aired_at` = ▶ aired; any
  other `used_in` = ✎ `<script>`; otherwise `state` (new / seen / archived).
- **Ticks**: send the item ids in tick order. Folded ids are accepted too.
- **"tick + w"**: `git-news --from` (done = the W1 shape: `script`, `id`, `origin`,
  `fallback_reason`, `scripts[]`, plus `from`: the item ids used). **R**: `regenerate` (done
  adds `replaces` and `items`).
- **`--cached` with no cache**: `"cache":"missing"`, `items: []`. Then start a `--refresh`.
- **Feeds pane**: one row per `feeds[]` entry. Show `error` when `ok` is false.

## Fake writer parity (player-owned, not edited)

`player/demo/fake-bin/radio-writer` needs `sources --json` (it can just `cat` a copy of
`contracts/fixtures/inbox/items.json` into the done line), `inbox mark` (print
`{"event":"done","changed":N}`), `git-news --from` (a script with `sources[].id` set), and
`regenerate` (a new id `<id>-v2` with `replaces`).

## Contract notes (no change made)

- `used_in[].draft` is required by inbox.v1. Until W2's drafts exist it holds the script's
  `draft.id` when present, else the script id.
- inbox.v1 has no `voiced` in `used_in`. The player can see voicing from `segments/` by the script
  id.
- The design fixture lists a PR id in a CI item's `folded`. W3 keeps a CI story and a PR story
  apart, because they are different news: `folded` holds only same-story ids (git merge/tag
  folded into PR/release, later red commits folded into a streak). The CI item names its PR in
  `facts`.

## Decisions needed

1. **Score numbers**: red CI 60, release 55, tag 50, PR/merge 45, green again 40, flaky 30, plus
   the freshness bonus (+20 under 1 h … +5 under a day) and W1's age penalty. On the real repos the
   many fresh samurai-radio merges (61-66) outrank most sansara PRs (63 at 3 h). Should there be a
   per-repo weight in `[[writer.repos]]` (e.g. `weight = 10`)? The design mockup shows
   "repo weight 12".
2. **Bot PRs**: scored down by 25, not hidden. Should they be hidden by default, using the T1
   filter rules (bot logins, title patterns)?
3. **samurai-radio master CI is red** (6 commits in a row on GitHub Actions). This is not a writer
   issue, but it tops the real inbox.
4. **Merge order**: this branch is based on track/writer (W1 + T3d). Only `main.rs` (+34 lines),
   `lib.rs` (+7), `Makefile` (+10) and this file touch existing files.
