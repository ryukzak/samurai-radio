# Voice track: checkpoint V2c "fewer Spanish false alarms"

Branch `track/voice`, 2 code commits on top of master `5467e34` (`2876931`, `99b6c49`), plus this
report. The V2b report (languages, sting lift, baked preview) is in git history at `5467e34`.

**Result:** English news lines with Spanish-looking names (Con Edison, Una Corp, the ES module, the
Y combinator, El Niño, Los Angeles) are now read in English. All the writer's Spanish phrases are
still read in Spanish, and all its Russian phrases are still read in Russian.

## 1. What was built

- **New Spanish rule** (`src/lang.rs`, `detect`). Russian is unchanged: any Cyrillic letter makes
  the sentence Russian. A sentence is Spanish only if one of these holds:
  1. it has `¡` or `¿`;
  2. it has a Spanish letter (ñ á é í ó ú) **and** at least one distinctive Spanish word;
  3. it has at least two distinctive Spanish words.

  Everything else is English.
- **Function words never count.** `el los las del y es está muy que qué una con para esta` were
  removed from the word list. The list now holds only distinctive words: `hola amigo(s)
  amiga(s) equipo buen buena buenos buenas día días noche noches tardes gracias mucha muchas
  muchos suerte todos todas bienvenidos saludos queridos compañeros nuestro ánimo trabajo vamos
  adelante sigan tengan hasta pronto mañana noticias ...`.
- **Proper nouns are ignored.** A capitalised word after the first word of the sentence is taken
  as a name: neither its letters nor the word itself count. So `El Niño` gives no `ñ`,
  `Buenos Aires` gives no `buenos`, and `Una Corp` gives no `una`. The first word always counts,
  because every sentence starts with a capital letter (`Buenas noches, amigos.`).
- **`ñ` alone is no longer enough.** In V2b, `ñ` alone made a sentence Spanish. Now it is just one
  of the Spanish letters in rule 2.
- **Unchanged:** the forced `language` setting (`en | ru | es`), merging only within one language,
  and the splitter.
- **`make demo-v2c`** (in `voice/`, or from the repo root). It checks the language of the 4 false
  alarms, 5 Spanish phrases and 3 Russian phrases without loading the model, and fails if any
  language is wrong. It then prints a mixed line per sentence and renders that line baked.
  `validate.py` checks the segment, and the demo plays it. `SILENT=1` plays through
  `mpv --ao=null`, and `NO_RENDER=1` stops after the language check.

## 2. How it was tested (real output)

**Before (V2b binary, built from master `5467e34`):**
```
   0ms | es | Con Edison and Una Corp report earnings today.
   0ms | es | The ES module loader and Y combinator met.
   0ms | es | El Niño returns this winter.
   0ms | en | Los Angeles traffic is heavy.
```

`make test`: 57 unit tests (3 new) and 2 real-model tests, all pass.
`cargo clippy --release --all-targets -- -D warnings` is clean, and `cargo fmt --check` is clean.
```
running 57 tests
test lang::tests::cyrillic_is_russian ... ok
test lang::tests::english_with_spanish_looking_names_stays_english ... ok
test lang::tests::english_is_the_default ... ok
test lang::tests::spanish_markers ... ok
test lang::tests::mixed_line_gets_one_language_per_sentence ... ok
test lang::tests::forced_language_wins ... ok
test lang::tests::writer_phrases_keep_their_language ... ok
test lang::tests::mixed_line_with_names_splits_right ... ok
test lang::tests::whole_chunk_splits_take_the_chunk_language ... ok
test lang::tests::short_sentences_merge_only_within_one_language ... ok
...
test result: ok. 57 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.38s
running 2 tests
test renders_station_id_fixture_with_the_real_model ... ok
test renders_a_three_language_line_with_the_real_model ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 36.10s
```

What the new tests check:
- **`english_with_spanish_looking_names_stays_english`.** These stay English: the 3 false alarms,
  `Los Angeles traffic is heavy.`, `Señor Frog's opens a new café in Buenos Aires.`,
  `Shares of Banco Santander rose y-o-y, para analysts.` and `The team said que sera, sera.`
- **`writer_phrases_keep_their_language`.** All 7 of the writer's Spanish phrases and its 3 Spanish
  greetings are Spanish. So are 5 versions without `¡`: `Ánimo, equipo.`, `Buen trabajo, amigos.`,
  `Sigan así, equipo.`, `Que tengan un buen día, amigos.` and `Buenas noches, amigos.` All 7
  Russian phrases and 3 Russian greetings are Russian.
- **`mixed_line_with_names_splits_right`.** One paragraph mixes the false alarms with Spanish and
  Russian phrases. It splits into en / es / en / ru / es, and forced `es` still wins everywhere.
- The V2b tests still pass unchanged: `Mañana más noticias.` is still Spanish, because it has `ñ`
  plus the words `mañana` and `noticias`.

`SILENT=1 make demo-v2c`, rc 0:
```
== English lines with Spanish-looking names (V2b called these es):
   en  ok   Con Edison and Una Corp report earnings today.
   en  ok   The ES module loader and Y combinator met.
   en  ok   El Niño returns this winter.
   en  ok   Los Angeles traffic is heavy.

== the writer's phrases:
   es  ok   ¡Ánimo, equipo!
   es  ok   ¡Buen trabajo, amigos!
   es  ok   Sigan así, equipo.
   es  ok   Que tengan un buen día, amigos.
   es  ok   ¡Buenas noches, amigos!
   ru  ok   Добрый вечер, друзья!
   ru  ok   Вперёд, команда!
   ru  ok   Отличная работа, друзья!

== mixed line, per sentence (language = auto):
    220ms | en | El Niño returns this winter, says Con Edison.
    220ms | es | ¡Ánimo, equipo!
    220ms | ru | Вперёд, команда!
      0ms | en | Back to the music.

== render baked into /var/folders/.../radio-v2c.kpXxxI:
   [1/4] [en]   3.6s audio in  10.9s (rtf 3.04) "El Niño returns this winter, says Con Edison."
   [2/4] [es]   1.4s audio in   7.0s (rtf 4.88) "¡Ánimo, equipo!"
   [3/4] [ru]   1.8s audio in   4.3s (rtf 2.34) "Вперёд, команда!"
   [4/4] [en]   1.5s audio in   3.8s (rtf 2.52) "Back to the music."
   13:31:54 voice: rendered v2c-mixed in 27.0 s: 9.09 s audio, -16.2 LUFS
   validate.py: 1 files checked, 0 errors
== playing: /var/folders/.../radio-v2c.kpXxxI/out/v2c-mixed.wav
```
`shellcheck scripts/demo_v2c.sh` is clean.

## 3. Try it

```sh
cd voice
make test                     # 57 unit + 2 real-model tests, silent
make demo-v2c                 # language check + mixed line rendered and played (SILENT=1, NO_RENDER=1)
./target/release/radio-voice split --text "El Niño returns. ¡Ánimo, equipo! Вперёд, команда!"
```

## 4. Known limitations

- **Bare Spanish is missed more often than before (by design).** These now read as English:
  - Spanish with no `¡`/`¿`, only one distinctive word and no accent, e.g. `Amigos, the news!`;
  - a Spanish word that is capitalised mid-sentence, e.g. `Gracias, Equipo.`

  The writer's phrases all open with `¡`, so they are safe.
- **A name as the first word still counts.** The first word is never treated as a name.
  `Buenos Aires gets rain.` stays English, because it has one word and no accent. But
  `Mañana Capital raises a new fund.` is read as Spanish (checked: `es`), because the opener has
  both `ñ` and a list word.
- Any Cyrillic letter still makes the whole sentence Russian.
- I did not listen to the render. I checked only the language tags, that the segment is valid,
  and the loudness.

## 5. Decisions needed from you

1. **OK with the stricter rule?** The trade-off: fewer English lines are read with a Spanish
   accent, but bare Spanish lines with no `¡` and only one distinctive word are read in English.
2. **Writer contract (suggestion, no change made).** Ask the writer to always open Spanish asides
   with `¡` or `¿`. Then detection is exact, with no contract change.
3. Still open from V2b: the listening check of voice B in Russian and Spanish, a separate flash
   level, and the runtime license choice.
