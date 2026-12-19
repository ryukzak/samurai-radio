# Writer track: checkpoint S2 "radio-writer plan fills the program-clock slots"

Branch `track/slots-writer`. It merges `track/slots-contract` (S1: the slots v1 contract and
`docs/slots-design.md`), then adds commits that change only `writer/`. Nothing is pushed or
merged. (L3's checkpoint: `git show 53f1073:writer/CHECKPOINT.md`.)

## Try it

```
cd writer && make demo-slots-writer            # fake clock, fixture inbox, template words, ~5 s after the build
cd writer && make demo-slots-writer CLAUDE=1   # step 2 with words by the signed-in claude
```

## What was built

- **`src/slots/`** (new module):
  - **`clock.rs`** reads the `[schedule]` table of config.toml. A missing table gives the
    built-in clock, and a unit test checks that it equals
    `contracts/fixtures/config/schedule.toml`. It checks the schema's bounds, computes the
    `clock_hash`, and expands one local date into clock slots. Daily entries replace hourly
    ones; on a default weekday that gives 36 slots, and none on a Saturday. It also re-expands
    a day after the clock changes: it adds new future slots, removes future slots that are
    still empty, marks future slots that had work as `superseded`, and never changes past
    slots.
  - **`day.rs`** holds the slot and day-file types and the single write path. Each write takes
    `flock` on `slots-YYYY-MM-DD.json.lock`, re-reads the file, and applies the change. It sets
    `updated_at` on each changed slot, bumps `rev`, then writes `<name>.<pid>.<n>.tmp` and
    renames it. If nothing changed, nothing is written.
  - **`plan.rs`** is the planner, described below.
  - **`oneoff.rs`** adds hard one-off slots:
    - Calendar reminders: `origin: reminder`, with `event_uid`, in state `voicing` with the
      reminder script. A moved or cancelled meeting marks the slot `superseded`; if the meeting
      moves back, the slot returns.
    - Breaking news from `watch`: `origin: breaking`, `at` = now.
- **`radio-writer plan`** implements the spec's flags: `--until HH:MM | --ahead MIN`,
  `--slot ID...`, `--regenerate`, `--date`, `--dry-run`, `--json-progress`, `--json` and
  `--no-llm`. Three hidden flags support tests and demos: `--now`, `--no-refresh` and
  `--weather-fixtures`.
  - Exit codes: 0, 1 on an error, 3 when another plan holds `state/writer/plan.lock`
    (`{"code":"busy"}`), and 64 for a usage error.
  - Slots are handled soonest first:
    1. Pick candidates: empty slots, not locked, not merge news. Planned or writing slots left
       by a dead run are reset first.
    2. Apply the policy:
       - `always` fills the slot.
       - `if_news` builds a pool from the inbox: items not archived, not aired, not already in
         a non-slot script, not in a planned..aired slot of that day, and at most 24 h old.
         The top 3 by score go into the slot. With an empty pool the slot waits until
         `at - 5 min`, then is `skipped` with `nothing_new`.
       - `if_due` (weather) compares a fingerprint of the repo weather with the last weather
         slot filled today (`state/writer/plan.json`). If it is the same, the slot gets
         `nothing_changed`.
    3. Check the news rules (`news_gap`, `news_cap`) and record the reason.
    4. Move the slot planned → writing, write the script with no lock held, then mark it
       voicing.
  - The scripts:
    - Each slot's script is `scripts/slot-<id>.script.json`, with `air_hint {mode: at}`.
    - `expires_at` is never earlier than the end of the window + 15 min.
    - It is written in the voice of the slot's time: the time check says the slot's time, and
      "N minutes ago" is counted from the slot's time.
    - Regenerating writes `-r2`, `-r3` and so on, with `replaces`.
  - The fold: items from a missed or skipped slot go back to the pool. The next news slot takes
    them and carries the note "covers stories from 15:45".
  - Words come from the existing generators: the compose news composer, `routine`,
    `weather::script` and `retro`. The backend (claude, local or template) follows
    `[writer.llm]`; `--no-llm` uses templates and never calls `gh`.
  - A dry run writes nothing: no day file, no lock file, no config.toml and no inbox refresh.
- **`radio-writer watch`** runs the same plan code every 60 s. `--no-plan` turns it off. The
  lookahead is `[schedule] lead_minutes` (default 45), the contract's name for it. The watch
  logs the slots that went to voicing or skipped. When the TUI's plan holds the lock, it skips
  that minute. The watch's calendar poll and the `reminder` command now also create the
  reminder slot, and a breaking script also creates the breaking slot.

## How it was tested (real output)

- `cargo test`: every suite passes. That includes 127 lib unit tests (4 new in
  `slots::clock`), the new `tests/slots.rs` (14 tests), and the existing `cal` and `watch`
  suites. `cargo clippy --all-targets` is clean. The `tests/slots.rs` tests:
  - **Fill and idempotency:** it fills the lead window; a second run leaves the day file
    byte-identical and writes no new script.
  - **Empty pool:** the slot waits, then gets `nothing_new`.
  - **Fold:** the next news slot takes the same stories, and no item is in two live slots.
  - **Gap:** merge news at 15:54 gives 15:45 `news_gap` while 16:15 takes the items. Merge news
    at 15:42 does not block 15:45, which airs from 15:52.
  - **Cap:** two news in the hour with cap 2 gives `news_cap`.
  - **Locks and regenerate:** a locked slot is untouched. Regenerating a locked slot writes
    `-r2`, which `replaces` the old script, and the slot stays locked. A ready slot stays
    ready and its `script_id` becomes `-r3`. `--regenerate` without `--slot` exits 64.
  - **Fill now:** `--slot` on a slot the user skipped fills it; an unknown slot exits 1.
  - **Dry run:** a snapshot of every file in the home is identical before and after, and in the
    JSON plan 16:15 waits because its items went to 15:45.
  - **Dates:** `--until 09:30` at 23:00 touches both files; `--date` on Monday works.
  - **The user wins:** a stub claude skips and locks the slot in the middle of writing. The slot
    stays `skipped (user)` and the script is deleted.
  - **Busy and flock:** a second plan exits 3 with `busy` while the first finishes with claude.
    Two writers each run 100 locked updates and every change is kept (rev 200).
  - **Weather and retro:** the weather fills once, then gets `nothing_changed`. The retro reads
    the configured repo.
  - **Watch:** the watch writes slot scripts on the real clock.
  - `tests/cal.rs`: the reminder slots are hard and carry `event_uid`. A moved meeting gives
    `superseded`, and moving it back brings the slot back to `voicing`.
- `python3 contracts/validate.py` reports 0 errors on the `state/` and `scripts/` of every
  test home (`make test` now loops over `target/test-slots/*`), and the demo's own step 7
  reports "6 files checked, 0 errors".
- `make demo-slots-writer` exited 0. Highlights:
  - Step 2 filled 15:45 news and the 16:00 time check ("It's four o'clock at Health
    Samurai ..."), skipped 15:30 weather with `failed` (no repos configured), and left 16:15
    waiting ("decides at 16:10").
  - Step 3: "day file byte-identical (no rev bump)".
  - Step 4: 16:15 took the stories, with the note "covers stories from 15:45".
  - Step 6: "17:15-news -> skipped | reason: news_gap | note: too close to merge news at 17:24"
    while 17:45 took the new item.
  - With `CLAUDE=1`, both slots got `"words":"claude"`.

## Decisions needed

1. **Free news versus slot news (duplicates).** `watch` still writes its per-event git news
   and roundups as before, and they do not cite inbox item ids. A news slot can therefore
   re-tell a merge that the watch already wrote, or that merge news covers. Proposal: when the
   player reads slots (S4), the watch stops its free news while `[schedule] enabled`, and keeps
   breaking news and merge news. Until then nothing changes for today's player.
2. **AUTO on today's player.** Slot scripts are ordinary ready jingles to today's player. In
   MANUAL they wait for the user; in AUTO the old player may air them at any gap, not at the
   slot time. If that is unwanted before S4, run `watch --no-plan` (or set `[schedule] enabled
   = false`) until S4 merges.
3. **The spec's gap example contradicts its own rule.** Section 10 says merge news at 13:12
   skips 13:15. Under the rule in section 4 ("no point in [at, at + window] at least 10 min
   from it"), 13:22 qualifies, so 13:15 is filled and airs from 13:22. I implemented the rule,
   and the tests use 15:54 to show a skip. Please confirm, or ask for "at itself must be 10 min
   clear".
4. **When late kinds are decided.** Weather (`if_due`) and the retro are decided 10 min before
   `at`, not 45: the weather then describes the state near airing and calls `gh` once instead
   of every minute, and the retro covers the afternoon. News and the time check fill as soon
   as they enter the lead.
5. **Weather `if_due` is compared with the last weather slot that was filled** (voicing, ready
   or aired), not only the last one aired, so a voiced weather report that has not aired yet
   is not repeated.
6. **A news slot holds at most 3 items, and items older than 24 h are not news**
   (`MAX_ITEMS`, `POOL_HOURS`).
7. **Inbox refresh.** `plan` refreshes `inbox/items.json` when it is older than 10 min and a
   repo is configured, so the watch refreshes the inbox about every 10 min, which includes
   `gh` calls.
