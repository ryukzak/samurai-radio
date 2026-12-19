# Writer track: checkpoint L3 "Local model, production-ready"

Branch `track/w-lane`, after R5. Only `writer/` changed. **The default backend is still `claude`.**
(L2's checkpoint: `git show 16a97f1:writer/CHECKPOINT.md`.)

## Try it

```
cd writer && make demo-l3              # models, doctor, the eval fixes, the eval once per case (~4 min, silent)
cd writer && make demo-l3 STATION=1    # + the full-station run with the real voice, twice (~12 min more, silent)
cd ~/.samurai-radio/llm-ab && mpv --no-video pair-*.wav   # the blind A/B (L4): already made, see below
```

## What was built

- **`radio-writer models`** (`src/llm/models.rs`):
  - `models` / `models list`: each pinned model, with its size, source and state (missing, wrong
    size, present, sha256 ok, sha256 mismatch), and the free disk.
  - `models verify [NAME]`: hashes the files now.
  - `models download NAME`:
    - the pinned Hugging Face revision;
    - a size line, and the free disk before;
    - refuses when less than 12 GB would be left free;
    - resumes a `.part` file;
    - checks the sha256 before it moves the file into place.
  - A verified file gets a `<file>.sha256` stamp (hash, size, mtime), so `doctor` and `models`
    do not hash 2.5 GB every time. A changed file is hashed again.
  - The pins moved from `scripts/fetch_llm.sh` into Rust. The script now only calls
    `radio-writer models download`.
- **`radio-writer doctor`**: one line each for:
  - the config;
  - the words chain ("local, claude (then the templates)");
  - the claude CLI;
  - **the local model**: its name, its role (backend, fallback or not used), the file, whether
    the sha256 is ok, and the fix (`radio-writer models download NAME`);
  - the watch worker's status.

  It exits 1 when something the configured chain needs is missing.
- **Lazy load, unload when idle, and memory.** The watch worker loads the model only through the
  `llm-serve` child, on the first local reply. The writer stays at 7 MB, and the model lives in the
  child. The child exits:
  - after `idle_unload_secs` (default 300 s);
  - **new:** at once while idle, when the Mac has less than `unload_below_free_pct` of its memory
    free (new key in `[writer.llm]`, default 30 %, 0 = off; it reads `kern.memorystatus_level`,
    the number `memory_pressure` prints).

  The voice uses up to 9-10 GB while it renders. Without this rule the swap traffic was 6-8 times
  the baseline (see the table below). The model loads again in about 4 s from the page cache.
- **Eval findings fixed:**
  - **Numbers are spoken words.** `src/numbers.rs` handles:
    - versions: "version zero point three point one", "one point oh point oh";
    - times: "seven thirty", "ten o'clock";
    - decimals, ordinals, percent, thousands, years ("twenty twenty-six");
    - digits glued to a name: "Qwen three".

    It runs on every model reply that airs: `news::judge` (all generators) and polish
    (`polish::aired`). Required strings, and the draft's names and links, keep their digits.
    The reminder's number words now come from the same helper.
  - **Doubled punctuation** is made single, both in the words and in the phrase: "!." becomes
    "!", "?!." becomes "?!", ".." becomes ".", ",." becomes ".". An ellipsis stays.
  - **Unnatural ru/es phrases** are refused by `lang::clean_phrase`, and a vetted phrase airs
    instead. Refused:
    - "Хорошо делается" and any "хорошо/отлично + -ается/-ется" verb;
    - calques: "держите себя", "продолжайте хорошую", "счастливого кодирования / дня",
      "имейте ...", "buen hecho", "mantengan el buen trabajo", "feliz codificación",
      "ten un buen día", "buena trabajo";
    - a repeated word, or a lower-case start.

    Every vetted phrase still passes.
  - **Rubric check `digits`** (eval, both backends): the aired words keep no digit. It is part of
    the pass bar, and the report column is "digits left (want 0)".
- **Origin and model:** local words get `origin: local`, polish gets `local-polish`, and the new
  `model` field (contract v1 already allows it) is the lower-case file stem, e.g.
  `qwen3-4b-instruct-2507-q4_k_m`. It is set on:
  - scripts, by `label`;
  - desk scripts, by `compose::write`;
  - reminders;
  - the polish `--json` done line.

  Claude and template scripts carry no `model`.
- **Blind A/B kit for L4** (`make llm-ab`, `llm_ab.sh`, `radio-writer eval --ab-scripts DIR`):
  - **10 cases:** news, breaking, roundup, retro, routine closing, reminder, polish, one Russian
    phrase, one Spanish phrase, merge news.
  - Each case is written by local:qwen3-4b and by claude, as it would air. A reply that fails the
    station's checks is asked again, up to 3 times; all 20 passed on the first try.
  - Each text is voiced with `radio-voice render`, station voice B.
  - The pairs are shuffled at random into `~/.samurai-radio/llm-ab/pair-NN-A.wav` and `-B.wav`.
  - `.key.csv` (mode 600) says who is A.
  - `README.md` says how to listen, with the texts per letter below a line.
  - The work is resumable (`OUT/.work`, removed when the kit is done).

## How it was tested (real output)

- `cargo test --release`: all pass. That is 123 lib tests (plus 2 ignored), with new tests for:
  - numbers;
  - judge (digits and punctuation, a required "Room 101" kept);
  - unnatural phrases;
  - models: the stamp, a wrong size, a bad hash, refusing under the disk floor;
  - the `model` label;
  - the memory reading.

  All integration tests pass, `golden` included: the goldens are byte-identical.
- The ignored tests:
  - `downloads_and_resumes_a_small_pinned_file` (network) passes. It is the real HF download of a
    pinned 11 KB file: a fresh fetch, then a resume from a cut `.part`, both checked by sha256.
  - `make test-local`: 6 of 6 pass with the new child flags. The child loads in 3.15 s.
- `cargo clippy --release --all-targets -D warnings` and `cargo fmt` are clean. shellcheck is
  clean on the new scripts.
- `make demo-l3` (output trimmed):
  ```
  qwen3-4b    sha256 ok     2.33 GiB (2497281120 bytes), unsloth/Qwen3-4B-Instruct-2507-GGUF@a06e946b
  ok    local model    qwen3-4b: backend; ~/.samurai-radio/models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf sha256 ok
  | local:qwen3-4b | 33 | 100.0% | 0.0% | 4.9 s | ... | digits left 0 |
  | claude         | 33 |  97.0% | 0.0% | 3.0 s | ... | headline 1 | digits left 0 |
  local:qwen3-4b: PASS (...; digits left in aired words: 0 (want 0))
  ```
  An earlier run the same day: local 100 % at 2.8 s, claude 100 %, digits 0 and 0.
  - Local versions now read "Version one point zero point zero is live". At L2, 27 of 84 local
    texts had digits.
  - Local phrases: "Удачи вам, друзья!", "¡Ánimo, equipo!", "Хорошего дня, товарищи!",
    "¡Buena suerte, equipo!".
- **Full-station runs** (`demo_l3_station.sh`):
  - Each run has the writer watch on a throwaway repo, with 4 merges 50 s apart plus the intro
    (5 jingles); `radio-voice watch` with the real voice B; and the player headless with
    `--ao null` on a test tone.
  - Each run is 300 s, with memory sampled every ~2 s (footprint and `memory_pressure`). The
    swap counts come from `vm_stat`.
  - Other agents' jobs were running on this Mac at the same time, so read the numbers relative
    to the baseline.

  | run | lowest memory free | peak footprint: voice / llm child | swapins / swapouts (pages) | local reply |
  |---|---|---|---|---|
  | template words (baseline) | 12 % | 9855 MB / - | 120,329 / 187,800 | - |
  | local, idle 60 s, no memory rule (L2 behaviour) | 9 % | 8904 / 4867 MB (resident all along) | **922,079 / 1,162,609** | 7.6-10.7 s, 25-33 tok/s |
  | local, idle 0 (unload after each reply) | 5 % | 9950 / 5456 MB | 241,424 / 326,408 | ~3 s + 3.6-7 s load |
  | **local, defaults (idle 300 + unload under 30 % free)** | 10 % | 9014 / 6326 MB | **134,836 / 324,899** | 2.8-3.8 s + 3.8-4.2 s load |

  - With the defaults, swapins stay at the baseline (1.1 times) and swapouts are 1.7 times the
    baseline. There is no swap storm.
  - The log shows the child leaving each time the voice starts a render, for example
    `llm-serve exits (memory free 7% < 30%, idle 5 s)`.
  - All 5 scripts are `origin: local`, `model: qwen3-4b-instruct-2507-q4_k_m`, with no digits
    ("Studio track four is now live ... with three fixes").
  - The voice made 5 segments, and validate.py reports 0 errors.
- `make llm-ab`: 20 of 20 passed on the first try. The renders took 14-78 s each. The kit is 29 MB
  in `~/.samurai-radio/llm-ab/`, and the README texts have no digits.
- Disk: 30 GB free. I deleted `writer/target/debug` (8.3 GB); the A/B kit is 29 MB.

## Decisions needed

1. **The L4 blind A/B** (yours). The listen command:
   ```
   cd ~/.samurai-radio/llm-ab && mpv --no-video pair-*.wav
   ```
   Vote A, B or same per pair, then open `.key.csv`. `README.md` has the texts.
2. **Memory defaults:** keep the model 300 s, but give it up at once while idle when memory free
   is under 30 % (the voice rendering). **OK?** The alternative is idle 0, which reloads for every
   jingle (about 4 s): fewer swapins than no rule, but more than the 30 % rule.
3. **Digits in template words.** Templates are untouched, so the template airs "The studio 4
   track was merged" (from the branch `track/studio-4`), and the voice reads the digit. Running
   `numbers::spell_digits` over the templates would change their texts. The plan lists template
   texts as "do not change", so I left them. **Spell them out too?** Git news ids come from the
   event (`git-merge-<hash>`). I have not checked whether anything else keys on a template's text.
4. **Proposal for packaging (not my folder):** `samurai-radio doctor` could print the
   `radio-writer doctor` "local model" line.
5. **Claude's `model`:** left out. The CLI picks the model, and the envelope's `modelUsage` could
   fill it in if you want.

## Notes

- The headless player played the music but aired none of the 5 segments in these runs. I did not
  look into why; its help lists jingle airing under `--air-test` only. The run measures the
  writer, the voice and memory. The player's own footprint is 2 MB; mpv is a separate process and is not counted.
- Still open from L1/L2: the cargo-deny license exceptions, and whether `local-llm` stays on by
  default on macOS (+60 MB binary).
