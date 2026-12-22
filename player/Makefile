# Samurai Radio, track 1: the player.
CARGO ?= cargo

.PHONY: screenshots demo-cast-player demo-programs-player demo-programs-tui demo-placeholder demo-slots-player demo-slots-tui build test demo-r6 demo-r7 demo-r8 demo-r9 demo-roll demo-pfx demo-pfx-headless demo-p2-headless demo-p3-headless demo-p3b-headless demo-p3c-headless demo-p3d demo-p3d-headless demo-pt demo-hotfix demo-small demo-small-headless

build:
	$(CARGO) build --release

# C4 cast in the player (docs/cast-design.md 9): the contract's pending cast
# day (Mon 2027-01-11, Workday by_daypart, 10:05) drawn at 170x60: speaker
# chips (tentative dim, hand-off arrows, the pin, duets), the header's hosts;
# NOW during the fx-014 duet; H on 10:00 rewrites it and 09:45 (a stand-in
# writer records the plan commands); then every cast test. Silent, offline
# (~15 s).
demo-cast-player:
	@echo "== the RUNDOWN with speakers (cast fixture day, 10:05)"
	@$(CARGO) test --locked -q --lib ui::cast_tests::the_rundown_shows -- --nocapture 2>&1 | grep -E "^(║|┏|┃)"
	@echo "== NOW: who speaks follows the duet's line times"
	@$(CARGO) test --locked -q --lib ui::cast_tests::now_names -- --nocapture 2>&1 | grep -E "^(NOW|  )"
	@echo "== H: swap the speaker of 10:00"
	@$(CARGO) test --locked -q --lib ui::cast_tests::h_on_a_written -- --nocapture 2>&1 | grep -E "^(H on|  )"
	@echo "== every cast test (H on each slot state, the dangling take, the picker's hosts, strict readers)"
	@$(CARGO) test --locked -q --lib cast -- --test-threads=4 2>&1 | grep "test result"

# Unit tests (RSS fixture, decoder, list/seek/volume rules, state file, TUI
# screens at 80 and 170 columns, settings form, segment spool, station,
# radio effect graph, jingles, schedule, timeline) + silent mpv
# integration tests (seeks, resume, auto-advance, airing with the live
# effect, fades, failure skips, the jingle studio with fake writer/voice).
# All silent (--ao null) and offline.
test:
	$(CARGO) test

# R6 player layering (refactor, no behaviour change): the module graph has no
# cycles but restart<->station, only the event loop uses crate::tui, screens read
# no files; then the R0 safety net: the air-test golden and the 80x24 / 170x60
# screen snapshots, byte-identical. Silent, offline (~1 min).
demo-r6:
	@echo "== layering: module cycles, who uses crate::tui, screens read no files"
	@$(CARGO) test --locked -q --test layering -- --nocapture --test-threads=1 2>&1 | grep -oE "(cycle|crate::tui|views|test result).*"
	@echo "== R0 net: headless air-test golden + TUI snapshots (unchanged)"
	@$(CARGO) test --locked -q --test golden_air 2>&1 | grep "test result"
	@$(CARGO) test --locked -q --lib screen_snapshots 2>&1 | grep "test result"
	@git diff --quiet master -- tests/golden tests/snapshots && echo "goldens and snapshots: byte-identical to master"

# R7 player studio split (refactor, no behaviour change): studio.rs becomes
# studio/{actions,keys,menu,editor,gen}.rs, one function per Action and a
# key-to-action table. Runs the direct Studio::act and Studio::key tests (the
# stand-in writer and voice, no mpv), then the R0 net: the headless air-test
# golden and the 80x24 / 170x60 screen snapshots, byte-identical. Silent,
# offline (~1 min).
demo-r7:
	@echo "== studio files (lines)"
	@wc -l src/studio.rs src/studio/*.rs
	@echo "== Studio::act, one test per Action; Studio::key, the key table"
	@$(CARGO) test --locked -q --lib studio::tests -- --test-threads=4 2>&1 | grep "test result"
	@echo "== the studio end to end (real binary, stand-in writer and voice)"
	@$(CARGO) test --locked -q --test studio 2>&1 | grep "test result"
	@echo "== R0 net: headless air-test golden + TUI snapshots (unchanged)"
	@$(CARGO) test --locked -q --test golden_air 2>&1 | grep "test result"
	@$(CARGO) test --locked -q --lib screen_snapshots 2>&1 | grep "test result"
	@git diff --quiet master -- tests/golden tests/snapshots && echo "goldens and snapshots: byte-identical to master"

# R8 player views and input (refactor, no behaviour change): draw_studio,
# draw_dialogs and timeline::plan split into small functions in
# studio_view/{studio_panel,dialogs}.rs and timeline/plan.rs; ui.rs keys and
# clicks in ui/{keys,click}.rs (one handler per dialog and per target, a
# screen-key table); the tests in tests.rs files; the UI reads an injected
# Clock. Shows the files, the screens pinned at 00:30, noon, 21:00 and ten
# days ago (the same), the layering guard, then the R0 net: the headless
# air-test golden and the 80x24 / 170x60 snapshots, byte-identical. Silent,
# offline (~1 min).
demo-r8:
	@echo "== files (lines)"
	@wc -l src/ui.rs src/ui/*.rs src/studio_view.rs src/studio_view/*.rs src/timeline.rs src/timeline/*.rs src/clock.rs
	@echo "== the screens on a pinned clock (midnight-proof)"
	@$(CARGO) test --locked -q --lib snapshots_do_not_depend_on_the_wall_clock -- --nocapture 2>&1 | grep -E "pinned|test result"
	@echo "== ui event tests (keys, clicks, drags, dialogs) and the timeline plan"
	@$(CARGO) test --locked -q --lib ui::tests 2>&1 | grep "test result"
	@$(CARGO) test --locked -q --lib timeline::tests 2>&1 | grep "test result"
	@echo "== layering: module cycles, who uses crate::tui, views (submodules included)"
	@$(CARGO) test --locked -q --test layering -- --nocapture --test-threads=1 2>&1 | grep -oE "(cycle|crate::tui|views|test result).*"
	@echo "== R0 net: headless air-test golden + TUI snapshots (unchanged)"
	@$(CARGO) test --locked -q --test golden_air 2>&1 | grep "test result"
	@$(CARGO) test --locked -q --lib screen_snapshots 2>&1 | grep "test result"
	@git diff --quiet master -- tests/golden tests/snapshots && echo "goldens and snapshots: byte-identical to master"

# R9 player airing state machine (refactor, no behaviour change): the Air
# phases carry the airing's data (How, the schedule row, merge news), End says
# how a segment ended, Break holds the next episode between tracks; tick() and
# finish() are small functions in src/station/airing.rs. Runs the airing trace
# (every airing path step by step, recorded before the refactor and never
# changed since), the station and history-file tests, the airing integration
# tests (real mpv, silent), then the R0 net: the headless air-test golden and
# the 80x24 / 170x60 snapshots, byte-identical. Silent, offline (~2 min).
demo-r9:
	@echo "== files (lines)"
	@wc -l src/station.rs src/station/*.rs
	@echo "== the airing trace: written before the refactor, unchanged since (commits that touched it)"
	@git log --oneline -- tests/golden/station-trace.txt
	@grep -c "^-- " tests/golden/station-trace.txt | sed 's/^/steps: /'
	@grep "^== " tests/golden/station-trace.txt
	@$(CARGO) test --locked -q --lib station::trace 2>&1 | grep "test result"
	@echo "== station tests (air now, scheduled, after track, break-in with pause/seek/skip, merge news, restart, hotfix) + old history files"
	@$(CARGO) test --locked -q --lib station:: 2>&1 | grep "test result"
	@echo "== airing with real mpv (silent)"
	@$(CARGO) test --locked -q --test airing --test break_in 2>&1 | grep "test result"
	@echo "== R0 net: headless air-test golden + TUI snapshots (unchanged)"
	@$(CARGO) test --locked -q --test golden_air 2>&1 | grep "test result"
	@$(CARGO) test --locked -q --lib screen_snapshots 2>&1 | grep "test result"
	@git diff --quiet master -- tests/golden/air-test.jsonl tests/snapshots && echo "air-test golden and snapshots: byte-identical to master"

# HOTFIX: a jingle at the current position that is still being voiced
# keeps the music; it airs once voiced (fake voice takes 10 s; silent).
demo-hotfix:
	$(CARGO) test --lib hotfix -- --nocapture --test-threads=1

# Silent seek check on the newest real episode (streamed): starts at 60 s,
# seeks +30 s then -30 s, exit 0 only if both land within 2 s.
demo-p2-headless:
	$(CARGO) run --release --quiet -- --headless --seek-test --start-at 60 --ao null

# Silent, no network: --air-test on a generated tone in a throwaway
# RADIO_HOME. The test switches Air mode to auto first (manual is the
# default since P3b). JSON lines (positions left out) show the settings file being
# written through the form, the am_1930s graph set and moved live (mpv's
# verdict on each change), fx-001 then fx-003 aired with aired/ files, the
# expired fx-004 skipped, and the duck, pause and resume ramps. Then
# contracts/validate.py checks aired/ and the settings descriptor.
demo-p3-headless:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/p3-home.sh); mkdir -p $$H/descriptor; \
	./target/release/radio-player settings --schema > $$H/descriptor/player.settings.json; \
	RADIO_HOME=$$H ./target/release/radio-player --headless --air-test --ao null \
	  --url 'av://lavfi:sine=frequency=220:sample_rate=44100' > $$H/events.jsonl; rc=$$?; \
	grep -v '"event":"position"' $$H/events.jsonl; \
	echo "--- config/player.toml"; cat $$H/config/player.toml; \
	echo "--- aired/"; ls $$H/aired; \
	echo "--- python3 contracts/validate.py aired/ descriptor/"; \
	python3 ../contracts/validate.py $$H/aired $$H/descriptor; vrc=$$?; \
	rm -rf $$H; echo "air test exit $$rc, validate exit $$vrc"; [ $$rc -eq 0 ] && [ $$vrc -eq 0 ]

# Silent, offline: --studio-test on a generated tone in a throwaway
# RADIO_HOME with the fake writer and voice. JSON lines (positions and
# volume steps left out) prove the flow: manual mode lists fx-002 and never
# airs it; g writes a script (text only); v voices it; w writes one by hand
# (Spanish + Russian), e edits it, v voices it, e again makes it text only;
# enter airs a library jingle; t schedules the news in 1 s (airs over the
# ducked music, aired/ written) and the library item after this track
# (airs between tracks after a seek to the end); x deletes; the library
# refuses. Then contracts/validate.py checks scripts/, segments/, aired/.
demo-p3b-headless:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/p3b-home.sh --no-feed); \
	RADIO_HOME=$$H RADIO_WRITER_BIN=$$PWD/demo/fake-bin/radio-writer RADIO_VOICE_BIN=$$PWD/demo/fake-bin/radio-voice \
	  ./target/release/radio-player --headless --studio-test --ao null > $$H/events.jsonl; rc=$$?; \
	grep -v '"event":"position"\|"event":"volume"' $$H/events.jsonl; \
	for d in scripts segments segments/library aired state; do echo "--- $$d/"; ls $$H/$$d; done; \
	echo "--- state/player-schedule.json"; cat $$H/state/player-schedule.json; echo; \
	echo "--- logs/writer.log"; cat $$H/logs/writer.log; echo "--- logs/voice.log"; cat $$H/logs/voice.log; \
	echo "--- python3 contracts/validate.py scripts/ segments/ aired/"; \
	python3 ../contracts/validate.py $$H/scripts $$H/segments $$H/aired; vrc=$$?; \
	rm -rf $$H; echo "studio test exit $$rc, validate exit $$vrc"; [ $$rc -eq 0 ] && [ $$vrc -eq 0 ]

# P3c "Mouse" (try it live in make demo-p3d; Settings > Screen > Mouse turns it off).
# Silent and offline: the mouse tests with their transcript. Hit-testing
# from the drawn layout, event injection (click, double-click, right-click,
# drag, wheel) on a 170 x 60 test buffer, and the real binary in a 170 x 60
# pseudo-terminal clicked with SGR mouse bytes (capture on, settings open
# and close, q quits, capture released; mouse = false ignores clicks).
demo-p3c-headless:
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture ui:: mouse:: 2>&1 | grep -v '^$$'
	@$(CARGO) test --quiet --test mouse_pty -- --test-threads=1 --nocapture 2>&1 | grep -v '^$$'
	@echo "--- quieter noise (hiss, crackle 0.35) and Breaking news skips the minimum gap:"
	@$(CARGO) test --lib -- breaking defaults_and_file_values the_player_tab 2>&1 | grep '^test \|test result'

# P3d "Timeline manages jingles" + one config.toml. The station TUI (the
# real radio-writer / radio-voice when built, else the stand-ins in
# demo/fake-bin) in a throwaway RADIO_HOME made by demo/p3d-home.sh: config.toml
# is the contract fixture (hiss 0.55, repos list), aired/ has two past
# jingles (one skipped). Try: the timeline shows past jingles dimmed (↑ to
# them: the studio shows their text); kind badges everywhere; g news,
# i routine menu, r retro (today | this week); a or [+] on a timeline row
# writes a NEW jingle for that slot (kind menu, then writing… voicing…
# ready); [ ] move ±1 min, { } ±5 min, drag a row onto another; R
# regenerates the text, o listens, k skips the airing jingle, ←/→ seek
# ±5 s inside it; h hides aired, f cycles the kind filter; s settings:
# Writer tab has the repos list (enter edit, x remove). Edit
# $$RADIO_HOME/config.toml in an editor while it runs: within a second the
# LOG says "config.toml: reloaded" (bad TOML: the error, last values kept).
# make demo-p3d AO=null is silent.
demo-p3d:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/p3d-home.sh); top=$$(git rev-parse --show-toplevel); \
	for t in writer voice; do \
	  T=$$(echo $$t | tr a-z A-Z); \
	  if [ -n "$$(eval echo \$${RADIO_$${T}_BIN:-})" ] || command -v radio-$$t >/dev/null || [ -x "$$top/$$t/target/release/radio-$$t" ]; then \
	    echo "$$t: the real radio-$$t"; \
	  else export RADIO_$${T}_BIN=$$PWD/demo/fake-bin/radio-$$t; echo "$$t: not built, using the stand-in demo/fake-bin/radio-$$t"; fi; \
	done; echo "RADIO_HOME=$$H (edit $$H/config.toml while it runs)"; sleep 1; \
	RADIO_HOME=$$H ./target/release/radio-player $(if $(AO),--ao $(AO)); \
	echo "RADIO_HOME was $$H"; for d in scripts segments aired state state/replaced logs; do echo "$$d/:"; ls $$H/$$d 2>/dev/null; done; \
	echo "(rm -rf $$H when done)"

# Silent and offline: the P3d tests with their transcript (fake writer and
# voice, temp RADIO_HOME only; ~/.samurai-radio is never touched), then the
# studio flow of demo-p3b-headless validated against contracts/.
demo-p3d-headless:
	@echo "=== kinds, badges, timeline (aired rows, slots, clock-only times)"
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture kind:: timeline:: 2>&1 | grep -v '^$$'
	@echo "=== jingle seek (±5 s) and skip (fade, aired as skipped)"
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture seek_inside_a_jingle_and_skip_it 2>&1 | grep -v '^$$'
	@echo "=== the timeline manages jingles (regenerate, move, add at a slot, keys act on the ▸ row, drag, older writer, marks, filter, suggestions, when written)"
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture regenerate_replaces move_a_planned add_a_jingle_at timeline_keys_act_on_the_picked_row on_a_music_row_the_jingle_keys_refuse jingle_keys_refuse_while_the_log a_pending_pick_survives two_overlapping_writes a_jingle_before_a_later_episode schedule:: an_older_writer drag_a_jingle the_studio_marks kind_badges schedule_suggestions written_is_relative the_wide_screen_at_170 2>&1 | grep -v '^$$'
	@echo "=== config.toml: self-documenting, in-place edits, live reload, bad edits, migration, race, repos list"
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture config:: the_writer_tab 2>&1 | grep -v '^$$'
	@echo "=== the studio flow, validated"
	@$(MAKE) --no-print-directory demo-p3b-headless 2>&1 | tail -3

# PT: when each jingle was written / voiced (relative under
# jingle_age_relative_hours, then the clock; "~" = the file's mtime).
# The helper and render tests, then the studio flow (fake writer/voice,
# a temp RADIO_HOME, silent) and the ages its headless JSON reports.
demo-pt:
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture written_is_relative a_guessed_time jingle_ages written_and_voiced_times jingle_age 2>&1 | grep -v '^$$'
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/p3b-home.sh --no-feed); \
	RADIO_HOME=$$H RADIO_WRITER_BIN=$$PWD/demo/fake-bin/radio-writer RADIO_VOICE_BIN=$$PWD/demo/fake-bin/radio-voice \
	  ./target/release/radio-player --headless --studio-test --ao null > $$H/events.jsonl; rc=$$?; \
	grep '"event":"jingles"' $$H/events.jsonl | tail -1 | tr '{' '\n' | grep '"key"' | \
	  sed -E 's/.*"created_at":([^,]*),.*"key":"([^"]*)".*"voiced_age":([^,]*),"voiced_at":([^,]*),.*"written_age":([^,}]*).*/\2  written \5 (\1)  voiced \3 (\4)/'; \
	rm -rf $$H; echo "studio test exit $$rc"; [ $$rc -eq 0 ]

# PFX "Radio break-in": music -> static rises under it -> the music ducks
# -> the jingle (fx-001, 10.7 s) -> a static tail -> the music returns.
# Renders 20 s WAVs (default settings, a throwaway RADIO_HOME) with the
# player's own static graphs and break-in curves (ffmpeg makes the
# sources, the same Timeline the station follows sets the levels):
#   out/pfx-demo.wav          the break over the music
#   out/pfx-demo-sweep.wav    the same with the tuning whistle on
#   out/pfx-demo-between.wav  after this track: no music to duck, the next
#                             episode starts after the static tail
# prints each phase (times, levels, loudness), then plays out/pfx-demo.wav
# out loud. make demo-pfx AO=null renders and checks without sound.
# Live: make demo-p3d, pick a jingle, enter (Settings > Player >
# Transition has the timings; "Radio break-in" off is the old duck).
demo-pfx:
	@$(CARGO) build --release --quiet
	@H=$$(mktemp -d -t radio-pfx); \
	for v in ":pfx-demo" "--sweep:pfx-demo-sweep" "--between:pfx-demo-between"; do \
	  flag=$${v%%:*}; name=$${v##*:}; echo "--- out/$$name.wav $$flag"; \
	  RADIO_HOME=$$H ./target/release/radio-player render-break --out out/$$name.wav $$flag || exit 1; \
	done; rm -rf $$H; \
	ls -l out/*.wav; \
	if [ "$(AO)" != "null" ]; then echo "playing out/pfx-demo.wav (20 s)"; mpv --no-config --really-quiet --no-video out/pfx-demo.wav; fi

# Silent and offline: three live break-ins through real mpvs (--ao null),
# with the transcript of every command (volume ramps, static on/off, the
# jingle's load time), then the pure-curve unit tests.
demo-pfx-headless:
	@$(CARGO) test --quiet --test break_in -- --test-threads=1 --nocapture 2>&1 | grep -v '^$$'
	@$(CARGO) test --lib -- transition:: station::tests::the_break station::tests::a_pause_during station::tests::pause_and_seek station::tests::between_episodes station::tests::the_break_in_off render:: 2>&1 | grep '^test \|test result'

# ROLL: the one position line lives in NOW (the header has no bar). While
# a jingle airs it turns into "JINGLE · KIND · 0:07 / 0:18" with the
# jingle's bar, and the headline (the segment's title, else its first
# words) rolls right to left under it. Throwaway RADIO_HOME (demo/roll-home.sh),
# air mode auto: fx-001 (short title, still), fx-002 (long title, rolls),
# fx-003 (no title: its first words) air about a minute apart. Click or
# drag the NOW bar: the music, or the jingle while one airs (to the end
# skips it). q quits. SILENT=1 plays nothing (mpv --ao=null).
demo-roll:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/roll-home.sh); \
	RADIO_HOME=$$H RADIO_VOICE_BIN=$$H/bin/radio-voice ./target/release/radio-player $${SILENT:+--ao null}; \
	echo "RADIO_HOME was $$H"; echo "aired/:"; ls $$H/aired 2>/dev/null; echo "(rm -rf $$H when done)"

# SMALL fixes: the station TUI (as demo-p3d, mouse on) with three text-only
# scripts and the stand-in voice worker (demo/fake-bin/radio-voice watch,
# FAKE_VOICE_SECONDS=12 a script). Watch the header badge "🎙 voicing 1 ·
# 2 waiting", the studio and timeline labels (queued #n, ⠋ voicing 4 s
# (≈12 s), voiced 0:02) and the LOG "ready to air: ..." as each is voiced.
# The header's vol ▕███████░░░▏ 70 slider: click sets it, drag scrubs it,
# the wheel steps it. Double-click a timeline row: an episode plays now
# (the one on now resumes), a jingle airs now (a text-only one says
# "waiting for ... to be voiced"). Never runs the real voice model.
# make demo-small AO=null is silent.
demo-small:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/small-home.sh); \
	RADIO_HOME=$$H FAKE_VOICE_SECONDS=$${FAKE_VOICE_SECONDS:-12} demo/fake-bin/radio-voice watch 2>$$H/fake-voice.log & W=$$!; \
	trap 'kill $$W 2>/dev/null' EXIT INT TERM; \
	RADIO_HOME=$$H RADIO_WRITER_BIN=$$PWD/demo/fake-bin/radio-writer RADIO_VOICE_BIN=$$PWD/demo/fake-bin/radio-voice \
	  ./target/release/radio-player $(if $(AO),--ao $(AO)); \
	kill $$W 2>/dev/null; echo "RADIO_HOME was $$H"; ls $$H/segments; echo "(rm -rf $$H when done)"

# Silent and offline: the SMALL tests with their transcript (volume slider
# click/drag at 170x60 and 80x30, double-click on episode and jingle rows,
# the voice queue labels and badge from status files, ready to air, a
# failed render), then the fake worker's status files checked by
# contracts/validate.py.
demo-small-headless:
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture volume double_click voice_queue a_failed_v voicing:: 2>&1 | grep -v '^$$'
	@H=$$(sh demo/small-home.sh --no-feed); \
	RADIO_HOME=$$H FAKE_VOICE_SECONDS=1 FAKE_VOICE_FAIL=station demo/fake-bin/radio-voice watch 2>/dev/null & W=$$!; \
	sleep 5; kill $$W; sleep 1.2; echo "--- fake worker: status/voice.status.json"; cat $$H/status/voice.status.json; \
	ls $$H/segments | grep 'fx-00[135]'; python3 ../contracts/validate.py $$H/status $$H/segments; rc=$$?; rm -rf $$H; exit $$rc

# S3 "The SCHEDULE (now RUNDOWN) replaces the timeline" (program clock, docs/slots-design.md).
# Silent and offline (~3 min): the slot unit tests (clock expansion, flock,
# news rules, migration), the station's slot driver headless (soft at the
# track end inside the window, over the mix, hard at its time, MANUAL vs
# AUTO, skip, missed, ready when voiced, merge news, air now), the RUNDOWN
# panel (snapshots 170x60 + 80x30, keys, clicks, A, F/R run the writer),
# then the real binary headless in a throwaway RADIO_HOME: the stand-in
# writer (examples/fake_slot_writer: `plan`) fills two slots due in the next
# minutes, the stand-in voice voices them, the player airs both in AUTO,
# and contracts/validate.py checks every file written. The interactive
# version: make demo-slots-tui.
demo-slots-player:
	@$(CARGO) build --release --quiet --bin radio-player --examples
	@echo "=== slots: clock, day file, flock, news rules, migration"
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture slots:: 2>&1 | grep -v '^$$'
	@echo "=== the station's slot driver (headless, fake clock)"
	@$(CARGO) test --quiet --lib -- --test-threads=1 station::slot_tests 2>&1 | grep -E '^test |test result'
	@echo "=== the RUNDOWN panel: snapshots, keys, clicks"
	@$(CARGO) test --quiet --lib -- --test-threads=1 ui::slot_tests 2>&1 | grep -E '^test |test result'
	@echo "=== the real player, headless and silent, on a live clock"
	@caffeinate -i sh demo/slots-headless.sh

# The station TUI on the program clock, in a throwaway RADIO_HOME
# (demo/slots-home.sh): two slots in the next minutes, the stand-in writer
# (F fills a slot, R regenerates it) and the stand-in voice worker. Tab to
# the RUNDOWN, try ↑/↓ Enter F R e L X m a h, A for AUTO. AO=null is silent.
demo-slots-tui:
	@$(CARGO) build --release --quiet --bin radio-player --examples
	@H=$$(sh demo/slots-home.sh manual); \
	RADIO_HOME=$$H FAKE_VOICE_SECONDS=$${FAKE_VOICE_SECONDS:-3} demo/fake-bin/radio-voice watch 2>$$H/fake-voice.log & W=$$!; \
	trap 'kill $$W 2>/dev/null' EXIT INT TERM; \
	RADIO_HOME=$$H RADIO_WRITER_BIN=$$PWD/target/release/examples/fake_slot_writer RADIO_VOICE_BIN=$$PWD/demo/fake-bin/radio-voice \
	  ./target/release/radio-player --url $$H/music.wav $(if $(AO),--ao $(AO)); \
	kill $$W 2>/dev/null; echo "RADIO_HOME was $$H (a throwaway folder: delete it when done)"; ls $$H/state

# P3/P4 programs in the player (docs/rundown-design.md Part A): the RUNDOWN
# (was SCHEDULE), the Programs picker, meeting blocks (planned silence with a
# reminder before and a welcome back after), quiet blocks, the talk cap at
# airing time. Runs the programs unit tests (presets, expansion, start /
# switch / stop, meeting edits), the station on a fake clock (silence in
# MANUAL and AUTO, restart inside a meeting, E / > / C, quiet, talk cap, auto
# start), the screens (the contract fixture's Workday at 14:12 inside a
# meeting, 170x60 and 80x30 golden files, the picker's keys), prints the
# 170x60 screen, then the real player headless and silent (mpv --ao=null) on
# a live clock through a one-minute meeting. Silent, offline (~4 min).
demo-programs-player:
	@$(CARGO) build --release --quiet --bin radio-player --examples
	@echo "=== programs: presets, [[program]], expansion, start / switch / stop, meeting edits, talk"
	@$(CARGO) test --quiet --lib -- --test-threads=1 slots::program 2>&1 | grep -E '^test |test result'
	@echo "=== the station on a fake clock: a meeting in MANUAL (each step)"
	@$(CARGO) test --quiet --lib -- --test-threads=1 --nocapture station::block_tests::a_meeting_is_planned_silence_with_a_reminder_and_a_welcome_back_in_manual 2>&1 | grep -vE '^$$|^running|^test result'
	@echo "=== the station on a fake clock: silence, restart, E / > / C, quiet, talk cap, programs"
	@$(CARGO) test --quiet --lib -- --test-threads=1 station::block_tests 2>&1 | grep -E '^test |test result'
	@echo "=== the screens: RUNDOWN, header, NOW in a meeting, the picker, the meeting keys"
	@$(CARGO) test --quiet --lib -- --test-threads=1 ui::program_tests ui::slot_tests 2>&1 | grep -E '^test |test result'
	@echo "=== tests/snapshots/ui-program-170x60.txt (Fri 8 Jan 2027 14:12, Workday, inside the Sprint review)"
	@cat tests/snapshots/ui-program-170x60.txt
	@echo "=== the real player, headless and silent, on a live clock"
	@caffeinate -i sh demo/programs-headless.sh

# The TUI with a program on air, in a throwaway RADIO_HOME
# (demo/programs-home.sh 150 120): "Demo focus" starts by itself, a
# two-minute meeting starts in 3-4 minutes (the music fades out, a merge news
# waits, the welcome back airs, the music resumes). Tab to the RUNDOWN; P
# opens the Programs picker (Enter start now, S auto start, x stop); during
# the meeting E ends it, > extends it, C cancels the silence. AO=null is
# silent.
demo-programs-tui:
	@$(CARGO) build --release --quiet --bin radio-player --examples
	@H=$$(sh demo/programs-home.sh 150 120); \
	RADIO_HOME=$$H RADIO_WRITER_BIN=$$PWD/target/release/examples/fake_slot_writer RADIO_VOICE_BIN=$$PWD/demo/fake-bin/radio-voice \
	  ./target/release/radio-player --url $$H/music.wav $(if $(AO),--ao $(AO)); \
	echo "RADIO_HOME was $$H (a throwaway folder: delete it when done)"

# "On adding a new jingle, add it immediately as a placeholder." Silent and
# offline (~1.5 min, needs tmux): the TUI-buffer tests for every way a
# jingle is added (g, i, r, w, R in the studio; F, R, Enter, double-click, a
# in the RUNDOWN; "add a jingle here"; merge news; a calendar reminder):
# the row is on the very next frame, keeps its place and pick through
# writing -> voicing -> ready, a failure keeps its row with the reason and
# a retry key. Then the real station TUI in a detached tmux (--ao null,
# stand-in writer and voice, a throwaway RADIO_HOME), keys pressed by the
# script, the rows captured after each key (demo/placeholder-tmux.sh).
demo-placeholder:
	@$(CARGO) build --release --quiet --bin radio-player --examples
	@echo "=== the TUI buffer, every way a jingle is added (stand-in writer and voice behind gates)"
	@$(CARGO) test --lib -- --test-threads=1 --nocapture ui::placeholder_tests 2>&1 | grep -E '^  |^test |test result' | sed 's/^test ui::placeholder_tests::/== /; s/ \.\.\. /\n/'
	@echo "=== the real TUI in tmux (silent)"
	@sh demo/placeholder-tmux.sh

# The day view's preview (fast, no station): draws the fixture day at 170x60 into $(PREVIEW_OUT).
PREVIEW_OUT ?= /tmp/tui-preview.txt
tui-preview:
	@PREVIEW_OUT=$(PREVIEW_OUT) cargo test -q --lib tui_preview -- --ignored >/dev/null && echo "$(PREVIEW_OUT)"

# The README's screenshots: the day view drawn from an invented Friday, written as
# SVG into ../docs/screenshots/ (a dev tool; the normal test run writes nothing).
screenshots:
	@SCREENSHOTS=1 cargo test -q --release --lib screenshots -- --ignored --nocapture 2>/dev/null | grep '\.svg'
