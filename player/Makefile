# Samurai Radio, track 1: the player.
CARGO ?= cargo

.PHONY: build test demo-p1 demo-p1-headless

build:
	$(CARGO) build --release

# Unit tests (RSS fixture, decoder, TUI) + silent mpv integration tests.
test:
	$(CARGO) test

# The TUI: plays the newest music-for-programming episode out loud.
# space = play/pause, q = quit.
demo-p1:
	$(CARGO) run --release --quiet --

# 10 s silent stream check against the newest real MFP episode: JSON lines,
# exit 0 only if the position advanced.
demo-p1-headless:
	$(CARGO) run --release --quiet -- --headless --seconds 10 --ao null
