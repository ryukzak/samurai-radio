# Voice track: recommendation (Samurai Radio, 1930s AM announcer)

## 1. Recommendation

Primary pipeline:
1. Design an original announcer voice once with **Qwen3-TTS 1.7B VoiceDesign** (MLX 5- or 6-bit), running in **mlx-audio 0.6.12** in a uv Python 3.12 venv. Use a trait-only text description.
2. The user picks the best take. That take becomes our own synthetic reference clip.
3. Render every jingle by cloning that clip with **Qwen3-TTS 0.6B Base (4-bit)**, one sentence at a time.
4. Concatenate the sentences and run the result through the ffmpeg `am_1930s` chain.

Fallback: **VoxCPM2 8-bit** in the same venv. It does design and style-prompted cloning in one model, but it runs slower than real time. Kokoro-82M is only a pipeline placeholder.

## 2. Viable options

| Model | Runtime on Mac | Disk | License | Voice control | Fit for 1930s announcer | Score/10 |
|---|---|---|---|---|---|---|
| [Qwen3-TTS 1.7B VoiceDesign](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign) + 0.6B Base | Native MLX via mlx-audio 0.6.12 (Py ≥3.11). Upstream PyTorch is CUDA-first, so skip it. | VoiceDesign: 6-bit 2.70 GB, 5-bit 2.50 GB, 4-bit 2.31 GB, 8-bit 3.08 GB. 0.6B-Base: 4-bit 1.71 GB, 8-bit 1.99 GB (each ships its own 0.68 GB tokenizer). Venv adds about 1-1.5 GB. | Apache-2.0 weights, MIT runtime | Free-text `instruct` voice design. Base clones from `ref_audio` + `ref_text`. **Clone mode takes no instruct.** `--speed` is "not directly supported yet". | Best fit: the only MLX family with both design and clone. Showman, grin and pace are likely. Mid-Atlantic accent unproven, with no public demos. | 8.5 |
| [VoxCPM2](https://huggingface.co/openbmb/VoxCPM2) ([MLX 8-bit](https://huggingface.co/mlx-community/VoxCPM2-8bit)) | MLX via mlx-audio (the ReadTheDocs "unsupported" note is stale). PyTorch MPS also works. | 8-bit 3.23 GB, 4-bit 2.30 GB, bf16 4.96 GB | Apache-2.0 | `(description)text` prefix or `--instruct` for design. Clones with a per-line style prefix such as `(slightly faster, cheerful tone)`. 48 kHz output. | Strong: per-line pace and energy control on a locked voice. RTF 0.85 means **slower** than real time: about 70 s per 60 s on an unnamed chip, an estimated 1.5-2.5 min on M2 Pro. Borderline. | 7.5 |
| [Chatterbox / Chatterbox-Turbo](https://github.com/resemble-ai/chatterbox) (second stage only) | MLX via mlx-audio. PyTorch MPS via `example_for_mac.py`. | turbo-8bit 0.71 GB, turbo-4bit 0.42 GB. MLX `chatterbox-8bit` 0.93 GB (multilingual model). | MIT. **Retired, unmaintained since Aug 2026.** | Clone only, no design. Turbo has `[laugh]`/`[chuckle]` tags but no exaggeration knob. `exaggeration`/`cfg_weight` exist only on the original/multilingual model. | Adds energy and audible grin on top of a reference designed with Qwen3. Copies the reference's accent and cannot create one. | 6 |
| [Qwen3-TTS 1.7B CustomVoice](https://huggingface.co/mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-6bit) | MLX via mlx-audio. This is the model behind the 1.67x real time / 3.88 GB benchmark. | 6-bit size unverified | Apache-2.0 | Preset English voices Ryan and Aiden, plus an emotion/style instruct. Deterministic speaker, no clone step. | Simplest consistent voice, but a modern preset timbre. Untested for the era. (Score is mine, not the researchers'.) | 6 |
| [Maya1](https://huggingface.co/maya-research/maya1) (experimental) | `mlx-community/maya1-4bit` through mlx-audio's generic llama/SNAC path. Whether `<description>` conditioning works there is **unverified**. Vendor supports CUDA only. | 1.86 GB for the 4-bit safetensors. The repo totals 8.5 GB because of stray shards, so **download with an allow-pattern**. SNAC codec is extra. | Apache-2.0 | `<description="...">` design plus 20 inline tags (laugh, chuckle, mischievous, excited, sarcastic...). No cloning. | Richest grin and laugh toolkit. Fragile runtime, and the voice drifts between jingles. | 5 |
| [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) | Native MLX via mlx-audio (also needs `misaki`) | 0.39 GB | Apache-2.0 | 54 fixed presets (e.g. `bm_george`), `--speed`. No design, no clone, no style. | Placeholder or emergency fallback only. Flat, modern delivery. | 3.5 |

Excluded:
- **Parler Large**: 9.3 GB, no accent control.
- **IndexTTS2**: estimated 3-5+ min per 60 s on M2 Pro, custom license.
- **F5-TTS**: CC-BY-NC weights.
- **macOS `say`**: the SLA forbids commercial or public use, so dev placeholder only.
- **Non-commercial licenses**, even though some MLX cards are mislabeled: OmniVoice, Voxtral-4B, Spark-TTS, Echo-TTS, Fish S2, Higgs Audio v3.
- **Kyutai TTS**: no custom voices.

## 3. ffmpeg `am_1930s` chain

The researcher tested this chain on local ffmpeg 9.1 and checked every option against `ffmpeg -h filter=<name>`. The fact-checker did not re-run it. Output was -16.9 dB RMS and -1.46 dBFS peak.

```bash
ffmpeg -y -i voice.wav \
 -f lavfi -i "anoisesrc=color=pink:amplitude=0.02:sample_rate=22050:seed=7" \
 -f lavfi -i "aevalsrc='if(lt(random(0),0.0006),(random(1)-0.5)*0.9,0)':s=22050" \
 -f lavfi -i "sine=frequency=60:sample_rate=22050" \
 -filter_complex "[0:a]aresample=22050,aformat=channel_layouts=mono,highpass=f=300:poles=2,highpass=f=300:poles=2,lowpass=f=3400:poles=2,lowpass=f=3400:poles=2,equalizer=f=1500:t=q:w=1.2:g=5,acompressor=threshold=0.08:ratio=6:attack=5:release=120:makeup=3,asoftclip=type=atan:threshold=0.7:oversample=4,acrusher=bits=10:samples=1:mix=0.25:mode=log:aa=1,aecho=in_gain=0.9:out_gain=0.25:delays=23|37:decays=0.35|0.2,vibrato=f=0.6:d=0.02[v];[1:a]highpass=f=400,lowpass=f=5000[hiss];[2:a]highpass=f=800,lowpass=f=6000[crk];[3:a]volume=0.006[hum];[v][hiss][crk][hum]amix=inputs=4:duration=first:weights='1 0.6 0.5 1':normalize=0,lowpass=f=4500,alimiter=limit=0.89,loudnorm=I=-16:TP=-1.5:LRA=7,aresample=44100" -c:a pcm_s16le out.wav
```

What each stage does:
- **Band-pass:** two stacked 300 Hz high-passes and two stacked 3.4 kHz low-passes give a steep AM/telephone band of about 24 dB/oct.
- **`equalizer` +5 dB at 1.5 kHz:** horn-speaker honk.
- **`acompressor` 6:1:** period broadcast limiting.
- **`asoftclip` atan:** tube-style saturation.
- **`acrusher` 10-bit at 25% mix:** light grit.
- **`aecho` 23/37 ms:** small boxy cabinet or room.
- **`vibrato` 0.6 Hz, 2%:** wow and flutter. Set `d=0` if it sounds seasick.
- **Noise beds:** pink hiss band-limited to 400 Hz-5 kHz, random-impulse crackle, and a faint 60 Hz hum.
- **`amix duration=first:normalize=0`:** stops the noise when the voice ends and avoids level division.
- **`alimiter` + `loudnorm`:** -16 LUFS output. The final `aresample` is needed because loudnorm upsamples internally.
- **Pace and music:** if the voice is too slow, put `atempo=1.08` (pitch-preserving) before the chain. Mix music beds in before the chain so they get the same treatment.

## 4. Spike protocol for the implementing agent

**Models (about 7.6 GB downloaded at peak; 15 GB is free):**
1. `mlx-community/Qwen3-TTS-12Hz-1.7B-VoiceDesign-6bit` (2.70 GB)
2. `mlx-community/Qwen3-TTS-12Hz-0.6B-Base-4bit` (1.71 GB). The repo ID follows the mlx-community naming pattern; confirm it on HF before use.
3. `mlx-community/VoxCPM2-8bit` (3.23 GB)
4. Optional extra round: `mlx-community/chatterbox-turbo-8bit` (0.71 GB), fed the Qwen reference clip, using `[chuckle]` tags.

**Install.** Run in zsh or bash; the user's login shell is fish, so call the venv binaries directly instead of activating the venv.
```bash
brew install uv
mkdir -p /Users/samurai/src/samurai-radio/spike/{scripts,ref,out,blind}
cd /Users/samurai/src/samurai-radio/spike
export HF_HOME="$PWD/.hf"          # all model downloads stay here, so cleanup is one rm
uv venv -p 3.12 .venv
uv pip install --python .venv/bin/python "mlx-audio==0.6.12"
.venv/bin/python -m mlx_audio.tts.generate --help   # confirm --instruct/--ref_audio/--ref_text/--output_path/--join_audio
```

**Design round.** Use script S1 as the design line so the reference clip's transcript is known. Run 3 voice descriptions × 2 takes for each model. Never put Alastor or any real person's name in a prompt.
- V1: "Middle-aged American male radio announcer from the 1930s, mid-Atlantic accent with crisp non-rhotic vowels, rapid theatrical delivery, bright smiling showman tone, exaggerated enunciation."
- V2: "Adult male radio showman, about 40, bright tenor-baritone, crisp transatlantic accent, 1930s American broadcast announcer, very fast and theatrical, beaming grin in the voice, exaggerated rising and falling intonation, crisp consonants, playful and slightly sinister charm, close to the microphone."
- V3: "Fast-talking 1930s American radio showman, mid-Atlantic accent, clipped consonants, rapid-fire patter with sudden dramatic pauses, larger-than-life, a grin you can hear."

```bash
# Qwen3 design
/usr/bin/time -l .venv/bin/python -m mlx_audio.tts.generate --model mlx-community/Qwen3-TTS-12Hz-1.7B-VoiceDesign-6bit \
  --lang_code English --text "$(cat scripts/s1_ident.txt)" --instruct "$V1" --output_path out/qwen_V1_t1
# VoxCPM2 design
/usr/bin/time -l .venv/bin/python -m mlx_audio.tts.generate --model mlx-community/VoxCPM2-8bit \
  --text "$(cat scripts/s1_ident.txt)" --instruct "$V1" --output_path out/vox_V1_t1
```

The user picks one take per model. Copy it to `ref/qwen_ref.wav` or `ref/vox_ref.wav` and keep `ref/*.txt` (the S1 transcript) next to it. Because Qwen's Base clone takes no instruct, the chosen take must already carry the showman delivery.

**Lock and render S1-S5.** Render sentence by sentence and concatenate. Also time S5 as a single pass.
```bash
# Qwen3 clone
.venv/bin/python -m mlx_audio.tts.generate --model mlx-community/Qwen3-TTS-12Hz-0.6B-Base-4bit \
  --ref_audio ref/qwen_ref.wav --ref_text "$(cat ref/qwen_ref.txt)" --text "$(cat scripts/s2_merge.txt)" --output_path out/qwen_s2
# VoxCPM2 clone with style prefix
.venv/bin/python -m mlx_audio.tts.generate --model mlx-community/VoxCPM2-8bit \
  --ref_audio ref/vox_ref.wav --ref_text "$(cat ref/vox_ref.txt)" \
  --text "(fast, theatrical, grinning showman tone)$(cat scripts/s2_merge.txt)" --output_path out/vox_s2
```

**The 5 test scripts** (placeholders; real event wording comes from the GitHub-scope track):
- **S1 ident (~12 s):** "Good evening, ladies and gentlemen, and welcome — welcome! — to Samurai Radio, broadcasting live from the engine room of your very own code. Stay tuned, folks!"
- **S2 merge (~20 s):** "Extra, extra! A pull request has been merged into main — reviewed, approved, and sent sailing! Three cheers for the crew... and do keep those tests green, won't you? Ha-HA!"
- **S3 failure (~20 s):** "Oh dear, oh dear... the nightly build has taken a tumble, folks! Two tests down and the deploy is holding its breath. Calm yourselves — our finest engineers are already on the case!"
- **S4 release (~25 s, numbers and jargon):** "Hot off the presses! Version two point fourteen point one has shipped, featuring forty-two fixes, a brand-new dashboard, and one mysterious rollback. Ladies and gentlemen — the future is now!"
- **S5 roundup (~60 s, about 160 words):** a multi-paragraph morning news roundup covering merges, reviews, a failed job and a release. It tests speed, drift and consistency.

**Measure:**
- Wall time and max RSS from `/usr/bin/time -l` for every render.
- Hard gate: S5 (60 s) must render in ≤ 3 min on the M2 Pro.
- Log the results to `out/timings.csv`.

**Blind A/B by the user:**
1. Process every clip through `am_1930s`.
2. For each script, copy the Qwen and VoxCPM2 versions to `blind/S{n}_A.wav` and `blind/S{n}_B.wav` with a random A/B assignment. Write the mapping to `blind/.key.csv` and do not show it to the user.
3. Add one raw, unprocessed pair (S4) so the accent can be judged without the radio mask.
4. The user scores each clip 1-5 on: era/accent, showman energy and grin, intelligibility, and consistency with S1. The user also states a preference for each pair.
5. Reveal the key only after scoring. The winner is the highest total among models that pass the speed gate; on a tie, pick the smaller or faster model.
6. If both models fail on accent, escalate to the user. Options are a Chatterbox-Turbo energy pass, a Maya1 experiment, or MOSS-VoiceGenerator (no Mac path documented).

**Cleanup after the spike:**
- Commit the chosen `ref/*.wav`, `ref/*.txt` and the winning description text into the repo, for example `/Users/samurai/src/samurai-radio/voice/`.
- Delete the loser: `rm -rf "$HF_HOME/hub/models--mlx-community--VoxCPM2-8bit"` (or the Qwen directories if VoxCPM2 wins).
- If Qwen wins, keep only 0.6B-Base-4bit and delete VoiceDesign-6bit; re-download it if the voice ever needs redesigning. Production footprint is about 1.7 GB of model plus about 1-1.5 GB of venv.
- If VoxCPM2 wins, keep only VoxCPM2-8bit: about 3.2 GB plus the venv.
- Run `uv cache clean`, check that `~/.cache/huggingface` has no leaked downloads, and verify with `du -sh "$HF_HOME"` and `df -h /`.

## 5. Risks and open points

- No public demo shows any open model producing a convincing mid-Atlantic 1930s accent. Expect a possible generic American result; the radio chain partly masks this.
- All M2 Pro speeds are unmeasured. Every figure comes from third parties or unnamed chips; the spike must measure them.
- VoxCPM2 runs slower than real time, so a 90 s jingle may exceed the 3 min budget. Chunking and parallel sentence renders are untested.
- Qwen3 Base clone mode takes no instruct, so per-jingle pace and energy can only come from the reference take or ffmpeg `atempo`.
- Qwen3 `--speed`/`--pitch` flags exist but speed is "not directly supported yet" in the code.
- VoiceDesign output varies per call. The voice must be locked through a reference clip, not by re-describing it.
- Long 60-90 s texts may drift: render sentence by sentence. `--join_audio` is reported but unverified in fact-check.
- mlx-audio moves fast: pin 0.6.12, the version verified on PyPI on 2026-12-15.
- The 0.6B-Base 4-bit repo ID and the exact `--output_path` naming behaviour are unverified; confirm with `--help` and the HF repo.
- Chatterbox is retired. The PyTorch path watermarks output; the MLX path apparently does not (unverified).
- Maya1's 4-bit repo is 8.5 GB unless downloaded with an allow-pattern, and its description conditioning in mlx-audio 0.6.x is unverified.
- Spike peak disk is about 9 GB including the venv. That is fine with 15 GB free, but cleanup is mandatory to return to the ≤6 GB target.
- License traps: several mlx-community cards mislabel non-commercial weights (e.g. OmniVoice) as Apache-2.0. Always check the upstream card.
- Ethics: prompts must describe traits only, never Alastor or a real announcer. The reference clip must always be our own generated audio.
- Open: the user approves the final voice and names through the blind A/B; the agent does not self-select.
- Open: which GitHub events the test scripts announce depends on the setup and scope design in the other track. S2-S5 are placeholders.
