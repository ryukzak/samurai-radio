# Samurai Radio, track 1: the player.
CARGO ?= cargo

.PHONY: build test demo-p1 demo-p1-headless demo-p2 demo-p2-headless demo-p3 demo-p3-headless

build:
	$(CARGO) build --release

# Unit tests (RSS fixture, decoder, list/seek/volume rules, state file, TUI
# screens, settings form, segment spool, station, radio effect graph) +
# silent mpv integration tests (seeks, resume, auto-advance, airing with
# the live effect, fades, failure skips). All silent (--ao null).
test:
	$(CARGO) test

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
# RADIO_HOME. JSON lines (positions left out) show the settings file being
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
