# Samurai Radio, voice track. Run from voice/ (or `make demo-v2d` from the repo root).
# SILENT=1 makes every demo decode audio through mpv --ao=null instead of playing it.
BIN := ./target/release/radio-voice

.PHONY: build test test-real fmt clippy demo-cast-voice models-design models-base spike spike-design spike-blind \
        demo-v1 demo-v2c demo-v2d demo-v2e demo-r11 preview clean-spike \
        spike-female spike-female-2 spike-female-3 listen-female demo-vf \
        spike-male listen-male demo-vm1 demo-vm1-pick

build:
	cargo build --release

# Unit tests (no model; the real-model tests are marked ignored). Release profile shares the
# build. Silent: nothing is played.
test:
	cargo test --release

# The real-model tests too (fx-003 render, a three-language preview): loads the TTS model
# (~2 GB RAM, needs make models-base).
test-real:
	RADIO_VOICE_REAL_TESTS=1 cargo test --release

fmt:
	cargo fmt --check

clippy:
	cargo clippy --release --all-targets -- -D warnings

# C3: the cast. Renders a 3-line Kenta/Kaede dialogue, one jingle each and the fx-014 retro duet
# (default cast, baked sound), prints speakers and line times, validates, saves the audio to
# ~/.samurai-radio/cast-demo/ (OUT=...) and plays it (SILENT=1: mpv --ao=null).
demo-cast-voice: build
	scripts/demo_cast_voice.sh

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

# VF: female voice round. 3 original descriptions (texts/f*.desc) x 2 seeds read the ident plus a
# short news line; each take is also cloned and voiced on air (fx-007, baked 1930s sound). The
# blind set goes OUTSIDE the repo, to $$RADIO_HOME/vf-blind/ (key in .key.csv), with a metrics
# table (duration, ebur128 loudness, pitch) in .metrics.csv. Needs models-design + models-base.
spike-female: build
	scripts/spike_female.sh

# VF round 2 (after "E and F maybe, A C like a baby, B D artificial"): f4/f5 refine F1, f6/f7
# refine F3 toward a grown, lower, natural voice; 2 takes each. A take with a median pitch over
# 250 Hz (or under 140 Hz: reads as a man), that clips or runs away is re-rendered with the next
# seed. Round 1's E and F are copied in as prev_E / prev_F. Blind set in $$RADIO_HOME/vf-blind-2/.
VF2_HOME = $(or $(RADIO_HOME),$(HOME)/.samurai-radio)
spike-female-2: build
	VF_ROUND=VF2 VF_VOICES="4 5 6 7" VF_MAX_PITCH=250 VF_MIN_PITCH=140 VF_TAKES=$(VF2_HOME)/vf-takes-2 \
	VF_OUT=$(VF2_HOME)/vf-blind-2 VF_PREV="$(VF2_HOME)/vf-blind:E F" scripts/spike_female.sh

# VF round 3 (after round 2's "A, D, E ok; B like an airport; C, F, G, H no; more emotional and
# live"): f8/f9 evolve f4/f5, f10/f11 evolve f6 toward an expressive, warm, humorous storyteller.
# Gate: median pitch 140..260 Hz and a pitch range (p90 - p10) of at least 70 Hz (not monotone).
# Every radio_* is loudness-matched to station-B on air, every raw take to -18 LUFS.
# Round 2's A, D, E are copied in as prev_A / prev_D / prev_E. Blind set in $$RADIO_HOME/vf-blind-3/.
spike-female-3: build
	VF_ROUND=VF3 VF_VOICES="8 9 10 11" VF_MAX_PITCH=260 VF_MIN_PITCH=140 VF_MIN_RANGE=70 VF_NORM=1 \
	VF_TAKES=$(VF2_HOME)/vf-takes-3 VF_OUT=$(VF2_HOME)/vf-blind-3 \
	VF_PREV="$(VF2_HOME)/vf-blind-2:A D E" scripts/spike_female.sh

# Blind listening for VF: the six raw takes A..F, then the same letters as they would air.
# SILENT=1 decodes through mpv --ao=null.
VF_DIR = $(or $(RADIO_HOME),$(HOME)/.samurai-radio)/vf-blind
MPV_OUT = $(if $(filter 1,$(SILENT)),--ao=null --really-quiet,)
listen-female:
	@test -f $(VF_DIR)/all.wav || { echo "no blind set yet: make spike-female"; exit 1; }
	@echo "== raw takes A..F (1 s gaps)"; mpv --no-video $(MPV_OUT) $(VF_DIR)/all.wav
	@echo "== on air A..F (fx-007 news, cloned, baked 1930s sound)"; mpv --no-video $(MPV_OUT) $(VF_DIR)/all_radio.wav

# VF milestone demo: build the blind set once (kept, so letters stay put), then listen.
demo-vf:
	@test -f $(VF_DIR)/all.wav || $(MAKE) spike-female
	@$(MAKE) --no-print-directory listen-female

# VM round 1: a new male voice for Kenta. texts/m1..m4.desc (texts/male-descriptions.md) x 2
# seeds; gate: median pitch 85..300 Hz (station-B itself is 283), pitch range >= 50 Hz, no clipping, no runaway (next seed on
# a failure). The CURRENT voice B joins as one more blind letter (9 letters A..I). Each letter:
# take_X (raw, -18 LUFS), radio_X (on air, matched to station-B on air), duet_X (the letter, then
# Kaede, through the cast line renderer); plus ref_station-G_radio.wav. Set in $$RADIO_HOME/vm-blind-1/.
VM_TAKES = $(VF2_HOME)/vm-takes-1
VM_DIR = $(VF2_HOME)/vm-blind-1
spike-male: build
	VF_ROUND=VM1 VF_PREFIX=M VF_TITLE="Male station voice (Kenta)" VF_VOICES="1 2 3 4" \
	VF_MIN_PITCH=85 VF_MAX_PITCH=300 VF_MIN_RANGE=50 VF_NORM=1 VF_INCLUDE_B=1 VF_DUET=1 \
	VF_TAKES=$(VM_TAKES) VF_OUT=$(VM_DIR) scripts/spike_female.sh

# Blind listening for VM1: raw takes, on air, duets with Kaede, then Kaede alone (SILENT=1: mpv --ao=null).
listen-male:
	@test -f $(VM_DIR)/all_duet.wav || { echo "no blind set yet: make spike-male"; exit 1; }
	@echo "== raw takes A..I (1 s gaps)"; mpv --no-video $(MPV_OUT) $(VM_DIR)/all.wav
	@echo "== on air A..I (fx-007 news, cloned, baked 1930s sound)"; mpv --no-video $(MPV_OUT) $(VM_DIR)/all_radio.wav
	@echo "== duets A..I: each letter, then Kaede"; mpv --no-video $(MPV_OUT) $(VM_DIR)/all_duet.wav
	@echo "== Kaede alone on the same jingle"; mpv --no-video $(MPV_OUT) $(VM_DIR)/ref_station-G_radio.wav
	@echo "== README: $(VM_DIR)/README.md"

# VM1 milestone demo: build the blind set once (kept, so letters stay put), then listen.
demo-vm1:
	@test -f $(VM_DIR)/all_duet.wav || $(MAKE) spike-male
	@$(MAKE) --no-print-directory listen-male

# VM1 pick installed: Kenta Ikazuchi in voice C (texts/m4.desc seed 2) with the default cast. Renders
# cast-dialogue (Kenta / Kaede / Kenta) and cast-kenta once into ~/.samurai-radio/cast-demo-c/
# (OUT=...; RENDER=1 renders again), checks kenta -> station-C at 1.08, then plays (SILENT=1).
demo-vm1-pick: build
	scripts/demo_vm1_pick.sh

clean-spike:
	rm -rf spike/takes spike/blind spike/takes-f spike/blind-f spike/demo spike/logs spike/*.wav
