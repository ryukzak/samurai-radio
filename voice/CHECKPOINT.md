# Voice track: checkpoint V2d "Jingle kinds in the voice"

Branch `track/voice`, 3 commits on top of master `297a327` ("contracts: jingle kinds ..."):
`6aff418` (code), `43157d3` (a stale real-model test fixed), `0084f5c` (`make demo-v2d`), plus
this report. The V2c report (fewer Spanish false alarms) is in git history at `88f4d3b`.

**Result:** the voice reads all seven kinds (`routine news breaking retro` + the older
`roundup aside station_id`) and copies `kind`, `routine` and `covers` into the segment. The sting
now comes from one setting per kind that the TUI can show. An unknown future kind does not crash:
it renders like news and goes out as `news`.

## 1. What was built

- **Kinds** (`src/script.rs`). `Kind` has all seven contract values plus `Unknown`, which catches
  any other value. Each kind maps to one of four families:

  | script kind | family (sting setting) | segment `kind` |
  |---|---|---|
  | routine, station_id | routine | as given |
  | news, roundup, aside | news | as given |
  | breaking | breaking | as given |
  | retro | retro | as given |
  | anything else | news | `news` (the segment schema takes only the 7 values) |

- **`routine` and `covers`** are parsed and copied into the segment when present. The voice adds
  neither field on its own: a `station_id` script stays `kind: station_id` with no `routine`. Two
  cases are dropped instead of failing the jingle, because copying them would make the segment
  invalid: an unknown `routine` value, and `covers` whose `from`/`to` is not a date-time.
- **A sting per kind** (`src/config.rs`, `src/stings.rs`). Four new choice settings in a new
  TUI group, "Stings". Each takes `chime | flash | none`:

  | key | default | applies to |
  |---|---|---|
  | `sting_routine` | chime | routine, station_id |
  | `sting_news` | chime | news, roundup, aside, unknown kinds |
  | `sting_breaking` | flash | breaking |
  | `sting_retro` | chime | retro |

  `chime` puts a chime before the voice. `flash` is the bulletin pattern: a telegraph flash
  before the voice and a chime after it, which is what breaking had before. `none` plays no sting.
  The `stings` bool stays as a master switch, moved to the "Stings" group. The old fixed rule
  (breaking flash+chime, station_id/roundup chime, aside nothing) is gone. There was no rule based
  on priority to remove.
- **`closing_outro_silence`** (Timing group, 0 to 5 s, default 1.0 s). It replaces
  `outro_silence` (0.4 s) for `routine: closing`.
- The worker log names the sting: `render fx-001-breaking (kind breaking, sting flash, ...)`.
- **`make demo-v2d`** (in `voice/`, or from the repo root). On a throwaway `$RADIO_HOME` it renders
  fx-006 (routine intro), fx-007 (news), fx-008 (retro, today) and fx-001 (breaking), plus a
  closing routine made from fx-006. It prints the sting settings and each segment's
  kind/routine/covers and length, runs `validate.py`, and plays the jingles in air order.
  `SILENT=1` plays through `mpv --ao=null`.

## 2. How it was tested (real output)

`make test`: 62 unit tests (5 new) and 2 real-model tests, all pass.
`cargo clippy --release --all-targets -- -D warnings` is clean, `cargo fmt --check` is clean, and
`shellcheck scripts/demo_v2d.sh` is clean.
```
test result: ok. 62 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.44s
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 29.35s
```
The new tests:
- `script::jingle_kinds_routine_and_covers_parse`: fx-006, fx-007 and fx-008 parse, and every
  legacy kind maps to the right family.
- `script::unknown_kind_and_routine_do_not_crash`: `weather_alert` parses as Unknown and is
  written as `news`. Routine `sunrise` is dropped, and so is a bad `covers`.
- `config::sting_per_kind_defaults_legacy_and_unknown`: checks the defaults for all 8 kinds,
  that overrides apply, and that a bad value (`gong`) gives one warning and keeps the default.
- `config::closing_gets_its_own_outro`.
- `render::every_kind_renders_a_valid_segment_with_its_sting`. This is the post-model pipeline
  with a synthetic 1 s voice (no model, real ffmpeg), on 10 scripts: fx-006, a closing routine,
  fx-007, fx-008, fx-001, fx-002, fx-003, an aside, an unknown kind and an unknown routine. It
  checks segment kind/routine/covers and that the duration matches the expected sting and outro
  (`sting_news = none` here, to check an override). It then runs `validate.py` on the output:
  `validate.py: 10 files checked, 0 errors`.
- The old `stings::sting_selection_by_kind` test was replaced by `sting_layout_per_choice`.

Fixed along the way: `tests/render_fixture.rs` still expected `effect: am_1930s` from the
defaults. That has been wrong since `eee248c` made `bake_effect = true` the default, so
`make test` failed on master. The test now expects no `effect` field, and its silence comment
matches the 0.2 s / 0.4 s defaults.

`SILENT=1 make demo-v2d` (real model, Metal):
```
== sting settings (descriptor defaults; change them in the TUI, group 'Stings'):
   closing_outro_silence = 1.0
   stings = true
   sting_routine = "chime"
   sting_news = "chime"
   sting_breaking = "flash"
   sting_retro = "chime"
14:36:07 voice: render fx-001-breaking (kind breaking, sting flash, priority 90, voice B, 4 queued after it)
14:36:32 voice: wrote .../segments/fx-001-breaking.segment.json (15.6 s audio, -15.9 LUFS, effect none (baked)) in 24.5 s
14:36:32 voice: render fx-007-news (kind news, sting chime, priority 50, voice B, 3 queued after it)
14:36:49 voice: wrote .../segments/fx-007-news.segment.json (10.0 s audio, -15.5 LUFS, effect none (baked)) in 17.4 s
14:36:49 voice: render fx-008-retro-day (kind retro, sting chime, priority 30, voice B, 2 queued after it)
14:37:12 voice: wrote .../segments/fx-008-retro-day.segment.json (12.5 s audio, -15.6 LUFS, effect none (baked)) in 22.8 s
14:37:12 voice: render demo-routine-closing (kind routine, sting chime, priority 20, voice B, 1 queued after it)
14:37:23 voice: wrote .../segments/demo-routine-closing.segment.json (7.5 s audio, -15.3 LUFS, effect none (baked)) in 10.9 s
14:37:23 voice: render fx-006-routine-intro (kind routine, sting chime, priority 20, voice B, 0 queued after it)
14:37:46 voice: wrote .../segments/fx-006-routine-intro.segment.json (12.4 s audio, -15.6 LUFS, effect none (baked)) in 22.6 s
== segments (id: kind routine covers, seconds):
   demo-routine-closing   kind=routine  routine=closing  covers=-       7.54 s
   fx-001-breaking        kind=breaking routine=-        covers=-      15.57 s
   fx-006-routine-intro   kind=routine  routine=intro    covers=-      12.39 s
   fx-007-news            kind=news     routine=-        covers=-      10.03 s
   fx-008-retro-day       kind=retro    routine=-        covers=today  12.48 s
== contracts/validate.py (dev tool):
5 files checked, 0 errors
```
`radio-voice settings --schema` passes `validate.py`. It has 14 settings, the 5 new ones included.

## 3. Decisions needed

1. **`aside` now gets a chime.** It used to get no sting. Per the contract, aside means news, so it
   follows `sting_news`. If asides should stay bare, set `sting_news = none`, or ask for a
   separate setting.
2. **`flash` adds a chime after the voice.** That is the old breaking sound, and `flash` is the
   only choice that adds a closing sting. Should there be separate before/after settings?
3. **A closing sting for `closing`?** Today the closing routine gets the routine sting (a chime
   before) and 1.0 s of silence after. A "sign-off" sting after the voice could be added later.

No contract change proposed.
