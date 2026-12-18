# Writer track: checkpoint T2b "Git news worker"

Branch `track/writer`. `intro`, `git-news` and `show` work as they did in T2a. This milestone adds a long-running worker that turns new local git events into scripts in the live spool, plus the settings descriptor and the status file that the TUI reads.

## Try it

```
cd writer && make demo-t2b
```

The demo runs `radio-writer watch` on the main repo (`/Users/samurai/src/samurai-radio`) for about 2 minutes:
- It uses a throwaway `RADIO_HOME` (mktemp) and scans every 30 s.
- The words come from the real `claude` CLI.
- It makes no commits and changes nothing in the repo. It only prints the status lines, the worker log, `validate.py`, and the scripts it wrote.
- To change the length, set `DEMO_SECONDS=60`.

## What was built

**`radio-writer watch [--repo PATH ...] [--interval 60] [--offline]`** (`src/watch.rs`)

*Repos and scanning*
- With no `--repo` and no `repos` setting, it watches the repo it was started in.
- Every interval it scans each repo with the T2a collector (`gitlog::Repo::events`), looking back `since_days`.

*Seen state* (`$RADIO_HOME/state/writer/seen.json`, written atomically)
- It records every event it announced, batched or dropped, so an event is never announced twice, even across restarts.
- It also records the commit SHAs that commit batches covered. A branch that keeps growing gets a new batch id with each new tip, and only its new commits are reported.

*What gets written* (to `$RADIO_HOME/scripts/<id>.script.json`)
- **Merges and tags:** each gets its own `breaking` script, merges into master first.
- **Small events** (new branches, worktrees, commit batches) are batched into one `roundup` script, id `git-roundup-<hash of member ids>`. The roundup says one sentence per branch and covers at most 6 branches; anything more waits for the next one.
- **When a roundup goes out:**
  - when 3 small events are waiting
  - when the oldest has waited 10 min
  - on the first scan after start
  - otherwise small events wait, so a single commit does not become a jingle every minute.
- **Rate limit:** at most `max_per_hour` scripts in any rolling hour. The intro does not count. Events over the limit wait; they are not dropped.
- **Score threshold:** events scoring under `min_score` are marked seen and never announced.

*Station intro*
- On startup it writes `station-intro` once, if `intro_on_start` is on.
- It skips the intro if `station-intro` is already in `scripts/`, `segments/` or `aired/`.

*Words*
- The last 3 transcripts in `aired/` are added to the claude prompt ("do NOT reuse their openings, sign-offs or turns of phrase"). If nothing has aired yet, the worker's own last scripts are used instead.
- If claude fails, or with `--offline` or `use_claude = false`, the T2a templates are used. A roundup template was added.

*Stopping*
- SIGTERM or SIGINT stops it cleanly, and a running claude call is killed at once.
- The seen state is saved and the status becomes `stopped`. The exit code is 0.

*Output*
- stdout: the written script paths.
- stderr: a timestamped log.

**`radio-writer settings --schema`** (`src/settings.rs`) prints a settings v1 descriptor for track `writer`:
- `repos`: text, comma separated. `""` means the repo the worker was started in.
- `since_days`: 2
- `interval_seconds`: 60
- `max_per_hour`: 6
- `min_score`: 20
- `intro_on_start`: true
- `target_seconds`: 18
- `use_claude`: true

The worker reads `$RADIO_HOME/config/writer.toml` and reloads it when its mtime changes (polled every 200 ms):
- Unknown keys are ignored.
- Missing or wrongly typed keys take the default.
- A file that does not parse means defaults, with a log line saying so.
- Order of precedence: file, then CLI flag, then default.

**Status** (`src/status.rs`): `$RADIO_HOME/status/writer.status.json` per status v1.
- Rewritten on every state change and at least every 10 s.
- States: `starting`, `working`, `idle`, `error` (every repo failed to scan), `stopped`.
- Example `working` message: `"writing: merge of the voice track"`, with `current` set to the script id.
- Example `idle` message: `"watching 1 repo, 13 events today, 4/6 scripts this hour, 1 waiting, last scan 22 s ago"`.
- Counters: `repos`, `scans`, `events_today`, `scripts_written`, `scripts_last_hour`, `max_per_hour`, `pending`, `interval_seconds`, `claude_fallbacks`, `last_scan_age_seconds`.
- `radio-writer status` prints the line.

**Other changes**
- `GitEvent` now carries the batch's commit `(sha, subject)` pairs.
- `ask_claude_cancellable` was added.
- `Gen` now carries the recent transcripts, the cancel flag and the target length.
- `join_and` now says "a and b" instead of "a, and b".
- New dependency: `signal-hook 0.3` (already in the local cargo cache).

## How it was tested (real output)

`make test` runs all of these. All are offline and silent; the worker tests set `RADIO_WRITER_CLAUDE=/nonexistent/claude` as well as `--offline`.

```
test result: ok. 14 passed   (unit: settings parse/descriptor, plan: merges first, rate limit, roundup cap, lone small event waits, commits never repeated)
test result: ok. 3 passed    (T2a git_news)
test result: ok. 18 passed   (T1 offline)
test result: ok. 3 passed    (T2b tests/watch.rs, real worker processes)
4 files checked, 0 errors    (validate.py target/test-news)
9 files checked, 0 errors    (validate.py target/test-watch: scripts, status files, settings descriptor)
```

`tests/watch.rs` uses a temp git repo and a spool under `target/test-watch/`. The worker runs as a real process with `--interval 1`.

`new_merge_gives_exactly_one_script_and_restarts_never_repeat`:
- **First run:** the intro, one merge (`breaking`), and one roundup holding the 4 small events. 3 scripts in total.
- **While it runs,** the test merges new work from a side clone into master. This creates no branch, so the merge is the only new event. Exactly 1 new script appears: `git-merge-…`, about "the writer track".
- **SIGTERM:** exit code 0, status `stopped`, and status v1 shape checked. `validate.py` reports `5 files checked, 0 errors`.
- **Restart:** the intro script is deleted and an `aired/station-intro.aired.json` is added. After 3 scans no script was written, the existing files' mtimes are unchanged, and the intro is not rewritten. No `.tmp` files are left.

`config_reload_changes_interval_and_rate_limit_holds`:
- **Start:** `config/writer.toml` holds `max_per_hour = 1`, `intro_on_start = false` and an unknown key. The worker starts with `--interval 3600`. One scan runs, and only the merge is written; the roundup waits.
- **Reload interval:** the TUI-style tmp + rename write sets `interval_seconds = 1`. The log shows `interval now 1 s`, scans continue every second, and the limit still holds.
- **Raise the limit:** with `max_per_hour = 5` the waiting roundup goes out.
- **SIGINT:** exit code 0, status `stopped`, `3 files checked, 0 errors`.

`settings_schema_is_a_writer_descriptor`: the descriptor has 8 keys, and `validate.py` reports `1 files checked, 0 errors`.

Real `make demo-t2b` (2026-12-18, real claude, main repo, 120 s):

```
status lines (every 5 s, when they change):
  [  5s] working  writing: merge of the player track
  [ 10s] working  writing: merge of the writer track
  [ 15s] working  writing: roundup of 4 branches
  [ 25s] idle     watching 1 repo, 13 events today, 4/6 scripts this hour, last scan 22 s ago
  [ 55s] idle     watching 1 repo, 13 events today, 4/6 scripts this hour, 1 waiting, last scan 0 s ago
  [stop] stopped  stopped after 4 scans, 4 scripts written (updated 0 s ago)

worker log:
  12:58:19 watching /Users/samurai/src/samurai-radio every 30 s (words: claude)
  12:58:21 wrote station-intro (station_id, words by claude)
  12:58:21 scan 1: 13 new event(s): 3 breaking, 10 for a roundup, 0 below score 20, 0 waiting (budget 6)
  12:58:26 wrote git-merge-1092ba4a641c8554 (breaking, words by claude)
  12:58:29 wrote git-merge-c6c49ac25212f21c (breaking, words by claude)
  12:58:32 wrote git-merge-dc8c1aef955f2178 (breaking, words by claude)
  12:58:43 wrote git-roundup-5e76ee3daadaff54 (roundup, words by claude)
  12:59:13 scan 2: 1 new event(s): 0 breaking, 0 for a roundup, 0 below score 20, 1 waiting (budget 2)
  13:00:19 status stopped: stopped after 4 scans, 4 scripts written
6 files checked, 0 errors

--- station-intro (station_id, ~8.0 s) ---
Good evening, ladies and gentlemen... this is Samurai Radio, bringing you the latest news from the Samurai workshop, where this very station is being built! Stay tuned!

--- git-merge-1092ba4a641c8554 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... the player track has joined the main line, twelve changes strong! The radio can now play, skip ahead, keep a playlist, and pick up where you left off. And now, ladies and gentlemen... back to the music!

--- git-merge-c6c49ac25212f21c (breaking, ~18.0 s) ---
Stop the presses, ladies and gentlemen! Word arrives hot from the Samurai workshop... the writer track has landed on the main line, seven changes in all! The radio now gathers fresh news from the workshop and writes its own bulletins. Now, friends... let the band play on!

--- git-merge-dc8c1aef955f2178 (breaking, ~18.0 s) ---
Hear ye, hear ye, good listeners! Late word from the Samurai workshop... the voice track is on the main line, seven changes in all! The radio now speaks with its own voice, dressed up like an old-time AM set. Strike up the orchestra, maestro!

--- git-roundup-5e76ee3daadaff54 (roundup, ~33.0 s) ---
Good evening, America! Fresh bulletins from the Samurai workshop... The writer track opened its own workbench, with four changes teaching it to watch the workshop and keep roundups short. The voice track got a workbench too, three changes tuning its chimes and recording reference clips. The player track opened shop with eight changes, and now a jingle replays at the press of a key. The main line logged eleven changes, putting the station behind one front door. And now... the music resumes!
```

Each script opens and signs off differently, because the prompt includes the recent transcripts. The "1 waiting" item is a new writer-branch commit made during the run. It waits for company (fewer than 3 small events and under 10 min), as designed.

## Decisions needed

1. **First start with a backlog.** A fresh spool announces everything in the last `since_days` (default 2). On the main repo that is the intro, 3 merges and 1 roundup in the first 25 s. The alternative is a quiet start: mark the backlog as seen and announce only what happens after the worker starts. Which do you want? A `since_days` of 1 already trims it.
2. **Contract wording (no change made).**
   - `contracts/README.md` says `state/` belongs to the player. This milestone asked for `state/writer/`, so the writer now writes `state/writer/seen.json`. The player's file is `state/player.json`, so they do not collide. Please amend the README: "state/<track>/ for other tracks".
   - `status.v1.schema.json`'s description says `status/<track>.json`, but the README and `validate.py` use `<track>.status.json`. I followed the README: `status/writer.status.json`.
3. **`repos` default.** The descriptor default is `""`, meaning "the repo the worker was started in", rather than a path baked in when `settings --schema` ran. A TUI that saves defaults would otherwise pin a path. OK?
4. **Roundup pacing is fixed in code:** 3 items or 10 min, at most 6 branches. Should these become settings?
5. **Integration (not my folder).** `integration/radio.sh` should start `radio-writer --home "$RADIO_HOME" watch` (from the repo root, with stdout and stderr to `logs/`) next to the library worker. Then the TUI's Station panel picks up `status/writer.status.json`.
6. **Scripts expire 3 days after writing** (`expires_at`), as in T2a. The intro expires after 365 days.
