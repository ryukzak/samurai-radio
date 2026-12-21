# Integration checkpoint: merge news breaks in only when the station's repo is the focus

Branch `track/breaking-focus` (with the writer's breaking-news focus, see writer/CHECKPOINT.md). Nothing is
pushed or merged. No demo target; stub voice only.

## What changed

- `station.sh`: on a master move the merge news is `radio-writer git-news --since-commit <last>
  --air-asap-if-focus` (when the writer's `git-news --help` lists it; an older writer still gets
  `--air-asap`). The writer makes it air_asap only when the station's repo is the breaking-news focus (the
  repo the user works in now, or pinned with `radio-writer focus`); otherwise it is regular news. The
  rebuild and restart on a master move are unchanged. `STATION_ROOT` is now exported (the writer's
  `[writer.breaking] mode = "station_root"` reads it).
- `tests/g3_test.sh`: the fake writer lists `--air-asap-if-focus`; check 4 asserts station.sh passes it,
  check 9 runs a writer without it and asserts the old `--air-asap`.
- `integration/README.md`: the merge news paragraph.

## How it was tested (real output)

`make ci` at the worktree root: `failed: 0, skipped: 0`, every check PASS (player, writer 326 tests,
writer-nolocal 326, voice, g3 18 checks, tunein, e2e, contracts, schemas, shellcheck, actionlint, hygiene,
gitleaks). e2e with this branch's release writer (stub voice):

    git-news  merge news: master moved 50a53350a -> bd2699b88; writer git-news --since-commit --air-asap-if-focus
    script    scripts/git-merge-bcdbe00683853f0e.script.json: air_asap true, priority 95
    aired     aired/git-merge-bcdbe00683853f0e.aired.json, player event reason asap
    PASS: merge -> news on the air in 36 s

(the throwaway repo just merged = the most recently active repo = the focus). The not-focus case (regular
news, priority 50, the note in `sources`) is covered by writer `tests/focus.rs`
`merge_news_air_asap_only_when_the_repo_is_the_focus`, which runs the same command line.

## Decisions for you

- Merging the station's own repo while you work in another repo now gives regular news, not a break-in.
  `[writer.breaking] mode = "station_root"` brings back the old behaviour.
