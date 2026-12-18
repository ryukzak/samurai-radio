# Writer track: checkpoint T3c "News after a restart", "Polish my draft", "Say when"

Branch `track/writer` (up to date with master `a71ee43`). Only `writer/` changed.

Three things the user asked for:

1. "after restart ... news about what we merged before last rerun" -> `git-news --since-commit <sha> --air-asap`.
2. "When I manually write a jingle -- i would like to adjust my draft by claude" -> `polish`.
3. "Add to jingle generation time (if less than 4 hour -- related)" -> every generated jingle says
   WHEN its story happened: relative under 4 hours, the time of day or the day beyond.

## Try it

```
cd writer && make demo-t3c             # real claude words + a real polish
cd writer && make demo-t3c OFFLINE=1   # template words, a stub claude for polish
```

The demo uses a throwaway repo and `RADIO_HOME` in `$TMPDIR`. It never touches `~/.samurai-radio`
or the repo.

## What was built

### 1. `radio-writer git-news --since-commit <sha> [--air-asap]` (`src/merges.rs`)

- Looks in every repo path of config.toml `[[writer.repos]]` plus `--repo` (default: the current
  repo). A repo that does not know `<sha>` is skipped; clones of one repo count once.
- Items: the merges on the first-parent line of the default branch after `<sha>`, plus tags on the
  new commits.
- Up to 3 items: one `news` script each, with the watch worker's id (`git-merge-<hex>`), so the
  worker never announces the same merge again. More than 3: ONE roundup `git-merges-<hex of the
  member ids>`, with `covers` (oldest..newest item, label "the 5 changes since the last restart")
  and one `sources` entry per item.
- `--air-asap`: `"air_asap": true` and priority 95 (only the intro, 100, airs first).
- Re-running is idempotent: an item is skipped when it is in the ledger
  `state/writer/merge-news.json`, or its script is already in `scripts/`, `segments/` or `aired/`.
  "nothing new to announce: no script written" on stderr, exit 0.
- Unknown `<sha>`: `error: unknown commit "...": not in <dirs>`, exit 2.
- Words by Claude, template fallback (as before). `integration/station.sh` detects the flag with
  `git-news --help | grep -q -- --since-commit` (a test keeps that true), so after this merge it
  uses the real flag instead of `--since 1h`.

### 2. `radio-writer polish` (`src/polish.rs`): for the player's jingle editor (P3e)

```
radio-writer polish --kind K [--routine R] (--text T | --text-file F | --text-file - | --json-in SCRIPT)
                    [--instruction "make it funnier"] [--target-seconds N] [--language ru,es]
```

- Prints ONE line of JSON on stdout: `{"text": "...", "notes": "...", "seconds": 10.8}`. It writes
  no file.
- Claude rewrites the draft with the house style (`llm::HOUSE_STYLE`, the same 1930s mid-Atlantic
  announcer). The prompt lists the facts that must stay: links, numbers, names, Cyrillic phrases.
  It asks for at most `target * 2.5` words; the default length comes from the kind (news 20 s,
  breaking 18, routine 10, station id / time check 6, retro 30). Phrases in the team languages are
  kept untranslated and spelled correctly.
- A name or link that the reply lost is flagged in `notes` ("Check: the draft's "Anna Petrova" is
  not in the text.").
- `--json-in`: the script's `text`, `kind`, `routine` and `target_seconds` are the defaults; its
  `created_at` tells Claude when the time words were true.
- No template fallback. Exit 4 (one line on stderr) when there is no claude, it fails, times out
  or is not signed in. Exit 5 when the reply is not the asked JSON.

How the player should call it (P3e), for example from the "write a jingle" editor:

```
radio-writer --home "$RADIO_HOME" polish --kind news --text-file - --instruction "make it funnier"
  (draft on stdin)
-> exit 0, stdout: {"text":"...","notes":"...","seconds":17.2}
-> exit 4, stderr: error: polish needs the Claude CLI: ...       (show it, keep the draft)
-> exit 5, stderr: error: claude's reply is malformed: ...       (offer "try again")
```

To edit an existing script: `radio-writer polish --json-in <scripts/x.script.json> [--instruction ...]`.
The player then writes the new `text` into its own script copy. A call takes 5 to 30 s, so run it
off the UI thread.

### 3. Every jingle says when (`src/when.rs`, setting `relative_hours`, default 4)

- Less than `relative_hours` before the moment of writing: relative words. "just a moment ago"
  (< 2 min), "just a few minutes ago" (< 13 min), "twenty minutes ago", "half an hour ago",
  "about an hour and a half ago", "about four hours ago" (half hours, rounded).
- Older: the time of day or the day, in local time. "at half past nine this morning", "at two
  o'clock in the small hours", "yesterday evening", "early yesterday morning", "on Tuesday
  afternoon", "last week, on Friday", "on the eighteenth of November".
- In the Claude prompt: each item carries its when-words, the event time and the writing time
  ("It happened twenty minutes ago (event time Friday 18 December 2026, 13:40; this is written at
  Friday 18 December 2026, 14:00).", or `[when: ...]` per roundup line), plus the rule ("if it
  happened less than four hours before the time of writing, say it relative to now ...; if it is
  older, give the time of day or the day ...; never read out digits, dates or time zones").
- In the templates: the same words ("The voice track was merged into the main line about an hour
  and a half ago, ..."; roundups give each item its own).
- Covered: `git-news` (single and `--since-commit`), the watch worker's news and roundups, and
  `polish`. Polish keeps every time mention pointing at the same moment, and restates it as of now.
  Example: a script written at 12:10 that says "just landed", polished at 14:40, becomes "about
  two and a half hours ago".
- `relative_hours = 0` in `[writer]` = always the time of day. It is in the settings descriptor
  (group "Words", 0 to 24 h, step 0.5); the parser accepts 0 to 168.
- Not covered: the repo weather already says its window ("since half past eleven"), and retro and
  routine jingles have no single event. No GitHub event is turned into a script yet (the GitHub
  collectors only fill the store), so nothing changed there.

## How it was tested (real output)

`make test`: all 114 tests pass (lib 47; t3c 15; git_news 5; llm 2; offline 18; preview 9; t3 3;
t3b 9; watch 6). contracts/validate.py finds 0 errors in every output dir, including
`target/test-t3c/{singles,roundup,when}/out`. `cargo fmt --check` and
`cargo clippy --all-targets -- -D warnings` are clean.

New tests:

- `src/when.rs` (unit): 10 min, 20 min, 90 min, 3 h 59 (relative, "about four hours ago"), 4 h 01
  ("at ten o'clock this morning"), yesterday ("yesterday evening", "early yesterday morning"), 3
  days ("on Tuesday afternoon"), last week ("last week, on Friday"), a month. The window as a
  setting (1 h, 0, 24 h), and the prompt rule and line.
- `tests/t3c.rs` (throwaway git repos, stub `claude` on PATH, never the real one):
  - since-commit: singles with air_asap and watch ids; more than 3 = one roundup; a rerun writes
    nothing; one more merge = one single; already voiced or aired = skipped; the config.toml
    repos are searched; unknown sha = exit 2; the station's `--help` detection.
  - when: merges dated 26 h ago, 90 min ago and now get "yesterday ...", "about an hour and a half
    ago" and "just a moment ago". With `relative_hours = 0` in config.toml there is no " ago". The
    roundup template has one when per item. The Claude prompt contains the event time, the writing
    time and the rule.
  - polish: the instruction, length, facts, languages, draft and house style are in the call; the
    default length comes from the kind; lost facts are flagged; `--json-in`; exit 4 (missing, and
    `is_error` "Not logged in"); exit 5 (prose, no `text`, non-JSON); time words are kept, and
    the draft's `created_at` is passed.

`make demo-t3c` with the real claude (abridged):

```
== 1. a station repo: base commit, then 4 merges (26 h, 90 min, 20 min ago, now) and a tag
--- git-merges-1ad83752a89e5c6e (news, ~37.0 s) ---
Flash! Ladies and gentlemen, Samurai Radio is back on the air with a fresh build and a bundle of
news! Yesterday afternoon, the player learned to seek, keep a playlist and resume where it left
off. About an hour and a half ago, the announcer's voice moved onto the graphics chip. Twenty
minutes ago, the writer learned to gather the news after a restart. Just a moment ago, the station
learned to restart itself when new work is merged... and version zero point three point zero, the
live station, has arrived! Back to the music!
1 files checked, 0 errors

== 2. the same range again: 5 item(s), 0 new, 5 already announced
  nothing new to announce: no script written
one more merge, then a restart: 6 item(s), 1 new, 5 already announced
--- git-merge-4a2f0f8a1b8fe954 (news, ~18.0 s) ---
Flash! Ladies and gentlemen, Samurai Radio is back on the air with something new! Just a moment
ago, the workshop's writers delivered a brand new about page, telling the story of who we are and
how we came to be. And now... back to the music!

¡Buen trabajo, amigos!
an unknown commit:
error: unknown commit "0123456789abcdef": not in .../repo
exit code 2

== 3. polish a hand-written draft
draft: hey everyone, Anna shipped the new player today. 3 panels now and resume finally works.
docs: https://github.com/ryukzak/samurai-radio . Отличная работа!
$ radio-writer polish --kind news --text "$DRAFT" --instruction "make it funnier" --language ru,es
{"text":"Flash! This just in, ladies and gentlemen! Earlier today, Anna shipped the new player...
three panels now, and resume finally works. Yes, finally! Wander off mid-tune and it waits for you
like a faithful old hound.\n\nThe documents are at https://github.com/ryukzak/samurai-radio.
Отличная работа!","notes":"I rewrote it as a 1930s bulletin and added a 'faithful old hound' joke
about resume. I kept 'today' as 'earlier today', and the link and Russian sign-off are exactly as
written (42 words).","seconds":17.2}
no claude at all:
error: polish needs the Claude CLI: start /nonexistent/claude (is Claude Code installed and signed in?): No such file or directory (os error 2)
exit code 4
```

`polish --json-in fx-010` (created_at 12:10Z, "just landed") at about 14:40Z, real claude:

```
{"text":"Flash! ... About two and a half hours ago, the player landed on master: seek, playlist and
resume, in one mighty merge! ... Back to the music!","notes":"I swapped the opener for a punchier
'Flash!' and restated 'just landed' as 'about two and a half hours ago', since it happened at ten
past one. ...","seconds":10.8}
```

A draft with a clock time ("voice track merged at 13:05 ... thanks Ivan!"):

```
{"text":"This just in, ladies and gentlemen! About two and a half hours ago, the voice track was
merged... and your announcer now renders on Metal, twice as fast as before! Our warmest thanks to
Ivan!","notes":"... The merge at 13:05 was less than four hours ago, so the station's rule required
'about two and a half hours ago' instead of reading the time aloud ...","seconds":14.0}
```

`make demo-t3c OFFLINE=1`, the template roundup:

```
Welcome back, ladies and gentlemen ... Samurai Radio returns on a fresh build, with five pieces of
news from the workshop ... Merge of the player track yesterday afternoon, with seek, playlist and
resume, merge of the voice track about an hour and a half ago, with the announcer renders on Metal,
merge of the writer track twenty minutes ago, ..., and new milestone version 0 point 3 point 0 just
a moment ago, with live station. ... That is the news. Now, back to the music!
```

## Follow-ups and decisions needed

- **Time words go stale on air (follow-up for the desk / player).** The words are fixed when the
  script is written, and the voiced jingle may air much later ("twenty minutes ago" airing three
  hours later). The writer does not re-render. Proposal for the desk's Send (P3e or later): before
  sending a queued script that is older than ~15 min, run `radio-writer polish --json-in <script>`
  (it gets `created_at` and restates the time as of now, as shown above), then re-voice. An
  alternative is a contract change: an optional `event_at` field in script v1, so any track can
  tell a script's time words are stale. Not done: `contracts/` is not mine.
- Roundup ids hash the member ids, so a range already announced as a roundup stays de-duplicated.
  But if some items of a roundup had aired as singles earlier (from the watch worker), only the
  rest go into a new script. I think this is right; say if you want otherwise.
- `relative_hours` default 4, as asked. Set it in `[writer]` in config.toml.
