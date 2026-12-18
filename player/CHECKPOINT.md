# Player — checkpoint P3 "Settings, live radio sound, airing, fades"

Branch `track/player`, crate `player/` (binary `radio-player`). P1/P2 behaviour is unchanged except for the
two P2 follow-ups below. Built in your priority order: settings first.

## Try it

```
cd player                 # or from the repo root: make demo-p3 / make demo-p3-headless
make demo-p3              # TUI, audible: jingles air over the music; press s for Settings
make demo-p3-headless     # silent, no network: JSON lines proving all of P3, then validate.py
make test                 # unit + silent integration tests
```
`demo-p3` builds a throwaway `RADIO_HOME` (`demo/p3-home.sh`). Its `segments/` holds the fixtures:
fx-001 and fx-002 are marked `"effect": "am_1930s"`, fx-004 has expired. The min gap is set to 1 min, and your feed cache and
resume point are copied in. A demo-only stand-in `radio-voice` script answers `settings --schema` with the voice
fixture and `preview` with a fixture clip. fx-001 airs right away; press `s` while it plays and move the Radio
sound sliders. On quit, the demo prints the folder, aired/ and config/ (the folder is kept; it prints the `rm -rf` line).

## What was built

1. **Settings screen (`s`)** (`form.rs` model, `settings_view.rs` drawing). It has one tab per track: **Player** (built
   in), **Writer** and **Voice**. The Writer and Voice tabs come from `<binary> settings --schema`. The binary is found through
   `$RADIO_WRITER_BIN` / `$RADIO_VOICE_BIN`, then `radio-writer` / `radio-voice` on PATH, with a 5 s timeout. The descriptor is checked
   against the v1 rules. A missing binary, or one that prints junk, shows the tab as "not installed" with the reason. The player looks again
   each time Settings opens. The form is generic and grouped by `group`:
   - number: a slider. ←/→ move it by `step` on the min..max grid. The value and unit show next to it.
   - bool: a toggle. choice: cycles. text: edited in place (enter saves, esc cancels).
   - `r` resets to the default. `v` runs the descriptor's `preview` argv on a thread and plays the printed audio path over ducked
     music. On the Player tab, `v` replays the newest `am_1930s` segment through the live effect, so you can tune by ear.
   - The selected row shows its help, its default, and "heard at once" or "from the next jingle". Changed values are bold; `live` ones are marked.
   - Every change is saved at once to `$RADIO_HOME/config/<track>.toml` (tmp + rename). Defaults apply when a key is absent, unknown
     keys are kept, and dotted keys become TOML tables. A broken TOML file is never overwritten: the form shows "not saved: …".
     The music keeps playing, and space, +/-, n/p and q still work. `radio-player settings --schema` prints the player's descriptor.
   - The player also re-reads `config/player.toml` within 1 s when someone else changes it.
2. **Live radio effect** (`effect.rs`). The Player's "Radio sound" group has hiss, crackle, hum (0–1), band low cut (200–500 Hz),
   band high cut (2500–5000 Hz), saturation, echo and wow/flutter (0–1), all `live: true`. A segment with
   `"effect":"am_1930s"` plays through an mpv lavfi graph adapted from the research chain:
   - voice: 2×highpass, 2×lowpass, a +5 dB horn EQ at 1.5 kHz, a 6:1 compressor, drive → atan softclip → trim, acrusher grit and vibrato;
   - a small room made of two short delays (23 and 37 ms);
   - pink-noise hiss, random-impulse crackle and 60 Hz hum, generated inside the graph;
   - all mixed by one `amix`, then a limiter.

   `loudnorm` is dropped because it needs look-ahead and cannot run live. Every slider except wow maps to a named filter with runtime options, so a move is an
   `af-command` (for example `amix@mix weights`, `highpass@lc1 f`), and mpv's reply ("success") is read back. vibrato has no
   runtime options, so a wow move replaces the graph (`af set`). mpv keeps the position when it does this. Segments without an effect play as they are.
3. **Airing** (`segments.rs` spool, `station.rs` brain, `deck.rs` with two mpvs). `segments/` is read every second.
   - Ready means the JSON parses and the audio file exists. Not yet aired means there is no `aired/<id>.aired.json`.
   - Expired segments are never aired and are reported once (fx-004).
   - Order: highest priority first, then the soonest expiry.
   - Air policy (Player "On air" group): min gap between jingles (counted from the end of the last airing in `aired/`), max per
     hour (counted from `aired/` over the last 60 min), and the music level under a jingle (default 15 %).
   - Sequence: the music ramps down → the segment plays on the second mpv → `aired/<id>.aired.json` is written atomically
     (`completed`, `played_seconds`) → the music ramps back.
   - Quitting mid-jingle records `completed:false`. A segment that cannot be played at all is not recorded and not retried.
   - The TUI shows ` ON AIR  breaking · fx-001-breaking · 1930s radio effect · music at 15 %`, or when the next jingle can air.
4. **Play/pause fade**. Space ramps the music to 0 over the fade time (setting, default 0.7 s), then pauses. Space again unpauses at
   volume 0 and ramps back up. Space during the fade-out cancels it. A fade of 0 pauses at once. Ducking uses the same ramp
   code and the same fade time (at least 0.2 s). Volumes step every 30 ms while a ramp runs.
5. **P2 follow-ups**
   - The header is now `NOW PLAYING · music for programming   #78 · 3rd newest of 80` (`#80 · newest of 80` for the first). The
     list title is `EPISODES · newest first · playing #78 · 3rd newest of 80`.
   - An episode that fails to load is skipped to the next one, with a note like `#78 failed (…), skipped`. After 3 failures in a row
     the player stops with `ERROR: … (3 failed in a row, stopped)`. n/p/enter/space, or an episode that plays, reset the count.
6. **Headless** now runs on the same Station and the same two mpvs. `--air-test` scripts the P3 check: it sets the min gap to 0
   through the form, airs what is ready, moves sliders 1 s and 2 s into an effect segment, then presses space twice.

## Test output (real)

`make test`, run 3 times in a row with no flakes, all silent:
```
unittests src/lib.rs   test result: ok. 71 passed   (settings, form, view, effect, segments, station, app, tui...)
tests/p2.rs            test result: ok. 6 passed
tests/p3.rs            test result: ok. 4 passed    (descriptor; airing + live effect + fades; failure skips; graph levels)
tests/p3_tabs.rs       test result: ok. 1 passed    (Voice tab from $RADIO_VOICE_BIN with the fixture, Writer not installed)
tests/play_fixture.rs  test result: ok. 4 passed
```
Graph levels rendered through mpv (`--ao=pcm`) on fx-002: dry −19.6 dB RMS; default effect −18.9 dB, peak 0.89; all sliders at
the extremes −18.6 dB, peak 0.89 (the limiter holds).

`make demo-p3-headless` (exit 0, 36 s; key lines; `$H` is the temp home):
```
{"event":"settings_saved","key":"min_gap_minutes","from":5.0,"value":0.0,"saves":5,"file":"$H/config/player.toml",...}
{"event":"settings_file","toml":"hiss = 0.4\nmin_gap_minutes = 0\n",...}
{"event":"skipped","id":"fx-004-expired","reason":"expired","t":0.003}
{"event":"duck","id":"fx-001-breaking","from_volume":100.0,"to_volume":53.13,"level_percent":15.0,"seconds":0.7,"t":0.004}
{"event":"filter","op":"set","mpv":"success","t":0.726}
{"event":"on_air","id":"fx-001-breaking","kind":"breaking","priority":90,"effect":"am_1930s","t":0.726}
{"event":"settings_saved","key":"low_cut","from":300.0,"value":400.0,"saves":10,"t":1.761,...}
{"event":"filter","op":"command","target":"highpass@lc1","command":"f","argument":"400","mpv":"success","t":1.761}
{"event":"filter","op":"command","target":"volume@drive","command":"volume","argument":"3.1","mpv":"success","t":1.761}
{"event":"filter","op":"command","target":"amix@mix","command":"weights","argument":"1 0.25 0.15 0.0168 0.5 0.012","mpv":"success",...}
{"event":"settings_saved","key":"wow","from":0.3,"value":0.0,"saves":6,"t":2.759,...}
{"event":"filter","op":"rebuild","mpv":"success","t":2.761}
{"event":"aired","id":"fx-001-breaking","file":"$H/aired/fx-001-breaking.aired.json","played_seconds":10.7,"completed":true,"t":10.988}
{"event":"music_back","volume":100.0,"t":11.708}
{"event":"on_air","id":"fx-002-roundup","priority":50,"effect":"am_1930s","t":12.458}   ... aired at 27.514
{"event":"filter","op":"clear","mpv":"success","t":28.981}
{"event":"on_air","id":"fx-003-station-id","priority":10,"effect":"none","t":28.981}     ... aired at 31.59
{"event":"key","key":"space","t":33.871}
{"event":"fade","direction":"out","from":1.0,"seconds":0.7,"t":33.871}
   volume 86.55 → 73.18 → 59.85 → 46.51 → 32.82 → 19.33 → 5.98 → 0.0
{"event":"fade","direction":"out","done":true,"volume":0.0,"t":34.593}   then {"event":"paused","paused":true}
{"event":"key","key":"space","t":35.125}   {"event":"fade","direction":"in","from":0.0,"seconds":0.7}
   volume 13.32 → 26.44 → ... → 94.0 → {"event":"volume","music":100.0,"fade_in_done":true,"t":35.85}
{"event":"summary","air_test":{"ok":true,"settings_written":true,"filter_changes":10,"filter_verdicts_all_success":true,
  "live_change_on_effect_segment":true,"aired":["fx-001-breaking","fx-002-roundup","fx-003-station-id"],
  "expired_skipped":["fx-004-expired"],"fade_out_then_paused":true,"fade_in_to_full":true},"stopped_by":"air-test",...}
--- python3 contracts/validate.py aired/ descriptor/
4 files checked, 0 errors
air test exit 0, validate exit 0
```

TUI, driven in a detached tmux (100×34, `--ao null`, the demo home, the real feed):
```
║  NOW PLAYING · music for programming   #80 · newest of 80                                        ║
║  Episode 80: Nicolas Tilly                                                                       ║
║  ███████████                             7:20 / 1:04:06                                          ║
║  state: PLAYING   vol 100                                                                        ║
║   ON AIR  breaking · fx-001-breaking · 1930s radio effect                                        ║
║   EPISODES · newest first · playing #80 · newest of 80 ──────────────────────────────────────    ║
```
`s`, then → → on Hiss (the jingle and the music kept playing):
```
║                                     SAMURAI RADIO · SETTINGS                                     ║
║  ▶ Episode 80: Nicolas Tilly   7:25 / 1:04:06   state: PLAYING   vol 100    ON AIR fx-001-break  ║
║   Player    Writer (not installed)    Voice                                                      ║
║  Radio sound                                                                                     ║
║  ▸ Hiss                       ━━━━━━━━━━━━●──────── 0.60       live                              ║
║    Crackle                    ━━━━━━━━━━●────────── 0.50       live                              ║
║    Band low cut               ━━━━━━━●───────────── 300 Hz     live                              ║
║    ...                                                                                           ║
║  On air                                                                                          ║
║    Min gap between jingles    ●──────────────────── 1 min                                        ║
║    Music under a jingle       ━━━━━●─────────────── 15 %       live                              ║
║  Playback                                                                                        ║
║    Fade time                  ━━━━━●─────────────── 0.7 s                                        ║
║  Hiss: Pink tube-radio hiss under the voice (400 Hz to 5 kHz).  default 0.50 · heard at once     ║
║  Hiss = 0.60                                                                                     ║
║  ↑/↓ choose  ←/→ change  enter toggle/edit  r default  v hear the radio sound  tab next track    ║
```
Also seen in that session:
- Tab showed "Writer is not installed. … set RADIO_WRITER_BIN". On Voice, enter on "Intro and outro stings" wrote
  `stings = false` to config/voice.toml.
- `v` showed "rendering a voice preview...", then `ON AIR voice-preview`.
- `v` on Player replayed fx-002 through the effect, and → on Band low cut moved it live.
- esc returned to the player. Space showed PAUSED after the fade, and space again showed PLAYING.
- On quit: `aired/fx-001-breaking.aired.json` (validate: 1 file, 0 errors) and `state/player.json` were written, and no mpv was left running.

## Known limitations

- Moving wow rebuilds the graph, which may make a tiny click. The other sliders do not.
- The preview from the Voice tab plays as is, without the radio effect, because the preview argv cannot say whether its audio is dry.
- Durations in aired/ are mpv's eof time for a completed jingle (the contract's `duration_seconds`), or the last
  position for an interrupted one.
- The TUI's `vol 100` is the listener's volume; the ducked level is shown on the ON AIR line.
- Headless `--air-test` with a generated tone prints a `duration` line every 5 s, because the tone's length keeps growing.
- `demo-p3` streams the real feed (needs network); `demo-p3-headless` does not.

## Decisions needed

1. **Ducking depth.** "Music under a jingle 15 %" is 15 % of loudness (mpv's volume is cubic: volume factor ∛0.15 ≈ 0.53,
   about −16 dB). Is 15 % right, or do you want the music quieter or louder under the voice?
2. **Breaking news and the min gap.** All segments obey the min gap and the hourly cap. Should `kind: breaking` (or priority ≥ 90)
   skip the gap?
3. **Voice previews and the effect.** If the voice will send dry `am_1930s` segments, should its preview also go through
   the live effect? Option: a `"preview_effect": "am_1930s"` field in settings v1. That is a contract change, so it is only proposed here.
4. **Defaults by ear.** The defaults are hiss 0.5, crackle 0.5, hum 0.2, band 300–3400 Hz, saturation 0.5, echo 0.5, wow 0.3 and
   fade 0.7 s. They match the research chain, but please tune them in `make demo-p3` and tell me the values you settle on.
5. **Contract note (proposal only).** The README says "only the TUI writes config/". The player itself reads `config/player.toml`
   and reloads it within 1 s on change, as specified. No contract changes were made.
6. The P2 questions about wrapping after #1 and `--fresh` keeping the volume still stand.
