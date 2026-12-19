# Female station voice: original descriptions (milestone VF, rounds 1 and 2)

Each voice is described from traits only: age, pitch, pace, texture, accent, period manner. No real
person, performer, announcer, film, radio or game character is named or meant. The VoiceDesign model
(Qwen3-TTS 1.7B) invents a speaker from the text; the takes are then judged blind.

The description given to the model is the exact line in `texts/f<N>.desc`.

| # | Working name | Pitch | Pace | Texture | Period diction |
|---|---|---|---|---|---|
| F1 | warm news-reader | medium alto | brisk, businesslike | warm, clear, a faint smile | crisp mid-Atlantic, soft non-rhotic vowels, clipped consonants |
| F2 | variety-hour hostess | bright high-medium soprano | quick, lilting, rising lines | sparkling, bubbly, theatrical | elegant rounded vowels, crisp enunciation |
| F3 | late-evening voice | low smoky contralto | unhurried, deliberate pauses | velvety, cool, dry wit, close mic | refined mid-Atlantic, long polished vowels |

## F1: warm and brisk news-reader (`texts/f1.desc`)

> Adult woman radio news-reader of the 1930s, about 35, warm medium-pitched alto, crisp
> mid-Atlantic accent with soft non-rhotic vowels, brisk and businesslike pace, clear clipped
> consonants, confident and friendly, a faint smile in the voice, close to the microphone.

The everyday voice: reads the news fast and clear without sounding cold. Fits `news`, `routine`.

## F2: bright, smiling variety-hour hostess (`texts/f2.desc`)

> Cheerful woman hosting a 1930s variety-hour radio show, about 30, bright high-medium soprano,
> sparkling mid-Atlantic accent with elegant rounded vowels, quick lilting delivery with playful
> rising lines, broad smile you can hear, bubbly and theatrical, crisp enunciation.

The show voice: the female counterpart of the male showman. Fits `routine` intros, `retro`.

## F3: low, cool late-evening voice (`texts/f3.desc`)

> Low, cool woman announcer for a late-evening 1930s radio program, about 40, smoky contralto,
> refined mid-Atlantic accent with long polished vowels, unhurried measured pace with deliberate
> pauses, velvety and composed, a hint of dry wit, intimate close-microphone tone.

The night voice: slow and calm. Fits `closing`, `retro`, evening hours. Probably too slow for
`breaking`.

## Round 2: older, lower, more natural (f4..f7)

Round 1 verdict, blind: the two F2 takes "sound like a baby" (median pitch 340 to 390 Hz); F3 seed 1
and F1 seed 1 "too artificial"; F3 seed 2 and F1 seed 2 "maybe". Round 2 refines those two
directions toward a grown woman of about 40 to 50: lower and fuller (aim: median pitch about 170 to
210 Hz), relaxed natural breathing and phrasing, conversational warmth, less theatrical or
sing-song, nothing breathy or childlike, still the 1930s mid-Atlantic radio cadence. F2's
direction is dropped. The descriptions keep traits only, as above.

| # | From | Pitch | Pace | Texture | Kept from round 1 |
|---|---|---|---|---|---|
| F4 | F1 | warm low alto, full chest tone, stays low | easy, conversational, relaxed breathing | friendly, assured, talks to the listener as an equal | warm, crisp, friendly |
| F5 | F1 | low-medium alto, rich, firm | brisk but unforced, pauses for breath | sincere, a quiet smile, spoken not performed | brisk news-reader, clipped consonants |
| F6 | F3 | deep smoky contralto, resonant chest voice, low steady pitch | calm, unhurried, conversational | composed, warm, gentle dry humor | composed, smoky, unhurried |
| F7 | F3 | low contralto, warm smoky grain, clear firm tone | measured, natural speaking rhythm, falling phrase ends | grounded, self-assured, friendly | composed, smoky, unhurried |

### F4: mature news-reader, low and conversational (`texts/f4.desc`)

> Mature woman reading the news on 1930s radio, about 42, warm low alto with a full rounded chest
> tone, natural relaxed breathing and easy conversational phrasing, steady even pitch that stays
> low, crisp mid-Atlantic accent with soft non-rhotic vowels, clear consonants, friendly and
> assured, talking plainly to the listener as an equal, close to the microphone.

### F5: mid-forties evening news announcer, firm and unaffected (`texts/f5.desc`)

> Grown woman in her mid-forties, the evening news announcer of a 1930s radio station, low-medium
> alto, rich, firm and grounded, brisk but unforced pace with natural pauses for breath, polished
> mid-Atlantic diction with clipped consonants, warm and sincere like an experienced colleague, a
> quiet smile, plain unaffected delivery that sounds spoken rather than performed.

### F6: mature late-evening voice, deep and resonant (`texts/f6.desc`)

> Mature woman announcer for a late-evening 1930s radio program, about 48, deep smoky contralto,
> full and resonant chest voice, calm unhurried conversational pace with relaxed natural
> breathing, refined mid-Atlantic accent with long polished vowels, composed and warm, a gentle
> dry humor, low steady pitch, intimate close-microphone tone.

### F7: night-time host, low and grounded (`texts/f7.desc`)

> Woman in her forties hosting a 1930s night-time radio hour, low contralto with a warm smoky
> grain and a clear firm tone, grounded and self-assured, measured relaxed delivery in natural
> speaking rhythm, refined mid-Atlantic accent with softly rounded vowels, composed and friendly,
> settled low pitch with gentle falling phrase ends, close to the microphone.

Round 2 is `make spike-female-2`: two takes per description, a take whose median pitch is over
250 Hz (or under 140 Hz, where it reads as a man's voice), that clips or that runs away is moved
to `rejected/` and the next seed is rendered instead.
The blind set is `$RADIO_HOME/vf-blind-2/` (letters A..H), with round 1's E and F copied in as
`prev_E.wav` / `prev_F.wav` (not part of the blind letters).

## What each take reads

Each take reads `texts/vf_take.txt`: the male round's ident (`texts/s1_ident.txt`), so the voices
compare on equal text, plus one short news line:

> Good evening, ladies and gentlemen, and welcome — welcome! — to Samurai Radio, broadcasting live
> from the engine room of your very own code. Stay tuned, folks! Word from the wire: the nightly
> build is green.

A take is also the clone reference, and the clone model holds about 20 s of reference. The first
VF round used a longer news line; those takes ran 17 to 23 s, and a 22.8 s one overflowed the cache.
So the news line is now short, and a take over 15 s is cut at the pause after "folks!" for its
reference (transcript: the ident only). `.key.csv` says which references were cut.

The on-air test (`radio_<L>.wav`) clones each reference and reads fixture fx-007 (news) through the
real render path. A chosen voice goes to `ref/station-<NAME>.wav` with its reference transcript as
`ref/station-<NAME>.txt`.
