# Samurai Radio writer (track 2). All targets run from writer/.
RADIO_HOME ?= $(HOME)/.samurai-radio
BIN := target/release/radio-writer
RW  := $(BIN) --home "$(RADIO_HOME)"
# Public repos recorded into tests/data by `make fixtures` (5 most recently pushed at dump
# time + two repos that carry real bot/chore PRs for the filter tests).
FIXTURE_REPOS := HealthSamurai/hyper-fhir-studio,HealthSamurai/aidbox-docs,HealthSamurai/hyper-fhirchat,HealthSamurai/hyper-specgraph,HealthSamurai/fhirtone,HealthSamurai/fhir-server-performance-benchmark,HealthSamurai/formbox-renderer

# T2a: local git history -> radio news. Repo to report on, and where the scripts go.
# Default: the main checkout of this repo (works from a worktree too).
NEWS_REPO ?= $(abspath $(shell git rev-parse --path-format=absolute --git-common-dir)/..)
NEWS_OUT  ?= target/demo-news-text

.PHONY: build test demo-t3e demo-t3d demo-w1 demo-w1-offline demo-t3c demo-t3b demo-t3 demo-t3-offline demo-t2c demo-t2b demo-news-text demo-t1 demo-t1-auto demo-t1-collect demo-t1-offline demo-t1-offline-all fixtures clean demo-cal demo-w3
build:
	cargo build --release --quiet
	@# CAL: bind the embedded Info.plist (calendar usage text) to an ad-hoc signature (macOS).
	@if [ "$$(uname)" = Darwin ]; then codesign -s - -f $(BIN) 2>/dev/null || true; fi

# Offline: replays tests/data and builds throwaway git repos; never calls gh, claude or the network.
# Then an offline intro + git-news run on this repo, checked by contracts/validate.py.
test: build
	cargo test
	rm -rf target/test-news && mkdir -p target/test-news
	$(BIN) --home target/test-home intro --out-dir target/test-news --offline >/dev/null
	$(BIN) --home target/test-home git-news --repo .. --since 30d --max 3 --out-dir target/test-news --offline >/dev/null
	python3 ../contracts/validate.py target/test-news
	python3 ../contracts/validate.py target/test-watch
	python3 ../contracts/validate.py target/test-t3/routine target/test-t3/retro target/test-t3b/weather-out
	python3 ../contracts/validate.py target/test-t3c/singles/out target/test-t3c/roundup/out target/test-t3c/when/out
	python3 ../contracts/validate.py target/test-cal/reminder/scripts target/test-cal/watch/scripts
	python3 ../contracts/validate.py target/test-t3d/config/scripts target/test-t3d/templates/singles target/test-t3d/templates/merged target/test-t3d/prompt/merged
	python3 ../contracts/validate.py target/test-t3e/every/scripts target/test-t3e/every/merged target/test-t3e/claude/with-title/scripts target/test-t3e/claude/messy-title/scripts target/test-t3e/claude/no-title/scripts target/test-t3e/claude/plain-text/scripts
	python3 ../contracts/validate.py target/test-w1/twice/scripts target/test-w1/fresh/scripts target/test-w1/fallback/scripts target/test-w1/settings/scripts
	python3 ../contracts/validate.py target/test-w3/refresh/home/inbox target/test-w3/mark/home/inbox target/test-w3/used/home/inbox target/test-w3/from/home/inbox target/test-w3/from/home/scripts
	$(BIN) --home target/test-home retro --period week --repo .. --out-dir target/test-news --offline >/dev/null
	python3 ../contracts/validate.py target/test-news

# T3e: a headline (script `title`, at most 60 characters) on every jingle, for the player's
# rolling title line: template headlines from every command on a throwaway repo, a stub claude's
# {text, title} reply (and the older replies without one), polish's title. Prints id + title +
# the first 60 characters of text per script. ONLINE=1: the real claude on this repo's last 3
# merges. Never touches ~/.samurai-radio or the repo.
demo-t3e: build
	./demo_t3e.sh $(abspath $(BIN)) $(NEWS_REPO) $(ONLINE)
# CAL: calendar reminders. Default: a FAKE work calendar (offline, silent): the coming meetings,
# `reminder --next` twice (written once), the watch worker writing the due reminders once, a
# moved meeting's reminder retracted. REAL=1: the real work calendar ([writer.calendar] match),
# the next meetings and one reminder script (words by claude; OFFLINE=1: templates). Throwaway
# RADIO_HOME; never touches ~/.samurai-radio.
REAL ?= 0
demo-cal: build
	./demo_cal.sh $(abspath $(BIN)) $(REAL) $(OFFLINE)

# T3d: names in the news. A throwaway repo with real-name, email-only and handle-only authors,
# a Co-authored-by trailer (a person and an AI), a bot and a .mailmap entry: who each story
# credits, template singles and roundup, [writer.people] aliases / never_name, the prompt (stub
# claude). ONLINE=1: one real claude run on this repo's own last merge.
# Never touches ~/.samurai-radio or the repo.
ONLINE ?= 0
demo-t3d: build
	./demo_t3d.sh $(abspath $(BIN)) $(NEWS_REPO) $(ONLINE)
# W3: the Writer desk's inbox. Offline: a fixture repo with 3 clones and recorded gh replies
# (stub gh), sources / inbox mark / git-news --from / regenerate, validated. ONLINE=1: the real
# gh (read-only) on the repos of your config.toml, copied into a temp RADIO_HOME: the top 15.
# Never touches ~/.samurai-radio or the repo.
ONLINE ?= 0
demo-w3: build
	./demo_w3.sh $(abspath $(BIN)) $(ONLINE)

# W1: ground fixes for the Writer desk, on a throwaway repo (5-day-old merge of 20 commits, 2-hour-old one of 2;
# one): git-news twice = two files (fresh ids) with the fresh story first, words by the real claude
# (OFFLINE=1: labelled templates); a failing stub claude = a template labelled with the reason; a
# SIGTERM during a slow stub claude = exit 2, no file, no claude left; kinds / measure JSON.
# Never touches ~/.samurai-radio or the repo.
demo-w1: build
	./demo_w1.sh $(abspath $(BIN)) $(OFFLINE)

demo-w1-offline: build
	./demo_w1.sh $(abspath $(BIN)) 1

# T3c: the merge news after a station restart (git-news --since-commit <sha> --air-asap) on a
# throwaway repo with 4 merges and a tag, then `polish` of a hand-written draft by the real claude
# (OFFLINE=1: template words and a stub claude). Never touches ~/.samurai-radio or the repo.
demo-t3c: build
	./demo_t3c.sh $(abspath $(BIN)) $(OFFLINE)

# T3b: one config.toml, live. Migrates an old-style throwaway home (writer.toml + config/*.toml)
# into a self-documented config.toml, shows the worker reloading it within a second (in-place
# edit, a bad edit kept out, fixed again), then the weather in the repos it lists: CI and pull
# requests via gh, commits from the main repo, words by claude (OFFLINE=1: template words).
# Never touches ~/.samurai-radio or the repo.
OFFLINE ?= 0
WINDOW ?= 6
demo-t3b: build
	./demo_t3b.sh $(abspath $(BIN)) $(NEWS_REPO) $(OFFLINE) $(WINDOW)

# T3: one jingle of every kind (routine x5, news/breaking, retro day + week) from the main repo,
# words by the real claude CLI; the weather is the main repo's repo weather (T3b: CI via gh,
# commits). Throwaway home; never touches the repo or the spool.
demo-t3: build
	./demo_t3.sh $(abspath $(BIN)) $(NEWS_REPO)

# Same with template words: no claude (the weather still asks gh for CI runs).
demo-t3-offline: build
	./demo_t3.sh $(abspath $(BIN)) $(NEWS_REPO) 1

# T2c: an intro and three news scripts from the main repo, words by the real claude CLI, with the
# team-language greetings and phrases. DEMO_PHRASE_CHANCE=1 so every news script shows its phrase
# (the setting's default is 0.25). Throwaway output dir; never touches the repo or the spool.
DEMO_LANGUAGES ?= ru,es
DEMO_PHRASE_CHANCE ?= 1
demo-t2c: build
	./demo_t2c.sh $(abspath $(BIN)) $(NEWS_REPO) "$(DEMO_LANGUAGES)" $(DEMO_PHRASE_CHANCE)

# T2b: the watch worker on the main repo for ~2 min (DEMO_SECONDS), throwaway RADIO_HOME, real
# claude. Prints status lines while it runs, then the scripts it wrote. Never touches the repo.
DEMO_SECONDS ?= 120
demo-t2b: build
	./demo_t2b.sh $(abspath $(BIN)) $(NEWS_REPO) $(DEMO_SECONDS)

# T2a: intro jingle + the top news story from the main repo's last 7 days, words by the
# signed-in Claude CLI (falls back to templates if claude fails). Prints both scripts' text.
demo-news-text: build
	rm -rf $(NEWS_OUT) && mkdir -p $(NEWS_OUT)
	$(BIN) intro --out-dir $(NEWS_OUT) > $(NEWS_OUT)/files.txt
	$(BIN) git-news --repo $(NEWS_REPO) --since 7d --max 1 --out-dir $(NEWS_OUT) >> $(NEWS_OUT)/files.txt
	@python3 ../contracts/validate.py $(NEWS_OUT)
	@echo; $(BIN) show $$(cat $(NEWS_OUT)/files.txt)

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

# Same preview, fully offline, from the committed real sample: summary, top 5 per kind.
demo-t1-offline: build
	$(BIN) preview --fixtures tests/data --days 30

# Everything: every item, every dropped item with its rule, scores and links.
demo-t1-offline-all: build
	$(BIN) preview --fixtures tests/data --days 30 --all --show-dropped --verbose

# Re-record the sanitized real sample (public repos only; needs `gh auth login`).
fixtures: build
	$(RW) dump-fixtures --days 30 --repo $(FIXTURE_REPOS) --org HealthSamurai

clean:
	cargo clean
