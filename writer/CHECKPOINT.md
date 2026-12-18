# Writer track: checkpoint W1 "Ground fixes for the Writer desk"

Branch `track/writer`. Master is merged in (T3c, Step 0 contracts, V-a voice). Only `writer/` changed.
Design: writer_desk_design.md (B), (E), (G). This milestone has no contract change. It does fill
script v1's optional `origin`, which Step 0 put on master.

## Try it

```
cd writer && make demo-w1             # real claude for the two git-news runs; stub claudes for 2 and 3
cd writer && make demo-w1 OFFLINE=1   # template words everywhere
```

The demo uses a throwaway repo and home in `$TMPDIR`. It never touches `~/.samurai-radio` or the
repo. It shows these things:
1. `git-news` run twice gives 2 files.
2. The fresh story is ranked first.
3. A template fallback is labelled with its reason.
4. A cancelled run (SIGTERM) leaves no file and no claude process.
5. The `kinds` and `measure` JSON.

## What was built (audit items)

| Item | Fix |
|---|---|
| A4 one config path | Everything reads `$RADIO_HOME/config.toml`. Only the one-shot migration reads the old paths, renamed `paths::old_writer_toml` and `settings::old_config_path` so nothing else calls them by mistake. Stale docs that pointed at `writer.toml` / `config/writer.toml` are fixed. The fixture-dump format (`tests/data/writer.toml`) is a test fixture, not a home path. |
| C11 settings + recent airs everywhere | `git-news`, `intro`, `routine`, `retro`, `polish` all apply `use_claude`, `languages`, `phrase_chance`, `breaking_score`, `relative_hours`. `git-news` also applies `target_seconds`, `since_days` (default `--since`) and `min_score` (new `--min-score`). All of them send the last 3 aired transcripts to claude, topped up with the newest scripts already in `--out-dir`, so a second run does not repeat the first one's words. `polish` refuses (exit 4) when `use_claude = false`. New `--target-seconds` on every generating command. |
| B5 ranking | `gitlog::score`: size adds at most 5 (was 10), and age takes 1 point per 6 hours, up to 30 (was 1 a day, up to 9). Test: a 2-hour-old merge of 2 commits (90) now beats a 5-day-old merge of 20 (75; before it was 95 against 91). Both W1 ranking tests fail with the old formula (checked). A day-old merge still beats a fresh new branch. The GitHub scorer (`score.rs`, preview) was not changed: it already loses 0.04 a day, up to 0.25. |
| B6 overwrite | `git-news`, `intro`, `routine`, `retro` write under a fresh id. That is the event id (or `station-intro`, `routine-…`, `retro-…`) when free, else `<id>-<4 hex>`. An id is taken if any of these exist: `out_dir/<id>.script.json`, `segments/<id>.segment.json`, `aired/<id>.aired.json` (in `$RADIO_HOME` and next to `out_dir`). Files are written as `.tmp` then renamed. The `--since-commit` ledger de-dup is unchanged. |
| C10 silent fallback | Every script now records who wrote it, in three places: (1) `"origin": "claude"\|"template"` (script v1, from Step 0); (2) a last `sources[]` entry `{"type":"station","title":"words: template (<reason>)"}` or `"words: claude"`, last so the player's title (the first source) does not change; (3) stderr `written (TEMPLATE words: <reason>)` and the `done` JSON. Possible reasons: `offline`, `use_claude = false`, `claude timed out after 90 s`, `claude exited with …: <first stderr line>`, `unusable: claude's reply was empty or too long`, `unusable: claude left out the fixed greetings`. The watch worker and the merge news label their scripts the same way. |
| C12 cancel | SIGTERM or SIGINT sets a flag. The claude call (in its own process group, polled every 100 ms) kills the whole group. The command writes nothing, prints `{"event":"error","code":"cancelled",…}` and exits 2. Because every script of a run is generated before any is written, a cancel never leaves a partial set. A second signal ends the process at once. |

### Protocol (`--json-progress`, alias `--json`) on git-news / intro / routine / retro / polish

stdout carries only JSON lines. Human logs go to stderr.

```
{"event":"progress","stage":"collect|prompt|claude|check|write","t":3.33,"elapsed_ms":3329,"detail":"..."}
...
{"event":"done", ...payload, "elapsed_ms":N}            exactly one of these two
{"event":"error","code":"cancelled|not_found|no_claude|malformed|usage|error","message":"..."}
```

I followed the design's `{"event":..}` shape. The `t` field from the brief is included in every
progress line.

Exit codes: `0` ok, `1` error, `2` cancelled, `3` not found (unknown `--since-commit`, or no repo
for the weather; before W1 an unknown commit gave exit 2), `4` no claude (polish), `5` malformed
reply (polish), `64` usage. A usage error with `--json-progress` also prints an error line with
code `usage`. Without the flag the output is as before: one script path per line on stdout, and
`polish` prints `{"text","notes","seconds"}`.

### New: `kinds --json`, `measure`

- `kinds --json` lists the kinds `news`, `breaking`, `retro`, `routine`, with the routines intro,
  closing, station_id, time_check and weather (reminder is not built yet). Each comes with its
  priority, expiry, default and allowed seconds, and the command that makes it. It also gives the
  team `languages`, the current `settings`, and `words_per_second`.
- `measure --json (--text-file F|- | --text T) [--target-seconds N]` gives: `words`, `chars`,
  `seconds` (= words / 2.5), `target_seconds`, `over_by`, `fits`, `langs_found` (en/ru/es),
  `unreadable` (`[{at, text}]`) and `urls`.
- `measure --constants --json` gives `{"words_per_second":2.5,"voice_chars_per_second":15.0,"min_seconds":3.0,"max_seconds":180.0}`.
- The 2.5 words a second is the same constant the writer's prompts use (`speak::WORDS_PER_SECOND`)
  and the same as the player's `jingles.rs` (`words / 2.5`). The voice has no words-per-second
  constant. Its only pacing number is the ~15 chars/s frame bound in `voice/src/text.rs`, which
  is shown for information only.

## How it was tested

- `make test` passed: 124 cargo tests and `validate.py` over every output dir (all 0 errors).
  `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- New `tests/w1.rs` (7 tests) runs the real binary on throwaway repos and homes, with stub claudes
  (never the real one):
  - git-news run twice gives 2 files (`<id>` and `<id>-xxxx`), and the fresh merge wins.
  - intro, routine station-id and retro week each run twice give +2 files each.
  - A failing claude, a too-long reply and a good reply each set the right origin, reason and
    words note. The stages come in order: collect, prompt, claude, check, write, then done.
  - SIGTERM to the writer while a sleeping stub claude and its grandchild run: exit 2 in under 2 s,
    an error line with code `cancelled`, no files, and both processes gone.
  - With `config.toml` `target_seconds = 12`, `languages = "es"` and an aired transcript: the
    claude prompt of every command (git-news, intro, routine closing, retro, polish) holds the
    aired text, git-news says "12 seconds", and intro asks for Spanish. With `use_claude = false`
    there is no claude call: intro is labelled `use_claude = false` and polish exits 4.
    `min_score = 100` writes nothing.
  - Ranking unit test; `kinds`; `measure`; a bad flag gives exit 64 and a usage line.
- Existing tests updated: t3b and t3c expect the words note as the last source, and an unknown
  commit now exits 3.

### Real output (`make demo-w1`, real claude; `$T` = the temp dir)

```
== 1. git-news twice: two files, the fresh story first
   0a13693 2 hours ago  Merge track/player: the seek bar and the resume button
   3023490 5 days ago  Merge track/voice: the announcer renders on Metal

$ radio-writer git-news --repo REPO --since 7d --out-dir $T/scripts --json-progress    # run 1
{"detail":"git history of $T/repo since 7d","elapsed_ms":1,"event":"progress","stage":"collect","t":0.0}
{"detail":"227 words of prompt","elapsed_ms":224,"event":"progress","stage":"prompt","t":0.22}
{"detail":"asking claude (timeout 90 s)","elapsed_ms":224,"event":"progress","stage":"claude","t":0.22}
{"detail":"checking claude's words","elapsed_ms":3329,"event":"progress","stage":"check","t":3.33}
git news from $T/repo since 7d (5 events, min score 20):
 -> [ 90] merge       2h  Merge track/player into master (2 commits): ...
    [ 75] merge     120h  Merge track/voice into master (20 commits): ...
    [ 50] branch      2h  New branch track/player
{"detail":"git-merge-5b10153ee747e5b2","elapsed_ms":3329,"event":"progress","stage":"write","t":3.33}
written (words by claude): $T/scripts/git-merge-5b10153ee747e5b2.script.json
{"elapsed_ms":3330,"event":"done","events":5,"fallback_reason":null,"id":"git-merge-5b10153ee747e5b2","min_score":20,"origin":"claude","script":"$T/scripts/git-merge-5b10153ee747e5b2.script.json","scripts":[{"fallback_reason":null,"id":"git-merge-5b10153ee747e5b2","kind":"breaking","origin":"claude","path":"...","seconds":20.4,"target_seconds":18.0,"words":51}],"since":"7d"}
# run 2: same story, a fresh id
written (words by claude): $T/scripts/git-merge-5b10153ee747e5b2-514d.script.json

--- git-merge-5b10153ee747e5b2-514d (breaking, ~18.0 s) ---
Ladies and gentlemen, stop the presses! Some two hours ago, the player track joined the main line at the Samurai workshop. Skip ahead in any program, or resume right where you stopped... Now, let the band play on!

Хорошей пятницы, друзья!

--- git-merge-5b10153ee747e5b2 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... about two hours ago, the player track was merged into the main line! Listeners may now slide along a program with a brand new seek bar, and pick up right where they left off. And now... back to the music!

Так держать, друзья!
2 files checked, 0 errors

== 2. claude fails: the template, labelled with the reason
  claude failed (claude exited with exit status: 1: Not logged in (demo stub)), using the template
{"detail":"template words: claude exited with exit status: 1: Not logged in (demo stub)",...,"stage":"check",...}
written (TEMPLATE words: claude exited with exit status: 1: Not logged in (demo stub)): $T/scripts/git-merge-5b10153ee747e5b2-bdd8.script.json
{..."event":"done",...,"fallback_reason":"claude exited with exit status: 1: Not logged in (demo stub)","origin":"template",...}
the file: ... "sources": [{"type":"git","title":"Merge track/player into master (2 commits): ..."},
                         {"type":"station","title":"words: template (claude exited with exit status: 1: Not logged in (demo stub))"}],
          "origin": "template"
3 files checked, 0 errors

== 3. SIGTERM while claude runs: exit 2, no file, no claude left
{"detail":"asking claude (timeout 90 s)","elapsed_ms":152,"event":"progress","stage":"claude","t":0.15}
   claude stub running: pids 35311 35272 - sending SIGTERM to the writer (35094)
{"code":"cancelled","event":"error","message":"cancelled (SIGTERM): nothing written"}
   writer exit code: 2
   files in the out dir: 0
   claude processes still alive: 0
   OK

== 4. for the desk
$ radio-writer measure --json --text-file draft.txt --target-seconds 8
{"chars":118,"elapsed_ms":0,"event":"done","fits":false,"langs_found":{"en":22,"es":0,"ru":0},"over_by":0.8,"seconds":8.8,"target_seconds":8.0,"unreadable":[],"urls":0,"words":22,"words_per_second":2.5}
```

## What the player desk (P1) calls

All commands take `--home "$RADIO_HOME"`. Read stdout line by line. Each line is progress until
`event` is `done` or `error`. To cancel, send SIGTERM to the writer pid; the writer kills claude
itself.

```
radio-writer kinds --json
radio-writer measure --constants --json
radio-writer measure --json --text-file - --target-seconds 20          # text on stdin
radio-writer git-news --repo <repo> [--since 7d] [--max 1] [--min-score N] [--target-seconds N] --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer intro --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer routine closing|station-id|time-check|weather --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer retro --period day|week --repo <repo> --out-dir "$RADIO_HOME/scripts" --json-progress
radio-writer polish --kind news --text-file - [--instruction "..."] [--target-seconds N] --json-progress
```

- `done` for the script commands: `{"event":"done","script":<path|null>,"id":<id|null>,"origin":"claude|template"|null,"fallback_reason":<str|null>,"scripts":[{"path","id","kind","routine"?,"origin","fallback_reason","words","seconds","target_seconds"}],...}`.
  git-news adds `"events"`, `"since"` and `"min_score"`. `--since-commit` adds `"air_asap"` and
  `"skipped"`. `scripts: []` with `script: null` means nothing was newsworthy: not an error.
- `done` for polish: `{"event":"done","text","notes","seconds","origin":"claude","target_seconds"}`.
  It stores nothing. There is no template fallback: the error codes are `no_claude` (exit 4) and
  `malformed` (exit 5).

## Player milestone: id rule the fake writer needs (not edited, player-owned)

`player/demo/fake-bin/radio-writer` already makes fresh ids (`git-news-HHMMSS-$$`), so it never
overwrites. To match the real writer it needs these changes:
1. Accept `--json-progress`/`--json` and print the same JSON lines (`collect` … `write`, then
   `done` with `script`, `id`, `origin`, `fallback_reason`, `scripts`).
2. Use the real id rule: the base id (e.g. `git-merge-<hex>`), plus `-<4 hex>` when the script,
   segment or aired file already exists. Today `headless.rs:731` looks for ids starting with
   `git-news`, but the real ids start with `git-merge-` / `git-tag-` / `station-intro` /
   `routine-` / `retro-`.
3. Write `"origin"` and the `words: …` source.
4. `FAKE_WRITER_FAIL=timeout` gives `origin: template`, `fallback_reason: "claude timed out after 90 s"`.
5. Handle SIGTERM: exit 2 with `{"event":"error","code":"cancelled"}`.
6. Support `kinds --json` and `measure --json`.

## Contract notes (no change proposed in W1)

- `origin` (script v1) is on master since Step 0, and the writer now fills it with `claude` or
  `template`. The fallback reason has no script field; draft.v1 has `fallback_reason`, which W2
  will fill. Until then the reason is in the `words: …` source.
- The `[writer.desk]` settings fixture waits for W2. The writer's `config.toml` parser still knows
  only the `repos` and `sources` sub-tables, so W2 adds `desk`.

## Decisions needed

1. **Age penalty numbers:** 4 points a day, up to 30. With these, commit batches (base 20) fall
   under `min_score` 20 once they are about 6 hours old (size helps a little: +1 for every 4
   commits). The watch worker scores at scan time, so it still announces fresh batches. OK, or
   should commit batches age more slowly?
2. **Words note in `sources[]`:** it is added to every script (claude and template). The player's
   title comes from the first source, so nothing visible changes. Once W2's drafts carry
   `fallback_reason`, should it stay, or go for template scripts only?
