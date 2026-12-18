# Samurai Radio, track 1: the player.
CARGO ?= cargo

.PHONY: build test demo-roll demo-pfx demo-pfx-headless demo-p1 demo-p1-headless demo-p2 demo-p2-headless demo-p3 demo-p3-headless demo-p3b demo-p3b-headless demo-p3c demo-p3c-headless demo-p3d demo-p3d-headless demo-pt demo-hotfix demo-small demo-small-headless

build:
	$(CARGO) build --release

# Unit tests (RSS fixture, decoder, list/seek/volume rules, state file, TUI
# screens at 80 and 170 columns, settings form, segment spool, station,
# radio effect graph, jingles, schedule, timeline) + silent mpv
# integration tests (seeks, resume, auto-advance, airing with the live
# effect, fades, failure skips, the jingle studio with fake writer/voice).
# All silent (--ao null) and offline.
test:
	$(CARGO) test

# HOTFIX: a jingle at the current position that is still being voiced
# keeps the music; it airs once voiced (fake voice takes 10 s; silent).
demo-hotfix:
	$(CARGO) test --lib hotfix -- --nocapture --test-threads=1

# The TUI: plays the newest music-for-programming episode out loud.
# space = play/pause, q = quit.
demo-p1:
	$(CARGO) run --release --quiet -- --fresh

# 10 s silent stream check against the newest real MFP episode: JSON lines,
# exit 0 only if the position advanced.
demo-p1-headless:
	$(CARGO) run --release --quiet -- --headless --seconds 10 --ao null

# The TUI, out loud, resuming where you left off (state/player.json).
# ←/→ -30s/+30s, n/p next/previous episode, +/- volume, l or tab list,
# ↑/↓ enter pick an episode, space play/pause, q quit (saves the spot).
demo-p2:
	$(CARGO) run --release --quiet --

# Silent seek check on the newest real episode (streamed): starts at 60 s,
# seeks +30 s then -30 s, exit 0 only if both land within 2 s.
demo-p2-headless:
	$(CARGO) run --release --quiet -- --headless --seek-test --start-at 60 --ao null

# The TUI out loud in a throwaway RADIO_HOME (demo/p3-home.sh): the fixture
# segments air over the music one minute apart (fx-001 and fx-002 through
# the live 1930s radio effect, fx-004 is expired and never airs).
# s = settings: ↑/↓ choose, ←/→ change (heard at once on a jingle),
# v on Player replays a jingle through the radio sound, tab = Writer (not
# installed) / Voice (a demo stand-in binary), s or esc back. space fades
# out and pauses / resumes and fades in. q quits; the home is kept.
demo-p3:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/p3-home.sh 1); \
	RADIO_HOME=$$H RADIO_VOICE_BIN=$$H/bin/radio-voice ./target/release/radio-player; \
	echo "RADIO_HOME was $$H"; echo "aired/:"; ls $$H/aired 2>/dev/null; \
	echo "config/:"; cat $$H/config/*.toml 2>/dev/null; echo "(rm -rf $$H when done)"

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

# The station TUI out loud, manual first, in a throwaway RADIO_HOME
# (demo/p3b-home.sh): the jingle library from the contract fixtures and
# fx-002 waiting in segments/ (listed, never aired on its own). Best in a
# 170 x 60 terminal (below 120 columns: compact, j opens the studio).
# j studio · ↑/↓ choose · enter air now · t schedule (after this track |
# in N min | at HH:MM) · g git news (this repo) · i intro · w write your
# own (tab kind, ctrl+s save) · e edit · v voice · x delete · p playlist ·
# s settings · tab focus · q quit. Real radio-writer / radio-voice are
# used when built (PATH or <repo>/<track>/target/release); otherwise the
# stand-ins in demo/fake-bin (fixture text, fixture audio).
# make demo-p3b AO=null runs it silently.
demo-p3b:
	@$(CARGO) build --release --quiet
	@H=$$(sh demo/p3b-home.sh); top=$$(git rev-parse --show-toplevel); \
	for t in writer voice; do \
	  T=$$(echo $$t | tr a-z A-Z); \
	  if [ -n "$$(eval echo \$${RADIO_$${T}_BIN:-})" ] || command -v radio-$$t >/dev/null || [ -x "$$top/$$t/target/release/radio-$$t" ]; then \
	    echo "$$t: the real radio-$$t"; \
	  else export RADIO_$${T}_BIN=$$PWD/demo/fake-bin/radio-$$t; echo "$$t: not built, using the stand-in demo/fake-bin/radio-$$t"; fi; \
	done; sleep 1; \
	RADIO_HOME=$$H ./target/release/radio-player $(if $(AO),--ao $(AO)); \
	echo "RADIO_HOME was $$H"; for d in scripts segments aired state logs; do echo "$$d/:"; ls $$H/$$d 2>/dev/null; done; \
	echo "(rm -rf $$H when done)"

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

# P3c "Mouse": the station TUI (as demo-p3b) with mouse capture. Use a
# 170 x 60 terminal (iTerm2 or Terminal.app) and click around: a pane
# focuses it; a timeline row picks it (the studio shows its text), a
# double-click on a jingle airs it, a right-click opens the menu (play now,
# voice, edit, reschedule, remove); the studio buttons [g news] .. [x delete];
# the header bar seeks (drag scrubs), ▶/⏸ toggles, the wheel on "vol"
# changes the volume; the wheel scrolls the timeline, studio, playlist,
# log and settings; settings tabs, sliders (click or drag), toggles,
# [Preview]; dialogs: fields, options, [Save]/[Schedule]/[Cancel], a click
# outside cancels; every key in the bottom bar is clickable.
# Settings > Screen > Mouse turns it off. make demo-p3c AO=null is silent.
demo-p3c: demo-p3b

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

# P3d "Timeline manages jingles" + one config.toml. The station TUI (as
# demo-p3b) in a throwaway RADIO_HOME made by demo/p3d-home.sh: config.toml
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
# Live: make demo-p3b, pick a jingle, enter (Settings > Player >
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

# SMALL fixes: the station TUI (as demo-p3b, mouse on) with three text-only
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
