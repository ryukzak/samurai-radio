# Player: checkpoint P3d, "Timeline manages jingles" (kinds, played history, one config.toml)

Branch `track/player` (worktree `samurai-radio-wt/player`), crate `player/`. Master `d74dd3e` (PFX break-in, V2e,
T3b, T3c, desk contracts, V-a, the STATION update line) is merged in. Only `player/` changed.

## Try it

```
cd player
make demo-p3d             # the station TUI in a throwaway RADIO_HOME (AO=null is silent)
make demo-p3d-headless    # silent, offline: the P3d tests with their transcript, then the validated studio flow
make test                 # everything (174 tests), silent and offline
```
`make demo-p3d` builds a fresh home with `demo/p3d-home.sh`. Its `config.toml` is the contract fixture, and `aired/`
holds two past jingles, one of them skipped. The demo uses the real `radio-writer` / `radio-voice` when they are built,
and the stand-ins in `demo/fake-bin/` when they are not. Your own `~/.samurai-radio/config.toml` is never read or
written by the demo or by the tests: they use a temporary `RADIO_HOME` only. Open a 170 x 60 window and try:
- **Timeline = the jingle manager.** Pick a planned jingle row (with keys or a click) and use the keys below. They
  always act on the `▸` row, even after another action (such as adding a jingle) selected something else:
  - `[` / `]` to move it ±1 min, and `{` / `}` for ±5 min. You can also drag the row onto another row. The plan
    redraws at once with the new clock time.
  - `t` for "after this track", "in N min" or "at HH:MM". Double-click (or `▶ air now`) airs it now.
  - `R` writes the text again: same kind, routine and sources. The old files go to `state/replaced/`, and the jingle
    is back to text only.
  - `v` voices it again, `e` edits the text, `o` previews it (heard through the radio sound, not aired, no `aired/`
    record), and `x` removes it.
  - The right-click menu has all of these.
- **New jingle at a place:** select a row, then press `a` or click its `[+]`. The dialog title names the place:
  `ADD A JINGLE after this track · ~16:44, before #77 Artist 77`. A row's `[+]` means "just before this row". Pick a kind: news, a routine (intro /
  closing / station id / time check / weather), retro (today / this week), or write your own. A placeholder row
  shows `writing… N s`, then `voicing…`, then `ready`. The jingle is scheduled exactly there (after this track, or
  at the row's time). A failure shows `failed: …` on the row (`x` removes it) and goes to LOG. Nothing blocks the UI.
- **Kinds:** badges appear everywhere: `ROUTINE·intro`, `NEWS`, `BREAKING`, `RETRO·today`, `REMINDER 11:30`, and
  `OTHER·…` for a kind this player does not know yet. In the studio, `g` is news, `i` the routine menu and `r` retro.
  An older writer that lacks the command shows "writer: command not available".
- **Played history:** every airing in `aired/` (this run and earlier runs) is a dimmed past row in the timeline,
  showing how it aired (air now / scheduled / after track / skipped at 0:06). Pick one to read its full text. The
  studio marks aired jingles (`✓ aired 14:05 ×2`). `h` hides aired jingles, and `f` cycles the kind filter.
- **When a jingle was written (your request):** each jingle that has not aired shows `✎ 12 min ago` in the studio
  list, and `· written 12 min ago` above its text. Timeline jingle rows end with `· ✎ 12 min ago`. The time is
  relative under 4 hours (`just now`, `12 min ago`, `2 h 05 min ago`). After that it is the clock time (`09:12`), with
  the date if it was another day (`Dec 17 09:12`). It is computed live and never stored.
- **One progress bar:** only the full-width header bar is left. The NOW panel shows what comes next instead (next
  jingle in N min · kind, next episode). While a jingle airs, the bar is the jingle's (`JINGLE · kind · 0:07 / 0:18`).
  `←`/`→` seek ±5 s inside the jingle, a click or drag on the bar seeks too, and `k` skips the rest (fade out, music
  back up, `aired/` records `completed: false` at mm:ss).
- **Clock times only:** timeline rows show their clock time, with no stored "in 5 min". A live relative hint appears
  only on the NOW "next jingle" line and in the schedule list.
- **config.toml (CFG):** the Settings tabs write `[player]`, `[writer]` and `[voice]` in place. Comments, order and
  other tables are kept, and the write goes through tmp + rename. The file is checked every second. An outside edit
  applies live (LOG: `config.toml: reloaded, player settings applied`). An unknown key gets one warning. Bad TOML is
  reported in one line (`not valid TOML: … at line 3, column 8`) and the last good values stay. The Settings footer
  shows `config.toml: reloaded 15:47:13` or the error. On first run the old `config/<track>.toml` and `writer.toml`
  are migrated (race-safe), and every key is documented with a comment.
- **Writer tab, repos list:** this edits `[[writer.repos]]`, the `github = "owner/name"` entries and their local
  `paths` (`~` and globs work). `enter` edits, `x` removes, and `[+]` adds. Each entry checks its paths:
  `2 git clones ✓` or `✗ not a git repo: ~/src/x`. The save message says the same.

## Test output (real, `make demo-p3d-headless` and the CFG tests)

```
=== kinds, badges, timeline (aired rows, slots, clock-only times)
  fx-001-breaking.script.json        breaking  BREAKING           aired kind breaking
  fx-002-roundup.script.json         news      NEWS               aired kind roundup
  fx-003-station-id.script.json      routine   ROUTINE·station id aired kind station_id
  fx-004-expired.script.json         news      NEWS               aired kind aside
  fx-005-git-merge.script.json       breaking  BREAKING           aired kind breaking
  fx-006-routine-intro.script.json   routine   ROUTINE·intro      aired kind station_id
  fx-007-news.script.json            news      NEWS               aired kind roundup
  fx-008-retro-day.script.json       retro     RETRO·today        aired kind roundup
  fx-009-reminder.script.json        routine   REMINDER 11:30     aired kind station_id
  fx-010-redeploy-news.script.json   news      NEWS               aired kind roundup
....jingle written (now 15:00):
     -20 s before: just now
      40 s before: just now
     750 s before: 12 min ago
    3900 s before: 1 h 05 min ago
   14340 s before: 3 h 59 min ago
   14400 s before: 11:00
   57600 s before: Dec 17 23:00
.
=== jingle seek (±5 s) and skip (fade, aired as skipped)
seek inside a jingle, then skip it:
  on air: BREAKING at 2 of 10.7 s (the header bar is the jingle's)
  → : [SegmentSeek(7.0), Log(Object {"event": String("jingle_seek"), "length": Number(10.7), "to": Number(7.0)})]
  bar click at 80 %: seek to Some(8.56)
  skip: ["aired", "unduck"]
  aired/fx-001-breaking.aired.json: {   "aired_at": "2026-12-18T12:00:00.000Z",   "completed": false,   "id": "fx-001-breaking",   "kind": "breaking",   "played_seconds": 6.5,   "script_id": "fx-001-breaking",   "transcript": "Stop the presses, Samurai listeners! ... Fresh off the wire: Aidbox just shipped a brand new release! The changelog is longer than my mustache, and twice as handsome. ... Back to the music!",   "v": 1 } 
.
=== the timeline manages jingles (regenerate, move, add at a slot, drag, older writer, marks, filter, suggestions, when written)
 ▸  NEWS                written by hand         ✎ just now        text only - press v
  NEWS  written by hand · hand-20261218-144236 · written just now
.jingle written (now 15:00):
     -20 s before: just now
      40 s before: just now
     750 s before: 12 min ago
    3900 s before: 1 h 05 min ago
   14340 s before: 3 h 59 min ago
   14400 s before: 11:00
   57600 s before: Dec 17 23:00
.generate at a place in the timeline:
  placeholder: ROUTINE·time check writing… 0 s
  landed: ROUTINE·time check intro · ready 0:02 · ✎ just now
  retro at 15:54:46: RETRO·this week day summary · ready 0:02 · ✎ just now
  write my own: NEWS written by hand · ready 0:02 · ✎ just now
.  failed placeholder: ROUTINE·closing failed: writer: command not available (routine closing) · x removes
.mouse: drag a planned jingle, [+]:
  press   (  9,14) on Some(TimelineRow { index: 1, entry: Some(2), jingle: Some("script:hand-20261218-144240") })
  release (  9,19) on Some(TimelineRow { index: 4, entry: None, jingle: None })
  -> moved to after this track
  click   ( 78,13) on AddAt(0)
  click   ( 79,13) on Some(AddAt(0))
..move ±1 / ±5 min and after this track:
  ]: 15:55 NEWS written by hand · text only - press v · ✎ just now
  }: 16:00 NEWS written by hand · text only - press v · ✎ just now
  [: 15:59 NEWS written by hand · text only - press v · ✎ just now
  {: 15:54 NEWS written by hand · text only - press v · ✎ just now
  ] on the after-track jingle: at 16:24
  t + after this track: back after the track
.regenerate (fake writer and voice):
  R on the timeline row: ROUTINE·intro intro · writing… · ✎ 11:00
  new text: (intro, 15:42:40) Good morning, ladies and gentlemen! Доброе утро, друзья! ¡Buenos días, amigos! This is Samurai Radio, warming up the tubes for another day at Health Samurai. Stay tuned!
  state/replaced/: ["intro-1.m4a", "intro-1.script.json", "intro-1-seg.segment.json"]
  v: ROUTINE·intro intro · ready 0:02 · ✎ just now
  hand-written and library: refused with a reason
..aired marks, ×N, h and f:
  ✓ aired 15:37 ×2; timeline rows for both airings
  h hides aired; f: routine → news → breaking → retro → all
  after a restart: ["ROUTINE·station id “You're listening to Samurai…” · aired", "ROUTINE·station id “You're listening to Samurai…” · skipped at 0:01"]
.
=== config.toml
  in-place write seen after 11.167µs
  rename-over seen after 6.25µs
.repos: is each path a git repo?
  ["<tmp>/sansara"] -> Ok("git repo ✓")
  ["<tmp>/sansara", "<tmp>/sansara-*"] -> Ok("3 git clones ✓")
  ["<tmp>/sansara-?"] -> Ok("2 git clones ✓")
  ["<tmp>/notes"] -> Err("not a git repo: <tmp>/notes")
  ["<tmp>/gone-*"] -> Err("nothing at <tmp>/gone-*")
  [] -> Ok("")
.config.toml edited outside (as the 1 s watch sees it):
  LOG: ["ready", "config.toml: unknown key [player] volume_knob (ignored)", "config.toml: reloaded, player settings applied"]
  settings: ┃                      ║  s/esc back  space play/pause  +/- volume  q quit   config.toml: not valid TOML: TOML parse error at line 3, column 8 (  ║                      │
  settings: ┃                      ║  s/esc back  space play/pause  +/- volume  q quit   saved to config.toml at once · config.toml: reloaded 15:47:13        ║                      │
.writer tab: repos list ([[writer.repos]]):
  |┃16:28   ♪  ROUTINE·sta║  Repos  github = GitHub news, paths = local clones (globs ok); enter edit, x remove                                      ║                      │
  |┃         “You're liste║    HealthSamurai/sansara      ~/src/sansara, ~/src/sansara-*  2 git clones ✓                                             ║                      │
  |┃17:29   #76 Artist 76 ║    ryukzak/samurai-radio      ~/src/samurai-radio, ~/src/samurai-radio-wt/*  10 git clones ✓                             ║                      │
  |┃18:30   #75 Artist 75 ║    [+] add a repo (owner/name: ~/src/clone, …)                                                                           ║                      │
  click   ( 28,21) on Some(SettingRow(4))
  -> added healthsamurai/aidbox: ~/src/aidbox
  click   ( 28,19) on Some(SettingRow(2))
  click   ( 28,20) on Some(SettingRow(3))
  -> ["HealthSamurai/sansara: ~/src/sansara, ~/src/sansara-*", "atomic-ehr/codegen: ~/src/codegen", "healthsamurai/aidbox: ~/src/aidbox"]
  click   ( 28,21) on Some(SettingRow(4))
  -> "not-a-repo" refused: not owner/name
.
=== the studio flow, validated
--- python3 contracts/validate.py scripts/ segments/ aired/
9 files checked, 0 errors
studio test exit 0, validate exit 0
```

## Fix round 3 (verifier findings: boundary order, pending rows, overlapping writes)

1. **A jingle at a later track boundary is tied to the track, not to a time.** The `[+]` on `#78` used to store an
   absolute time (`When::At`), so after a 15 s pause or a seek back the jingle slid inside the previous track
   (`#79 continues … 0:12 left`). The slot is now `When::BeforeEpisode { url, label }`. In the schedule file it is
   `{"type": "before_episode", "url": "…78-datassette.mp3", "label": "#78 Datassette"}`. The timeline puts the jingle
   right before that episode's row, whatever the estimates. The station turns it into an "after this track" entry
   when that episode is the one starting (`Schedule::reach_boundary`). It also does this if the listener skipped
   past the boundary, so the jingle airs at the next track end. Only "in N min", "at HH:MM" and rows inside a track
   still store a clock time. The `[+]` on the next episode stays "after this track". **Old schedule files still load**
   (the new variant is additive; tested with a v1 file).
2. **Pending rows have a stable id.** Each add-at-slot write gets an id from a counter. The row id is
   `pending:<id>`, not its list position, so when an earlier write finishes the `▸` stays on its own row.
   `DropPending { id }` drops that write only. `x` on a pending row now asks first:
   `press x again to drop routine closing for before #77 Phonaut`.
3. **Each add-at-slot write has its own out dir** (`state/gen/<id>/`), as Regenerate does with `state/regen/<id>/`.
   When the write ends, its one script is renamed into `scripts/` and scheduled at its slot. Diffing `scripts/` before
   and after is gone for these writes, so two overlapping writes can no longer get each other's script. A dropped
   write's dir is removed, and what its job writes later is never scheduled. `g`/`i`/`r` without a slot still write
   straight into `scripts/`.
4. **Minors.** With the LOG focused, `[ ] { } R v o e x t` refuse (`the LOG is focused: tab to the timeline or the
   studio, then pick a jingle`) instead of acting on the studio selection. While the timeline `▸` is on a music
   row, the studio shows no `▸` (it showed the first jingle as a stand-in). All estimated times are whole seconds:
   track starts, the jingles between tracks, and "continues" rows. A stored clock time is shown exactly. The add
   dialog at a boundary names the place once: `ADD A JINGLE before #77 Phonaut · ~22:23`.

Tests (new; all in `make demo-p3d-headless`):
- `a_jingle_at_a_track_boundary_keeps_its_place_and_the_pick_its_row` (timeline, extended): `#78`'s slot is
  `BeforeEpisode`. Besides the 50 jittered redraws, it also covers a 15 s pause, a 10 min seek back, both together,
  and a 5 min pause with a seek forward. In every case the jingle stays right before `#78`:
  ```
  50 redraws with ±1 s jitter: #78 estimated at 3 different seconds; the jingle stayed before it, every pick on its row
  pause 15 s, position 1800: [… "18:01 #79 continues from 31:07, 30:12 left", "18:32 NEWS boundary · …", "18:32 #78 Artist 78 (1:01:18)", …]
  pause 15 s, position 1200: [… "18:01 #79 continues from 21:07, 40:12 left", "18:42 NEWS boundary · …", "18:42 #78 Artist 78 (1:01:18)", …]
  ```
- `a_jingle_before_a_later_episode_waits_for_that_boundary` (station): a jingle placed before the episode after next
  does not hold the first track end. After a pause and a seek back it is still not due. At the next track end it
  holds the music (`between_tracks`) and airs.
- `old_files_load_and_a_boundary_slot_waits_for_its_track` (schedule): a file with `after_track` and `at` entries
  loads. A `before_episode` entry round-trips, is never timed or due, and becomes after-track only at its boundary.
- `a_pending_pick_survives_an_earlier_write_finishing` (ui): two writes at slots (time check 0.2 s, retro 3 s, set
  with FAKE_WRITER_SLEEP through a small wrapper), with `▸` on the retro's row. The time check lands, and `▸` is
  still on the retro (`after the time check landed, ▸ pending:2 = RETRO·this week writing… 0 s`). The first `x` asks,
  the second drops the retro, and the time check stays scheduled. The retro's script is never scheduled, and
  `state/gen/` ends up empty.
- `two_overlapping_writes_schedule_their_own_scripts` (ui): both writes take 1 s, and the studio looks only after
  both are done. Before this fix, both new scripts would have been in `scripts/` at that point. Now each lands at its
  own slot exactly once: `time check: AfterTrack`, `retro week: BeforeEpisode { …76.mp3, "#76 Artist 76" }`.
- `jingle_keys_refuse_while_the_log_is_focused` (ui): a studio jingle is selected and the LOG is focused. `R x v t e
  o` open nothing, start no job, and leave the schedule as it was.
- `on_a_music_row_the_jingle_keys_refuse_and_touch_nothing` (extended): with `▸` on a music row, only one `▸` is on
  the screen (the timeline's). It fails without the fix.
- `an_older_writer_says_command_not_available`: `x` on the failed placeholder now needs two presses.

Driven in tmux at 170x60 (`radio-player --ao null` in a `demo/p3d-home.sh` home, fake writer and voice,
FAKE_WRITER_SLEEP=6):
- I added a time check at `#78`'s `[+]` and then a retro "this week" at `#77`'s `[+]` while the first was still
  writing. Both landed in their own places (`before #78 Datassette` and `before #77 Phonaut` in SCHEDULE), each
  voiced (`ready 0:02`).
- Then I paused for 16 s and seeked back 12 × 30 s (20:14 to 14:21). The order was unchanged:
  `21:43 ROUTINE·time check` was right before `21:43 #78 Datassette`, and the retro was right before `#77`.
  Estimated times moved by 6 min as a block.
- I started a station-id write after this track and, 3 s later, a "closing" write before `#77`, with `▸` on the
  closing row. The station id landed and `▸` stayed on `ROUTINE·closing writing… 4 s`. The first `x` showed
  `press x again to drop routine closing for before #77 Phonaut`, and the second `routine closing for before #77
  Phonaut: removed`. When its job ended, nothing was scheduled and `state/gen/` was empty.
- With `tab tab` to the LOG, `R` gave `the LOG is focused: tab to the timeline or the studio, then pick a jingle`.
- `state/player-schedule.json` held `before_episode` entries (with url and label) next to `after_track` ones.

All green: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` clean, `make test` 174 passed,
`make demo-p3d-headless` exit 0.

Seen, not fixed (not in this round's list): with fast repeated seeks, the timeline's past part gets one
zero-length row per seek (`#80 Nicolas Tilly · played 19:50–19:50`). This was already the case before this round.

## Fix round 2 (verifier findings in the real TUI)

1. **Timeline keys no longer hit a jingle that is not on the `▸` row.** Before, with `▸` on a music row the studio
   selection was empty, and `Studio::index()` fell back to the first jingle in the list, so `R` / `x` / `v` / `o` / `e`
   hit it (at 170x60: `▸` on `#79 Corticyte`, `R` rewrote the scheduled 22:21 intro). Now, with the timeline focused,
   the jingle keys (`[ ] { } R v o e x t`) resolve only from the `▸` row. On a music row, a row that is gone, or with
   no pick, they refuse with `pick a jingle in the timeline first` and touch nothing. `R` and `x` never fall back to
   the first studio jingle anywhere (the studio pane included). `R` on a voiced jingle now asks first:
   `press R again to write intro again (its voice is dropped)`. `x` already asked before deleting (unscheduling a
   timeline entry stays one key: it deletes no file).
2. **The `▸` pick is a row identity, not an index.** Each timeline row has a stable `id` (`entry:7`, `pending:0`,
   `now`, `ep:#78 Datassette`, `cont:entry:7` for the music after entry 7, aired/past rows by their fixed time). The
   pick stores the id and is resolved to a row at draw and key time, so `] { }` and drawing land on the same row as
   estimates move. **Boundary order is stable:** estimated track ends are rounded to whole seconds, equal times keep
   a fixed order (older entry first), and a timed jingle within 5 s after an estimated track start stays *before*
   that track (shown at the boundary). A jingle placed "before #77" stays before it.
3. **config.toml warnings:** `[[writer.repos]]`, `[writer.sources.*]`, `[writer.calendar]`, `[writer.desk]` and
   `[writer.people]` are the writer's own tables and are no longer reported as unknown keys on reload. A real typo
   (`tyop`) still is.

Tests (new or changed):
- `on_a_music_row_the_jingle_keys_refuse_and_touch_nothing` (ui): a voiced, scheduled intro; `▸` on a music row,
  then with no pick: `R R x x v o e t ] {` each refuse, open no dialog, and leave the schedule, `scripts/`,
  `segments/` and `state/replaced/` unchanged. The studio pane with nothing chosen: `R x` refuse too. Real output:
  ```
  ▸ on a music row (or no pick): R v o e x t [ ] refuse:
    ▸ #78 continues from 26:12, 37:54 left
    a music row: R R x x v o e t ] { -> 'pick a jingle in the timeline first', nothing changed
    no pick: R R x x v o e t ] { -> 'pick a jingle in the timeline first', nothing changed
    studio pane, nothing chosen: R x refuse too
    ▸ on the voiced intro: R asks first (press R again ...)
  ```
- `timeline_keys_act_on_the_picked_row_after_generating_at_a_slot` (kept; it now runs on the id-based pick): pick A,
  generate a time check at another `[+]`, then `]` moves A and `x` unschedules A.
- `a_jingle_at_a_track_boundary_keeps_its_place_and_the_pick_its_row` (timeline): a jingle at `#78`'s slot, plus one
  mid-`#79` (so a "continues" row exists). It runs 50 redraws with the position jittered by -1.0 to +1.0 s. The
  jingle stays right before `#78`, and the picks (the jingle, `#78`, `#79 continues`) resolve to the same rows every
  time: `50 redraws with ±1 s jitter: #78 estimated at 3 different seconds; the jingle stayed before it, every pick on
  its row`. With the 5 s slack set to 0, the test fails (`jitter 0.6: … #78 …, NEWS boundary …`).
- `the_writers_own_tables_are_not_unknown_keys` (config): the fixture `[writer]` plus calendar/desk/people tables
  gives `unknown ["tyop"]` only.
- `regenerate_replaces_the_text_and_resets_the_voice` and `move_a_planned_jingle_by_keys` now pick the row in the
  timeline (they used to select in the studio with the timeline focused, which is now refused), and press `R` twice
  on the voiced intro.

Driven in tmux at 170x60 (`make demo-p3d AO=null`, the fake writer and voice):
- `▸` on `#77 Phonaut`, `a` and then routine: intro. The intro row sits at 22:35, before `#77`, and `▸` stays on `#77`.
  Then `R x v o e` on `#77`: LOG `pick a jingle in the timeline first` ×5, nothing changed.
- `↑` to the intro, then `R`: `press R again to write intro again (its voice is dropped)`. A second `R`: `regenerated …
  (old files in state/replaced/…)`. `]`: `moved intro at 22:36`, and `▸` follows it. `↓` to `#77 continues`, then `x`:
  refused. `↑`, then `x`: `unscheduled intro`.
- A time check at `#78`'s `[+]`: 20 captures, 1 s apart, all show the same order (`time check` before `▸ #78`).
- An outside edit of `config.toml`, adding `[writer.calendar]`: LOG `config.toml: reloaded, player settings applied`,
  with no unknown-key warning.

All green: `cargo fmt`, `cargo clippy --all-targets -- -D warnings` clean, `make test` 169 passed,
`make demo-p3d-headless` exit 0 (`9 files checked, 0 errors`; it now runs the music-row test too).

## Fix round (verifier findings)

- **Blocking: timeline keys hit the wrong jingle.** The `▸` row came from `timeline_pick`, but `[ ] { } x R v o e t`
  acted on `studio.selected`. Adding a jingle at a slot moved `selected` to the new jingle, and a picked music row left
  `selected` on an old jingle. Fix (`ui.rs`, `sync_pick`): before every key while the timeline has focus, the
  selection is set from the `▸` row. A jingle row selects its entry or jingle, and a music row selects nothing, so
  `]` and `x` do nothing there. A right-click on a timeline row also selects that row, so the menu's keys act on it.
  New test `timeline_keys_act_on_the_picked_row_after_generating_at_a_slot` (in `demo-p3d-headless`). Without the
  fix it fails. Real output:
  ```
  ▸ row A, generate at another slot, then ] and x act on A:
    ▸ NEWS written by hand · text only - press v · ✎ just now
    [+] AddAt(0)
    click   ( 79,13) on Some(AddAt(0))
    ]: A 16:16:02 -> 16:17:02, the time check stays At { at: 2026-12-18T15:05:02.777478Z }
    x: unscheduled written by hand; the time check stays
    ▸ on a music row: ] and x leave the schedule alone
  ```
- **Branch behind master:** master (`b4025f3` T3c, `a71ee43`, the desk contracts, V-a, `d74dd3e`) is merged in.
  Master's new fixture `fx-011-desk-v2` (a breaking script with draft, origin, replaces and air_hint) is read as
  `BREAKING`, and the fixture-count test is now 11.
- **Which boundary `[+]` means:** the add dialog's title now names the clock time and the row the jingle lands
  before. Real output: `title: ADD A JINGLE after this track · ~16:44, before #77 Artist 77 (1:01:17)`.
- **`state/replaced/` stamp:** the folder name now uses local time (`20261218-155127.666`), the same clock as LOG and
  the UI.
- **Hermetic writer-tab test:** tests point `~` at the temp home (a test-only thread-local in `config.rs`; the
  product still uses `$HOME`). The test makes `src/sansara` and `src/sansara-2` there and expects
  `2 git clones ✓`. The real home is no longer read.
- **Fake writer titles:** `demo/fake-bin/radio-writer` titles its jingles after the request:
  `ROUTINE·time check time check`, `RETRO·this week this week in review`. These were `intro` / `day summary` before.
- **"When written" (your request: relative if under 4 hours):** this was already done and is unchanged. Rows show
  `✎ just now / 12 min ago / 3 h 59 min ago`, then a clock time, then a date once the jingle is older than a day.
- All green after the merge: `cargo fmt --check`, `cargo clippy --all-targets` clean, `make test` 166 passed,
  `make demo-p3d-headless` exit 0 (`9 files checked, 0 errors`).

## Merge with master (PFX)

- Kept both sides in `station.rs` and `deck.rs`: P3d's `SegmentSeek`/`SegmentStop` and PFX's `Static*` outs.
- Master's voice-queue labels: P3d's `timeline::Progress` gained `auto_voice`. With `radio-voice watch` running, a
  text-only jingle shows `in voice queue` (timeline, studio, headless snapshot), and a new script logs `wrote …: in the
  voice queue`. Failed and writing states still take precedence.
- `kind.rs` test: master added fixture fx-010 (news), so the fixture count is now 10.

## Known limitations

- Drag-to-move drops the jingle at the target row's slot (its time, or "after this track"). There is no
  minute-precise drag; use `[ ] { }` for that.
- A segment (`seg:`) has no `created_at` in the contract, so its "written" time is the segment file's mtime. Library
  jingles show none.
- The git check is a filesystem test (`<path>/.git` exists) and does not run `git`. Globs work only in the last path
  part (`~/src/sansara-*`).

## Decisions needed

- Contract (proposal): an optional `created_at` on segment v1. Today the player falls back to the file mtime.
- Is "written" wanted on aired jingles in the studio list too? Today that column shows the `✓ aired` mark once a
  jingle has aired, and the written time stays above its text.

# Previous milestone: PFX, "Radio break-in" (music -> jingle -> music)

Branch `track/player-fx` (its own worktree), crate `player/`, 4 small commits on top of master `e8b3474`. Only
`player/` changed. The audio path is in `station.rs`, `deck.rs`, `mpv.rs` and `player_settings.rs`, plus the new
`transition.rs` and `render.rs` modules. No UI file was restructured: the new settings show up in the existing
settings screen as one more group.

## What it sounds like

Before, the music just ducked over 0.7 s and the voice started. Now the station sounds like someone breaking into the
broadcast:

```
 t (s)   0          1.2        2.0                    voice end  +0.6         +2.1
         |-- static in --|-- cross --|-- voice ... ----|-- tail --|-- music return --|
 static  0 ........./‾‾‾‾‾ peak ‾‾‾‾‾\_ under (0) _____/‾‾ peak ‾‾\.................0
 music   100 % ‾‾‾‾‾‾‾‾‾‾‾‾‾‾\_______ 15 % (duck) ______________________/‾‾‾‾‾‾‾ 100 %
 voice                              ▶ loadfile                       ■ ends
 whistle (tuning_sweep, off by default)                       /‾\__ (in the tail)
```
1. **Static in, 1.2 s:** a radio-static bed (pink hiss band-passed 400 Hz to 5 kHz, plus crackle, like the live
   am_1930s beds) starts silent *under* the music and rises to its peak.
2. **Cross, 0.8 s:** with the static at its peak, the music ducks to 15 %, as if the signal is being overtaken.
3. **Voice:** the jingle starts, and the static settles to the "under voice" level within 0.3 s. That level is 0 by
   default, because baked segments carry their own noise and dry `am_1930s` ones get it from the live chain.
4. **Out:** when the voice ends, the static comes back for a 0.6 s tail (an optional tuning whistle glides through it).
   Then the music returns to 100 % over 1.5 s while the static fades away.

**Between episodes** ("after this track"), there is no music to duck: static in (1.2 s), then the voice, then the 0.6 s
tail. The next episode starts as the static fades out under it. All the ramps are smoothstep (no corners), with a 50 ms
minimum so a 0 setting never clicks. The same path is used everywhere: air now, scheduled, auto (`segments/`), after
this track, and settings previews (previews write no `aired/`).

**Settings > Player > Transition** (all saved to `config/player.toml` like the others; the key names are final for
P3d's `config.toml`): `transition` (Radio break-in, on), `static_in_seconds` 1.2, `overlap_seconds` 0.8,
`static_peak` 0.5, `static_under_voice` 0.0, `static_out_seconds` 0.6, `music_return_seconds` 1.5, `tuning_sweep`
(off). They take effect from the next break. **Radio break-in off** gives back the old duck exactly (fade time, no static).

## Try it

```
cd player
make demo-pfx             # renders 3 x 20 s WAVs and plays out/pfx-demo.wav out loud (AO=null: silent)
make demo-pfx-headless    # silent, offline: 3 live break-ins through real mpvs, transcript of every command
make radio                # (repo root) the real station: j, pick a jingle, enter -> hear the break-in
make test                 # everything (140 tests), silent and offline
```
To listen:
- **`player/out/pfx-demo.wav`**: music, then the break-in, then fx-001 (10.7 s), then music.
- `player/out/pfx-demo-sweep.wav`: the same break with the tuning whistle.
- `player/out/pfx-demo-between.wav`: "after this track" (no music under it, the next episode after the tail).

The WAVs are rendered offline (`radio-player render-break`). ffmpeg renders the sources from the **same lavfi graphs**
the live static mpv plays (`transition::static_source` / `sweep_source`) and decodes the jingle. The levels come from
the **same pure `Timeline`** the station follows, converted the way mpv does (cubic volume). The music is a generated
four-chord tune, so the demo works offline; `--music FILE` uses any file instead. mpv's `--ao=pcm` is not used because
it does not run in real time, so it cannot capture three mpvs driven by the wall clock. The live path is proven by the
headless tests below.

## How it works

- `src/transition.rs` (new, pure): `Ramp` (linear for the old fades, smoothstep for the break), `Curve` (ramps in
  sequence that hold in between), and `Transition::{break_in, under_voice, break_out}`. These return the music, static
  and whistle curves plus the voice / music-back instants. `Timeline` lays out a whole break as a pure function of
  `t` (`at(t) -> {phase, music, noise, sweep, voice}`). The unit tests and the WAV render use it.
- `station.rs`: `duck` is now a `Curve`, with new `noise` and `sweep` curves. `duck_for` becomes `break_in` when
  the setting is on. `Ducking` lasts until the voice time. On air, the static settles under the voice. `finish`
  builds the break-out, and `Restoring { until, between }` covers the static tail between episodes (then the next
  episode). New outs: `StaticStart`, `StaticVolume`, `StaticSweep`, `StaticStop`. The static's mpv volume is
  `listener volume x static curve x pause fade`, so a pause fades it with the music. Its mpv stops once it is silent and
  nothing airs.
- **Pause / seek / skip:** space during static-in or cross cancels the break (the music goes back to 100 % and the
  static to 0 over 0.2 s, and the jingle waits). Space on air pauses the voice and fades the static with the music.
  Resume brings both back. A seek or skip on air moves the music only. The break-out then always returns the duck to
  1.0 and the static to 0 (tested).
- `deck.rs`: a **third mpv** plays the static as `av://lavfi:<static graph>`, with an `@radio` af that mixes in the
  whistle through `volume@sweep` (moved by `af-command`). It boots 1 s after the other two, or at the first break if
  that comes sooner, so three mpvs never start at once. Its commands are fire-and-forget (`mpv.rs`:
  `set_filter_nowait`, `filter_command_nowait`), so the loop never waits on it.
- `headless.rs`: a music volume is printed when the music's own ramps settle (the static may still move).
- `main.rs`: the `radio-player render-break [--out WAV] [--jingle A] [--music A] [--seconds N] [--break-at S]
  [--sweep] [--between]` subcommand.

## Test output (real)

`make test`, all silent (`--ao null`) and offline:
```
unittests src/lib.rs   test result: ok. 115 passed; 0 failed   (6 transition, 5 station break-in, 1 render new)
tests/p2.rs            test result: ok. 6 passed; 0 failed
tests/p3.rs            test result: ok. 4 passed; 0 failed
tests/p3_tabs.rs       test result: ok. 1 passed; 0 failed
tests/p3b.rs           test result: ok. 5 passed; 0 failed
tests/p3c_pty.rs       test result: ok. 2 passed; 0 failed
tests/pfx.rs           test result: ok. 3 passed; 0 failed   (new)
tests/play_fixture.rs  test result: ok. 4 passed; 0 failed
```
`make demo-pfx-headless`: the first live break-in, through three real mpvs. These are the commands the station sent,
with t in seconds since the break began (volume steps under 10 not shown):
```
  0.001  static start (lavfi bed, volume 0)
  0.001  log {"event":"duck","id":"voice-preview","style":"break_in","voice_in":2.0}
  0.270  static volume 10.27
  0.631  static volume 42.69
  1.039  static volume 75.46
  1.238  music volume 99.70           <- the cross starts at 1.2 s
  1.593  music volume 77.21
  1.856  music volume 57.13
  2.019  segment loadfile fx-003-station-id.m4a
  2.019  log {"event":"on_air","id":"voice-preview"}
  2.165  static volume 41.44           <- the static settles under the voice
  2.332  static volume 0.00
  4.614  log {"event":"unduck","seconds":2.1,"style":"break_out"}
  4.743  static volume 74.83           <- the tail
  4.899  whistle 0.992
  5.767  music volume 67.54           <- the music returns from 5.2 s
  6.073  static volume 31.13
  6.718  music volume 100.00
  6.718  log {"event":"music_back","volume":100.0}
  6.718  static stop
static mpv at t=1.6: {"af_label":"radio","path":"av://lavfi:anoisesrc=color=pink:...","volume":79.370003}
```
The test also checks that the static rises monotonically and that the music stays at 100 until 1.2 s, then ducks
monotonically to 53.13 (15 % loudness). It checks the jingle loads within 1.95 to 2.25 s, the whistle reaches 1 and
ends at 0, mpv's own music `volume` reads 100 at the end, and the static mpv reads `idle-active`. The other two live
tests: **space mid-cross** (the static is stopped at 1.74 s, no jingle loads, and after the pause/resume the music is
at 100) and **after this track** (voice 1.22 s after the static starts, no music volume change, the next episode
loads 0.65 s after the voice ended, and the static is stopped 1.5 s later under it).

`make demo-pfx AO=null`, phase by phase (out/pfx-demo.wav, rms of each stretch of the mix):
```
Music        0.0- 3.0   music 100            static 0       -18.6 dB
StaticIn     3.0- 4.2   music 100            static 39.7    -17.8 dB
Cross        4.2- 5.0   music 76.6 (mid)     static 79.4    -17.9 dB
Voice        5.0-15.7   music 53.1           static 0       -17.6 dB
StaticOut   15.7-16.3   music 53.1           static 79.4    -20.1 dB   (-18.6 with the whistle)
MusicReturn 16.3-17.8   music 76.6 (mid)     static 39.7    -21.2 dB
Done        17.8-20.0   music 100            static 0       -18.7 dB
```
The static bed peaks at about -20 dBFS. That is close to the music (-18.6) and a jingle (-16 LUFS), so the static
takes over without being louder than the voice. The settings descriptor still validates
(`python3 contracts/validate.py` on `settings --schema`: 0 errors).

## Changes to existing tests (why)

- `station.rs` unit tests: the existing duck tests run with `transition.on = false` (the old behaviour, which is still
  reachable). The break-in has its own five tests.
- `tests/p3.rs` "episodes that fail are skipped": `--seconds 2` became `4`. mpv's first event takes about 1.4 s on this
  machine under load, and the test already failed 1 run in 6 on the old code before any PFX change.
- The new **Transition** group sits after Studio and before Screen. The existing settings-screen and mouse tests (which
  expect Fade time and Mouse where they were) pass unchanged.

## Known limitations

- The demo WAV is a faithful offline render, not a capture of the live mpvs (see above). The live behaviour is checked
  by the command transcripts.
- The static's volume is stepped by mpv's `volume` property (every 30 ms tick, steps of at least 0.25), like the
  existing duck. It is smooth to the ear but not sample-accurate.
- If a break starts before the static mpv has booted (at most about 1 s after launch), the static's first commands run
  when it comes up, so that one break's static-in can start late.
- Errors from the static mpv are not shown (its commands are fire-and-forget). The test reads back its `af` and
  `path`.

## Decisions needed

1. **Levels by ear:** are the defaults right after listening to `out/pfx-demo.wav`? Static peak 0.5, static in 1.2 s,
   cross 0.8 s, tail 0.6 s, music return 1.5 s, and the voice cutting the static to 0 within 0.3 s. Should the
   whistle default to on?
2. Should a **small static bed under the voice** (`static_under_voice` about 0.05 to 0.1) be the default for *dry*
   segments only, since baked ones already carry noise? This needs no contract change, because the player knows
   `effect`.
3. **Merging with P3d:** P3d moves settings to `config.toml`. The eight keys above keep their names. `CHECKPOINT.md`,
   `Makefile` and `player_settings.rs` (one new group, `TRANSITION`) will conflict only textually.

---

# Previous milestone: P3c, "Mouse" (plus quieter noise and the breaking-news gap setting)

Branch `track/player`, crate `player/` (binary `radio-player`). Master is merged in (P3b plus the
`tests/p3_tabs.rs` fix, fast-forward to `d2b17c2`), and P3c sits on top of it in 8 small commits. Only `player/` changed.

## Try it

```
cd player                 # or from the repo root: make demo-p3c / make demo-p3c-headless
make demo-p3c             # the station TUI (same throwaway home as demo-p3b); AO=null is silent
make demo-p3c-headless    # silent, offline: the mouse tests with their transcript (below)
make test                 # everything (125 tests), silent and offline
```
Open a **170 x 60** iTerm2 or Terminal.app window, run `make demo-p3c` and click around:
- **Panes:** click to focus (TIMELINE, JINGLE STUDIO, LOG). The wheel scrolls the timeline, the studio list, the
  playlist, the log and the settings.
- **Timeline:** a click picks a row (it is marked `▸`, and the studio shows its text). A double-click on a jingle airs it
  now. A right-click opens a small menu: `▶ play now`, `v voice`, `e edit`, `t reschedule`, `x remove from the schedule`.
  "Reschedule" opens the schedule dialog, and the new time replaces the old entry.
- **Studio:** a click selects a row, a double-click airs it, and a right-click opens the same menu (with schedule/delete).
  The key hints are now buttons: `[g news] [i intro] [w write] [e edit] [v voice] [▶ play] [t schedule] [x delete]`.
- **Header:** click the progress bar to seek there, or drag to scrub. Click `▶`/`⏸` to play/pause with the fade. Use the
  wheel on `vol 70` (header, or NOW) to change the volume.
- **Settings:** click a tab. Click or drag a slider (the change is heard at once on a jingle). Click a toggle or choice to
  change it. Click a text control to edit it. `[Preview]` works, and so does every key label in the footer.
- **Dialogs (Write, Schedule, Playlist, Settings, menu):** click the fields, the options, `‹ ›` around the minutes, and
  `[Save]` / `[Schedule]` / `[Cancel]`. A click outside the dialog cancels it. In the playlist, a click selects and a
  double-click plays.
- **Bottom key bar:** every key label is clickable (`←/→`, `n/b`, `+/-` and `↑/↓` are two targets each).
- **Settings > Screen > Mouse** (default on, applied at once) turns mouse capture off, so the terminal's own text
  selection works again. Every key still works either way.

The noise is lower: Hiss and Crackle now default to **0.35** (they were 0.50). Your own `config/player.toml` values
still win. **Settings > On air > "Breaking news skips the minimum gap"** (default on, live): a `breaking` segment airs
inside the min gap, but it still counts toward Max jingles per hour. Music under a jingle stays at 15 %.

## What was built

- `src/mouse.rs`: hit-testing. While a screen draws, every clickable thing records `(Rect, Target)`. Dialogs draw
  last, so they sit on top. `Hits::at(x, y)` and `Hits::wheel_at(x, y)` are pure functions of the drawn layout. Under an
  open dialog, the whole screen is a `Cancel` target, and the wheel stops there. `hot_line` builds a line from parts and
  records each part's columns (display width, so ▶ ‹ › and Cyrillic line up). `key_parts` splits `←/→` into two keys.
- `src/ui.rs`: the TUI's state and input, taken out of `tui::run`, so tests can drive it with no terminal and no mpv:
  - `Ui::key` is the old key routing, unchanged in behaviour.
  - `Ui::mouse` turns a click into the same changes the keys make. A click on a key label is that key, and a studio
    button focuses the studio and then presses its key.
  - Direct changes (all pure model calls): seek to a point on the bar, select a row or tab, set a slider to the point
    clicked, the menu, the wheel.
  - Double-click: the same target twice within 400 ms. A drag acts once per column, not once per motion report.
- `tui::run` now draws `Ui` and runs its outs on mpv. Mouse capture uses crossterm `EnableMouseCapture` (SGR 1006,
  which iTerm2 and Terminal.app both send). It is released on exit (`DisableMouseCapture` before `ratatui::restore`)
  and on panic (a hook releases it before ratatui's own restore hook runs). It is toggled live by the `mouse` setting.
- `App::seek_abs` / `Station::seek_to`: absolute seeks. They are clamped like the arrow keys, and they close the
  timeline stretch the same way.
- The timeline rows now carry their schedule entry and jingle key, so a click knows what it is on.
  `Focus::Log` was added: `tab` cycles timeline, studio, log, and `↑/↓` scrolls the log when it has focus. The LOG
  title shows "N newer below" while it is scrolled back.
- Settings: the label column widens to fit the longest label (the new 35-character label broke the alignment).
  `Form::select_tab`, `select_row` and `set_fraction` were added.
- `segments::Policy` gained `breaking_skips_gap`. `check(log, now, breaking)` skips only the gap test for a breaking
  segment, and the hourly cap still holds. The station passes `kind == "breaking"`.

## Test output (real)

`make demo-p3c-headless` (silent and offline). The ui tests inject events on a 170 x 60 TestBackend buffer at
coordinates found in the drawn screen. The pty test runs the real binary in a 170 x 60 pseudo-terminal and writes SGR
mouse bytes into it:
```
running 19 tests
..........focus and select:
  click   ( 84,51) on Some(Pane(Log))
  click   ( 84, 5) on Some(Pane(Studio))
  click   ( 97,11) on Some(StudioRow(Jingle("lib:lib-station-id-B")))
  click   ( 19,14) on Some(TimelineRow { index: 1, entry: Some(2), jingle: Some("script:hand-20261218-133834") })
  -> timeline row picked; the studio shows its text
.double-click and the right-click menu:
  double  (  9,17) on Some(TimelineRow { index: 3, entry: Some(1), jingle: Some("lib:lib-station-id-B") })
  -> 2 outs, log: air now: station-id
  right   ( 23,14) on Some(TimelineRow { index: 1, entry: Some(2), jingle: Some("script:hand-20261218-133834") })
  click   ( 25,18) on Some(MenuItem(3))
  click   ( 56,28) on Some(Key(Enter))
  -> rescheduled: in 12 min -> after this track
  right   (  9,16) on Some(TimelineRow { index: 2, entry: Some(3), jingle: Some("script:hand-20261218-133834") })
  click   ( 11,21) on Some(MenuItem(4))
  -> removed from the schedule
  right   ( 97,10) on Some(StudioRow(Jingle("lib:lib-station-id-B")))
  click   (  1,58) on Some(Cancel)
.hit-testing the drawn 170x60 layout:
  SAMURAI RADIO                  at (  2, 1) -> Some(Pane(Header))
  vol 70                         at (151, 1) -> Some(Volume)
  written by hand · in 12 min    at ( 19,14) -> Some(TimelineRow { index: 1, entry: Some(2), jingle: Some("script:hand-20261218-133834") })
  [g news]                       at ( 84,41) -> Some(StudioKey(Char('g')))
  [▶ play]                       at (132,41) -> Some(StudioKey(Enter))
  [x delete]                     at (154,41) -> Some(StudioKey(Char('x')))
  station-id (library)           at ( 97,11) -> Some(StudioRow(Jingle("lib:lib-station-id-B")))
  p playlist                     at ( 68,59) -> Some(Key(Char('p')))
  q quit                         at (132,59) -> Some(Key(Char('q')))
.settings: tabs, sliders, toggles:
  click   (120,59) on Some(Key(Char('s')))
  click   ( 84,15) on Some(Slider { row: 0, x: 64, width: 21 })
  -> hiss 1.00 (heard at once)
  drag    ( 64,15)
  -> hiss 0.00
  click   ( 65,28) on Some(SettingToggle(11))
  -> breaking_skips_gap = false (saved)
  wheel down x30 ( 26,15) over the settings
  click   ( 65,38) on Some(SettingToggle(15))
  -> mouse = off
  click   ( 63,12) on Some(Tab(2))
  click   (  0, 0) on Some(Cancel)
  -> Voice tab; closed by a click outside
.studio buttons, the write and schedule dialogs:
  click   (104,41) on Some(StudioKey(Char('w')))
  click   ( 61,20) on Some(WriteKind(1))
  click   (  2,58) on Some(Cancel)
  -> write dialog: kind roundup by click, closed by a click outside
  click   ( 97,11) on Some(StudioRow(Jingle("lib:lib-station-id-B")))
  click   (142,41) on Some(StudioKey(Char('t')))
  click   ( 66,26) on Some(PickerChoice(1))
  click   ( 64,26) on Some(PickerMinutes(true))
  click   ( 56,28) on Some(Key(Enter))
  -> scheduled station-id in 6 min
  click   (155,41) on Some(StudioKey(Char('x')))
..header: seek, scrub, play/pause, volume:
  click   ( 85, 2) on Some(Progress { x: 2, width: 166 })
  -> seek to 32:15 of 1:04:07
  drag    ( 43, 2)
  -> scrub to 15:55
  click   ( 18, 1) on Some(PlayPause)
  -> fade out (pause)
  wheel up   (151, 1) over Some(Volume)
  wheel down (151, 1) over Some(Volume)
  wheel down (151, 1) over Some(Volume)
  -> volume 70 -> 75 -> 65
.the key bar and the playlist:
  click   ( 68,59) on Some(Key(Char('p')))
  click   ( 35,17) on Some(PlaylistRow(5))
  wheel down ( 35,17) over Some(Pane(Playlist))
  double  ( 35,18) on Some(PlaylistRow(6))
  -> episode 74 plays
  click   (132,59) on Some(Key(Char('q')))
  -> quit
.the wheel:
  wheel up   (  2,15) over Some(Pane(Timeline))
  wheel up   ( 84,51) over Some(Pane(Log))
  wheel down ( 84, 9) over Some(Pane(Studio))
  -> timeline +2, log 2 back, studio selection one down
.
test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 84 filtered out; finished in 0.87s
running 2 tests
capture on: ESC[?1000h ESC[?1002h ESC[?1003h ESC[?1015h ESC[?1006h
click 's settings' (col 121, row 60): SETTINGS drawn
click (1,1) outside the dialog: closed, the studio list drawn again
click 'q quit' (col 133, row 60): exited, exit status: 0
capture released on exit: ESC[?1006l ESC[?1000l
.mouse = false: no capture, a click is ignored, the q key quits (exit status: 0)
.
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.98s
--- quieter noise (hiss, crackle 0.35) and Breaking news skips the minimum gap:
test player_settings::tests::defaults_and_file_values ... ok
test form::tests::breaking_skips_gap_is_a_toggle_on_the_player_tab ... ok
test station::tests::breaking_news_skips_the_min_gap_when_the_setting_says_so ... ok
test settings_view::tests::the_player_tab_shows_groups_sliders_and_help ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 99 filtered out; finished in 0.01s
```
`make test` (everything, silent and offline):
```
     Running unittests src/lib.rs
test result: ok. 103 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.04s
     Running unittests src/main.rs
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/p2.rs
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.46s
     Running tests/p3.rs
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 19.45s
     Running tests/p3_tabs.rs
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.15s
     Running tests/p3b.rs
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.23s
     Running tests/p3c_pty.rs
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.27s
     Running tests/play_fixture.rs
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 15.99s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```
`radio-player settings --schema` validates with `python3 contracts/validate.py` (1 file checked, 0 errors). `cargo clippy
--all-targets` is clean.

## Known limitations

- I could not click in a real iTerm2 or Terminal.app window from here. The pty test sends the exact SGR byte sequences
  those terminals send, through the real crossterm parser and binary. Please confirm by hand: `make demo-p3c` in a
  170 x 60 window.
- The panic path is not exercised by a test. The hook wraps ratatui's, and the exit path is tested.
- Clicking inside the write dialog's text focuses the text field but does not move the cursor to the click (the
  arrows/home/end still do).
- "Breaking" means `kind == "breaking"` (the contract has no priority-0 rule; the breaking fixture has priority 90).
- With capture on, the terminal's own text selection needs a modifier while dragging (Option in iTerm2).
  The Mouse setting turns capture off.

## Decisions needed

1. Should the right-click menu also exist on episodes in the timeline (for example "play this episode next")? Right now
   it appears only on jingle rows.
2. Should "breaking" also cover high priority (say >= 80), not only `kind: breaking`?

---

# Previous milestone: P3b, "Jingle studio" (manual first)

Branch `track/player`, crate `player/` (binary `radio-player`). Latest master (voice V2b/V2c with `render`, writer T2c,
the status schema reformat) is merged in (`fdca649`), and the fix round below sits on top of it.
Your direction is built in: **manual first**. Nothing airs unless you play it (enter) or schedule it (t).

## Try it

```
cd player                 # or from the repo root: make demo-p3b / make demo-p3b-headless
make demo-p3b             # the station TUI out loud; use a 170 x 60 terminal (AO=null for silence)
make demo-p3b-headless    # silent and offline: JSON lines prove the studio flow, then validate.py
make test                 # unit tests + silent integration tests
```
`demo-p3b` builds a throwaway `RADIO_HOME` with `demo/p3b-home.sh`:
- `segments/library/` holds the jingle library, made from the contract fixtures: `news-flash` and `roundup` are
  `am_1930s` dry speech, and `station-id` plays as is.
- `fx-002-roundup` sits in `segments/` like a freshly voiced segment. It is listed and never airs on its own.
- Your feed cache and resume point are copied in.
- The real `radio-writer` / `radio-voice` are used when they are built (PATH or `<repo>/<track>/target/release`).
  Otherwise the demo says so and uses the stand-ins in `demo/fake-bin`, which produce fixture text and fixture audio. From the
  main checkout, where the tools are built, `g` and `i` call the real writer (Claude CLI) and `v` calls the real
  `radio-voice render <script> --out-dir <segments>` (voice V2b; its CLI matches what the player sends). If a voice
  without `render` is found, `v` shows "voice: render not available". Use `AO=null` for a silent run.

Keys: `j` studio · `↑/↓` choose · `enter` air now · `t` schedule · `g` git news · `i` intro · `w` write (arrows,
home/end move the cursor; tab = kind, then ←/→ or its first letter; ctrl+s = save) · `e` edit · `v` voice · `x` delete (or unschedule a schedule row; press it twice to delete) · `p` playlist ·
`s` settings · `tab` focus · `esc` back · `q` quit.

## Fix round (verifier findings)

Blocking:
1. **`at HH:MM` takes the time as the dialog says to type it.** `13:41`, `1341` and `9:05` all schedule. The colon
   is added after two digits as before, and a typed colon after it is ignored (it was doubled into `13::`). Test:
   `studio_view::tests::at_hh_mm_takes_the_colon_typed_or_not`. Seen in the real TUI in tmux at 170 × 60: typing
   `15:58` showed `at 15:58▏` and enter scheduled `at 15:58`.
2. **No child outlives the TUI.** `jobs.rs` starts every writer/voice child in its own process group
   (`process_group(0)`). On quit (`Jobs` is dropped with the studio, also on error paths), each group gets SIGTERM,
   up to 2 s to end, then SIGKILL; a job thread that has not spawned yet will not spawn (`stopping` flag under the
   same lock). Unit test `jobs::tests::quitting_stops_the_children_and_their_children`: a shell child that sleeps
   1.5 s and then writes a file is stopped in under 2 s, its process group is gone, and the file never appears.
   Repeated in the real TUI in tmux: `FAKE_VOICE_SLEEP=30`, `w` + text, `v`, then `q`. The TUI exited 0 at once,
   `pgrep` found no `radio-voice` and no `sleep 30`, 30 s later `segments/` held no `hand-…` segment, and
   `logs/voice.log` ended with `--- render hand-20261218-125755 exited: signal: 15 (SIGTERM)`.

Minor:
3. The header's `next:` now agrees with NOW: a timed entry due before the track ends comes first, else the first
   after-this-track entry (the 170 × 60 test now expects `next: written by hand at …`, due in 12 min).
4. A finished episode's past row ends at its own length (the length is taken before mpv moves to the next
   episode). Unit test: the after-track test sets a 3847 s duration and checks the row ends at 3847.
5. In the minutes field, the first digit replaces the preset 5 (`1` → 1 min, `12` → 12 min). Test
   `typed_minutes_replace_the_preset`; tmux: `t ↓ 1 enter` scheduled `in 1 min`.
6. The studio's job row shows the latest result or error for 20 s, so the compact overlay shows it too (tmux at
   100 × 40 with `RADIO_WRITER_BIN=/nonexistent/radio-writer`, `j i`: `› writer: RADIO_WRITER_BIN is set to
   /nonexistent/radio-writer, which does not exist`). LOG lines now wrap instead of being cut.
7. `enter` on a text-only item logs only `… is text only: press v to voice it first`.
8. The write dialog has a real cursor: ←/→, ↑/↓ (by line), home/end, backspace, delete; text is inserted at the
   cursor. The kind line shows all four kinds with the chosen one marked, `tab to change`, and in the kind field
   ←/→ or a kind's first letter (`b r a s`) picks it. Test `the_write_dialog_moves_its_cursor` (Cyrillic and `¡ ¿`).
9. **Every airing is recorded.** The first airing of a segment writes `aired/<id>.aired.json` as the contract says.
   A repeat (a library jingle aired twice) keeps that file and writes `aired/<id>.<UTC stamp>.aired.json`, same
   aired v1 content. See decision 2.
10. Master is merged (see the top).
11. **Timeline history survives a restart** in `state/player-history.json` (player-private, tmp + rename, the last
    300 items). On quit the music played so far is closed into a row. A seek closes the stretch played so far and
    starts a new one (for example `#80 · played 7:21–9:02`, then `#80 · played 9:32–…` after a +30 s seek).

## What was built

1. **Manual first.** A new player setting `air_mode` (choice `manual|auto`, default `manual`, in the "On air" group).
   - In manual mode, segments in `segments/` are listed in the studio and never aired automatically.
   - Auto mode is the P3 behaviour: min gap and hourly cap.
   - Scheduled airings and air-now ignore the gap and the cap, because you chose them.
   - The header shows `MANUAL` and the next scheduled item, e.g. `next: station-id after this track`.
2. **Wide screen for 170 × 60** (`studio_view.rs`):
   - **Header** (full width): station name, now playing, progress bar, ON AIR lamp, MANUAL, the next scheduled item,
     and the clock.
   - **Left column, 82 columns:**
     - **NOW:** state, episode, progress, `next jingle in N min · title · HH:MM`, and the ON AIR / note line.
     - **TIMELINE:** one chronological programme (`timeline.rs`, pure and unit tested):
       - Past rows are dimmed: episodes played (`played 0:00–1:00`), jingles aired with their time, `paused 3 min`.
       - The current row is highlighted (PLAYING / PAUSED / BETWEEN TRACKS).
       - The plan follows, computed from durations. Each scheduled jingle appears at its time with its kind, title,
         when, voice state (`voiced 0:11` / `voicing N s` / `text only - press v`) and its first line of text.
       - A timed jingle is followed by `#80 continues from 33:41, 30:25 left`. "After this track" jingles sit
         between the episodes, and the next 3 episodes follow with their start times.
       - A pause or a seek re-plans everything below, because the plan is computed from now and the position.
   - **Right column:**
     - **JINGLE STUDIO:** always visible. It shows SCHEDULE rows, the JINGLES list, the selected item's full text
       (wrapped), running jobs with a spinner, and key hints.
     - **STATION:** writer and voice lines from `status/<track>.status.json` (or `<track>.json`), else
       `ready (on demand)`. Older than 90 s shows as stale. Running jobs show as `working: git-news 4 s`. The player
       line shows the state, the mode, how many are scheduled, and the hold.
     - **LOG:** recent events with times.
   - **Bottom:** the key bar.
   - **Focus and dialogs:** `tab` moves focus between the timeline and the studio, and `j` focuses the studio. Settings
     (`s`), write/edit (`w`/`e`), schedule (`t`) and the playlist (`p`) open as centered dialogs.
   - **Below 120 columns:** the P3 compact screen, with `MANUAL` and the next item in its title line. `j` opens the
     studio as an overlay.
   - **Unicode:** widths are display widths (`unicode-width`). Cyrillic, accents and `¡ ¿` render and wrap. A test
     checks that every row of the 170 × 60 screen and of the write dialog is exactly 170 columns wide.
3. **The studio** (`studio.rs` model and actions, `jingles.rs` files, `jobs.rs` child processes, `schedule.rs`):
   - **Jingles:**
     - (a) `segments/library/*.segment.json` items, marked `(library)`. They cannot be deleted.
     - (b) Scripts in `scripts/`: "text only" until a segment in `segments/` has their `script_id`, then "voiced" with
       its duration. While the player renders one, it shows spinner + elapsed.
     - (c) Segments without a script.
     - Order: newest scripts first, then loose segments, then the library.
   - **`g`** runs `radio-writer git-news --repo <repo> --max 1 --out-dir $RADIO_HOME/scripts`. The repo is the new
     setting `news_repo`, or by default the git top level of the folder the TUI was started in.
   - **`i`** runs `radio-writer intro --out-dir …`.
   - **`v`** runs `radio-voice render <script> --out-dir $RADIO_HOME/segments`.
   - **How jobs run:**
     - Child processes on threads, each in its own process group; the UI never waits. Quitting stops them all.
     - stdout and stderr go to `logs/<tool>.log`, and a one-line result or error (the last stderr line) goes to the
       log and notes.
     - Binaries are found through `$RADIO_*_BIN`, then PATH, then `<git top>/<track>/target/release/radio-<track>`.
     - A `$RADIO_*_BIN` that is set but missing is named:
       `RADIO_WRITER_BIN is set to /x, which does not exist`. The settings tabs say the same.
     - Before its first render, the voice is probed with `render --help`. If that fails, the studio shows
       **`voice: render not available`** and everything else keeps working.
   - **`w`** opens a multi-line editor (cursor keys, enter = new line, tab = kind `breaking|roundup|aside|station_id`,
     ctrl+s or enter on the kind = save). The player writes a **script v1** itself, tmp + rename, with these fields:
     - id `hand-YYYYMMDD-HHMMSS`
     - priority by kind
     - `target_seconds` from the word count
     - `expires_at` = +7 days
     - `sources: [{type:"station", title:"written by hand"}]`
   - **`e`** rewrites the selected script's text. If it was voiced, its old segment (JSON + audio) moves to
     `state/replaced/<stamp>/`, so it is text only again.
   - **`x`** deletes the script and its segment (JSON + audio) and unschedules it. Library items refuse. On a
     schedule row, `x` unschedules.
   - **`enter`** airs it now over the ducked music through the P3 path. `"effect":"am_1930s"` gets the live radio
     chain; anything else plays as is. `aired/<id>.aired.json` is written (a repeat airing gets a stamped name).
   - **`t`** schedules `after this track` | `in N minutes` | `at HH:MM` (today, or tomorrow if that time has passed).
     - **In N min / at HH:MM:** airs at its time over the ducked music (duck, air, resume).
     - **After this track:** airs between episodes. The next episode's Play is held until the jingles have aired,
       with no ducking because the music has ended.
     - **Removal:** an entry is removed when it goes on air, so it airs once.
     - **Not voiced yet at its time:** a timed entry waits and airs once it is voiced. An after-track entry waits
       for the next track end.
     - **Persistence:** the schedule is kept in `state/player-schedule.json` (player-private, tmp + rename) and
       survives a restart. A broken file is kept as `.broken`.
4. **P3 verifier notes**
   - `tests/p2.rs` `resumes_the_saved_episode_a_little_early_and_saves_on_exit` is hardened:
     - The saved position must lie between 0.6 s before and 3 s after the last printed position, and after 6 s.
     - The second run's start is compared with the saved file exactly (±0.01), not with timing.
     - The first position may be 5.5–7.5 s.
     - It passed 3 of 3 times with 4 CPU-burning `yes` processes running.
   - `filter_readback` in `demo-p3-headless` is now printed only after the wow **rebuild**, and labelled
     `"after":"rebuild (af set)"`. Reason: mpv's `af` property shows the graph as last *set*, so after runtime
     af-commands alone it showed stale values. The commands' own `"mpv":"success"` verdicts remain their proof.
   - A set-but-missing `RADIO_WRITER_BIN` / `RADIO_VOICE_BIN` now says so (see 3).
   - `--air-test` and `demo/p3-home.sh` switch `air_mode` to `auto`, so `demo-p3` and `demo-p3-headless` behave as before.
5. **Headless `--studio-test`** (used by `demo-p3b-headless` and the tests) runs the whole studio on the real mpvs.
   It uses a generated 60 s tone as the "track" (`cache/studio-test-tone.wav`) and prints `jingles` / `timeline`
   snapshots and a checklist.

## Test output (real)

`make test` after the fix round, all silent and offline:
```
unittests src/lib.rs   test result: ok. 86 passed   (+ jobs quit/ok, HH:MM with and without colon, typed minutes, editor cursor,
                                                     aired repeat name, finished-episode row length)
tests/p2.rs            test result: ok. 6 passed
tests/p3.rs            test result: ok. 4 passed
tests/p3_tabs.rs       test result: ok. 1 passed
tests/p3b.rs           test result: ok. 5 passed    (studio end to end; written script is valid script v1 (validate.py: 0 errors);
                                                     voice without render; set-but-missing binary named; saved schedule airs after a restart + manual leaves segments/ alone)
tests/play_fixture.rs  test result: ok. 4 passed
```

`make demo-p3b-headless` (exit 0, 15 s; key lines; `$H` is the temp home):
```
{"event":"jingles","list":[{"key":"seg:fx-002-roundup","state":"voiced 0:15"},{"key":"lib:lib-news-flash-F","state":"voiced 0:10 (library)"},...]}
{"action":{"do":"git-news"},"event":"studio","message":"git-news: reading <repo>...","ok":true,"t":0.016}
{"event":"job_done","job":"git-news","message":"git-news: wrote git-news-132909-73615 (0 s)","ok":true,"t":0.359,"tool":"writer"}
{"event":"job_done","job":"render git-news-132909-73615","message":"render git-news-132909-73615: voiced (1 s)","ok":true,"t":0.956}
{"action":{"do":"write","kind":"aside","text":"¡Buenas noches, señoras y señores! ¿Listos para la música?\nДобрый вечер, дамы и господа."},"message":"wrote hand-20261218-122910 (text only: press v to voice it)","ok":true}
{"action":{"do":"edit",...},"message":"edited hand-20261218-122910","ok":true}
{"action":{"do":"edit",...},"message":"edited hand-20261218-122910 (old voice moved aside: text only again)","ok":true}
{"event":"air_now","id":"lib-station-id-F","jingle":"lib:lib-station-id-F","library":true,"t":1.555}
{"event":"on_air","id":"lib-station-id-F","scheduled":false,"between_tracks":false,"effect":"none","music_volume":53.51,"t":2.28}
{"event":"aired","id":"lib-station-id-F","file":"$H/aired/lib-station-id-F.aired.json","played_seconds":2.95,"completed":true,"t":4.85}
{"action":{"do":"schedule","jingle":"script:git-news-132909-73615","when":"in 1 s (test)"},"ok":true,"t":5.614}
{"action":{"do":"schedule","jingle":"lib:lib-station-id-F","when":"after this track"},"ok":true,"t":5.615}
{"event":"timeline","rows":["13:29:12 ♪ aired station_id · station-id · 0:02","13:29:15 …tone.wav · PLAYING 0:05 / 1:00",
   "13:29:16 ♪ breaking · Merge track/player into master · in 1 s (test) · voiced 0:02 “Hold the phone, folks! …”", …]}
{"event":"on_air","id":"git-news-132909-73615","scheduled":true,"between_tracks":false,"effect":"am_1930s","t":7.349}
{"event":"aired","id":"git-news-132909-73615","file":"$H/aired/git-news-132909-73615.aired.json","played_seconds":2.9,"t":9.923}
{"event":"key","key":"seek to the end","to":58.0}
{"event":"between_tracks","jingles":1,"t":12.297}
{"event":"on_air","id":"lib-station-id-F","scheduled":true,"between_tracks":true,"music_volume":100.0,"t":12.344}
{"event":"aired","id":"lib-station-id-F","played_seconds":2.95,"completed":true,"t":14.934}
{"event":"music_resumes","t":14.938}
{"action":{"do":"delete","jingle":"script:hand-20261218-122910"},"message":"deleted written by hand (1 files)","ok":true}
{"action":{"do":"delete","jingle":"lib:lib-station-id-F"},"message":"station-id is in the library and cannot be deleted","ok":false}
{"event":"summary","stopped_by":"studio-test","studio_test":{"ok":true,"steps_done":7,"checks":{"manual_mode":true,"segments_listed":true,
  "library_listed":true,"git_news_text_only":true,"news_voiced":true,"written_text_only":true,"edited":true,"hand_voiced":true,
  "edit_of_voiced_is_text_only_again":true,"air_now_wrote_aired":true,"scheduled_and_saved":true,"in_n_min_aired_once":true,
  "in_n_min_wrote_aired":true,"in_n_min_left_the_schedule":true,"after_track_aired_once":true,"schedule_empty":true,"deleted":true,
  "library_not_deletable":true,"manual_never_auto_aired":true,...}}}
--- state/player-schedule.json   {"v": 1, "entries": []}
--- logs/writer.log / logs/voice.log: one "--- <time> <binary> <args>" header per run, then the tool's stderr/stdout
--- aired/   (fix round run: the library station-id aired twice, both kept)
git-news-140015-5678.aired.json
lib-station-id-F.20261218T130027647Z.aired.json
lib-station-id-F.aired.json
--- state/   player-history.json  player-schedule.json  replaced
--- python3 contracts/validate.py scripts/ segments/ aired/
9 files checked, 0 errors
studio test exit 0, validate exit 0
```
`make demo-p3-headless` still exits 0: `settings_saved air_mode manual→auto`, three segments aired, fx-004 skipped,
and `filter_readback` printed once, after the rebuild: `highpass@lc1=f=400`, `vibrato=f=0.6:d=0`.

TUI driven in a detached tmux at **170 × 60** (`--ao null`, the demo home, the real feed, fake tools). Keys pressed: `j g v`,
`w` + "¡Hola! Добрый вечер." + tab → ctrl+s, then `t` in 5 min and `t` after this track on fx-002. Column widths below
are shortened; the real capture is 170 wide:
```
║ SAMURAI RADIO   ▶ Episode 80: Nicolas Tilly    off air    MANUAL   next: fx-002-roundup after this track     13:24:58 ║
║ ████████████████████                                                        7:36 / 1:04:06                              ║
╭ NOW ─────────────────────────────────────────────╮┏ JINGLE STUDIO ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
│ PLAYING   vol 100   #80 · newest of 80           │┃ SCHEDULE (2)                                                    ┃
│ Episode 80: Nicolas Tilly                        │┃ ▸ at 13:29:56 (in 5 min) · roundup · fx-002-roundup · voiced 0:15┃
│ next jingle in 5 min · fx-002-roundup · 13:29    │┃   after this track · roundup · fx-002-roundup · voiced 0:15     ┃
╭ TIMELINE ────────────────────────────────────────╮┃ JINGLES (6)  newest first · library last                        ┃
│13:24 ▶ #80 Nicolas Tilly · PLAYING 7:36 / 1:04:06│┃   station_id written by hand             text only - press v    ┃
│13:29   ♪ roundup · fx-002-roundup · in 5 min · voiced 0:15         breaking   Merge track/player into master  voiced 0:02
│         “Good afternoon, ladies and gentlemen, and welcome back…”  roundup    fx-002-roundup                  voiced 0:15
│13:30   #80 continues from 12:49, 51:17 left      │┃   breaking   news-flash (library)        voiced 0:10            ┃
│14:21   ♪ roundup · fx-002-roundup · after this track · voiced 0:15 station_id station-id (library)       voiced 0:02
│14:21   #79 Corticyte (4:00:00)                   │┃ ...
│18:21   #78 Datassette (1:30:00)                  │ STATION: writer ready (on demand) · voice ready (on demand) · player playing · manual · 2 scheduled
                                                    LOG: 13:24:52 git-news: wrote git-news-132452-34764 (0 s) · 13:24:54 render …: voiced (1 s) · …
space play/pause  ←/→ -30s/+30s  n/b next/prev episode  +/- volume  p playlist  j studio  tab focus  ↑/↓ scroll/choose  s settings  q quit
```
Also seen in that session:
- `p` opened the playlist dialog, and `s` opened Settings as a centered dialog. Settings has the new rows:
  "Air mode ‹ manual ›" and Studio > "News repo".
- At 100 × 34 the compact screen showed `SAMURAI RADIO  MANUAL  next: fx-002-roundup after this track`, and `j`
  opened the studio overlay.
- `enter` on station-id lit `ON AIR · station-id` in the header and wrote `aired/lib-station-id-F.aired.json`.
- After quitting, `state/player-schedule.json` still held both entries, and no mpv of ours was left running.

`make demo-p3b AO=null` (in tmux) printed `writer: not built, using the stand-in …` and `voice: not built, …`, because
this worktree has no built tools. It drew the screen, and on `q` printed the home and its folders.

## Known limitations

- The text editor moves by characters and lines; ↑/↓ move by logical line, not by wrapped row.
- Without `--url`, `--studio-test` plays a generated tone. With a single URL, nothing follows the between-tracks
  jingle, so the music does not continue.
- The STATION panel's `player` line is computed live. The player does not write `status/player.status.json`.
- `state/replaced/` (old voices of edited scripts) is never cleaned.
- Fixture durations show as `voiced 0:02` for 2.95 s, because the clock floors seconds.

## Decisions needed

1. **Ownership (contract proposal, not done).**
   - The table says the player reads `segments/` and writes `aired/`. By your P3b direction, the studio also does these:
     - writes `scripts/` (hand-written scripts with `sources.type = "station"`);
     - deletes scripts and segments;
     - moves an edited script's old segment to `state/replaced/`.
   - Should `contracts/README.md` say so? It would read: "the TUI may write and delete scripts/ and segments/ on the
     user's request".
2. **aired/ for repeat airings (contract clarification).** A segment that airs again now writes
   `aired/<id>.<stamp>.aired.json` beside the first `aired/<id>.aired.json`, so nothing is overwritten. The writer
   reads any `*.aired.json` by content and the voice checks only `<id>.aired.json`, so both work as is, and
   `validate.py` accepts the files. Should `contracts/README.md` allow that name, or should library airings leave
   `aired/` alone?
3. **The gap and the cap.** Scheduled and air-now jingles ignore the min gap and the max per hour, because you chose
   them. Keep that?
4. **Text-only items at their time.**
   - A timed entry that is not voiced waits, and airs when it is.
   - An after-track entry that is not voiced waits for the next track end.
   - The alternative is to drop it with a log line. Which do you want?
5. **Key changes.**
   - `p` is now the playlist dialog, and the previous episode moved to `b`.
   - `esc` no longer quits (it means back).
   - The `j/k/g/G` list aliases are gone because `j`/`g` are studio keys.
   - OK?
6. **Timeline history file.** The player now keeps `state/player-history.json` (its own, like
   `state/player-schedule.json`). Should `contracts/README.md` list it among the reserved state files?
7. **Pausing and timed jingles.** A timed jingle that comes due while you are paused airs as soon as you resume.
   Is that what you want, or should it be skipped?
8. Decisions 1–6 of P3 (ducking depth, breaking vs. the gap, voice previews and the effect, defaults by ear) still stand.
