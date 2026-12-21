# Writer track: checkpoint "Breaking news follows the repo you work in (focus)"

Branch `track/breaking-focus` (writer, integration/station.sh, contracts, docs; player untouched). Nothing
is pushed or merged. No demo target (not asked); no voice model run, no audio rendered.

Ask (user): "split regular (just from all inputs) and breaking news (from the current working dir)";
breaking news follows the repo the user works in right now, not a fixed repo.

## What changed

- `src/focus.rs` (new): the FOCUS. `[writer.breaking] mode = "focus"` (default): a pin
  (`$RADIO_HOME/state/focus.json`, contracts/focus.v1) wins, else AUTO: among the local clones of
  `[[writer.repos]]` (globs expanded; linked worktrees found under each clone's common git dir and grouped
  under its entry) the one with the newest mtime of its git dir's `HEAD`, `index`, `logs/HEAD` (+
  `refs/heads`, `refs/tags` for a main checkout; a worktree by its own git dir) within
  `focus_window_minutes` (default 30). Nothing active: no focus, nothing breaks in. `mode = "station_root"`
  ($STATION_ROOT, else the checkout the binary sits in), `mode = "off"`. `pin_hours` (default 0 = never).
  Pure Rust (no git subprocess); fetches (`refs/remotes`, `FETCH_HEAD`) do not count.
- `radio-writer focus [<path>] [--for 2h] [--clear] [--json]`: shows "breaking news: <repo> (auto|pinned|
  station root)" and why ("auto: last activity 14:05 in ~/src/x", "pinned at 14:05 until 16:05"); a path of
  no entry is an error listing the repos. `radio-writer doctor` has a `breaking` line.
- The gate (`Gen.focus`): `news::news` (watch, `git-news` window) makes `breaking` only a merge/tag of the
  focus repo that scores breaking, and then also `air_asap: true` + the inbox item id in `sources[0].id`;
  any other repo's would-be breaking story is `news` with a `station` source "regular news, not breaking:
  <repo> is not the breaking-news repo; breaking news comes only from <focus> (auto) now".
  `compose::from_items` (desk `git-news --from` without `--kind`): a "breaking" hint (red CI, fresh release)
  breaks in (air_asap) only for an item of the focus repo, else `news` + the note. Explicit kinds stand.
- Dedupe: a story that broke in carries its inbox item id, so `sources::annotate` marks the item used by a
  non-slot script and the news slots' pool skips it (merge news after a restart too).
- `git-news --since-commit --air-asap-if-focus` (what station.sh now asks): air_asap only when a repo that
  has the commit is the focus; else regular news (priority 50) with the note. `--air-asap` unchanged.
- Watch: resolves the focus at start and every scan (logged when it changes); the status file gets the
  optional `breaking_focus` {line, how, mode, repo, clone, last_activity, expires_at}.
- `GitEvent` gains `repo` (common git dir) and `sha` (merge commit); `script::Source` gains optional `id`.

## How it was tested

`cargo fmt`, `cargo clippy --all-targets --locked -- -D warnings` clean; `cargo test`: all green (lib incl.
2 new focus config tests). New `tests/focus.rs` (9 tests, fake repos in temp dirs, mtimes set with
`touch -t` against a fixed clock 2026-12-18T12:00Z): auto picks the most recently active clone; outside the
window no focus (fetch files ignored); pin wins, `--clear` back to auto, expired pin ignored, unknown path
lists repos; a worktree's own activity counts for its repo; modes station_root and off; breaking only for
the focus repo (other repo downgraded with the note); other repos' "breaking" hints downgraded (explicit
kind stands); dedupe via `used_in`; `focus` CLI (+ `--json`, `--for`, modes from config.toml, bad mode);
`git-news --since-commit --air-asap-if-focus` air_asap 95 when focus, regular 50 + note when not; outputs
pass contracts/validate.py. Goldens updated (intended): `git-news.txt`, `merges-roundup.txt` gain the item
ids, `git-news.txt` and `desk-from.txt` gain `air_asap: true` (the temp repo is the active one).
`make ci` at the worktree root: see integration/CHECKPOINT.md.

## Decisions for you

1. The watch does not follow CI: a red CI on the default branch breaks in only when the desk writes it
   (`git-news --from`, its "breaking" hint) for the focus repo. Want the watch to poll CI of the focus repo?
2. An explicit kind (desk `--kind breaking`, a clock slot of kind breaking) is never downgraded, and it does
   not set air_asap. OK, or should the gate apply to explicit picks too?
3. Only stories that broke in carry the inbox item id; the watch's regular news does not (unchanged), so a
   regular watch story can still be retold by a news slot, as today. Add ids to all watch news?
4. Manual `git-news` (window) also follows the gate: a fresh merge of the focus repo is breaking AND
   air_asap. Keep, or make air_asap watch-only?
5. Pin expiry default none (`pin_hours = 0`); auto window 30 min. Fine?
