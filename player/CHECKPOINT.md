# Player HOTFIX: a jingle still being voiced never stops the music

Branch `track/player-hotfix`, from master `7a8f7fe`. Only `player/` changed (`src/station.rs`, `src/studio.rs`,
`Makefile`).

```
cd /Users/samurai/src/samurai-radio-wt/player-hotfix/player && make demo-hotfix   # silent, ~11 s, fake voice
```

**Cause.** Two problems on master when a jingle at the current position had no audio yet:
- Enter / double click ("air now") on a jingle that was still being written or voiced was **refused** ("text only:
  press v to voice it first"). Nothing aired once the voice finished, so the user had to keep trying.
- A due timed row that waits for its voice set "waiting for X to be voiced", but the next tick (the segment scan,
  or manual mode) cleared it at once, so the screen showed nothing about the wait.

The music itself is never held for a jingle without audio: the timed path, the "after this track" path (the next
track starts at once; the jingle waits for the next track end) and merge news only start the static/duck once the
segment and its audio exist. The tests below pin that down.

**Fix.** Air now on a jingle without audio puts it on the timeline at the current moment (row "now (when voiced)",
added once) and says "waiting for <title> to be voiced (v)". The music is untouched; the normal break-in airs it as
soon as the audio appears. The waiting note is kept until the row airs or is removed. Voiced jingles air now as
before.

**Tests** (`station.rs`, all silent): `hotfix_a_timed_jingle_still_voicing_...` (timed row due now, 10 s of ticks:
no static, no duck, volume 80, note shown, then airs), `hotfix_after_this_track_still_voicing_...` (next track starts
at once; voiced later, it airs at the next track end), `hotfix_air_now_on_a_jingle_still_voicing_...`,
`hotfix_auto_mode_airs_a_waiting_timed_jingle_once_when_voiced`, and
`hotfix_air_now_while_the_fake_voice_renders_for_10_s` (real time: studio, the fake `radio-voice` sleeping 10 s,
Enter right after the render starts). Real output of `make demo-hotfix`:

```
test station::tests::hotfix_a_timed_jingle_still_voicing_keeps_the_music_then_airs_when_voiced ... ok
test station::tests::hotfix_after_this_track_still_voicing_starts_the_next_track_then_airs_at_the_next_end ... ok
test station::tests::hotfix_air_now_on_a_jingle_still_voicing_keeps_the_music ... ok
test station::tests::hotfix_air_now_while_the_fake_voice_renders_for_10_s ... break-in 11.1 s after Enter (the fake voice takes 10 s)
test station::tests::hotfix_auto_mode_airs_a_waiting_timed_jingle_once_when_voiced ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 126 filtered out; finished in 11.22s
```

`make test` (all suites), `cargo fmt`, `cargo clippy --all-targets -- -D warnings`: green.

**Decision for you:** none needed. "Air now" on a text-only jingle with no voice worker running also waits (press
`v` to voice it; the note says so); `x` on the timeline row cancels it.

---

# Player: checkpoint E2E, "a merge becomes news on the air" (G3 restart + air_asap)

Branch `track/player-asap` (its own worktree), from master `e866897`. Changed: `player/` (new `src/restart.rs`,
`src/asap.rs`, small hooks in `station.rs`, `tui.rs`, `headless.rs`, `main.rs`, `timeline.rs`, `studio_view.rs`,
`player_settings.rs`), `integration/station.sh` (one field), the new `integration/tests/e2e_merge_news.sh`, and
`make demo-e2e` in the root Makefile. Nothing in `contracts/`, `writer/` or `voice/`.

## Run it

```
cd /Users/samurai/src/samurai-radio-wt/player-asap && make demo-e2e          # silent, ~50 s, stub voice
cd /Users/samurai/src/samurai-radio-wt/player-asap && REAL=1 make demo-e2e   # silent, ~75 s, real radio-voice watch
```

**How you hear it for real:** run `make station` (from master, once this branch is merged), leave it playing, and
have the orchestrator merge any small change into master. About 10 s after the merge (one poll, the background
build), the music fades out for 1 s, the player restarts on the new build, fades back in where it was, and the header
and LOG say "back on air after update <sha>". The timeline shows "merge news: writing…", then "merge news: voicing…
<title>". When the voice is done, a row "news from the update" goes on the timeline 3 s later and airs with the
radio break-in, even in manual mode.

## What was built

1. **restart.json** (`src/restart.rs`): the TUI and headless loops poll `$RADIO_HOME/control/restart.json` every
   1 s. On a request, the player saves the resume point and a marker (`state/player-restart.json`: commit, URL,
   episode, position; player-private), fades the music out over 1 s, deletes the request and exits **75**. The
   schedule is already on disk. On start, a fresh marker (under 10 min old, used once) resumes the same audio at the
   saved spot minus the usual 3 s rewind (episode or `--url`, headless too). The music fades in over 1.5 s, and
   "back on air after update <short sha>" appears in the LOG and as a green badge in the header for 10 s.
2. **air_asap** (`src/asap.rs`, ticked from `Station::tick` every 1 s in both air modes): a voiced segment whose
   segment or script says `"air_asap": true`, with no aired/ record and not expired, is scheduled when first seen at
   that moment plus **`asap_delay_seconds`**. This is a new Player setting ("On air > Merge news delay", default 3 s,
   0 to 60, saved in config/player.toml like the others). It becomes a normal timed schedule row, said "news from the
   update", that you can move or remove like any row. Several at once: by priority, one after another, each
   (length + 3 s) after the previous one. Each segment id is scheduled once (`state/player-asap.json`), so a removed
   row does not come back. It airs through the normal `air_due` path, so it uses the normal break-in (PFX). The
   player's `aired` event carries `"reason": "asap"` (or `scheduled` or `direct`), and the LOG says "aired <id> (news
   from the update)". **The voice does not copy `air_asap` into the segment** (checked on the real REAL=1 output), so
   the player reads it from `scripts/<script_id>.script.json`.
3. **Placeholder rows:** while `state/station.json` has `news_since` and a `last_start` at most 2 min before this
   player started, the timeline gets a row right after NOW. It reads "♪ merge news: writing…" when there is no
   air_asap script yet (for at most 3 min), or "♪ merge news: voicing… <title>" for each air_asap script newer than
   the request that has no segment yet. Changes are also logged (`merge_news` event, LOG line).
   `integration/station.sh` now writes `news_since` into state/station.json when it runs
   `git-news --since-commit` (additive).
4. **E2E test** `integration/tests/e2e_merge_news.sh` (`make demo-e2e`). It uses a throwaway git repo as master and a
   temp RADIO_HOME. Real parts: `integration/station.sh`, the player built from this checkout, the writer from the
   main checkout (offline templates), git, and mpv `--ao null` on a 10 min generated tone. Stand-ins: cargo (the
   "build" after the merge, like g3_test) and, unless `REAL=1`, the voice (a stub that turns each script into a
   segment with the fixture audio after 3 s). It makes a real `git merge --no-ff`, then checks and prints every step.
5. **Unit tests:** restart (request seen once and deleted, broken file still counts, marker round-trip/used
   once/stale), station (fade-out to 0 in 1 s, silent start then fade-in, banner for 10 s), asap (+3 s; three at once
   by priority with gaps; aired, expired and handled skipped; handled ids persist across a restart; manual mode airs
   the asap one through the break-in but not the plain ready fx-001; a removed row stays removed; the delay setting),
   placeholders (writing, voicing, nothing, old request, writer wrote nothing), timeline rows. Also a real-TUI pty
   test, `tests/e2e_restart_pty.rs`: restart.json makes it exit 75 after the fade, the file is deleted, the marker is
   written, the next start shows the banner and q exits 0.

## How it was tested (real output)

`make demo-e2e` (stub voice):
```
16:20:37 + 17s  binaries         player 036d01a (this checkout), writer from /Users/samurai/src/samurai-radio
16:20:38 + 18s  on air           station up, master 223181a, player pid 79588, manual mode
16:20:42 + 22s  merge            Merge track/e2e-demo: the studio whistles -> master ab6f9fe
16:20:43 + 23s  build            station.sh: cargo build --release --locked (writer, voice, player) while the music plays
16:20:43 + 23s  restart.json     {"v":1,"reason":"merge","commit":"ab6f9fea803485d0047e37b1d69b84d2e926f1df","requested_at":"2026-12-18T15:20:43Z"}
16:20:45 + 25s  exit 75          player saved its spot (5.8 s), faded out 1 s, deleted restart.json, exited 75
16:20:45 + 25s  relaunch         station.sh started the new build
16:20:46 + 26s  resume           start_at 2.8 s (saved 5.8 - 3 s rewind), fade-in; LOG/header: back on air after update ab6f9fe
16:20:46 + 26s  git-news         merge news: master moved 223181a4b -> ab6f9fea8; writer git-news --since-commit
16:20:46 + 26s  script           scripts/git-merge-b60a66322067a61d.script.json: air_asap true, priority 95
16:20:48 + 28s  segment          segments/git-merge-b60a66322067a61d.segment.json (+ audio), voiced
16:20:48 + 28s  scheduled        timeline row 'news from the update' at 2026-12-18T15:20:51.923Z (~+3 s; delay setting 3 s), manual mode
16:20:54 + 34s  on air           ON AIR git-merge-b60a66322067a61d with the radio break-in (static in, music ducks, voice)
16:21:09 + 49s  aired            aired/git-merge-b60a66322067a61d.aired.json, player event reason asap: {"completed":true,"event":"aired",...
16:21:09 + 49s  placeholders     timeline showed: merge news: voicing… Merge track/e2e-demo into master (1 commits): Merge track/e2e-demo: the studio whistles;merge news: writing…;
16:21:09 + 49s  contracts        scripts/, segments/ validate; aired/: INVALID (see CHECKPOINT)
PASS: merge -> news on the air in 49 s
```
The player's own events from that run (headless JSON lines, abridged):
```
{"commit":"ab6f9fea80…","event":"restart","fade_seconds":1.0,"t":6.108}
{"event":"summary","restart":{"exit_code":75},"stopped_by":"restart",...}
{"event":"started","start_at":2.8,...}
{"banner":"back on air after update ab6f9fe","event":"resumed_after_update","fade_in_seconds":1.5}
{"event":"merge_news","placeholders":["merge news: writing…"],"t":0.024}
{"event":"merge_news","placeholders":["merge news: voicing… Merge track/e2e-demo into master (1 commits): ..."],"t":1.033}
{"at":"2026-12-18T15:20:51.923Z","delay_seconds":3.0,"event":"scheduled","id":"git-merge-b60a66322067a61d","reason":"asap","t":3.051}
{"event":"duck","style":"break_in","id":"git-merge-b60a66322067a61d","static_in":1.2,"overlap":0.8,"voice_in":2.0,"t":6.053}
{"event":"on_air","id":"git-merge-b60a66322067a61d","kind":"news","priority":95,"scheduled":true,"t":8.064}
{"completed":true,"event":"aired","id":"git-merge-b60a66322067a61d","played_seconds":15.5,"reason":"asap","t":23.157}
```
`REAL=1` (the real `radio-voice watch`, voice B, 7 lines rendered in ~40 s): the same steps, `script` at +9 s,
`segment` at +49 s, `scheduled` at +50 s (15:22:31), `on air` at +55 s, `aired` (reason asap) at +74 s.
PASS in 75 s.

Also run: `cargo test` (all suites, including the new pty test), `cargo fmt --check`, `cargo clippy --all-targets
-- -D warnings`, and `make demo-g3` (PASS: 13 checks). `tests/p3.rs airs_by_priority_with_the_live_effect_and_fades`
failed once under load in the first full run (an event read one line too early). It passed on its own twice and in
the next full run. It is timing, not this change.

## Decisions needed / contract proposals

1. **aired v1 `kind` enum** is `breaking|roundup|aside|station_id`, but the writer's merge news has `kind: "news"`,
   so the player's aired/ record for it fails `validate.py` ("'news' is not one of ..."). This already happens on
   master for any news segment. Proposal: aired v1 takes the same kind list as segment v1.
2. **aired v1 `reason`**: the record cannot say "asap" (`additionalProperties: false`). For now the reason is in the
   player's `aired` event and LOG only. Proposal: optional `"reason": "asap"|"scheduled"|"direct"|"auto"`.
3. **state/station.json `news_since`** (written by station.sh, read by the player for the placeholder): document it
   in contracts/README.md "Live station".
4. **The voice does not copy `air_asap`** into the segment (not in its `Desk` pass-through). The player handles it
   through the script, but the contract says segments carry it: a one-line voice fix.
5. On restart, a jingle that is on air is cut (recorded as interrupted, `completed: false`). Should the player wait
   for it to end first? The supervisor waits only 10 s before it SIGTERMs.

---

# Player: checkpoint PFX, "Radio break-in" (music -> jingle -> music)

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
