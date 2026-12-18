# Writer track: checkpoint T3e "A headline on every jingle"

Branch `track/writer`. The user's words: "For each jingle generate short text line, which should
shown in music position line." The player shows the line while the jingle airs; this milestone
is the writer's part only: every generated script now has the optional script v1 `title`. The
voice already copies `title` into the segment.

## Try it

    cd ~/src/samurai-radio-wt/writer/writer && make demo-t3e            # offline, ~5 s
    cd ~/src/samurai-radio-wt/writer/writer && ONLINE=1 make demo-t3e   # + real claude, ~1-2 min

## What was built

- `src/headline.rs` (new).
  - `clean` makes any headline fit the title line. It folds the text to one line and removes
    quote marks, backticks, markdown and emoji. An apostrophe inside a word stays ("Ivan's"). It
    also drops a leading "Title:" and a trailing full stop.
  - If the result is still over 60 characters, it is cut on a word boundary, without a dangling
    "and", "the", "to" or a half-open bracket at the end. An empty result means no headline.
  - `for_event` makes the deterministic headline for one git event:
    - a merge uses its own summary: "Merge track/writer: T3d names in the news (verified)" gives
      "Writer track: T3d names in the news";
    - a "Merge branch 'x'" or "Merge pull request #N from o/x" merge has no summary, so it uses
      the first real change instead, or "X merged into the main line";
    - a tag gives "Release v1.2.0 is out";
    - a new branch gives "Work begins on the voice track";
    - commits give "3 commits on the player track: ...".
  - The T3d names rule applies when the result fits: "Ivan ships the writer track: ...",
    "Olga and Kenji ship ...", "Ivan and crew ...", "Ivan tags release v0.3.1". Each headline has
    a list of candidates, and the first one that fits whole wins. So a name is dropped before the
    story is cut.
  - `for_roundup` gives "Workshop roundup: voice track and player track", or "... N stories from
    Ivan and crew" when the full list does not fit.
  - `from_text` makes a headline from the first sentence of spoken words, without "Flash!", "This
    just in" or "Ladies and gentlemen". Only polish uses it.
- Claude's reply format is now `{"text": ..., "title": ...}`.
  - The system prompt (`llm::SYSTEM_PROMPT`) sets the title rules: at most 60 characters, plain,
    no quotes or emoji, newspaper-headline style in the station's voice, the two example
    headlines, and a person's first name when the facts credit one.
  - The language-phrase request now says the `PHRASE:` line goes at the end of "text".
  - `llm::split_reply` reads the object even inside ```json fences or prose.
  - It stays backward compatible: a `{text}` reply without a title, or the older plain-text reply,
    still works. The words are used as before, and the headline comes from the template.
- `Gen.text()` keeps Claude's cleaned title. `Gen::headline(fallback)` returns it, or the cleaned
  template headline when the words are a template, Claude gave no title, or the reply was
  unusable. Every script builder sets `title` this way.
- Each command's template headline:
  - intro: "Good afternoon from Samurai Radio";
  - closing: "Samurai Radio signs off for the day";
  - station id: "You are tuned to Samurai Radio";
  - time check: "Time check: twenty to five at Health Samurai";
  - git-news (singles and roundup): `for_event` / `for_roundup`;
  - `--since-commit` restart news: singles, or "Back on a fresh build: ...";
  - retro: "Today in review: 3 merges, 1 release, 6 commits". It keeps as many whole counts as fit,
    never "4 commits, 2 new";
  - weather, from the stormiest repo: "Storm over codegen: 1 build still failing", "Sunny skies
    over X: 12 green builds", "Calm seas across the workshop".
- `polish` asks Claude for "title" too. Its output JSON is now `{text, notes, title, seconds}`
  (plus origin and target_seconds with `--json-progress`). The title is always there: Claude's
  cleaned title, or else the first sentence of the polished text.
- Other places that now show the title:
  - the `done` JSON line: `title` of the first script, and `title` in each entry of `scripts[]`;
  - the stderr summary: a `  title: ...` line;
  - `show`: a `title:` line, and the new `show --brief`, which prints id, title and the first 60
    characters of text (the demo uses it).
- The writer never adds a title to a hand-written script. It does not write those scripts: the
  desk does. Polish returns a title the desk may copy, and when it does not, the player falls back
  to the first words.

## How it was tested

- `make test`: all green. Lib 66 (4 new in `headline`, 1 new in `llm`, polish parsing extended),
  plus every integration suite. New: `tests/t3e.rs` (3 tests).
  - `every_command_writes_a_title_of_at_most_60_chars` runs intro, closing, station-id,
    time-check, git-news, `--since-commit --air-asap` (a 4-item roundup), retro day and week, and
    weather (recorded CI). It checks that every script has a title of 1 to 60 characters with no
    quotes or markup, and checks the exact headlines.
  - `claude_title_is_used_cleaned_or_derived_when_missing` uses a stub claude in four cases:
    `{text,title}`, a messy title, `{text}` with no title, and plain text. In every case the
    origin is claude, the words are claude's with no JSON in them, and the title is claude's,
    the cleaned one, or the template headline.
  - `polish_returns_a_title_with_or_without_claude_giving_one` covers polish.
  - `tests/git_news.rs` `check_script_v1` now requires a title of at most 60 characters on every
    offline script.
- `contracts/validate.py`: 0 errors on all the test output dirs, including the new
  `target/test-t3e/*` (17 files).
- `cargo fmt --check` and `cargo clippy --all-targets --release -- -D warnings` are clean.
- Unit tests check headlines made from typical merge, PR and CI titles:
  - "Merge track/writer: T3d names in the news (verified)" gives "Writer track: T3d names in the
    news", or with Ivan, "Ivan ships the writer track: T3d names in the news";
  - "Merge branch 'feature/live-seek'" gives "Live seek feature: Seek in the live stream";
  - "Merge pull request #42 from org/fix/ci-cache" with only a fmt commit gives "Ci cache fix
    merged into the main line", or "Olga ships the ci cache fix";
  - a tag gives "Release v1.2.0 is out";
  - an 80-character word is hard-cut to 60.

### Real output: `make demo-t3e` (offline part)

    $ radio-writer intro
       station-intro
           title: Good afternoon from Samurai Radio
           text:  Good afternoon, ladies and gentlemen! Добрый день, друзья! ¡
    $ radio-writer routine closing
       routine-closing-20261218
           title: Samurai Radio signs off for the day
           text:  Good evening to you, ladies and gentlemen! That brings our b
    $ radio-writer routine station-id
       routine-station-id-20261218-1641
           title: You are tuned to Samurai Radio
           text:  You are listening to Samurai Radio ... broadcasting from the
    $ radio-writer routine time-check
       routine-time-check-20261218-1641
           title: Time check: twenty to five at Health Samurai
           text:  It's twenty to five at Health Samurai ... and you are listen
    $ radio-writer git-news --since 1d --max 3
       git-merge-61ad254b4e04a686
           title: Olga and Kenji ship the writer track: Names in the news
           text:  Flash! From the Samurai workshop ... The writer track was me
       git-merge-c51e9be9d1996a92
           title: Maria and Giga ship the voice track: The announcer on Metal
           text:  Flash! From the Samurai workshop ... The voice track was mer
       git-merge-166190f2fab7b02e
           title: Ivan and Anna ship the player track: Seek and a playlist
           text:  Flash! From the Samurai workshop ... The player track was me
    $ radio-writer git-news --since-commit BASE --air-asap   (the restart roundup)
       git-merges-2d6bf9ff37558e65
           title: Back on a fresh build: 4 stories from Ivan and crew
           text:  Welcome back, ladies and gentlemen ... Samurai Radio returns
    $ radio-writer retro --period day
       retro-day-20261218
           title: Today in review: 3 merges, 1 release, 6 commits
           text:  And now, a look back at today on Samurai Radio! In the Samur
    $ radio-writer retro --period week
       retro-week-2026-w51
           title: This week in review: 3 merges, 1 release, 8 commits
           text:  And now, a look back at this week on Samurai Radio! In the S
    $ radio-writer routine weather   (recorded CI runs of atomic-ehr/codegen)
       routine-weather-20261218-18
           title: Storm over codegen: 1 build still failing
           text:  And now the weather in the repos! A storm front over codegen
    11 files checked, 0 errors

    == 2. claude's headline (a stub claude, canned replies; git-news --max 1)
       reply {text, title}:
       git-merge-61ad254b4e04a686
           title: Writer desk learns to put fresh news first
           text:  Flash! This just in from the Samurai workshop ... the writer
       reply with a messy title (quotes, emoji, 77 characters): cleaned and cut on a word
       git-merge-61ad254b4e04a686
           title: Flash! The writer desk learns, at long last, to put
           text:  Flash! This just in from the Samurai workshop ... the writer
       reply {text} with no title: the template headline
       git-merge-61ad254b4e04a686
           title: Olga and Kenji ship the writer track: Names in the news
           text:  Flash! This just in from the Samurai workshop ... the writer
       the older plain-text reply: the template headline
       git-merge-61ad254b4e04a686
           title: Olga and Kenji ship the writer track: Names in the news
           text:  Flash! This just in from the Samurai workshop ... the writer

    == 3. polish (stub claude): the output JSON carries a title
    (pwith)    {"text":"Ladies and gentlemen ... Olga has finished the voice workshop today! Come and listen.","notes":"period voice","title":"Olga ships the voice workshop","seconds":5.6}
    (pwithout) {"text":"Ladies and gentlemen ... Olga has finished the voice workshop today! Come and listen.","notes":"period voice","title":"Olga has finished the voice workshop today","seconds":5.6}

### Real output: `ONLINE=1 make demo-t3e` (the real claude, this repo's last 3 merges)

    == 4. ONLINE: the real claude on this repo's last 3 merges (git-news --since-commit)
       ab9fa3b Merge track/player-asap: E2E test merge -> restart -> merge news on air (verified)
       5152cff Merge track/writer: T3d names in the news (verified)
       bd12b07 Merge desk W1: g never overwrites, newer news first, labelled fallback, progress + cancel (verified)
       git-merge-a48b1d77ac18d623
           title: Aleksandr puts fresh news first at the writer desk
           text:  Flash! Ladies and gentlemen, Samurai Radio is back on the ai
       git-merge-474741d2eebac7ad
           title: Aleksandr teaches the news desk to name names
           text:  Flash! Ladies and gentlemen, Samurai Radio is back on the ai
       git-merge-2658f043b17b5039
           title: Aleksandr puts the player through its paces
           text:  Flash! Ladies and gentlemen, Samurai Radio is back on the ai
    3 files checked, 0 errors
    $ radio-writer polish --kind news --text 'Ivan made the writer give every jingle a short headline for the player.'
       {"text":"This just in, ladies and gentlemen! Ivan has set the writer to a fine new task... every jingle now carries a short headline for the player. Keep your eyes on the dial, folks, and you will see them!","notes":"Recast in the 1930s newsreader voice and kept within 50 words. The draft gave no time, so I added none.","title":"Ivan gives every jingle a headline","seconds":15.2}

The three stories print oldest first: the restart news airs in history order.

## Decisions needed

1. Claude now replies with a JSON object for every jingle, not plain words.
   - A reply that is not such an object is still used as plain words, so nothing breaks.
   - If Claude ever wraps the words oddly, the existing sanitizer (empty or too long) still falls
     back to the template.
   - OK to keep JSON as the one format?
2. All three real stories open the same way ("Flash! Ladies and gentlemen, Samurai Radio is back
   on the ai..."). That is the restart news's own prompt, not this milestone, but the rolling
   titles now make the repetition easy to see. Should the restart singles vary their opening
   (each is told the others)? That would be a small separate writer change.
3. The orchestrator's list mentioned "regenerate", "--from" and a calendar "reminder". The writer
   CLI has none of these. Regenerate in the player desk re-runs these same commands, so it gets
   titles. No reminder routine exists yet; when one is built it gets a headline through the same
   `Gen::headline` path.
4. Contract: no change is needed. `title` is the existing optional script v1 field (max 200 in the
   schema; the writer keeps it to 60). One proposal: should the schema say "at most 60 for the
   title line", or stay at 200 for desk titles?
