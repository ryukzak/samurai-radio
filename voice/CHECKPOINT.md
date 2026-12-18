# Voice track: checkpoint V2b "languages"

Branch `track/voice`, 2 code commits on top of master `e262f4e` (`cca6a19`, `0186f7e`), plus this report.
**Result:** the announcer now reads each sentence in its own language: English, Russian or
Spanish. All three use the same station voice B, as a cross-lingual clone. In dry mode the stings
are lifted so they sit about 4 dB under the voice. The preview always bakes the radio sound and
now greets in all three languages. Nothing runs on its own: `watch`, `render` and `preview` still
start only when someone runs them.

## 1. What was built

- **Per-sentence language** (new `src/lang.rs`; `src/tts.rs` no longer hard-codes `Language::English`).
  The text is split with the existing sentence splitter, and each sentence is tagged:
  - **Russian** if it has any Cyrillic letter.
  - **Spanish** if it has `¡`, `¿` or `ñ`. Also Spanish: an accented vowel (á é í ó ú) plus one
    common Spanish word, or two common Spanish words. The word list includes `hola amigos
    equipo buenos buenas días noches gracias todos`.
  - **English** otherwise. One stray word such as "Gracias to the whole crew" stays English.

  Each chunk goes to Qwen3-TTS with `Language::English`, `Russian` or `Spanish`, and the clone
  prompt is the same station reference for every chunk.
- **Short sentences merge only within one language.** The old rule merges sentences under 3 words
  into a neighbour. It now applies only inside a run of sentences in the same language, so
  `¡Hola, equipo!` is rendered on its own in Spanish instead of being read in English.
- **Splitter fix.** A sentence that starts with `¡`, `¿` or `«` was not seen as a new sentence, so
  `Добрый вечер, друзья! ¡Buenas noches, amigos!` came out as one chunk. It is now two.
- **Setting `language`** (choice `auto | en | ru | es`, default `auto`, group Delivery, `live: false`).
  It sits second in the descriptor, after `voice`. `en`, `ru` or `es` forces one language for the
  whole text. A bad value is logged and falls back to `auto`. The `clone`, `design` and `split`
  CLIs take `--language`.
- **Per-sentence log.** Every render line now shows the language, e.g.
  `[2/4] [ru] 1.7s audio in 5.0s "Добрый вечер, друзья!"`. `radio-voice split` prints
  `pause | lang | text` without loading the model.
- **Stings in dry mode lifted 10 dB** (`stings::sting_gain_db`). A baked render keeps the original
  level, because its compressor still lifts the stings. The decision was "from about 12 dB under
  the voice to about 4 dB under it". I measured the gap instead of using the V2 estimate: on a dry
  station_id render, the loudest 100 ms RMS of the chime was 13.9 dB under the speech unlifted. An
  8 dB lift left it 5.9 dB under, so the lift is 10 dB, which puts it 4.1 dB under (see §2).
- **Preview always bakes the am_1930s chain**, whatever `bake_effect` says, so it sounds like air.
  The default preview line is now
  `This is Samurai Radio, testing the wire. Добрый вечер, друзья! ¡Buenas noches, amigos! Stay tuned, folks!`
  (en, ru, es, en).
- **`make demo-v2b`** (in `voice/`, or from the repo root) renders the demo line dry and baked
  into a temp dir and prints the language of each sentence. It also prints the chime-to-voice gap
  of the dry render and the segment JSONs, runs `validate.py`, then plays the baked file.
  `SILENT=1` plays through `mpv --ao=null`.

## 2. How it was tested (real output)

`make test`: 54 unit tests, no model, 11 of them new. There are also 2 real-model tests, which are
ignored when the weights are absent:
```
running 54 tests
test lang::tests::cyrillic_is_russian ... ok
test lang::tests::english_is_the_default ... ok
test lang::tests::mixed_line_gets_one_language_per_sentence ... ok
test lang::tests::forced_language_wins ... ok
test lang::tests::spanish_markers ... ok
test lang::tests::whole_chunk_splits_take_the_chunk_language ... ok
test lang::tests::short_sentences_merge_only_within_one_language ... ok
test config::tests::language_is_read_and_bad_values_fall_back ... ok
test config::tests::descriptor_has_every_key_with_its_default_and_is_not_live ... ok
test text::tests::spanish_openers_and_cyrillic_start_sentences ... ok
test tests::preview_always_bakes_and_speaks_three_languages ... ok
test stings::tests::dry_stings_are_lifted_10_db_and_baked_ones_are_not ... ok
test render::tests::finish_writes_a_dry_or_baked_segment ... ok
...
test result: ok. 54 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.39s
running 2 tests
test renders_station_id_fixture_with_the_real_model ... ok
test renders_a_three_language_line_with_the_real_model ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 54.08s
```

What the new tests check:
- **Language detection:**
  - English: plain English, "The café on Main Street", "Los Angeles", empty text.
  - Russian: any Cyrillic.
  - Spanish: `¡ ¿ ñ`; an accent plus a Spanish word; two Spanish words.
  - One Spanish word inside English stays English.
- **Mixed line:** the demo line gives en / ru / es / en, with the right pauses.
- **Merging:** short sentences merge only within one language.
- **Forced mode:** `ru`, `es` or `en` applies to every chunk.
- **Sting level math:**
  - the gain is +10 dB in dry mode and 0 dB baked;
  - the RMS gain is exactly 10 dB for the chime and the flash;
  - the lifted peak stays under 0.45, while the voice is normalised to 0.89;
  - inside `assemble`, only the sting samples are scaled.
- **Preview:** it forces `bake_effect` and its line covers en / ru / es.
- **Model test:** it runs `radio-voice preview --text "<demo line>"` with `bake_effect = false` in
  the settings. It checks that stderr shows `[en] [ru] [es] [en]` with no frame-cap hit, that the
  segment has no `effect` (so it was baked), and that it is −16 ±1.5 LUFS.

`SILENT=1 make demo-v2b` from the repo root, rc 0, 55 s wall:
```
== line: Good evening, ladies and gentlemen! Добрый вечер, друзья! ¡Buenas noches, amigos! This is Samurai Radio.

== per-sentence languages (language = auto):
    220ms | en | Good evening, ladies and gentlemen!
    220ms | ru | Добрый вечер, друзья!
    220ms | es | ¡Buenas noches, amigos!
      0ms | en | This is Samurai Radio.

== render dry (bake_effect = false):
   [1/4] [en]   2.2s audio in   5.6s (rtf 2.60) "Good evening, ladies and gentlemen!"
   [2/4] [ru]   1.7s audio in   5.9s (rtf 3.51) "Добрый вечер, друзья!"
   [3/4] [es]   1.8s audio in   4.9s (rtf 2.67) "¡Buenas noches, amigos!"
   [4/4] [en]   1.9s audio in   4.4s (rtf 2.28) "This is Samurai Radio."
   13:19:14 voice: rendered v2b-languages in 21.3 s: 10.43 s audio, -15.5 LUFS

== render baked (bake_effect = true):
   [1/4] [en]   2.2s audio in   5.1s (rtf 2.37) "Good evening, ladies and gentlemen!"
   [2/4] [ru]   1.7s audio in   4.4s (rtf 2.61) "Добрый вечер, друзья!"
   [3/4] [es]   1.8s audio in   4.4s (rtf 2.37) "¡Buenas noches, amigos!"
   [4/4] [en]   1.9s audio in   4.5s (rtf 2.32) "This is Samurai Radio."
   13:19:34 voice: rendered v2b-languages in 18.8 s: 10.47 s audio, -15.8 LUFS

== dry render: loudest 100 ms RMS of the chime vs the voice (station_id: 0.4 s, chime, gap, voice, 0.6 s)
   chime -15.829250 dB, voice -11.738017 dB: chime 4.1 dB under the voice

== segments:
   dry   { ... "duration_seconds": 10.432, "loudness_lufs": -15.5, "transcript": "Good evening, ... This is Samurai Radio.", "effect": "am_1930s"}
   baked { ... "duration_seconds": 10.469, "loudness_lufs": -15.8, "transcript": "Good evening, ... This is Samurai Radio."}
   validate.py dry: 1 files checked, 0 errors
   validate.py baked: 1 files checked, 0 errors

== playing the baked render: /var/folders/.../radio-v2b.jpgAtT/baked/v2b-languages.wav
```

The same demo with the first lift I tried (+8 dB) measured `chime 5.9 dB under the voice`.
Without any lift the gap was about 13.9 dB.

Extra checks, run by hand:
- **Flash (breaking, dry, fx-003 text).** Same 100 ms RMS measure: flash −18.2 dB, voice
  −10.7 dB, closing chime −17.9 dB. Both stings sit about 7 dB under the voice. The voice in this
  short line ("You're listening to Samurai Radio! ... Stay tuned!") peaks louder than in the demo
  line, so the gap depends on the text.
- **Cross-lingual speaker similarity.** Each line was cloned from `ref/station-B.wav` (seed 7),
  then I took the cosine of its speaker embedding against the reference:
  ```
  0.992  en.wav  "Good evening, ladies and gentlemen, this is Samurai Radio."
  0.988  ru.wav  "Добрый вечер, друзья, это Самурай Радио."
  0.988  es.wav  "¡Buenas noches, amigos, esto es Samurai Radio!"
  ```
  The Russian and Spanish lines stay in voice B by this objective measure.
- **Speed:** the per-sentence language tag adds no time. The renders run at rtf about 2.3–3.5,
  and short chunks have the worst rtf.

## 3. Try it

```sh
cd voice
make test                     # 54 unit + 2 real-model tests, silent
make demo-v2b                 # en/ru/es line, dry + baked, plays the baked one (SILENT=1: mpv --ao=null)
make preview                  # three-language preview, always with the radio sound baked in
./target/release/radio-voice split --text "¡Hola, equipo! Добрый вечер! Here is the news."
echo 'language = "es"' >> ~/.samurai-radio/config/voice.toml   # force one language
```

## 4. Known limitations

- **I could not listen.** Pronunciation and accent were not checked by ear. What I checked: the
  language tag passed to the model, that there is no frame-cap runaway, the length of each chunk
  (1.7–1.8 s for a three-word greeting, which is plausible) and the speaker similarity. Please
  listen to how voice B sounds in Russian and Spanish.
- **Detection is rule based.** Spanish with no `¡ ¿ ñ`, no accents and only one common word reads
  as English (e.g. "Amigos, the news!"). A writer that wants Spanish can open with `¡`. Any
  Cyrillic word makes the whole sentence Russian, so an English sentence that quotes one Russian
  word is read in Russian. Other languages (French, German, ...) are read as English.
- **Short foreign greetings are separate model calls.** Each is a 1.5–2 s chunk, and short chunks
  have the worst rtf, so a line with two greetings takes about 8 s more to render than all-English.
- **The sting lift is one number for both stings.** The target was taken from the chime on the
  demo line (4.1 dB under the voice). The flash on the fx-003 text came out about 7 dB under the
  voice, partly because that voice line was louder.
- The pre-existing `cargo fmt` drift and 2 clippy warnings (`render.rs` `.last()`, `watch.rs`
  `matches!`) are unchanged. None of them is in new code.

## 5. Decisions needed from you

1. **Listening check.** Does voice B sound acceptable in Russian and Spanish? `make demo-v2b`
   plays it. If the accent is too strong, the fallback is a per-language reference clip. That
   needs a new designed take per language (VoiceDesign 1.7B, already on disk) and your blind pick.
2. **Writer side (not mine to change).** The writer decides when the announcer "adds a few words"
   for the team. It should write those words in the real script: Cyrillic for Russian, and `¡`/`¿`
   or accents for Spanish. Then detection is reliable. No contract change is needed: `text` is
   already free UTF-8.
3. **Separate flash level?** If the flash sounds too quiet next to the chime, I can give it its own
   lift, e.g. +12 dB instead of +10.
4. Still open from V2: the runtime license (keep TrevorS/qwen3-tts-rs, or switch to `qwen_tts`),
   cleanup of aired segments, m4a output, and the `integration/lib_audio.sh` stand-in.
