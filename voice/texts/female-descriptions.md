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

## Round 3: more emotional and live (f8..f11)

Round 2 verdict, blind: F4 seed 1, F5 seed 1 and F6 seed 2 "ok"; F7 seed 2 "like in airport" (a flat
announcement-booth read: avoid); F6 seed 3, F7 seed 1, F4 seed 2 and F5 seed 2 "no". The ask: keep the
ok directions, and make the voice more emotional and live. Round 3 evolves the three ok descriptions
toward generic traits only: expressive and emotionally alive, warm big-hearted humor with a ready
chuckle, a rich husky-warm alto with natural grain, animated pitch movement (not monotone, not
sing-song), conversational and spontaneous like talking to friends, a lively storyteller. Still a
mature woman of 40 to 50, median pitch aimed at about 165 to 230 Hz with a wider pitch range than
round 2, the 1930s mid-Atlantic radio cadence, not theatrical or booming, not announcement-flat.
F7's direction ("measured", "settled", "clear firm tone") is dropped.

| # | From | Pitch | Pace | Texture |
|---|---|---|---|---|
| F8 | F4 | rich husky-warm alto, rises and falls with the meaning | conversational, spontaneous | big-hearted humor, ready chuckle, crisp consonants |
| F9 | F5 | low warm husky alto deep in the chest, warms on good news, drops for an aside | unhurried, animated | a smile and a low laugh under the words, telling friends a story |
| F10 | F6 | smoky husky-warm alto, from low confidences to bright lifts | relaxed, natural breathing | lively storyteller, soft chuckle, intimate |
| F11 | F6 | husky smoky alto, leans in, rises with surprise, settles warmly | unforced, animated phrasing | a twinkle and a low throaty chuckle, talks to a dear friend |

### F8: expressive news-reader with a ready chuckle (`texts/f8.desc`)

> Mature woman reading the news on 1930s radio, about 44, rich husky-warm alto with a natural grain,
> expressive and emotionally alive, animated pitch that rises and falls with the meaning of each
> phrase, a ready warm chuckle in her voice, big-hearted good humor, conversational and spontaneous
> as if talking to friends in the room, crisp mid-Atlantic accent with soft non-rhotic vowels, clear
> consonants, lively but never theatrical or booming, close to the microphone.

### F9: evening announcer, low and warm, telling friends a good story (`texts/f9.desc`)

> Grown woman in her mid-forties, the evening news announcer of a 1930s radio station, low warm
> husky alto that sits deep in the chest, rich natural grain, animated and full of feeling, her
> voice warming with delight on good news and dropping lower still for a confiding aside, a smile
> and a ready low laugh under the words, polished mid-Atlantic diction with clipped consonants,
> unhurried, spontaneous and conversational like telling friends a good story, warm and genuine,
> not sing-song and not performed.

### F10: late-evening storyteller, smoky and amused (`texts/f10.desc`)

> Mature woman hosting a late-evening 1930s radio program, about 48, smoky husky-warm alto with a
> natural grain, expressive and alive, a lively storyteller who relishes every line, pitch moving
> freely from low warm confidences to bright amused lifts, big-hearted humor with a soft chuckle in
> the voice, relaxed natural breathing, refined mid-Atlantic accent with long polished vowels,
> intimate and spontaneous like chatting with old friends, close to the microphone.

### F11: late-night storyteller with a twinkle (`texts/f11.desc`)

> Woman about 46, the warm late-night storyteller of a 1930s radio hour, husky smoky alto with a
> natural textured grain, emotionally expressive and spontaneous, a twinkle and a low throaty
> chuckle in her voice, generous warm humor, animated phrasing that leans in, rises with surprise
> and settles warmly at the end of a line, never flat or monotone, refined mid-Atlantic accent with
> rounded vowels, talking to the listener like a dear friend, unforced and natural, close to the
> microphone.

F9's first draft ("lively", "brisk animated delivery", "voice lifting with delight") ran high: 8 of
9 seeds had a median pitch of 265 to 317 Hz. It was rewritten as above (a low husky alto that sits
deep in the chest, unhurried, dropping lower for an aside); the draft's seeds are logged in
`.rejected.csv` as "f9 draft 1". F10 and F11 say "alto", not "contralto": in round 2 a "deep contralto" seed came out at 105 Hz.

Round 3 is `make spike-female-3`: two takes per description. A take is re-rendered with the next
seed when its median pitch is outside 140 to 260 Hz, its pitch range (p90 - p10) is under 70 Hz
(monotone), it clips or it runs away. Every `radio_<L>.wav` is loudness-matched to station-B on air
(`ref_station-B_radio.wav`, within 0.5 LU) and every raw take to -18 LUFS, so loudness does not sway
the pick. The blind set is `$RADIO_HOME/vf-blind-3/` (letters A..H), with round 2's A, D and E
copied in (same loudness treatment) as `prev_A` / `prev_D` / `prev_E`.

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
