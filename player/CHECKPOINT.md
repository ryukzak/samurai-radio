# Player: checkpoint P3b, "Jingle studio" (manual first)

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
