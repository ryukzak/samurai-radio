# Station voice references

Clone references for `radio-voice render` / `watch` / `preview` (setting `voice`).
All are our own designed takes (Qwen3-TTS 1.7B VoiceDesign), 24 kHz mono 16-bit, unprocessed. No real
person's or character's voice. B and D: trait-only description `texts/v1.desc`, text
`texts/s1_ident.txt`. G: trait-only description `texts/f11.desc` (seed 1), text `texts/vf_take.txt`,
cut at the pause after the ident (13.6 s, as `scripts/spike_female.sh` does), so its transcript is
`texts/s1_ident.txt`. C: trait-only description `texts/m4.desc` (seed 2), text `texts/vf_take.txt`,
cut the same way (15.9 s), transcript `texts/s1_ident.txt`; it is the VM1 blind round pick (letter C,
`M4_seed2_ref.wav` + `.txt` in `~/.samurai-radio/vm-takes-1/`, the exact reference radio_C and duet_C
were rendered with).

| File | Spike take | Blind letter | Role |
|---|---|---|---|
| `station-C.wav` + `.txt` | `M4_seed2_ref.wav` (VM1) | C (VM1) | station voice and default: Kenta Ikazuchi (user's pick in VM1, as Buster Hale) |
| `station-B.wav` + `.txt` | `V1_seed2.wav` | B | former station voice (the male host until VM1); still a choice |
| `station-D.wav` + `.txt` | `V1_seed1.wav` | D | alternative |
| `station-G.wav` + `.txt` | `F11_seed1_ref.wav` (VF round 3) | G (round 3) | second station voice: Kaede Yūgure (user's pick in round 3, as Viola Brandt) |

The `.txt` is the exact transcript (needed for ICL cloning).

## Adding a voice (no code change)

Every `station-<NAME>.wav` + `station-<NAME>.txt` pair in this folder is a choice for the `voice`
setting (the TUI lists them; `radio-voice settings --schema` shows them). `NAME` is 1 to 32 of
`A-Z a-z 0-9 _ -`. `C` is the default (`voices::DEFAULT`, the `voice` setting's default, Kenta in
the default cast); the `library` / `jingle` commands still default to `B`. To add a voice, copy its reference here as, say,
`station-F1.wav` with its exact transcript as `station-F1.txt` (station-G is the VF round 3 reference
`F11_seed1_ref.wav` + `.txt`, station-C the VM1 reference `M4_seed2_ref.wav` + `.txt`). Use only our own designed takes.

Keep a reference short, at most about 15 to 16 s (B is 9.1 s, C 15.9 s). The clone model has room for about 20 s of
reference in its cache; a 22.8 s take failed with `KV cache overflow`.
