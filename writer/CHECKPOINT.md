# Writer track: checkpoint L2 "Local model eval"

Branch `track/w-lane`, after R4. Only `writer/` changed. **The default backend is still `claude`.**
(R4's checkpoint: `git show ac12dbf:writer/CHECKPOINT.md`.)

## Try it

```
cd writer && make demo-llm-eval        # local Qwen3-4B vs the signed-in claude, 33 cases x 3 runs, ~7 min, silent
cd writer && make demo-llm-eval QUICK=1                       # one run per case
cd writer && make demo-llm-eval BACKENDS=local:qwen3-1.7b,local:qwen3-4b,claude   # needs fetch_llm.sh qwen3-1.7b
cd writer && make test-local           # the real-model tests (ignored in cargo test), one at a time
cd writer && make demo-l1 LOCAL=1      # the L1 demo, now with Qwen3-4B
```

The report is `writer/out/llm-eval.md`, and every run is in `writer/out/llm-eval.json`.
`writer/out/` is gitignored.

## Result (real run, Apple M2 Pro 16 GB, 297 runs in 427 s)

| backend | runs | rubric pass | template fallback | median s | p90 s | max s | gen tok/s | load s | model process peak / after reply MB | checks failed | digits read out |
|---|---|---|---|---|---|---|---|---|---|---|---|
| local:qwen3-1.7b | 99 | 88.9% | 4.0% | 1.4 | 1.9 | 4.3 | 67.1 | 2.8 | 4898 / 3568 | lost 6, required 4, phrase 1 | 38 |
| **local:qwen3-4b** | 99 | **100.0%** | **0.0%** | **2.8** | 3.9 | 6.7 | 43.7 | 3.2 | 5458 / 1531 | - | 27 |
| claude | 99 | 100.0% | 0.0% | 3.0 | 5.7 | 14.2 | - | - | - | - | 0 |

Pass bar from the plan: at least 95% rubric, template fallback within 2 points of Claude, median
latency under 20 s.
- **qwen3-4b: PASS** (100%, +0.0 points, 2.8 s).
- **qwen3-1.7b: FAIL** (88.9%, +4.0 points).
  - The time check said "Half past seven", so the required "half past seven" check failed.
  - It dropped the credited name (Alice) in desk roundups.
  - One Russian phrase was broken ("Держите себя в check!").

A second identical run gave the same numbers: each model runs in a fresh child, and the sampler
seed is fixed.

The writer process itself stays at 16 to 18 MB RSS. The model lives in its child, which peaks at
4.7 to 6.1 GB while loading (mistral.rs makes load-time copies) and holds 0.8 to 4.2 GB after a
reply. The child exits when idle, and all of that memory goes back.

**Recommendation: Qwen3-4B-Instruct-2507 Q4_K_M.** It is now the default `model` (the default
*backend* is unchanged). I deleted the 1.7B file (1.75 GB). `scripts/fetch_llm.sh qwen3-1.7b`
still fetches it as a low-RAM option. Free disk: 13 GB at the start, 15 GB now (I deleted the 7 GB
debug target; one release build per worktree).

**Quality notes the rubric does not catch** (samples are in the report):
- The 4B model writes digits in 27 of 84 aired word runs ("version 0.3.1", "1.0.0"). The prompts
  say to read no digits, and Claude wrote none. **Decision 2** asks whether to fix this.
- It now and then gets a fact or a time wrong:
  - "a little more sparkle in the voice track" (made up);
  - a merge from yesterday afternoon called "just a few minutes ago" (demo-l1, git news);
  - "Calm seas in the harbour" for a weather report about one repo.
- Its polish changes the draft very little. Once it dropped a clause ("the writer now puts fresh
  news first"). Names and links were always kept.
- Its words are plainer and shorter than Claude's, and less 1930s.

## What was built

- **Model** `scripts/fetch_llm.sh qwen3-4b`:
  - source: `unsloth/Qwen3-4B-Instruct-2507-GGUF` at revision
    `a06e946bb6b655725eafa393f4a9745d460374c9` (Qwen publishes no GGUF of the 2507 release);
  - file: `Qwen3-4B-Instruct-2507-Q4_K_M.gguf`, 2,497,281,120 bytes;
  - sha256 `3605803b...4c67e597`, checked before the file is moved into place;
  - it now refuses if less than 12 GB would be left free.
- **`radio-writer llm-serve` (the plan's memory recommendation)**:
  - `Local` runs the model in a child `radio-writer llm-serve --idle-secs N`, with one JSON
    request and one JSON answer per line.
  - The child loads the model on its first request. It exits after `idle_unload_secs` without a
    request (0 = after each reply), or when the writer goes away (stdin closes).
  - The writer never maps the model.
  - In-process mode is used only when the binary is not `radio-writer` (library tests) or when
    `RADIO_WRITER_LLM_INPROC=1` is set.
  - Measured in-process with the 4B model: about 2.15 GB stays resident after an unload. With the
    child, the test checks that the process is gone and its RSS is 0.
- **L1 issues fixed**:
  - **PHRASE leak:** `lang::split_phrase` now also splits an upper-case `PHRASE:` in the middle of
    a line. Also, a constrained model gets the phrase as its own schema field (`Reply::WordsPhrase`
    = `{text, title, phrase}`). `split_reply` turns it back into the `PHRASE:` line, and removes a
    copy of the phrase from the end of the text. Without its own field, the 4B model left the
    phrase out every time.
  - **Headline truncation:**
    - The schema's `maxLength: 60` made llguidance stop the title in the middle of a word. The
      schema bound is now 120, and `headline::clean` cuts at a word boundary as before.
    - A reply cut off at `max_tokens` is now an error, so the template airs instead of half a
      bulletin.
    - `x-guidance: whitespace_flexible = false` was needed. Without it, a model that wanted to stop
      before a required key padded `\r  \r ...` up to max_tokens.
  - **Concurrent replies ("channel closed"):** one reply at a time. The child slot and the
    in-process `RUN` lock are held for the whole reply, and the idle reaper skips while a reply
    runs. `concurrent_replies_take_turns` runs 3 threads in each mode, and all succeed.
  - **Timeout covers load:** the deadline starts at the call. It covers waiting for the slot,
    starting the child, the model load and generation. On timeout or cancel the child is killed.
    `the_timeout_covers_the_load`: a cold child with a 1 s budget errors in under 4 s and is gone.
  - **demo temp dir:** `demo_l1.sh` removes its directory on exit (trap) and keeps its stats in
    `out/l1-stats.txt`. I removed 2 stale `radio-l1.*` directories left by L1.
  - **Ignored tests serialized:** a lock in `tests/local_llm.rs`, plus `make test-local` with
    `--test-threads=1`.
- **`radio-writer eval`** (`src/eval.rs`, cases in `eval/cases.json`, built in):
  - **33 frozen cases:**
    - every generator's R0 golden prompt: git news and breaking, back-on-air singles and roundup,
      the desk bulletin and its regeneration, retro day and week, intro, closing, station id,
      time check, weather, and the calendar reminder;
    - with and without ru/es phrases (the phrase request is added exactly as `Gen::text` adds it);
    - 5 polish drafts.
  - **Rubric:** the station's own checks. `Gen::check` became `news::judge` (same checks, same
    messages), so the eval measures what airs. The checks are:
    - the backend answered;
    - meta_talk;
    - sanitize;
    - required strings;
    - headline (kept by `headline::clean`, and at most 60 characters as asked);
    - phrase (usable, and no `PHRASE:` left in the words);
    - lost facts (the case's credited names; for polish, `polish::lost`).
  - **Fallback:** what would air the template.
  - **Also reported:** latency, load time, tok/s, the child's peak and after-reply RSS, the
    writer's own peak RSS, pass and fail counts by kind, every failure with its text, and a seed-1
    sample of each case from each backend.
  - **Runs:** claude runs in a thread beside the local models. Each local model gets a fresh
    child, which is stopped afterwards.
  - mistral.rs 0.8.1 has no per-request seed, so the "seeds" are 3 runs from a child whose
    sampler is seeded once.

## How it was tested (real output)

- `make demo-llm-eval BACKENDS=local:qwen3-1.7b,local:qwen3-4b,claude`: the table above.
- `make test-local` (4B), 6 of 6 pass:
  ```
  loads_lazily...: first reply (with load) 3.44 s, second 1.06 s; RSS loaded 6015 MB, after unload 2152 MB
  repeated_load_and_unload: RSS after each unload: [2164, 2166, 2169, 2171, 2171, 2171] MB
  the_child_answers...: child pid 78095: load 3.35 s, RSS 1006 MB (peak 4691 MB); writer RSS 2171 -> 513 MB
  concurrent_replies_take_turns ok; the_timeout_covers_the_load ok; a_cancel_ends_the_reply ok
  ```
- A real one-shot `routine intro` with `backend = "local"`:
  - writer: maximum RSS 16.7 MB, peak footprint 5 MB;
  - child: load 2.29 s, reply 2.09 s at 46 tok/s, peak 6134 MB;
  - script: `origin: local`, and validate.py reports 0 errors.
- `make demo-l1 LOCAL=1` (4B):
  - 20 of 20 replies are valid JSON, and all 16 scripts kept the local words;
  - load median 2.09 s, 43.9 tok/s, mean reply 3.38 s;
  - validate.py reports 0 errors.
  - The first load of the 4B model ever took 38 s (Metal kernels compile once, then they are
    cached).
- `cargo test --release`: all pass:
  - 110 lib tests, including new tests for eval, split_phrase, split_reply and the schema;
  - all integration tests, including `golden`. The goldens are byte-identical: Claude's prompts
    are unchanged.
- `cargo clippy --release --all-targets -D warnings` is clean, both with the default features and
  with `--no-default-features --features calendar`. `cargo fmt` is clean, and shellcheck is clean.

## Decisions needed

1. **Recommend Qwen3-4B for L3**, in the `llm-serve` child with `idle_unload_secs = 300`. Its
   load-time peak of up to 6.1 GB is brief, but it lands on top of the TTS. L3's full-station run
   should check RAM pressure while both are loaded. **OK?**
2. **Digits in local words.** Options:
   - (a) a writer-side `speak` pass that spells versions and numbers out ("zero point three point
     one"). It applies to every backend, so the template output and the goldens may change.
   - (b) a local-only system-prompt line.
   - (c) leave it to the voice.

   I recommend **(a)** in L3.
3. **Polish on local?** It keeps names and links, but it changes little and once dropped a clause.
   I recommend **keeping polish on Claude** (local as its fallback) until the L4 blind A/B.

## Still open from L1

1. **cargo-deny licenses** (root `deny.toml`, per-crate exceptions for mistral.rs deps): please
   confirm.
2. **`local-llm` on by default on macOS** (+60 MB binary, +90 s clean build), or opt-in until L4?
