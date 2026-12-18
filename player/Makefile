# Samurai Radio, track 1: the player.
CARGO ?= cargo

.PHONY: build test demo-p1 demo-p1-headless demo-p2 demo-p2-headless

build:
	$(CARGO) build --release

# Unit tests (RSS fixture, decoder, list/seek/volume rules, state file, TUI
# screens) + silent mpv integration tests (seeks, resume, auto-advance).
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
