# Player — checkpoint P1 "Plays MFP"

Branch `track/player`. Crate `player/` (binary `radio-player`), standalone (own Cargo.toml/Cargo.lock).
Not started: P2+ (segments/, aired/, auto-advance).

## What was built

- **Feed** (`src/feed.rs`): fetches https://musicforprogramming.net/rss.xml (ureq, native macOS TLS) and parses
  it with roxmltree. Each item gives number, title, mp3 enclosure URL, length in bytes, and `itunes:duration`
  in seconds. Items without a number or without an http(s) enclosure are skipped. The list is written
  atomically (tmp + rename) to `$RADIO_HOME/cache/mfp.json` (`$RADIO_HOME` defaults to `~/.samurai-radio`).
  A cache younger than 24 h is used without a fetch. An older cache is refreshed, and it is used anyway
  when the fetch or the parse fails (offline). The UI shows where the list came from ("feed: fetched now" /
  "cached 2h ago" / "OFFLINE, cache from 3d ago"). Fixture: a trimmed copy of the real feed (6 items) in
  `tests/data/mfp-rss-trimmed.xml`.
- **mpv** (`src/mpv.rs`): one mpv process, run with `--idle --no-video --no-config --ytdl=no
  --input-terminal=no`. It is controlled over JSON IPC through a socket pair (`--input-ipc-client=fd://0`),
  adapted from SuperGIT's `sg_radio` (MIT, credited in the module doc). Events: Loading, Playing,
  Paused, Buffering, Position (at most 1/s), Duration, Ended(eof|stop|error), Error, Exited. mpv quits
  when the Player is dropped (quit + socket shutdown, then kill if it is still running after 2 s). It also
  quits when the app crashes or is SIGKILLed, because the kernel closes our end of the socket.
  Verified by tests. The mpv binary comes from `--mpv`, then `$RADIO_MPV`, then PATH, then
  /opt/homebrew/bin, then /usr/local/bin.
- **TUI** (`src/tui.rs`, ratatui 0.30): the "SAMURAI RADIO" header, the now-playing line ("Episode 80:
  Nicolas Tilly"), a progress bar with position / duration, the state (LOADING / PLAYING / PAUSED /
  BUFFERING / ENDED / ERROR), and the last mpv error. Keys: space toggles play/pause (on ENDED or ERROR it
  replays), q, Esc or Ctrl-C quits. It starts the newest episode (highest number). `ratatui::init`
  installs the panic hook that restores the terminal, and every return path also restores it.
- **Headless** (`src/headless.rs`): `radio-player --headless --seconds N --ao null [--url URL]
  [--episode N]`. It prints one JSON line per event, with `t` = seconds since start, beginning with a
  `started` line (mpv pid, url, episode). It ends with `exited` and a `summary` line. It stops at N
  seconds or when the track ends. Exit 0 only if the position advanced. Headless defaults to `--ao null`.
- **Makefile**: `test`, `demo-p1`, `demo-p1-headless` (plus `build`).

## Try it

```
cd player
make demo-p1              # TUI, audible: newest MFP episode. space = play/pause, q = quit
make demo-p1-headless     # 10 s silent stream check of the newest real episode (needs network)
make test                 # unit + silent integration tests (no network needed)
# from the repo root, these also work: make demo-p1 / make demo-p1-headless
# extras: cargo run --release -- --episode 42      cargo run --release -- --ao null   (silent TUI)
```

## Test output (real)

`make test`:
```
cargo test
     Running unittests src/lib.rs (target/debug/build/radio-player/6ad32d96fdcb613c/out/radio_player-6ad32d96fdcb613c)
running 16 tests
test headless::tests::progress_needs_movement ... ok
test feed::tests::durations ... ok
test tui::tests::clocks ... ok
test feed::tests::rejects_junk ... ok
test feed::tests::number_from_the_url_when_the_title_has_none ... ok
test mpv::tests::decodes_a_track_from_start_to_end ... ok
test mpv::tests::events_as_json ... ok
test mpv::tests::a_new_track_reports_its_first_second_again ... ok
test mpv::tests::failures_and_errors ... ok
test tui::tests::states_follow_events ... ok
test feed::tests::parses_the_real_feed ... ok
test feed::tests::no_feed_and_no_cache_is_an_error ... ok
test feed::tests::a_feed_that_breaks_keeps_the_old_cache ... ok
test feed::tests::fetches_when_there_is_no_cache_then_uses_the_cache ... ok
test feed::tests::refreshes_a_day_old_cache_and_falls_back_to_it_offline ... ok
test tui::tests::the_screen_shows_header_episode_progress_and_state ... ok
test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src/main.rs (target/debug/build/radio-player/5d5bc335c9c8dc09/out/radio_player-5d5bc335c9c8dc09)
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/play_fixture.rs (target/debug/build/radio-player/42d93069343f3ad4/out/play_fixture-42d93069343f3ad4)
running 4 tests
test dropping_the_player_quits_mpv ... ok
test mpv_dies_with_a_crashed_player ... ok
test a_missing_file_fails ... ok
test plays_the_roundup_fixture_to_the_end ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.08s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`make demo-p1-headless` (exit 0):
```
cargo run --release --quiet -- --headless --seconds 10 --ao null
{"episode":80,"event":"started","feed":"feed: cached 2m ago","mpv_pid":2573,"t":0.0,"title":"Nicolas Tilly","url":"https://datashat.net/music_for_programming_80-nicolas_tilly.mp3"}
{"event":"paused","paused":false,"t":0.649}
{"event":"loading","t":0.65}
{"event":"position","seconds":0.0,"t":0.713}
{"event":"duration","seconds":3846.693,"t":0.713}
{"buffering":false,"event":"buffering","t":0.713}
{"event":"playing","t":0.713}
{"event":"position","seconds":1.006,"t":1.72}
{"event":"position","seconds":2.006,"t":2.719}
{"event":"position","seconds":3.024,"t":3.737}
{"event":"position","seconds":4.04,"t":4.753}
{"event":"position","seconds":5.037,"t":5.75}
{"event":"position","seconds":6.045,"t":6.758}
{"event":"position","seconds":7.004,"t":7.718}
{"event":"position","seconds":8.017,"t":8.73}
{"event":"position","seconds":9.017,"t":9.73}
{"event":"exited","last_words":null,"t":10.104}
{"advanced":true,"event":"summary","first_position":0.0,"last_position":9.017,"stopped_by":"time","t":10.104}
```

TUI, driven in a detached tmux with `--ao null` (space → PAUSED, space → PLAYING, q → the TUI exits and no mpv is left):
```
╔══════════════════════════════════════════════════════════════════════════════╗
║                                 SAMURAI RADIO                                ║
║                                                                              ║
║  NOW PLAYING · music for programming                                         ║
║  Episode 80: Nicolas Tilly                                                   ║
║                                                                              ║
║                                0:03 / 1:04:06                                ║
║  state: PLAYING                                                              ║
║                                                                              ║
║  space play/pause   q quit   feed: cached 1m ago                             ║
╚══════════════════════════════════════════════════════════════════════════════╝
```
(Blank rows are trimmed. The bar is a red gauge.) A manual SIGKILL of a headless run took its mpv down
within 1 s. The test `mpv_dies_with_a_crashed_player` checks this.

## Known limitations

- When an episode ends, the TUI shows ENDED and stays there. Space replays it. There is no auto-advance
  (that is P2).
- The feed is checked only at startup, not while the app runs.
- On SIGTERM or SIGHUP, mpv still exits (the socket closes), but the terminal is not restored, because there
  is no signal handler. Panic, q, Esc and Ctrl-C all restore it. The panic path relies on ratatui's
  hook and has no automated test.
- The offline fallback is unit-tested with a fake fetcher. It was not tried during a real network outage.
- Position updates come once per second, so the bar moves once per second. There are no seek or volume keys.
  Volume is mpv's default (100).
- The mpv read-ahead cache is capped at 32 MiB (episodes are 90–450 MB mp3s streamed over https).
- The integration tests need a real mpv. If none is found they fail; they do not skip.
- P1 neither reads `segments/` nor writes `aired/`. Nothing is written to the spool except `cache/mfp.json`,
  so there was nothing to run `contracts/validate.py` on.

## Decisions needed

1. What happens after an episode ends (for P2): the next older episode, a random one, or the newest again?
2. Headless mode defaults to `--ao null` even without the flag, so it is never audible by accident. Is
   that OK? The TUI uses mpv's default output unless `--ao` is given.
3. The HTTP client is ureq with native-tls (macOS Security.framework). The default rustls build pulls
   in aws-lc-sys, a large C build. Is native TLS OK?
4. No contract changes are proposed for P1.
