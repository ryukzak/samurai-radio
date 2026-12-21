# Samurai Radio writer (track 2). All targets run from writer/.
RADIO_HOME ?= $(HOME)/.samurai-radio
BIN := target/release/radio-writer
RW  := $(BIN) --home "$(RADIO_HOME)"
# Public repos recorded into tests/data by `make fixtures` (5 most recently pushed at dump
# time + two repos that carry real bot/chore PRs for the filter tests).
FIXTURE_REPOS := HealthSamurai/hyper-fhir-studio,HealthSamurai/aidbox-docs,HealthSamurai/hyper-fhirchat,HealthSamurai/hyper-specgraph,HealthSamurai/fhirtone,HealthSamurai/fhir-server-performance-benchmark,HealthSamurai/formbox-renderer

# The repo the news demos report on. Default: the main checkout of this repo (works from a
# worktree too).
NEWS_REPO ?= $(abspath $(shell git rev-parse --path-format=absolute --git-common-dir)/..)

.PHONY: build test demo-l4 demo-cast-writer demo-programs-writer demo-prog-plan demo-slots-writer demo-l0 demo-l1 demo-l3 llm-ab demo-llm-eval test-local demo-r4 demo-t3e demo-t3d demo-w1 demo-w1-offline demo-t3c demo-t3b demo-t3 demo-t3-offline demo-t2c demo-t2b fixtures clean demo-cal demo-w3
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
	python3 ../contracts/validate.py target/test-cal/reminder/scripts target/test-cal/watch/scripts target/test-cal/watch/state
	for d in target/test-slots/*/; do [ -d $$d/state ] || [ -d $$d/scripts ] || continue; python3 ../contracts/validate.py $$d/state $$d/scripts || exit 1; done
	for d in target/test-programs/*/; do [ -d $$d/state ] || continue; python3 ../contracts/validate.py $$d/state $$( [ -d $$d/scripts ] && echo $$d/scripts ) || exit 1; done
	for d in target/test-cast/*/; do [ -d $$d/state ] || continue; python3 ../contracts/validate.py $$d/state $$( [ -d $$d/scripts ] && echo $$d/scripts ) || exit 1; done
	python3 ../contracts/validate.py target/test-t3d/config/scripts target/test-t3d/templates/singles target/test-t3d/templates/merged target/test-t3d/prompt/merged
	python3 ../contracts/validate.py target/test-t3e/every/scripts target/test-t3e/every/merged target/test-t3e/claude/with-title/scripts target/test-t3e/claude/messy-title/scripts target/test-t3e/claude/no-title/scripts target/test-t3e/claude/plain-text/scripts
	python3 ../contracts/validate.py target/test-w1/twice/scripts target/test-w1/fresh/scripts target/test-w1/fallback/scripts target/test-w1/settings/scripts
	python3 ../contracts/validate.py target/test-w3/refresh/home/inbox target/test-w3/mark/home/inbox target/test-w3/used/home/inbox target/test-w3/from/home/inbox target/test-w3/from/home/scripts
	$(BIN) --home target/test-home retro --period week --repo .. --out-dir target/test-news --offline >/dev/null
	python3 ../contracts/validate.py target/test-news

# C2: the cast on the writer side (docs/cast-design.md): [writer] cast_emit = true, the default
# cast (Kenta Ikazuchi, Kaede Yūgure) and the fixture's "Cast workday" (by_daypart): the speakers of
# the whole day, a morning planned every 5 minutes with a stand-in player (alternation, hand-offs
# and takes, a duet sign-on, a meeting), the rundown with speakers, the words line by line, the
# persona + rundown blocks claude gets, an H swap with --keep-text, validate. Fake clock,
# template words, throwaway RADIO_HOME, silent; a few seconds after the build. ONLINE=1: one
# more fill by the real signed-in claude (the sign-off duet).
demo-cast-writer: build
	./demo_cast_writer.sh $(abspath $(BIN)) "$(ONLINE)"

# P2: programs on the writer side (docs/rundown-design.md Part A): the presets, a commented
# [[program]] table, a Friday Workday with two meetings from a fake calendar (silence blocks,
# reminder 5 min before, welcome back after), a moved meeting, the talk cap, validate, stop.
# Fake clock, template words, throwaway RADIO_HOME, silent; ~5 s after the build.
demo-programs-writer: build
	./demo_programs_writer.sh $(abspath $(BIN))

# The name docs/rundown-design.md P10 gives the same demo.
demo-prog-plan: demo-programs-writer

# L0 (R3): the LLM seam and [writer.llm]: default = words by claude (a logging stub claude), as
# today; backend = "template" with RADIO_WRITER_CLAUDE=/bin/false = templates and no call; the old
# use_claude = false; backend = "local" (a stub until L1) alone and with fallback = ["claude"]; a
# failing claude; the self-documented [writer.llm] section. Offline, silent, throwaway RADIO_HOME.
# ONLINE=1: one more intro by the real claude.
demo-l0: build
	./demo_l0.sh $(abspath $(BIN)) $(ONLINE)

# L1 spike: the local backend (GGUF, mistral.rs on Metal, JSON-schema constrained).
# Offline and quick by default; LOCAL=1 runs 20 generations by the model with measurements
# (needs radio-writer models download qwen3-4b first: 2.5 GB into ~/.samurai-radio/models/llm/;
# MODEL=qwen3-1.7b for the L1 model).
demo-l1: build
	caffeinate -i ./demo_l1.sh $(abspath $(BIN)) $(LOCAL) $(MODEL)

# L2: `radio-writer eval`: the local models present (Qwen3-4B; Qwen3-1.7B if fetched), each in its llm-serve child, against
# the signed-in claude on 33 frozen cases x 3 runs, judged by the station's own checks, with
# latency and memory; the plan's pass bar per local model. Writes out/llm-eval.md (+ .json) and
# prints the summary. Silent (no audio), ~15 min. Needs both models (radio-writer models download
# qwen3-1.7b / qwen3-4b); a missing model or claude is left out. QUICK=1: one run per case.
# BACKENDS=... overrides the list (e.g. BACKENDS=local:qwen3-4b,claude).
demo-llm-eval: build
	caffeinate -i ./demo_llm_eval.sh $(abspath $(BIN)) "$(QUICK)" "$(BACKENDS)"

# L3: the local model production-ready (default backend unchanged): models (pinned, sha256),
# doctor, the eval fixes (numbers in words, punctuation, ru/es phrases; `digits` in the rubric)
# and the eval once per case, local vs claude (~5 min, silent). STATION=1 adds the full-station
# run with the real voice, template baseline then local, measuring memory pressure (~15 min more,
# silent: mpv --ao=null).
demo-l3: build
	./demo_l3.sh $(abspath $(BIN)) "$(STATION)"

# L4: the local model is the default writer. The resolution table (doctor), ONE real local run
# (one news script about NEWS_REPO: backend, words, time, llm-serve peak RSS), llm-serve exiting
# after its idle time, and a missing model falling back to a stub claude, then the templates.
# Needs the model (radio-writer models download qwen3-4b, 2.33 GiB). No voice, silent; ~30 s.
demo-l4: build
	./demo_l4.sh $(abspath $(BIN)) "$(NEWS_REPO)"

# L3 (for the L4 decision): the blind A/B kit: 10 cases by the local model and by claude, voiced
# with the real voice (station voice B), shuffled into ~/.samurai-radio/llm-ab/pair-NN-A|B.wav,
# hidden key .key.csv, README with the texts. Nothing plays; prints the listen command (~25 min).
VOICE_BIN ?= $(abspath $(dir $(shell git rev-parse --path-format=absolute --git-common-dir)))/voice/target/release/radio-voice
llm-ab: build
	caffeinate -i ./llm_ab.sh $(abspath $(BIN)) $(VOICE_BIN)

# The real-model tests (ignored in `cargo test`), one at a time. MODEL=qwen3-4b picks the model.
test-local:
	RADIO_WRITER_TEST_MODEL=$(MODEL) cargo test --release --test local_llm -- --ignored --nocapture --test-threads=1

# R4 (refactor, behaviour unchanged): prompts.rs, length.rs, script.rs. The writer goldens (every
# generator's prompt to a logging stub claude, and its offline scripts) must be byte-identical,
# the new modules' unit tests pass, and every golden spool validates. Offline, silent; built
# without the local model (it is not touched) so it needs no mistral.rs build.
demo-r4:
	cargo test --quiet --no-default-features --features calendar --test golden
	cargo test --quiet --no-default-features --features calendar --lib -- prompts:: length:: script:: reminder:: compose::
	python3 ../contracts/validate.py target/test-golden/prompts/out target/test-golden/offline/out
	@git diff --quiet HEAD -- tests/golden && echo "R4: goldens byte-identical (tests/golden unchanged)"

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
# S2: `radio-writer plan` fills the day's program-clock slots (fake clock, the contract's inbox
# fixture, template words, throwaway home): the plan before (dry run), the run, idempotent again,
# a missed slot folding into the next news, lock + regenerate, the news gap after merge news,
# validate.py. Silent, offline, ~5 s. CLAUDE=1: step 2 with words by the configured model.
demo-slots-writer: build
	./demo_slots_writer.sh $(abspath $(BIN)) $(CLAUDE)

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

# Re-record the sanitized real sample (public repos only; needs `gh auth login`).
fixtures: build
	$(RW) dump-fixtures --days 30 --repo $(FIXTURE_REPOS) --org HealthSamurai

clean:
	cargo clean
