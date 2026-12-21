# Male station voice: original descriptions (milestone VM, round 1)

A new voice for the announcer Buster, the excited one of the cast (renamed Kenta Ikazuchi on
2026-12-21; this round is kept as it was). Each voice is described from
traits only: age, pitch, energy, texture, accent, period manner. No real person, performer,
announcer, film, radio or game character is named or meant. The VoiceDesign model (Qwen3-TTS 1.7B)
invents a speaker from the text; the takes are then judged blind, next to the current voice B.

The description given to the model is the exact line in `texts/m<N>.desc`.

## Why a new round

- The user picked voice G (`texts/f11.desc`) in the female round 3 and likes that direction:
  emotionally expressive, spontaneous, warm, a twinkle and a chuckle, animated phrasing, never flat.
- Negatives heard in the female rounds: "too artificial", "sounds like an airport announcement".
  The ask: "more emotional and live sound".
- Voice B came from `texts/v1.desc` ("rapid theatrical delivery ... exaggerated enunciation"): a
  showman, which is close to what the user called artificial. The new descriptions keep Buster
  excited and grinning, but human and textured: a host talking to friends, not a performer
  announcing to a hall.

What all four share with f11: "emotionally expressive and spontaneous", a chuckle or laugh in the
voice, animated phrasing that rises and settles, "never flat or monotone", conversational, close to
the microphone, mid-Atlantic 1930s diction. What they avoid: "announcer", "theatrical",
"exaggerated", "booming", "formal": the words that pull toward the announcement sound.

| # | Working name | Age | Pitch | Energy | Texture |
|---|---|---|---|---|---|
| M1 | bubbly variety host | ~36 | grown man's clear tenor, firm chest tone | bubbly, excited, quick happy laugh | light natural grain |
| M2 | late-evening gravel | ~52 | warm low baritone | hearty and easygoing, rumbling chuckle | gravelly rasp, lived-in grain |
| M3 | lively storyteller | ~43 | medium tenor-baritone | eyes-wide excitement, quick then slowing | natural breathy texture, soft chuckle |
| M4 | grinning baritone | ~47 | rich warm baritone | bursting with good news, bouncing rhythm | slight smoky gravel, throaty laugh |

Gate (`make spike-male`): median pitch 85 to 300 Hz, pitch range (p90 - p10) at least 50 Hz (not
monotone), no clipping, no runaway take. A take that fails is re-rendered with the next seed.

Why 300 Hz and not a textbook male range (about 85 to 180 Hz): the excited 1930s host is a raised,
bright voice. The current voice B measures a median of 283 Hz (the VF checkpoint showed with three
pitch methods and a low-band check that this is real, not an octave error), so a 180 Hz ceiling
would reject B itself. 300 Hz keeps B's register and cuts off the takes that drift into a
woman's or a child's pitch.

## M1: bubbly variety host (`texts/m1.desc`)

First wording (kept in `$RADIO_HOME/vm-takes-1/m1-first-wording/`): "bright youthful tenor ...
phrasing that jumps up with delight". All 8 seeds came out at a median of 318 to 432 Hz, too high
for a man. The wording now asks for "a grown man's clear tenor speaking voice with a firm chest
tone" and drops "youthful" and "jumps up"; the energy words stay.

The young, bright end: Buster as pure delight, laughing into his own lines. The tenor keeps him
clearly apart from Viola's husky alto in the duet without going thin. Risk: may still run high or
too fast; the gate catches the pitch.

## M2: late-evening gravel (`texts/m2.desc`)

The warm-gravel end: an older, lower man whose excitement is hearty rather than fast. Most "lived
in" of the four, the furthest from a polished announcement voice. Risk: may be too relaxed for
"the excited one"; the description keeps "excited" and "relish".

## M3: lively storyteller (`texts/m3.desc`)

The direct male counterpart of f11: the same storyteller traits (twinkle, chuckle, pitch that
follows the meaning, talking to friends) in a medium voice, with sudden excitement and slowing for
effect. Risk: the breathy texture may read as soft on the AM chain.

## M4: grinning baritone (`texts/m4.desc`)

The middle road between M1's energy and M2's warmth: a full baritone, bursting with good news,
bouncing rhythm, a throaty laugh, "human and unpolished". Closest to B's register, so it is the
fair like-for-like test against the current voice.
