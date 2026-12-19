# Player: checkpoint S3 (the SCHEDULE replaces the timeline)

Branch `track/slots-player`, on top of `track/slots-contract` (S1). That merge was a fast-forward. Only
`player/` changed after it. Nothing was pushed or merged.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/slots-player/player && make demo-slots-player
```

It is silent and offline and takes about 3 minutes. It runs:
1. The slot unit tests, the station's slot driver tests (headless, with a fake clock) and the SCHEDULE panel
   tests.
2. The real binary, headless, in a throwaway `RADIO_HOME`. The stand-in writer (`examples/fake_slot_writer`,
   `plan --ahead 5`) fills two slots due in the next two minutes. The stand-in voice voices them. The
   player airs both in AUTO, and `contracts/validate.py` checks every file written.

To try it by hand (the TUI, MANUAL, stand-in writer and voice worker; `AO=null` for no sound):
`make demo-slots-tui`. Press Tab to reach the SCHEDULE, then try ↑/↓, Enter, F, R, e, L, X, m, a and h, and
press A for AUTO.

## What was built

| Commit | What |
|---|---|
| `d1a2137` | `src/slots.rs` and `src/slots/`: the day file model (serde, field for field the S1 schema; the contract fixture reads and writes back the same JSON). `clock.rs` reads the [schedule] table of config.toml (defaults are `fixtures/config/schedule.toml`) and expands a local day into clock slots with stable ids: 36 on a weekday, none on Saturday, and the 17:30 retro replaces the 17:30 weather. `store.rs` does the locked read-modify-write: `flock` on `<file>.lock`, re-read, change, `rev`+1, `<file>.<pid>.<n>.tmp` + rename. `rules.rs` holds the news rules (gap, cap, wait inside the window, else skip). `migrate.rs` moves `player-schedule.json` into `migrated` slots once (timed entries become hard; "after this track" and "before episode N" keep an `anchor`) and renames the file `.migrated`. `Desk` holds the user edits: lock, skip/un-skip (a user slot is deleted instead), move, add, reopen. |
| `f2df35e` | `src/station/slotting.rs`, the station's slot driver, runs once a second. It turns voicing into ready when the slot's script has a segment. A ready slot whose voice was moved aside goes back to voicing. Expired segments become missed (`expired`); a window or time that passed becomes missed (`late`). It then **arms** slots as rows of the station's schedule, which is now in memory only, so the existing airing machine airs them. Hard slots get a timed row at `at` (the radio break-in). Soft slots inside their window get "after this track" when the mix ends inside the window; otherwise a timed row now, over the ducked music. They never cut a mix. A soft slot waits for a track end only while it is due 30 s (`BREAK_IN_LEAD`) before the window closes; past that point, or when the player is ENDED or failed with no break between tracks, it airs over the music (or the silence) at once, so it cannot go missed while waiting for a track end that never comes. Anchored user slots wait for their boundary. MANUAL arms only merge, user and migrated slots and "air now"; AUTO arms every ready slot. On the program clock the old AUTO scan of `segments/` is off. News rules are checked at airing time. When the row airs the slot becomes `aired` with `aired_at`. A row nobody armed becomes a one-off slot: merge news (asap) is a `merge` hard slot, and a studio `t` or "air when voiced" is a locked `user` slot. An airing with no slot (Enter in the studio) is logged as an aired `user` slot, so the day file is the day's log. |
| `65bf04c` | `src/schedule_view.rs` draws the SCHEDULE panel in the TIMELINE's place, with the same size and focus. A slot row shows the time, a glyph (✓●◐○·–✗), a kind badge in its colour, HARD and the origin, the state with the headline or the reason, and `locked` or `aired HH:MM` on the right. The picked row gets a second line saying how it will air ("soft until 14:30 · over the mix · waits for you (MANUAL)"). Each mix is one dim line (played mixes from the history, the mix on now, the next two with times). A `── now ──` rule sits in the upper third, with ▲/▼ for more. The bottom has the legend and clickable keys. `src/ui/slots.rs` handles the keys: ↑/↓ PgUp/PgDn Home/End pick; Enter airs now (exempt from the news rules, in any mode; a slot that is not ready is filled, then airs once voiced); F runs `radio-writer plan --slot ID --json-progress`; R adds `--regenerate`; e opens the studio editor on the slot's script and locks the slot; L locks; X skips; m moves (↑/↓ ±5 min, shift ±1, enter, esc); a adds a user slot; h hides the past. A, or a click on the header's mode, toggles MANUAL/AUTO and saves it to config.toml. Clicks pick a row, a double-click airs it, the wheel scrolls. NOW's "next" line and the header show the next slot and "slots: 2 ready, 2 voicing, 2 writing". When a writer job ends, the studio voices the new script unless the voice worker is running. |
| `564b9c3` | UI tests and the new snapshots `tests/snapshots/ui-slots-170x60.txt` and `ui-slots-80x30.txt` (a pinned Friday 14:11; every state and origin). The studio integration test now expects `player-schedule.json` to be migrated. |
| `30035a7` | `make demo-slots-player`, `make demo-slots-tui`, `demo/slots-home.sh`, `demo/slots-headless.sh`, and `examples/fake_slot_writer.rs` (a stand-in for S2's `radio-writer plan`, with `show` to print the day). |
| (fix) | A soft slot armed for a track end that never came went `missed: late` without airing (seen live: the 13:32 news, held by the news gap until 13:40:22, armed for the track end, then the player ENDED with no break; missed at 13:47). The missed check ran before the fallback, and `episode_end()` gave a future end for an ENDED player. Now the fallback runs at `deadline - 30 s`, before the missed check can fire; an "at the track end" row is armed only if the end comes before that point; `episode_end()` is None unless the music is loaded and playing; and an armed track-end row falls back at once when the player is ENDED or failed. |
| `626c93b` | A studio row taken off (x) deletes its user slot, or skips any other slot with reason `user`. A studio move ([ ] { }) moves its hard slot. |

## How it was tested (real output)

- `cargo test` passes everything: 243 lib tests (26 new) and every integration test.
  - New tests in `slots::tests` (7): the fixture round-trips; 36 slots on a weekday; the [schedule] table;
    two threads × 50 locked writes keep all 100 changes (rev 100, no .tmp left); the news gap and cap; Desk
    edits; the migration of the three `When` kinds.
  - New tests in `station::slot_tests` (13):
    - AUTO soft at the track end inside the window, and soft over the mix;
    - hard at 14:25, not before;
    - MANUAL waits, Enter airs, and the reminder is missed late;
    - skip is unarmed; paused past the window is missed;
    - voiced becomes ready, and the 14:10 news holds the 14:15 news until 14:20;
    - merge news airs in MANUAL as a `merge` slot;
    - studio air now is logged as a user slot;
    - a studio move or removal changes the slot;
    - the fallback (4, each fails on the old code): held by the news gap until 14:20, armed for a track end
      that never comes, it airs over the music at 14:29:30, inside its window, and is not missed; a track
      end at 14:29:45 is not waited for; an ENDED player arms it at once and it airs over the silence; a
      slot armed for the track end airs at once when the player ends with no break. A track end inside the
      window still airs at the track end (the first test, unchanged).
  - New tests in `ui::slot_tests` (6): the snapshots; every slot key changes the file on disk; A saves
    `air_mode` in config.toml; F/R run the writer with `plan --slot … --json-progress [--regenerate]`;
    clicks, double-click and wheel.
- The old goldens are byte-identical. `git diff master -- tests/golden tests/snapshots` shows only the two new
  `ui-slots-*` files: the air-test golden, the station trace and the 80x24 / 170x60 snapshots are unchanged.
  Headless `--air-test` and `--studio-test` keep the free schedule those goldens were recorded on.
- `cargo fmt --check` and `cargo clippy --all-targets` are clean. The layering guard passes, with
  `schedule_view` added to its views and no new cycles.
- `make demo-slots-player`: PASS. Real output of its live part:
  ```
  {"event":"slot","id":"20261219-1201-news","state":"ready","text":"12:01 NEWS armed: slot 12:01"}
  {"event":"on_air","id":"slot-20261219-1201-news","kind":"news","scheduled":true}
  {"event":"aired","id":"slot-20261219-1201-news","played_seconds":2.9,"reason":"scheduled","completed":true}
  {"event":"slot","id":"20261219-1202-routine-time_check","state":"ready","text":"12:02 ROUTINE·time_check armed: slot 12:02"}
  {"event":"aired","id":"slot-20261219-1202-routine-time_check", ...}
  12:01 ✓ NEWS  clock  aired · news for 12:01: two merges, one release  (aired 12:01:02)
  12:02 ✓ ROUTINE·time_check  clock  aired · It is 12:02, Samurai Radio  (aired 12:02:02)
  10 files checked, 0 errors
  ```
- `make demo-g3` (from the repo root): PASS, 18 checks.
- Not run: `make demo-e2e`, which needs a release build of the writer. Merge news on the program clock is
  covered by `merge_news_still_airs_in_manual_and_becomes_a_merge_slot`.

## Where it differs from the spec (simplified or not done)

- **`a`** adds a soft user slot 5 min after the picked slot, carrying the studio's picked voiced jingle (ready,
  locked) or empty (F fills it). There is no dialog for kind, hard, time or brief.
- **`t` in the studio** still opens the old picker (after this track / in N min / at HH:MM). The row it makes
  becomes a locked user slot, so it works, but the "next slots" picker of 7.2 is not built.
- **Not built:** dragging a slot row, dragging a studio jingle onto a slot, the right-click "add slot here",
  and the studio's "selected slot" card. A click on a slot shows its jingle in the studio.
- **Soft over the mix** uses the same radio break-in (static and duck) as a hard slot. The spec asks for no
  flash sting.
- **Collisions** air one after the other, in the airing machine's order (no 3 s spacing). Yesterday's ready
  slots are not carried over midnight.
- **Hard slot grace.** A hard slot not ready at `at` may still air for 30 min (merge news: always). A reminder
  should stop at its event's start, but the slot does not carry that start.
- **Clock changes.** The player only makes a missing day file. Re-expanding on a `clock_hash` change is left to
  the writer, as the README says.
- **Escape hatch.** `RADIO_SLOTS=0` runs the old free schedule.

## Contract proposals (for `contracts/`, not edited)

1. **`clock_hash`.** The player uses FNV-1a 32 (8 hex digits) of the JSON of the effective [schedule] (defaults
   filled, the key order of the schema). The writer (S2) must compute the same, or the README should define it.
2. **Unslotted airings.** An airing with no slot is written as a `user` slot: `hard`, `aired`, `locked`, and
   `note` holds how it aired ("air now"). Worth a line in the README.
3. **Migrated jingle gone.** A migrated entry whose jingle is gone becomes `missed` with reason `failed`, or
   `voicing` when only its script id is known.

## Decisions needed

1. **Past empty slots.** When the player starts mid-day, empty clock slots whose window has passed become
   `missed` (`late`). A morning with no writer shows a column of ✗. Alternative: leave them empty, or call them
   `skipped` with reason `off_hours`.
2. **Soft slots over the mix** use the full radio break-in. Keep it, or add a softer duck without static?
3. **Headless tests.** `--air-test` and `--studio-test` stay on the free schedule to keep their goldens; every
   other run (TUI, headless, `make station`) is on the program clock. OK?
4. **The studio's own "SCHEDULE (n)" list** (right panel) now shows the armed rows. Rename it "ARMED", or hide
   it, on the program clock?
