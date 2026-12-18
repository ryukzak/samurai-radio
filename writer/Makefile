# Samurai Radio writer (track 2). All targets run from writer/.
RADIO_HOME ?= $(HOME)/.samurai-radio
BIN := target/release/radio-writer
RW  := $(BIN) --home "$(RADIO_HOME)"
# Public repos recorded into tests/data by `make fixtures` (5 most recently pushed at dump
# time + two repos that carry real bot/chore PRs for the filter tests).
FIXTURE_REPOS := HealthSamurai/hyper-fhir-studio,HealthSamurai/aidbox-docs,HealthSamurai/hyper-fhirchat,HealthSamurai/hyper-specgraph,HealthSamurai/fhirtone,HealthSamurai/fhir-server-performance-benchmark,HealthSamurai/formbox-renderer

.PHONY: build test demo-t1 demo-t1-auto demo-t1-collect demo-t1-offline fixtures clean
build:
	cargo build --release --quiet

# Offline: replays tests/data, never calls gh or the network.
test:
	cargo test

# Interactive wizard (6 steps), then what would be announced from the last 7 days.
demo-t1: build
	$(RW) setup --no-preview
	$(RW) preview --days 7

# Non-interactive: org HealthSamurai, 5 most recently pushed public repos, then preview.
demo-t1-auto: build
	$(RW) setup --org HealthSamurai --top-repos 5 --yes --no-preview
	$(RW) preview --days 7 --show-dropped

# Store into $(RADIO_HOME)/writer.db twice: the second pass shows dedupe.
demo-t1-collect: build
	$(RW) collect --once --days 7
	$(RW) collect --once --days 7
	$(RW) preview --days 7 --from-db

# Same preview, fully offline, from the committed real sample.
demo-t1-offline: build
	$(BIN) preview --fixtures tests/data --days 30 --show-dropped

# Re-record the sanitized real sample (public repos only; needs `gh auth login`).
fixtures: build
	$(RW) dump-fixtures --days 30 --repo $(FIXTURE_REPOS) --org HealthSamurai

clean:
	cargo clean
