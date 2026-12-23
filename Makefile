.PHONY: validate ci install uninstall build-release demo-install radio station demo-g3 demo-e2e demo-r0 demo-tunein
validate:
	python3 contracts/validate.py

# Each track adds its own demo-<step> targets in <track>/Makefile.
radio:  ## THE station: one TUI; starts background workers, stops them on quit (VOICE=C|B|D|G, default C; TUNE_IN=0: no tune-in sound during the build)
	@integration/radio.sh

station:  ## the live station: make radio that stays on air; a commit on the branch on air (the main checkout's at start, usually master) rebuilds and restarts the player (G3; TUNE_IN=0: no tune-in sound during the build at start)
	@integration/station.sh

demo-g3:  ## G3 demo: the station supervisor against a throwaway repo and fake binaries (silent, ~15 s)
	@SILENT=1 integration/tests/g3_test.sh

demo-tunein:  ## the tune-in sound that covers the build at start: plays it (~36 s: ramp, hold, 2 s fade), writes ~/.samurai-radio/tune-in-demo/tune-in-preview.wav (SILENT=1)
	@integration/tune/demo.sh

demo-e2e:  ## E2E: a merge into master becomes news on the air (real station.sh, player, writer; stub voice, REAL=1 real voice; silent, ~1 min)
	@SILENT=1 integration/tests/e2e_merge_news.sh

demo-r0:  ## R0/R1 safety net: player air-test golden + screen snapshots, writer prompt/offline goldens, the de-flaked tests, g3 + e2e (silent, offline, ~3 min)
	@echo "== player: headless air-test golden, TUI snapshots 80x24 + 170x60, pty tests (readiness waits)"
	@cd player && cargo test --locked -q --test golden_air --test e2e_restart_pty --test mouse_pty
	@cd player && cargo test --locked -q --lib screen_snapshots
	@echo "== writer: golden prompts + offline scripts per generator, the de-flaked tests"
	@cd writer && cargo test --locked -q --test golden --test cal --test config_weather --test sources --test llm --test llm_phrase --test watch
	@echo "== integration: g3 + e2e"
	@ci/run.sh integration

jingle:  ## list jingles; NAME=<name>|all plays one; TEXT="..." speaks any text (VOICE=C|B|D|G SILENT=1 FRESH=1)
	@if [ -n "$(TEXT)" ]; then integration/jingle.sh --text "$(TEXT)" --sting $${STING:-chime}; else integration/jingle.sh $(NAME); fi

demo-news:  ## intro + news jingle from local git history (VOICE=C|B|D|G SILENT=1 OFFLINE=1)
	integration/demo_news.sh

demo-%:
	@for d in player writer voice; do \
	  if grep -q "^demo-$*:" $$d/Makefile 2>/dev/null; then $(MAKE) -C $$d demo-$*; exit $$?; fi; \
	done; echo "no demo-$* target yet"; exit 1

# CI, locally: the same checks as .github/workflows/ci.yml (fmt, clippy -D warnings, build, test,
# cargo-deny per crate; integration g3 + e2e; contracts; shellcheck; actionlint; publishing hygiene;
# gitleaks). Plus writer-nolocal (macOS only): the writer's clippy + tests built as Linux builds
# it (--no-default-features: no local model, no calendar), in writer/target/nolocal.
# Prints PASS/FAIL/SKIP per check; missing tools SKIP (STRICT=1 fails instead). Logs: .ci-logs/
ci:  ## run every CI check locally before pushing
	@ci/run.sh all

demo-ci:  ## CI milestone demo: the full local CI run (same as make ci)
	@ci/run.sh all

ci-%:  ## one part: ci-player|ci-writer|ci-writer-nolocal|ci-voice|ci-integration|ci-contracts|ci-shell|ci-actions|ci-hygiene|ci-secrets
	@ci/run.sh $*

# Install (also what the Homebrew formula runs): the three crates --release, the `samurai-radio`
# launcher, and its data. Models are not installed: `samurai-radio models` downloads them (~2.5 GB).
#   make install PREFIX=$$HOME/.local      (default /usr/local; DESTDIR for staging)
#   make uninstall PREFIX=...              (leaves ~/.samurai-radio alone)
# Respects CARGO_TARGET_DIR (one shared target dir for the three crates).
PREFIX ?= /usr/local
DESTDIR ?=
CARGO ?= cargo
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' player/Cargo.toml | head -n 1)
I_BIN = $(DESTDIR)$(PREFIX)/bin
I_LIBEXEC = $(DESTDIR)$(PREFIX)/libexec/samurai-radio
I_SHARE = $(DESTDIR)$(PREFIX)/share/samurai-radio

build-release:  ## cargo build --locked --release for player, writer, voice
	@for c in player writer voice; do \
	  echo "== cargo build --release ($$c)"; (cd $$c && $(CARGO) build --locked --release) || exit 1; \
	done

install: build-release  ## install samurai-radio into PREFIX (bin/, libexec/samurai-radio/, share/samurai-radio/)
	install -d "$(I_BIN)" "$(I_LIBEXEC)" "$(I_SHARE)/jingles" "$(I_SHARE)/ref"
	@for c in player writer voice; do \
	  t="$${CARGO_TARGET_DIR:-$$c/target}"; case $$t in /*) ;; *) [ -n "$$CARGO_TARGET_DIR" ] && t="$$c/$$t";; esac; \
	  echo "install radio-$$c"; install -m 755 "$$t/release/radio-$$c" "$(I_LIBEXEC)/radio-$$c" || exit 1; \
	done
	sed 's/@VERSION@/$(VERSION)/' packaging/samurai-radio.sh > "$(I_BIN)/samurai-radio.tmp"
	chmod 755 "$(I_BIN)/samurai-radio.tmp" && mv "$(I_BIN)/samurai-radio.tmp" "$(I_BIN)/samurai-radio"
	install -m 644 integration/jingles/*.txt "$(I_SHARE)/jingles/"
	install -m 644 voice/ref/station-*.wav voice/ref/station-*.txt voice/ref/README.md "$(I_SHARE)/ref/"
	@echo "installed samurai-radio $(VERSION) into $(DESTDIR)$(PREFIX). Next: samurai-radio doctor"

demo-install:  ## packaging milestone demo: install into a temp prefix, run samurai-radio from outside the repo (SILENT=1)
	@packaging/demo_install.sh

uninstall:  ## remove what make install put into PREFIX
	rm -f "$(I_BIN)/samurai-radio"
	rm -rf "$(I_LIBEXEC)" "$(I_SHARE)"
