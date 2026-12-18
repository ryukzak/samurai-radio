# Samurai Radio, voice track. Run from voice/ (or `make demo-v1` from the repo root).
# SILENT=1 makes every demo decode audio through mpv --ao=null instead of playing it.
BIN := ./target/release/radio-voice
LINE ?= Good evening, ladies and gentlemen! This is Samurai Radio, and the news is hot off the wire.

.PHONY: build test models-design models-base spike spike-design spike-s5 spike-blind \
        demo-v1 demo-v1-radio demo-v2 demo-v2b demo-v2c demo-v2d preview pick-ref clean-spike \
        spike-female listen-female

build:
	cargo build --release

# Unit tests (no model) + one real-model render of fx-003 (marked ignored when the weights are
# absent). Release profile shares the build. Silent: nothing is played.
test:
	cargo test --release

models-design:   # Qwen3-TTS 1.7B VoiceDesign + speech tokenizer, 4.52 GB
	scripts/fetch_models.sh design
models-base:     # Qwen3-TTS 0.6B Base (clone), 1.83 GB (+0.68 GB tokenizer if missing)
	scripts/fetch_models.sh base

spike: spike-design spike-blind

# S1 x 3 trait-only descriptions x 2 seeds -> spike/takes/
spike-design: build
	scripts/spike_design.sh

# S5 (~160 words) rendered by cloning spike/ref/announcer.wav, timed into spike/timings.csv.
# Gate: <= 180 s. Until the user picks a take (make pick-ref), the reference is a provisional
# pick recorded only in spike/blind/.key.csv.
spike-s5: build
	@test -f spike/ref/announcer.wav || { echo "no reference yet: make pick-ref TAKE=<letter>"; exit 1; }
	scripts/timed.sh clone_S5_announcer-ref_sentence clone --ref spike/ref/announcer.wav \
	  --ref-text "$$(cat spike/ref/announcer.txt)" --text-file texts/s5_roundup.txt \
	  --split sentence --seed 7 --out spike/s5_clone.wav
	$(BIN) radio spike/s5_clone.wav spike/s5_clone_radio.wav

spike-blind: build
	scripts/make_blind.sh

demo-v1:
	scripts/demo_v1.sh

# One short line in the announcer voice (clone of spike/ref/announcer.wav), through the chain.
demo-v1-radio: build
	@mkdir -p spike/demo
	@if [ -f spike/ref/announcer.wav ]; then \
	  $(BIN) clone --ref spike/ref/announcer.wav --ref-text "$$(cat spike/ref/announcer.txt)" \
	    --text "$(LINE)" --out spike/demo/line.wav; \
	else \
	  $(BIN) design --desc "$$(cat texts/v3.desc)" --text "$(LINE)" --out spike/demo/line.wav; \
	fi
	$(BIN) radio spike/demo/line.wav spike/demo/line_radio.wav
	@echo "dry:   spike/demo/line.wav"; scripts/play.sh spike/demo/line.wav
	@echo "radio: spike/demo/line_radio.wav"; scripts/play.sh spike/demo/line_radio.wav

# V2: the voice worker on a temp RADIO_HOME (fx-001/002/005 rendered, fx-004 expired and skipped).
demo-v2: build
	scripts/demo_v2.sh

# V2b: an English/Russian/Spanish line rendered dry and baked into a temp dir; prints the
# language of each sentence and plays the baked render (SILENT=1 for mpv --ao=null).
demo-v2b: build
	scripts/demo_v2b.sh

# Language check: English lines with Spanish-looking names, the writer's es/ru phrases, one mixed
# line (no model); then renders the mixed line baked and plays it. NO_RENDER=1 skips the audio.
demo-v2c: build
	scripts/demo_v2c.sh

# V2d: jingle kinds. Renders a routine intro, news, retro, breaking and a closing routine with the
# per-kind stings; prints kind/routine/covers per segment, validates, plays (SILENT=1).
demo-v2d: build
	scripts/demo_v2d.sh

# One short line (English, Russian, Spanish) with the settings in $$RADIO_HOME/config/voice.toml,
# always with the am_1930s chain baked in; prints the audio path.
preview: build
	@f=$$($(BIN) preview) && echo "$$f" && scripts/play.sh "$$f"

pick-ref:
	scripts/pick_ref.sh $(TAKE)

# VF: female voice round. 3 original descriptions (texts/f*.desc) x 2 seeds, each also voiced on
# air (fx-007 through the clone + render path), shuffled into spike/blind-f/ (key in .key.csv).
spike-female: build
	scripts/spike_female.sh

# Blind listening for VF: the six dry takes A..F, then the same letters as they would air.
# SILENT=1 decodes through mpv --ao=null.
MPV_OUT = $(if $(filter 1,$(SILENT)),--ao=null --really-quiet,)
listen-female:
	@test -f spike/blind-f/all.wav || { echo "no blind set yet: make spike-female"; exit 1; }
	@grep '^Order' spike/blind-f/README.md || true
	@echo "== dry takes A..F (1 s gaps)"; mpv --no-video $(MPV_OUT) spike/blind-f/all.wav
	@echo "== on air A..F (fx-007 news, cloned, baked 1930s sound)"; mpv --no-video $(MPV_OUT) spike/blind-f/all_radio.wav

clean-spike:
	rm -rf spike/takes spike/blind spike/takes-f spike/blind-f spike/demo spike/logs spike/*.wav
