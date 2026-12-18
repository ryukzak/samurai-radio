# Player — checkpoint P2 "Seek, playlist and resume"

Branch `track/player`, crate `player/` (binary `radio-player`). P1 (feed, mpv, TUI, headless) is unchanged
underneath. Not started: P3+ (`segments/`, `aired/`).

## What was built

- **Seek** (←/→): -30 s / +30 s. The seek is absolute, computed from mpv's exact `time-pos` (`Player::time_pos`;
  position events still come once a second). It is clamped at 0 and 3 s before the end, so a seek never
  ends an episode. A forward seek inside those last 3 s stays put. Pressing → twice quickly adds up (+60 s),
  because a seek mpv has not confirmed yet counts as the base for 2 s. The status line flashes `+30s` /
  `-30s`, or `+30s (end)` / `-30s (start)` when the seek was clamped. Space still plays/pauses.
- **Episode list**: under now playing when the terminal has ≥ 18 rows. `l` or Tab switches to a full-screen
  list (with a one-line now-playing bar). In a short terminal, ↑/↓/Home/End/Enter open the list view. Each row
  has the number, title and length (from the feed). The playing row has a `▶` marker, is red and bold, and
  shows `now 23:10 / 1:04:07` instead of the length. The selection is shown in reverse video. Header: `EPISODES ·
  now 3 of 80 · newest first`. Now playing also shows `episode 3 of 80 in the list`. Keys: ↑/↓ (and k/j),
  PgUp/PgDn, Home/End (g/G), Enter plays the selection, `c` jumps the selection back to the playing episode.
  When the episode changes, the list selects it and centers it. Scrolling keeps a 2-row margin and
  moves as little as possible (`playlist::ListView`, pure and unit-tested).
- **Episodes**: `n` plays the next (older) episode and `p` the previous (newer) one. `p` on the newest flashes
  "already the newest". When an episode ends (eof), the next older one starts. After the oldest (#1), the
  newest plays (decision 1). An episode that *fails* does not advance (see limitations).
- **Volume**: `+` / `=` up, `-` down, steps of 5 within 0–100. It is shown as `vol 70` and flashes `volume 70`.
- **Resume**: `$RADIO_HOME/state/player.json` holds `{"v":1,"episode":78,"title":"Datassette","position_seconds":1390.2,"volume":70,"saved_at_unix":…}`.
  It is written atomically (tmp + rename) every 10 s and on q / Esc / Ctrl-C. On start the TUI resumes that
  episode 3 s before the saved position. `--fresh` ignores the saved episode and position (it keeps the
  saved volume, see decision 2). `--episode N` also takes priority over the resume point. A saved episode
  that is gone from the feed, or a broken file, means the newest episode is played. This file is private to the
  player, not a contract.
- **Help**: two lines at the bottom list every key. The feed's origin is shown after them.
- **Headless**: it now drives the same `App` as the TUI, so auto-advance works headless too (an `advance`
  JSON line is printed). New flags: `--start-at S` (TUI too), `--seek-test` (after 1 s of play, seek +30 then -30, and print a
  `seek` line with from/target/landed/ok; exit 0 only if both land within ±2 s; the default timeout is 60 s), and
  `--resume` (headless reads and saves the state file like the TUI; without it headless never touches the file).
- **Code**: `app.rs` holds the controller (events + keys → commands, with no mpv and no terminal: unit-tested).
  `playlist.rs` holds the pure rules (seek clamping, volume, next/previous, list scrolling). `state.rs` is the
  resume file. `mpv.rs` gained `play_from` (loadfile `start=`), `seek_to`, `set_volume` and `time_pos`, and
  the decoder re-reports the position after a seek. `tui.rs` is drawing and the loop only.
- **Makefile**: `demo-p2` (TUI, audible, resumes), `demo-p2-headless` (silent seek check on the real newest
  episode). `demo-p1` now passes `--fresh`, so it still means "the newest episode".

## Try it

```
cd player            # or from the repo root: make demo-p2 / make demo-p2-headless
make demo-p2              # TUI, audible. ←/→ seek, n/p episode, +/- volume, l list, q quit (saves)
make demo-p2              # again: it resumes 3 s before where you quit
make demo-p2-headless     # silent: newest real episode from 60 s, seek +30 then -30 (needs network)
make test                 # unit + silent integration tests (no network needed)
# extras: cargo run --release -- --fresh    --episode 42 --start-at 600    --ao null (silent TUI)
```

## Test output (real)

`make test`: 38 unit tests, 6 new P2 integration tests and the 4 P1 integration tests. All of them pass, and all
are silent. The suite was run 3 times in a row with no flakes.
```
     Running unittests src/lib.rs
test app::tests::a_single_url_stops_at_its_end ... ok
test app::tests::seeks_count_from_the_exact_position_and_clamp ... ok
test app::tests::space_pauses_and_replays ... ok
test app::tests::volume_keys ... ok
test app::tests::snapshots_for_resume ... ok
test app::tests::next_previous_and_the_list ... ok
test app::tests::an_ended_episode_advances_to_the_next_older_one ... ok
test app::tests::states_follow_events ... ok
test mpv::tests::a_seek_reports_its_landing_and_keeps_the_exact_position ... ok
test playlist::tests::a_jump_centers_then_scrolling_is_minimal ... ok
test playlist::tests::moving_the_selection ... ok
test playlist::tests::next_is_older_and_wraps_previous_stops_at_the_newest ... ok
test playlist::tests::seeks_clamp_at_both_ends ... ok
test playlist::tests::scrolling_keeps_the_selection_in_view_with_a_margin ... ok
test playlist::tests::volume_steps_by_five_within_0_and_100 ... ok
test state::tests::resumes_a_little_before_the_saved_position ... ok
test state::tests::values_are_kept_in_range ... ok
test state::tests::junk_is_ignored ... ok
test state::tests::round_trip_through_the_file ... ok
test tui::tests::keys ... ok
test tui::tests::the_list_view_scrolls_to_the_selection_and_keeps_the_marker ... ok
test tui::tests::a_seek_flashes ... ok
test tui::tests::now_playing_with_the_list_under_it ... ok
test tui::tests::a_short_terminal_hides_the_list_under_now_playing ... ok
  (+ the 14 P1 unit tests: feed, mpv decoder, clocks, progress)
test result: ok. 38 passed; 0 failed
     Running tests/p2.rs
test flags_that_need_headless ... ok
test seeks_on_the_roundup_fixture_clamp_at_the_end_and_at_zero ... ok
test seeks_move_30_seconds_each_way_in_a_long_file ... ok
test fresh_and_plain_headless_ignore_the_saved_state ... ok
test resumes_the_saved_episode_a_little_early_and_saves_on_exit ... ok
test an_ended_episode_advances_to_the_next_older_one_and_the_oldest_wraps ... ok
test result: ok. 6 passed; 0 failed; finished in 10.51s
     Running tests/play_fixture.rs
test result: ok. 4 passed; 0 failed; finished in 15.76s
```
The P2 integration tests use a temporary `$RADIO_HOME` with a fake feed cache whose "episodes" are the contract
fixtures (#3 station-id, #2 roundup, #1 breaking), so they need no network. The unclamped ±30 s test uses a
120 s silent WAV that the test writes itself.

Seek test on `contracts/fixtures/segments/fx-002-roundup.m4a` (15.5 s; both seeks clamp):
```
{"delta":30.0,"event":"seek","from":1.006,"landed":12.83,"ok":true,"target":12.5,...}
{"delta":-30.0,"event":"seek","from":12.83,"landed":0.266,"ok":true,"target":0.0,...}
{"advanced":true,"event":"summary","seeks_ok":true,"stopped_by":"seek-test",...}
```
(`landed` is read 0.3 s after mpv restarts playback, which is why it is about 0.3 s past the target.)

`make demo-p2-headless` (real stream, exit 0, 4.4 s in all):
```
{"episode":80,"event":"started","feed":"feed: cached 22m ago","mpv_pid":29274,"of":80,"place":1,"resumed":false,"start_at":60.0,"t":0.0,"title":"Nicolas Tilly","url":"https://datashat.net/music_for_programming_80-nicolas_tilly.mp3","volume":100}
{"event":"paused","paused":false,"t":0.211}
{"event":"loading","t":0.212}
{"event":"position","seconds":60.0,"t":0.272}
{"event":"duration","seconds":3846.693,"t":0.272}
{"buffering":false,"event":"buffering","t":0.272}
{"event":"playing","t":0.294}
{"event":"position","seconds":61.003,"t":1.297}
{"event":"position","seconds":91.003,"t":1.298}
{"event":"playing","t":1.298}
{"delta":30.0,"event":"seek","from":61.003,"landed":91.267,"ok":true,"t":1.612,"target":91.003}
{"event":"position","seconds":61.267,"t":1.613}
{"event":"playing","t":1.613}
{"delta":-30.0,"event":"seek","from":91.267,"landed":61.532,"ok":true,"t":1.926,"target":61.267}
{"event":"exited","last_words":null,"t":2.134}
{"advanced":true,"episode":80,"event":"summary","first_position":60.0,"last_position":61.267,"seeks_ok":true,"stopped_by":"seek-test","t":2.134}
```

Auto-advance, headless, on the fake two-episode feed (position, pause and buffering lines left out):
```
{"episode":2,"event":"started","start_at":13.0,"title":"Fixture 2",...}
{"event":"playing","t":0.174}
{"event":"ended","reason":"eof","t":2.284}
{"event":"advance","from":2,"t":2.284,"to":1,"url":"…/segments/fx-001-breaking.m4a"}
{"event":"playing","t":2.708}
{"advanced":true,"episode":1,"event":"summary","stopped_by":"time",...}
```

TUI, driven in a detached tmux with `--ao null` and a temporary `$RADIO_HOME` (90×34; `--episode 78 --start-at 1380`):
```
║  NOW PLAYING · music for programming   episode 3 of 80 in the list                     ║
║  Episode 78: Datassette                                                                ║
║                                                                                        ║
║  █████████████████████             23:01 / 1:29:59                                     ║
║  state: PLAYING   vol 100                                                              ║
║                                                                                        ║
║   EPISODES · now 3 of 80 · newest first ─────────────────────────────────────────────  ║
║     80 Nicolas Tilly                                                          1:04:07  ║
║     79 Corticyte                                                              4:00:00  ║
║  ▶  78 Datassette                                                 now 23:01 / 1:29:59  ║
║     77 Phonaut                                                                2:00:00  ║
║     ...                                                                                ║
║  space play/pause  ←/→ -30s/+30s  n/p next/prev episode  +/- volume                    ║
║  ↑/↓ home/end select  enter play it  l list  q quit   feed: cached 22m ago             ║
```
Observed on screen in that session:
- → went from 23:08 to 23:38 with the `+30s` flash. → again, then 2 s later, showed 24:10. ← then showed 23:40 with `-30s`.
- `-` `-` `=` set the volume to 90, then 95.
- `n` switched to Episode 77 (`episode 4 of 80`, ▶ on 77). `p` went back to 78. At #80, `p` flashed `already the newest`.
- 5×↓ then Enter played #75. `l` showed the list view. End scrolled to #1. Home went to the top. Tab went back.
- `q` wrote `{"episode":75,"position_seconds":39.8,"volume":95,…}`.
- A plain restart resumed #75 at 0:36.8 and showed 0:39 three seconds later. In a 16-row terminal, ↓ opened the list
  view. Ctrl-C saved `40.4`.
- SIGKILL of the TUI 12.5 s after a start at 100 s left `position_seconds: 109.0` on disk (the 10 s save). No mpv was
  left running in any of these cases.

## Known limitations

- An episode that fails to load (network down, 404) shows ERROR and stays there; it does not skip to the next.
  This prevents a loop through all 80 episodes when offline. Press `n` or Enter to move on.
- On SIGTERM/SIGHUP the state is not saved on the way out (there is no signal handler), so up to 10 s are lost.
  The terminal is also not restored, as in P1. q, Esc and Ctrl-C (raw-mode key) save it.
- Lengths in the list come from the feed's `itunes:duration`, which can differ from mpv's by a second
  (78: 1:30:00 in the list vs 1:29:59 from mpv). The playing row and the bar use mpv's.
- The feed is read once at start. A new episode published while the player runs shows up only after a restart.
- Seeking on an http stream needs the server to support range requests (datashat.net does: a seek took about 0.3 s).
- The headless `--seek-test` sequence is fixed (+30, -30).
- P2 neither reads `segments/` nor writes `aired/`. The only new file is `state/player.json`, which is private
  to the player, so there was nothing to run `contracts/validate.py` on.

## Decisions needed

1. **After the oldest episode** (#1) ends, the player wraps to the newest (#80) so the station never goes
   silent. Is that right, or should it stop?
2. **`--fresh` keeps the saved volume** (it ignores only the episode and position), so a quiet setting is never
   lost to a blast at 100. Is that OK, or should `--fresh` also reset the volume to 100?
3. **List order is newest first**, so "episode 3 of 80" means the 3rd row (episode 78), not episode #3. Is that the
   reading you want, or should the place count from the oldest?
4. Should failed episodes auto-skip (for example at most one skip in a row)?
5. The P1 open questions about native TLS and headless defaulting to `--ao null` still stand.
6. No contract changes are proposed. `state/player.json` is player-only. Should it be listed in
   `contracts/README.md` as reserved for the player, so the other tracks never write there?
