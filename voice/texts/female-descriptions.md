# Female station voice: three original descriptions (milestone VF)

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
