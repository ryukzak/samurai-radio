# Writer track: checkpoint T2a "Local git news"

Branch `track/writer`. This is the simplest path from local git history to radio news. It needs no setup, no `gh` and no network, except for the `claude` CLI. The T1 GitHub/blog wizard is still in the crate, but this path does not use it.

## Try it

```
cd writer && make demo-news-text
```

The demo writes two scripts: the intro jingle and the top news story from the last 7 days of the main repo (`/Users/samurai/src/samurai-radio`). Both are validated against the contract, and then their text is printed.

## What was built

- **`radio-writer intro --out-dir DIR [--offline]`**
  - Writes `station-intro.script.json`, an opening ident of about 8 s.
  - Kind is `station_id` and priority is 100, so it airs before the news it opens.
  - Source is `{type: station, title: "Station ident"}`.
- **`radio-writer git-news --repo PATH [--since 7d] [--max 1] --out-dir DIR [--offline]`**
  - Reads history with plain `git` subprocess calls: `log`, `for-each-ref`, `reflog`, `worktree list`. It never looks at the working tree or the index, and a test checks that uncommitted files never reach the news.
  - It finds these events, ranked in this order (bigger and fresher stories score higher within each kind):
    1. merges into master (first-parent)
    2. tags
    3. new branches (from the reflog)
    4. new worktrees
    5. batched commits per branch, and commits made straight on master
  - Writes one script per top story:
    - merges and tags: `breaking`, 18 s
    - everything else: `roundup`, 20 s
  - Source is `{type: git, title: <event summary>}`.
  - Event ids look like `git-<kind>-<16 hex>` and are stable for the same merge, tag, branch, worktree or batch tip.
  - The list of events goes to stderr and the written paths go to stdout.
- **`radio-writer show FILES`** prints the spoken text of script files. The demo uses it.
- **Words**
  - The text comes from `claude -p ... --output-format json` with these options:
    - its own short newsreader system prompt
    - `--tools ""`, `--max-turns 1`, `--strict-mcp-config`, `--setting-sources ""`, `--no-session-persistence`
    - run from the temp dir, so no CLAUDE.md is loaded
  - The demo took about 6 s for two calls.
  - Claude only sees facts that can be spoken: branch names are made speakable (for example, `track/player` becomes "the player track"), and commit subjects are cleaned (no SHAs, URLs, issue numbers, `scope:` prefixes or markup).
  - The reply is sanitized: markdown, emoji, hashes and URLs are removed. A reply that is too long is rejected.
  - With `--offline`, or on any claude failure (including the 90 s timeout), a deterministic template is used, so the commands always work.
- Every file is written atomically (`.tmp` then rename) and passes `contracts/validate.py`.

## How it was tested

`make test` passes 7 unit tests, 18 T1 tests and 3 T2a tests. It then runs `intro` and `git-news --offline` on this repo, and `validate.py` reports `4 files checked, 0 errors`.

The T2a tests build a throwaway git repo containing:
- a `--no-ff` merge of `track/player`
- a tag
- `track/voice` checked out in a worktree, with a commit containing a fake SHA
- an uncommitted "SECRET" file

They check that every kind of event is found and the merge ranks first, that ids are stable and unique, and that the text has no `track/`, SHA, `#`, `*` or secret in it. They also check the script against schema v1 and that no `.tmp` files are left behind. All of these tests run offline.

Real output of `make demo-news-text` (Claude CLI, 2026-12-18):

```
intro written (words by claude)
git news from /Users/samurai/src/samurai-radio since 7d (11 events):
 -> [ 96] merge    Merge track/player into master (12 commits): Merge track/player: P1 plays MFP + P2 seek, playlist, resume (approved)
    [ 93] merge    Merge track/voice into master (7 commits): Merge track/voice: V1 local Rust voice (Qwen3-TTS on Candle/Metal) + am_1930s radio chain (approved)
    [ 50] branch   New branch track/writer
    [ 50] branch   New branch track/voice
    [ 50] branch   New branch track/player
    [ 40] worktree New worktree voice on track/voice
    [ 40] worktree New worktree writer on track/writer
    [ 40] worktree New worktree player on track/player
    [ 23] commits  7 new commit(s) on master
    [ 22] commits  5 new commit(s) on track/writer
    [ 20] commits  1 new commit(s) on track/player
written (words by claude): target/demo-news-text/git-merge-1092ba4a641c8554.script.json
2 files checked, 0 errors

--- station-intro (station_id, ~8.0 s) ---
Good evening, ladies and gentlemen... this is Samurai Radio, bringing you the very latest news from the Samurai workshop, where this station itself is being built. Stay tuned!

--- git-merge-1092ba4a641c8554 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... the player track has joined the main line, twelve changes strong! Our radio can now jump ahead in a song, keep a playlist, and pick up right where you left off. And now... back to the music!
```

The offline template for the same merge reads: "Flash! From the Samurai workshop ... The player track has just been merged into the main line, twelve commits in all. ... Among the changes: P1 plays MFP and P2 seek, playlist, resume, and a seek mpv never confirms lapses after 2 s. ... More news as it breaks. Now, back to the music!"

## Decisions needed

1. **Where the scripts go.** The demo writes to `writer/target/demo-news-text`, not to `$RADIO_HOME/scripts/`, so nothing reaches the live spool before you approve. Should the next step write to the spool so the voice track can read them?
2. **Ranking.** A bigger merge outranks a slightly newer one: the player merge (12 commits) beat the newer voice merge (7 commits). Should the newest merge always lead instead?
3. **No names.** Author names are never sent to Claude or read on air. Do you want them ("Aleksandr reports...")?
4. **Intro priority.** The intro uses priority 100, so it always airs first. The contract fixture's station id uses 10. Is 100 right for a programme opener?
5. **Contract proposal (no change made).** A script has no field that marks a programme opener as different from a periodic station id. A `role: "intro"` field, or a convention such as the id `station-intro`, would let the player order a bulletin.
