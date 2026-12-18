# Writer track: checkpoint T1 "Setup + collectors"

Branch `track/writer`. This milestone makes no LLM calls; those start in T2.

## What was built

The crate `writer/` builds the binary `radio-writer`. It is all Rust and uses `gh` as a subprocess for every GitHub call.

- **`radio-writer setup`** is a six-step wizard built on `inquire`. It writes `$RADIO_HOME/writer.toml`, using an atomic `.tmp` file plus rename.
  1. **Connect.** Runs `gh auth status` and prints only the account name. The token is never read, printed or stored.
  2. **Orgs and repos.** Pick orgs from `gh api user/orgs`, plus any others typed in. Repos come from up to 300 per org, sorted by `pushed_at`, as a checklist you can filter.
     - Checked by default: public, non-archived, non-fork repos pushed in the last 14 days (at most 10).
     - Private repos are never checked by default.
  3. **Event types.** On by default: releases, merged PRs, new repos, first-time contributors, closed milestones. Off by default: pushes, comments, CI runs.
  4. **Never-announce rules.**
     - Bot logins: `dependabot`, `renovate`, `github-actions`, and any login ending in `[bot]`.
     - Title regexes (case-insensitive): `^\s*chore(\(.*?\))?!?:`, `\bbump\b`, `\bwip\b`.
     - Labels: `security`, `confidential`, `do-not-announce`.
     - Excluded repos.
  5. **Blog.** Finds the feed through `<link rel=alternate>` on https://www.health-samurai.io, falling back to common feed paths. It found **https://www.health-samurai.io/rss.xml** (RSS 2.0, 299 entries) and test-fetches it, printing the latest 3 titles. You can also enter a URL or skip the blog.
  6. **Preview.** Replays the last N days through the filters and prints a rule-based score (0 to 1) and the reason for each event.
  - **Non-interactive mode:** `--yes` with `--org`, `--repos`, `--top-repos N`, `--events`, `--bot-logins`, `--title-patterns`, `--labels`, `--exclude-repos`, `--blog-url`, `--blog-site`, `--no-blog`, `--no-preview`. It also runs non-interactively when there is no TTY.
- **Collectors.** Each collector turns its data into one `Event {id, source, kind, repo, actor, title, url, ts, labels, summary}`.
  - The `id` is `<source>-<kind>-<16 hex of sha256(natural key)>`, for example a PR's id comes from `repo#number`. It fits the `script.v1` id pattern.
  - **GitHub:** releases, merged PRs, first-time contributors, closed milestones, new org repos. Opt-in: pushes and comments (repo events API) and CI runs.
  - **Pagination:** `per_page` and `max_pages` caps, and it stops once a page is older than the window. Up to 6 repos are fetched in parallel.
  - **Blog:** RSS and Atom via `feed-rs`. `utm_*` parameters are stripped. The author name is taken from `noreply@… (Name)` and the email is never kept.
- **Store.** `$RADIO_HOME/writer.db` uses SQLite (`rusqlite`, bundled).
  - Dedupe is `INSERT OR IGNORE` on the id, and `seen_at` records the first sighting.
  - It also stores `drop_reason`, or `score` plus `score_reason`, for T2 to use.
  - A watermark (`last_collect_at`) drives incremental collects.
- **Commands:** `setup`, `collect --once [--days N]` (without `--once` it loops every 15 min), `preview --days N [--from-db | --fixtures DIR] [--show-dropped] [--json]`, and `dump-fixtures`.
- **Fixtures.** `writer/tests/data/` holds a real, sanitized sample (208 KB):
  - 7 public HealthSamurai repos and the org's new repos, 30 days, 23 recorded API responses, plus 15 blog items.
  - Private repos, emails, token-shaped strings, `api.github.com` URLs and bulky nested objects are removed, and bodies are cut to 500 characters.
  - `dump-fixtures` refuses private repos and refuses to write if anything token-shaped survives.
- **Tests.** 18 offline tests in `tests/offline.rs`. They never call `gh` or the network.

## Try it

```sh
cd writer
make test               # 18 offline tests over the real fixture dump
make demo-t1            # interactive wizard, then preview --days 7
make demo-t1-auto       # non-interactive: org HealthSamurai, 5 most recently pushed public repos, then preview
make demo-t1-collect    # collect --once twice (second pass shows dedupe), then preview --from-db
make demo-t1-offline    # same preview, fully offline, from tests/data (shows the filters dropping real bot/chore PRs)
make fixtures           # re-record tests/data (needs gh login; public repos only)
```

- The demos write to `$RADIO_HOME`, which defaults to `~/.samurai-radio`. To try them in a throwaway folder, use e.g. `make demo-t1-auto RADIO_HOME=/tmp/radio-try`.
- I ran the demos below in a scratch folder. I did not touch your `~/.samurai-radio`.

## Real output

`make test`:
```
running 18 tests
test pagination_respects_caps_and_stops_at_window ... ok
test partial_config_uses_defaults ... ok
test collect_all_dedupes_within_a_batch ... ok
test filters_rules_table ... ok
test atom_feeds_parse_too ... ok
test committed_fixtures_hold_no_secrets ... ok
test feed_discovery_from_html ... ok
test sanitize_strips_private_and_secrets ... ok
test scoring_order ... ok
test config_round_trips ... ok
test replay_real_sample_normalizes_events ... ok
test real_ranking_is_sensible ... ok
test preview_render_lists_kept_and_dropped ... ok
test filters_drop_real_bots_and_chores ... ok
test bot_releases_follow_the_allow_flag ... ok
test blog_fixture_parses_without_emails ... ok
test ids_are_stable_across_runs ... ok
test store_dedupes_by_id_and_keeps_first_seen_at ... ok
test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s
```

`make demo-t1-auto` (excerpt; each kept line also prints `why: <reason> | <age> | <url>`):
```
[1/6] Connect to GitHub (via the gh CLI; no tokens are read or stored)
  ok: gh is signed in to github.com as ryukzak
[2/6] Organizations and repositories
  orgs: HealthSamurai
  HealthSamurai: 300 repos visible
  watch: HealthSamurai/hyper-fhir-studio
  watch: HealthSamurai/aidbox-docs
  watch: HealthSamurai/hyper-fhirchat
  watch: HealthSamurai/hyper-specgraph
  watch: HealthSamurai/fhirtone
...
[5/6] Blog feed
  discovering feed at https://www.health-samurai.io ...
  feed: https://www.health-samurai.io/rss.xml  (found via link rel=alternate)
  test fetch ok: "Health Samurai", 299 entries; latest:
    2026-12-17  Health Samurai Now Available in the Microsoft Marketplace
    2026-12-16  Aidbox, Formbox, MDMbox, Payerbox & Interbox 2611: Clinical Quality Measures, Patient Mat…
    2026-12-12  Self-compaction: the agent decides what to forget
Preview: last 7 days (2026-12-11 10:48 .. 2026-12-18 10:48 UTC)
WOULD ANNOUNCE (15)
  0.66  blog_post          blog                               Health Samurai Now Available in the Microsoft Marketplace
        why: blog post; 1d old  |  1d ago  |  https://www.health-samurai.io/news/health-samurai-now-available-in-the-microsoft-marketplace
  0.62  blog_post          blog                               Aidbox, Formbox, MDMbox, Payerbox & Interbox 2611: Clinical Quality Measures, P… by Valeria Fursa
  0.60  repo_created       HealthSamurai/hyper-specgraph      New repo HealthSamurai/hyper-specgraph: Version-aware, chapter-based Knowledge … by HealthSamurai
  0.60  repo_created       HealthSamurai/hyper-ehds           New repo HealthSamurai/hyper-ehds: Hyper plugin: EHDS implementation guides and… by HealthSamurai
  0.46  blog_post          blog                               Self-compaction: the agent decides what to forget by Nikolai Ryzhikov
  0.40  pr_merged          HealthSamurai/hyper-fhir-studio    Examples, FCM package functions, additional bindings in the drawer by niquola
  0.40  pr_merged          HealthSamurai/aidbox-docs          Highly available Aidbox: TCP keepalive for database connections by Aitem
  ...
NEVER ANNOUNCE (0)
```

`make demo-t1-collect`:
```
collect 2026-12-18 10:48:17 UTC: since 2026-12-11 10:48 | fetched 15 | new 15 | already seen 0 | announceable 15 | never-announce 0 | db total 15
collect 2026-12-18 10:48:19 UTC: since 2026-12-11 10:48 | fetched 15 | new 0 | already seen 15 | announceable 15 | never-announce 0 | db total 15
```

`make demo-t1-offline` (real sample, 30 days; the filters at work):
```
WOULD ANNOUNCE (85)
  0.66  blog_post          blog                               Health Samurai Now Available in the Microsoft Marketplace
  0.62  first_contribution HealthSamurai/fhir-server-perform… First contribution from @sameeragunarathne: Run the export test on WSO2 by sameeragunarathne
  0.60  repo_created       HealthSamurai/hyper-specgraph      New repo HealthSamurai/hyper-specgraph: ...
  0.57  release            HealthSamurai/formbox-renderer     @formbox/renderer@0.4.4 by github-actions[bot]
  ...
NEVER ANNOUNCE (6)  [bot author: 5, title matches: 1]
  -  pr_merged          HealthSamurai/formbox-renderer     Version Packages  <- bot author github-actions[bot]
  -  pr_merged          HealthSamurai/fhir-server-perform… Bump next from 16.3.4 to 16.4.5 in /ui  <- bot author dependabot[bot]
  -  pr_merged          HealthSamurai/formbox-renderer     chore: remove the @formbox/htmx package  <- title matches "^\\s*chore(\\(.*?\\))?!?:"
```

**Interactive wizard:** I tested it by driving a pseudo-terminal with `expect` and accepting every default. It picked HealthSamurai, pre-checked 10 public repos pushed in the last 14 days, and went through events, rules and the blog feed, saved, and printed the preview (37 announceable events). It has not yet been run by a person.

## Known limitations

- **First-time contributors:** only authors GitHub tags `FIRST_TIME_CONTRIBUTOR`/`FIRST_TIMER`, plus non-members (`CONTRIBUTOR`/`NONE`) confirmed by one `search/issues` lookup (at most 5 per repo per run). An org member's first PR, such as a new hire's, is not detected.
- **Monorepos and chart repos publish many releases at once.** Example: formbox-renderer released 8 packages from a single "Version Packages" merge, and helm-charts published 5 chart releases in one day. Each one is a separate event today. Grouping them into one roundup belongs in T2.
- **Pushes:** GitHub's events API no longer includes commit count or messages in `PushEvent`, so a push reads "pushed commits to main". That API also keeps only about 90 days and 300 events.
- **Milestones:** only one page (100) of closed milestones per repo, because the API cannot sort by close date.
- **New repos:** these come from the whole org, not just the watched repos. Private new repos are skipped unless `announce_private_new_repos = true`.
- **Blog dates:** blog `pubDate`s are day-precision (midnight). An incremental `collect` therefore re-reads the blog over `lookback_days` (default 3); dedupe makes this free.
- **Scoring:** a simple heuristic.
  - Base score by kind; release semver adjustments (major +0.15, minor +0.05, patch −0.1, pre-release −0.25).
  - PR prefixes `feat`, `fix`, `docs`/`test`/`refactor`/`ci`, and breaking changes.
  - Age penalty of −0.04 per day, capped at −0.25.
- **Speed:** setup takes about 7 s because it lists 300 repos. A live preview takes about 3–4 s.
- **Not done yet:** this milestone does not read `aired/` or write `scripts/`. Both are in T2. No contract change is needed so far: `Event.source` (`github`/`blog`) maps directly to `script.v1` `sources[].type`.

## Decisions needed

1. **Releases published by bots.** Almost every HealthSamurai release is published by `github-actions[bot]`, and the literal "bot authors" rule would drop all of them. I kept them by default (`[filters] allow_bot_releases = true`); the bot rule still drops bot PRs, comments and so on. Keep this default?
2. **Private repos.** You can select them in the wizard, but they are never checked by default, and new private repos are not announced. Since the station is internal, should private repos be announced more freely?
3. **Release floods** (formbox-renderer packages, helm-charts). Should T2 roll them into one "N releases in X" item per repo per hour? Or should helm-charts be added to the excluded repos?
4. **New-hire welcomes.** Should a member's first merged PR also be announced? This costs one extra search call per new author.
5. **Default repo pre-check in the wizard:** public repos pushed in the last 14 days, at most 10. Is that right, or should it be the 5 newest, as in `demo-t1-auto`?
