# Samurai Radio, voice track. Run from voice/ (or `make demo-v2d` from the repo root).
# SILENT=1 makes every demo decode audio through mpv --ao=null instead of playing it.
BIN := ./target/release/radio-voice

.PHONY: build test models-design models-base spike spike-design spike-blind \
        demo-v1 demo-v2c demo-v2d demo-v2e demo-r11 preview clean-spike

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

spike-blind: build
	scripts/make_blind.sh

# Listen to the blind set of `make spike`, one take at a time (SILENT=1: no prompts, no sound).
demo-v1:
	scripts/demo_v1.sh

# Language check: English lines with Spanish-looking names, the writer's es/ru phrases, one mixed
# line (no model); then renders the mixed line baked and plays it. NO_RENDER=1 skips the audio.
demo-v2c: build
	scripts/demo_v2c.sh

# V2d: jingle kinds. Renders a routine intro, news, retro, breaking and a closing routine with the
# per-kind stings; prints kind/routine/covers per segment, validates, plays (SILENT=1).
demo-v2d: build
	scripts/demo_v2d.sh

# V2e: [voice] from one config.toml: migration from the old files (race-safe), live reload in
# watch (in-place and rename edits, a broken edit keeps the last good values), then a render.
demo-v2e: build
	scripts/demo_v2e.sh

# R11: the jingle library rendered in Rust (`radio-voice library`): 6 jingles, skip when fresh,
# validate.py, length/loudness vs the old shell renders in out/r11-ab/ when present (SILENT=1).
demo-r11: build
	scripts/demo_r11.sh

# One short line (English, Russian, Spanish) with the [voice] settings of $$RADIO_HOME/config.toml,
# always with the am_1930s chain baked in; prints the audio path.
preview: build
	@f=$$($(BIN) preview) && echo "$$f" && scripts/play.sh "$$f"

clean-spike:
	rm -rf spike/takes spike/blind spike/demo spike/logs spike/*.wav
