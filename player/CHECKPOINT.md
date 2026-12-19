# Player: checkpoint R7 (studio split, refactor only)

Branch `track/p-lane`, from master `e6eb2dc`. Only `player/` changed. The behaviour is the same. The R0 net is
byte-identical: the headless air-test golden (`tests/golden/air-test.jsonl`) and the screen snapshots
(`tests/snapshots/ui-80x24.txt`, `ui-170x60.txt`) have no diff against master. `ui.rs` and every file in `tests/`
are unchanged.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/p-lane/player && make demo-r7
```

It is silent and offline and takes about 1 minute. It prints the studio files' sizes, then runs the direct
`Studio::act` / `Studio::key` tests, the studio end-to-end test, the golden and the snapshots, and checks that the
golden and snapshot files match master.

## What was built

1. **Tests first** (commit `bd3cf08`, against the old `studio.rs`): `src/studio/tests.rs`, 20 tests.
   - 18 call `Studio::act` directly, at least one per `Action`. They check the ok flag, the exact message (and that
     the LOG said it once), the headless JSON line, and what changed: files in `scripts/`, `state/gen/`,
     `state/regen/`, the schedule, the selection.
   - The writer and the voice are the stand-ins in `demo/fake-bin`. No mpv runs.
   - 2 call `Studio::key`. They cover every letter key, Tab and BackTab, Esc, the arrows in each focus, Enter, and
     the overlay on the narrow screen.
2. **The split** (commit `d382ecd`): `studio.rs` went from 1963 lines to 497.

   | File | Holds |
   |---|---|
   | `studio.rs` | The `Studio` state, reading the folders, the selection, `tick`. Re-exports, so every `crate::studio::X` path is unchanged. |
   | `studio/actions.rs` | `Action`, `act`, and one function per action (`git_news`, `regenerate`, `preview`, `drop_pending`, `write`, `edit`, `voice`, `air_now`, `schedule`, `delete`, `move_entry`, `unschedule`). Each returns a small `Did`. Also `action_json`. |
   | `studio/keys.rs` | `key`: `nav_key` (focus, scrolling, Enter), then `LETTERS`, the key-to-action table (`char` to `fn`). One function per non-trivial key. Also the x/R confirm. |
   | `studio/menu.rs` | `Menu`, `MenuDo`, `menu_key`. |
   | `studio/editor.rs` | The write dialog (`Editor`, `Draft`, the draft file) and the schedule dialog (`Picker`, `picker_key`, `suggest`). |
   | `studio/gen.rs` | `Gen`, `Slot`, `Pending`, `generate`, and what a finished job leads to (`follow_up`, `land`). |

   - `gen` is a reserved word in edition 2024, so the module is declared as `mod r#gen;`.
   - `keys.rs` is a sixth file, beyond the plan's four, to keep the key table out of `actions.rs`.
3. **`make demo-r7`** (commit `9a69c6d`).

## How it was tested

- `cargo test --locked`: all pass. That is 212 lib tests (192 before, plus 20 new) and every integration test,
  including the pty tests (`mouse_pty`, `e2e_restart_pty`) and `golden_air`.
- `cargo clippy --all-targets`: clean.
- `cargo fmt`: applied.

## Found on the way (not changed: behaviour is frozen in R7)

- `Generate { what: News, slot: Some(..) }` with no repo leaves an empty `state/gen/<id>/` dir. `generate` makes the
  dir before it checks for a repo. The next write for a place reuses the id and clears the dir, so nothing leaks for
  long. The fix is a one-line reorder, for a later item.

## Decisions needed

None.
