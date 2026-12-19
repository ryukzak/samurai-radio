# Station voice references

Clone references for `radio-voice render` / `watch` / `preview` (setting `voice`).
Both are our own designed takes (Qwen3-TTS 1.7B VoiceDesign, trait-only description `texts/v1.desc`,
text `texts/s1_ident.txt`), 24 kHz mono 16-bit, unprocessed. No real person's or character's voice.

| File | Spike take | Blind letter | Role |
|---|---|---|---|
| `station-B.wav` + `.txt` | `V1_seed2.wav` | B | station voice (user's pick) |
| `station-D.wav` + `.txt` | `V1_seed1.wav` | D | alternative |

The `.txt` is the exact transcript (needed for ICL cloning).

## Adding a voice (no code change)

Every `station-<NAME>.wav` + `station-<NAME>.txt` pair in this folder is a choice for the `voice`
setting (the TUI lists them; `radio-voice settings --schema` shows them). `NAME` is 1 to 32 of
`A-Z a-z 0-9 _ -`. `B` stays the default. To add the female voice picked in the VF round, copy
its take here as, say, `station-F1.wav` and the ident text (`texts/s1_ident.txt`) as
`station-F1.txt`. Use only our own designed takes.

Keep a reference short, at most about 15 s (B is 9.1 s). The clone model has room for about 20 s of
reference in its cache; a 22.8 s take failed with `KV cache overflow`.
