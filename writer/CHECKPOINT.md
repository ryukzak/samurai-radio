# Writer track: checkpoint T1b "readable preview"

Branch `track/writer`. The user said `make demo-t1-offline` was hard to read. The preview now shows a short summary, then the news grouped by kind, then one line about what was dropped. Nothing else changed: the scores, the filters and the `--json` output are the same as before.

## Try it

```
cd writer && make demo-t1-offline        # default view: summary, top 5 per kind, dropped as one paragraph
cd writer && make demo-t1-offline-all    # everything: --all --show-dropped --verbose (scores, reasons, links)
```

## What was built (`src/preview.rs`, rewritten)

- **Summary on top:** the period, the sources (repo count, which orgs are watched for new repos, the blog host) and the counts, e.g. "85 would be announced, 6 dropped: 3 blog posts · 7 new repos · 1 first contribution · 28 releases · 46 merged PRs".
- **Groups with plain headings,** in this order: Blog posts, New repos, First contributions, Releases, Closed milestones, Merged pull requests (then pushes, comments and CI runs if those are turned on). The best items come first in each group. Each item is one wrapped entry: a strength marker (`***` for score 0.6 and up, `**` for 0.45 and up, `*` below that), the age, and the short repo name. The `HealthSamurai/` prefix is dropped when the org is configured. Then the title, then `— person`, which is left out for bots and for the org itself. The "New repo X:" and "First contribution from @x:" prefixes are removed because the heading already says that.
- **Wrapping** goes by display width (`unicode-width`, which was already in Cargo.lock through `inquire`), so Cyrillic, accented letters and emoji line up. A word is never split; the only exception is a single word wider than the whole line. Width comes from `COLUMNS`, then the terminal size, then 100.
- **Limit:** each group shows its top 5, then "… and N more (use --all)". `--all` shows every item.
- **Dropped:** by default one paragraph, e.g. "Dropped 6: 5 by bots (github-actions, dependabot), 1 routine title." `--show-dropped` lists every dropped item by reason, with the bot's name or the readable filter rule.
- **New flags:** `--links` adds URLs. `--verbose` / `-v` adds the exact score and reason, the URLs and the full repo list.
- **Colour:** bold headings and a green marker, only when stdout is a terminal and `NO_COLOR` is unset. Piped output is plain.
- **One renderer** (`preview::report`) serves every route: `preview` from live sources, `--from-db` and `--fixtures` (so demo-t1, demo-t1-auto, demo-t1-collect and demo-t1-offline), and step 6 of `setup`.
- Small collector change (`src/github.rs`): new-repo descriptions were cut at 120 characters, which ended them mid-word with "…". The limit is now 350, which is GitHub's own cap.

## How it was tested (real output)

`make test`: everything passes, including 9 new tests in `tests/preview.rs`:
- a snapshot of the default output on tests/data, at the fixture's recorded "now" (`tests/snapshots/preview_default.txt`; to regenerate it run `UPDATE_SNAPSHOTS=1 cargo test --test preview`)
- the default view: top 5 per group, no raw kinds, no org prefix, no URLs or scores, and the dropped paragraph
- `--all` shows every item; `--show-dropped`; `--links` and `--verbose`
- at widths 80 and 160, every line fits and every title word appears whole
- Cyrillic, accents and emoji wrap by display width
- the binary's piped output contains no ANSI codes

`cargo fmt` and `cargo clippy --all-targets -D warnings` are clean. With a terminal (checked with `script`), there is colour; with `NO_COLOR=1` there are 0 escape codes.

`make demo-t1-offline`, the first 40 lines of the real output (51 lines in total; before this change it was 186):

```
cargo build --release --quiet
target/release/radio-writer preview --fixtures tests/data --days 30
Samurai Radio news preview: last 30 days (Nov 18 10:44 .. Dec 18 10:44 UTC)
Sources: 7 repos · new repos in HealthSamurai · blog www.health-samurai.io
News:    85 would be announced, 6 dropped: 3 blog posts · 7 new repos · 1 first contribution ·
         28 releases · 46 merged PRs
Key:     *** strong, ** fair, * weak; then how long ago it happened.

Blog posts (3)
  ***  1d  Health Samurai Now Available in the Microsoft Marketplace
  ***  2d  Aidbox, Formbox, MDMbox, Payerbox & Interbox 2611: Clinical Quality Measures, Patient
           Matching, and Payer-to-Payer — Valeria Fursa
  **   6d  Self-compaction: the agent decides what to forget — Nikolai Ryzhikov

New repos (7)
  *** 15h  hyper-specgraph: Version-aware, chapter-based Knowledge Graph plugin for Hyper (FHIR
           R4/R5/R6, FHIRPath, SMART, IGs; extensible via realm)
  *** 21h  hyper-ehds: Hyper plugin: EHDS implementation guides and Xt-EHR models for agents —
           obligations, elements, model-to-FHIR mapping with citations
  *   10d  hyper-fhir: Hyper plugin: Mirror public FHIR community sources into Postgres —
           chat.fhir.org (Zulip) and HL7 FHIR JIRA issues with comments — with search, hot
           discussions, issue-to-chat links and News digests.
  *   10d  hyper-fhirchat: Hyper plugin: search, read and query a read-only mirror of the public
           FHIR community chat (chat.fhir.org), with its service
  *   14d  fhirtone: Conformance testing toolkit for FHIR specs and IGs: suites × servers → matrix
           … and 2 more (use --all)

First contributions (1)
  ***  2d  fhir-server-performance-benchmark: Run the export test on WSO2 — sameeragunarathne

Releases (28)
  **   2d  formbox-renderer: @formbox/renderer@0.4.4
  **   2d  formbox-renderer: @formbox/theme@0.4.4
  **   2d  formbox-renderer: @formbox/hs-theme@0.5.3
  **   2d  formbox-renderer: @formbox/mantine-theme@0.4.4
  **   2d  formbox-renderer: @formbox/nshuk-theme@0.4.4
           … and 23 more (use --all)

Merged pull requests (46)
  *    2h  hyper-fhir-studio: Examples, FCM package functions, additional bindings in the drawer
           — niquola
  *   18h  aidbox-docs: Highly available Aidbox: TCP keepalive for database connections — Aitem
```

## Decisions needed

1. **Strength thresholds:** `***` is 0.6 and up, `**` is 0.45 and up. Merged PRs start at a score of 0.40, so most of them show `*`. Is that the right signal, or should each marker be relative to its group?
2. **Release bursts:** formbox-renderer publishes about 8 packages at once, so they fill the Releases group. Should the preview (and later the writer) fold releases from the same repo on the same day into one line, like "8 formbox packages 0.4.4"? That would be a scoring/grouping change, so it is left for you to decide.
3. `demo-t1-auto` still passes `--show-dropped`, so its dropped list is long. Should it drop the flag to match `demo-t1-offline`?

---

# Previous checkpoint: T2c "languages + pacing"

Branch `track/writer`. Everything from T2a/T2b still works. This milestone adds greetings and short phrases for the team's Russian and Spanish speakers, a quiet first start, roundup pacing as settings, and the two verifier fixes (status heartbeat during a claude call, process-group kill).

Still manual first: nothing runs unless the user starts `radio-writer watch` (or a one-shot command). With `quiet_start` on (the default), a first start announces nothing that already happened.

## Try it

```
cd writer && make demo-t2c
```

It writes an intro and the top 3 news scripts from the main repo (last 30 days) into a throwaway dir, with words from the real `claude` CLI. Then it runs `validate.py` and prints the four texts. `DEMO_PHRASE_CHANCE=1` (the demo default) makes every news script carry its phrase; the setting's default is 0.25. Try `DEMO_PHRASE_CHANCE=0.25` or `DEMO_LANGUAGES=es`. It never touches the repo or `~/.samurai-radio`.

## What was built

**New settings** (`src/settings.rs`, in `settings --schema`, now 14 keys; all reloaded from `config/writer.toml`)

| key | type | default | notes |
|---|---|---|---|
| `languages` | text | `"ru,es"` | comma separated; `""` = English only; unknown codes ignored |
| `phrase_chance` | number 0-1 | 0.25 | clamped to 0..1 |
| `quiet_start` | bool | true | |
| `roundup_min_events` | number | 3 | |
| `roundup_max_wait_minutes` | number | 10 | 0 = send at once |
| `roundup_max_branches` | number | 6 | |

`radio-writer intro` and `git-news` now read `languages` / `phrase_chance` from `$RADIO_HOME/config/writer.toml` too, and take `--languages` and `--phrase-chance` to override.

**Intro** (`news::intro`, used by `radio-writer intro` and the watch worker)
- English opening, then one greeting per configured language in order, then English again.
- Greetings follow the local hour: 5-11 morning, 12-17 afternoon, otherwise evening.
  - ru: "Доброе утро, друзья!" / "Добрый день, друзья!" / "Добрый вечер, друзья!"
  - es: "¡Buenos días, amigos!" / "¡Buenas tardes, amigos!" / "¡Buenas noches, amigos!"
- Claude writes the English parts and is told to copy the fixed greetings verbatim. If its reply lacks any of them, the template is used. So the foreign words on air are always the vetted ones.
- Offline template: `Good evening, ladies and gentlemen! Добрый вечер, друзья! ¡Buenas noches, amigos! This is Samurai Radio, bringing you the latest from the workshop. ... Stay tuned!`
- Length: 8 s plus 2 s per language.

**Phrases** (`src/lang.rs`)
- `lang::pick(script_id, languages, chance)`: SHA-256 of the id decides whether there is a phrase (probability `phrase_chance`), which language, and which vetted phrase. So the same script always gets the same choice. Breaking news and roundups both qualify; the intro does not.
- Vetted lists (7 each):
  - ru: Хорошего дня, команда! / Удачи, друзья! / Так держать, команда! / Отличная работа, друзья! / Вперёд, команда! / До встречи в эфире! / Берегите себя, друзья!
  - es: ¡Ánimo, equipo! / ¡Buen trabajo, amigos! / ¡Adelante, equipo! / ¡Mucha suerte, amigos! / ¡Hasta pronto, amigos! / ¡Sigan así, equipo! / ¡Que tengan un buen día!
- With claude: the prompt asks for a last line `PHRASE: ...` with at most 5 words in the target language, correct grammar, a cheer or good wish only (never news), and gives the vetted phrase as the example. Claude's phrase is kept only if it passes these checks:
  - at most 5 words and 60 characters
  - only that language's letters plus `, . ! ? ¡ ¿ -`
  - ends with `!` or `.`
  - for Spanish, `¡…!` and `¿…?` are paired
  - otherwise the vetted phrase is used.
- Offline: the vetted phrase.
- The phrase is the script's last paragraph (`\n\n` before it), so the voice can pause before switching language.
- `speak::sanitize` now keeps letters of any alphabet plus `¡ ¿` (emoji, markdown and so on are still stripped). Before this change it dropped everything non-ASCII.

**Quiet start** (`src/watch.rs`)
- On a first start (no `state/writer/seen.json`) with `quiet_start = true`, the first scan that reads a repo successfully marks every event it finds as seen and writes nothing. Log: `quiet start: N existing event(s) marked as seen; announcing only what happens from now on`.
- The intro still plays.
- Later starts (state exists) behave as before.
- `false` = the T2b backlog behaviour.

**Roundup pacing** from the settings: `Pacing { min_events, max_wait_minutes, max_branches }` replaces the constants. Changes are picked up live like the other keys.

**Verifier fixes**
- *Heartbeat:* every claude call in the worker (intro, breaking, roundup) runs inside `with_heartbeat`. A side thread rewrites `status/writer.status.json` every 10 s while the call runs: same `working` state and `current`, `updated_at` ticks, and the message gets the elapsed time, e.g. `writing: station intro (4 s)`. `RADIO_WRITER_STATUS_EVERY` (1-30 s) overrides the interval; it exists for the tests.
- *Process group:* `claude` is spawned with `process_group(0)`.
  - On cancel (SIGTERM/SIGINT) or timeout, the worker sends `SIGKILL` to the whole group, then reaps it.
  - After a normal exit, any group members still running are killed too, so a stray grandchild cannot keep the pipes open and hang the reader.
  - New `llm::ask_claude_with(bin, …)`.
  - New direct dependency: `libc 0.2`, which was already in Cargo.lock through signal-hook.

## How it was tested (real output)

`make test` (offline and silent; worker tests use `--offline` or a fake `claude` shell script, never the real CLI):

```
test result: ok. 22 passed   (unit: lang greetings/phrases/checker/rate, settings T2c keys, plan + pacing, sanitize keeps Cyrillic/¡)
test result: ok. 4 passed    (tests/git_news.rs)
test result: ok. 2 passed    (tests/llm.rs)
test result: ok. 18 passed   (T1 offline)
test result: ok. 6 passed    (tests/watch.rs, real worker processes)
4 files checked, 0 errors    (validate.py target/test-news)
17 files checked, 0 errors   (validate.py target/test-watch)
```

What each requested test does:
- **Intro has the configured greetings.**
  - `lang::tests::greetings_by_hour` checks the hour rule and the exact template.
  - `git_news::intro_greets_the_configured_languages…` checks `es` alone in the morning: `Good morning, ladies and gentlemen! ¡Buenos días, amigos! This is Samurai Radio…`, with no Cyrillic. It also checks `ru,es` in the afternoon, in order.
  - `watch::quiet_start…` checks the worker's intro with the defaults. Real output: `intro: Good afternoon, ladies and gentlemen! Добрый день, друзья! ¡Buenas tardes, amigos! This is Samurai Radio, bringing you the latest from the workshop. ... Stay tuned!`
- **Phrase choice is deterministic, with a rate near `phrase_chance`.**
  - `lang::tests::phrase_choice_is_deterministic_and_near_the_chance` uses 4000 ids at chances 0.1, 0.25 and 0.5. The rate is within ±0.03 of the chance, and the ru/es split within 0.5 ±0.08. The same id always gets the same pick; chance 0 and no languages mean never.
  - `git_news` checks the offline news on a temp repo: identical text on repeat, the vetted phrase as the last paragraph exactly when `pick` says so (`4 of 7 offline news scripts carry a phrase at chance 0.5`), never at 0, always at 1.
  - `llm::claude_phrase_is_checked` uses a fake claude. `PHRASE: Так держать, друзья!` is kept. `Keep it up, team!` and a 7-word Russian news sentence are replaced by the vetted phrase.
  - `lang::tests::vetted_phrases_pass_the_checker` runs every vetted phrase and greeting through the checker.
- **Quiet start** (`watch::quiet_start_announces_nothing_old_but_a_new_merge`)
  - No config file: after 3 scans the only script is `station-intro`, and the log says `quiet start: 5 existing event(s) marked as seen`.
  - A merge made while the worker runs: exactly 1 new script, `git-merge-…`.
  - After a restart, no second quiet-start line and nothing new. `validate.py`: 3 files, 0 errors.
  - The two T2b tests now set `quiet_start = false` and still pass, so the backlog behaviour is unchanged.
- **Pacing** (`watch::roundup_pacing_follows_the_settings`, real worker; plus the unit test `pacing_settings_are_honoured` for `max_branches` and the wait rule)
  - Settings: `roundup_min_events = 3`, `roundup_max_wait_minutes = 60`.
  - A new branch with one commit gives 2 events, which wait for 3 scans (`2 waiting`).
  - A second branch brings it to 4 events: one roundup covering alpha and beta.
  - The test then rewrites the file live with `roundup_max_wait_minutes = 0`. A lone new branch goes out at once (`roundup on the gamma track`).
- **Heartbeat during a slow claude, and group kill** (`watch::status_heartbeat_during_a_slow_claude_and_group_kill_on_sigterm`). The fake claude starts `sleep 300 &` (the grandchild), sleeps 5 s, then answers.
  - During the intro call: `heartbeat: 5 distinct updated_at during the call, last message Some("writing: station intro (4 s)")`. The test asserts at least 3.
  - Claude's intro is used, and the finished call's grandchild is dead.
  - Then a merge triggers a second call. SIGTERM mid-call: the worker exits 0 in under 3 s, the grandchild is dead, the status is `stopped`, and the cancelled news is not written.
  - `llm::timeout_kills_the_whole_group`: a 1 s timeout kills the fake and its grandchild.

Real `make demo-t2c` (2026-12-18 afternoon, real claude, main repo, phrase chance 1):

```
written (words by claude, es phrase): …/git-merge-1092ba4a641c8554.script.json
written (words by claude, es phrase): …/git-merge-6d3b3107b4d170e8.script.json
written (words by claude, ru phrase): …/git-merge-c6c49ac25212f21c.script.json

4 files checked, 0 errors

--- station-intro (station_id, ~12.0 s) ---
Good afternoon, ladies and gentlemen! Добрый день, друзья! ¡Buenas tardes, amigos! This is Samurai Radio... bringing you the latest news from the Samurai workshop, where this very station is being built. Stay tuned!

--- git-merge-1092ba4a641c8554 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... the player track has joined the main line, twelve commits strong! Our player can now jump ahead in a tune, keep a playlist, and pick up where you left off. And now... back to the music!

¡Buen trabajo, equipo!

--- git-merge-6d3b3107b4d170e8 (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... the player track has joined the main line, eight changes strong! Our radio now fades gently on play and pause, and skips any troubled episode all by itself. Splendid work, ladies and gentlemen... and now, back to the music!

¡Bravo, equipo!

--- git-merge-c6c49ac25212f21c (breaking, ~18.0 s) ---
Flash! This just in from the Samurai workshop... the writer track has joined the main line, seven commits strong! Our station can now read the workshop's own code news and turn it into words fit for the air... Ladies and gentlemen, back to the music!

Так держать, команда!
```

All three phrases are claude's own and passed the checks. The intro's greetings are the fixed ones, as required.

## Decisions needed

1. **Voice track: mixed-language text.** Scripts now contain Cyrillic and Spanish words: in the intro, and as the last paragraph of some news. The voice track must render them, which Qwen3-TTS supports. It may want to split on the `\n\n` paragraph break or switch language per sentence. No contract change is needed (`text` is any string), but the voice owner should know. Should the contract README say that `text` may contain ru/es?
2. **Claude's phrase or always the vetted one?** Claude's own phrase is used when it passes the checks (5 words, right alphabet, punctuation). The checks cannot judge grammar. If you want zero risk on air, I can make the phrase always come from the vetted lists, with claude only writing the English. Which do you prefer?
3. **Languages beyond ru/es.** Only `ru` and `es` are recognised, because each needs vetted greetings and phrases. Other codes are ignored. Should the descriptor's help text list them, or should `languages` become a multi-choice once the settings contract has one?
4. **Greeting time zone.** The greetings use the worker machine's local time. Teammates in other time zones hear "Добрый вечер" on the host's evening. OK?
5. **Quiet start scope.** Quiet start applies only when there is no `state/writer/seen.json`. Deleting that file is how to "start fresh". Should the TUI get a "forget what was seen" action, which would need a small contract addition?
6. **Test-only env knob.** `RADIO_WRITER_STATUS_EVERY` exists so the heartbeat test runs in seconds. It is harmless in production (the default is 10 s). Keep it?
