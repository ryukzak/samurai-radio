# Station voice references

Clone references for `radio-voice render` / `watch` / `preview` (setting `voice`).
All are our own designed takes (Qwen3-TTS 1.7B VoiceDesign), 24 kHz mono 16-bit, unprocessed. No real
person's or character's voice. B and D: trait-only description `texts/v1.desc`, text
`texts/s1_ident.txt`. G: trait-only description `texts/f11.desc` (seed 1), text `texts/vf_take.txt`,
cut at the pause after the ident (13.6 s, as `scripts/spike_female.sh` does), so its transcript is
`texts/s1_ident.txt`.

| File | Spike take | Blind letter | Role |
|---|---|---|---|
| `station-B.wav` + `.txt` | `V1_seed2.wav` | B | station voice (user's pick) |
| `station-D.wav` + `.txt` | `V1_seed1.wav` | D | alternative |
| `station-G.wav` + `.txt` | `F11_seed1_ref.wav` (VF round 3) | G (round 3) | second station voice (user's pick in round 3) |

The `.txt` is the exact transcript (needed for ICL cloning).

## Adding a voice (no code change)

Every `station-<NAME>.wav` + `station-<NAME>.txt` pair in this folder is a choice for the `voice`
setting (the TUI lists them; `radio-voice settings --schema` shows them). `NAME` is 1 to 32 of
`A-Z a-z 0-9 _ -`. `B` stays the default. To add a voice, copy its reference here as, say,
`station-F1.wav` with its exact transcript as `station-F1.txt` (station-G is the VF round 3 reference
`F11_seed1_ref.wav` + `.txt`). Use only our own designed takes.

Keep a reference short, at most about 15 s (B is 9.1 s). The clone model has room for about 20 s of
reference in its cache; a 22.8 s take failed with `KV cache overflow`.
