# Writer track: checkpoint R4 "Writer prompts and scripts"

Branch `track/w-lane`, on master `e6eb2dc`. Only `writer/` changed. A refactor: nothing a
listener, the voice or the player sees changes. (The L1 checkpoint is in git history:
`git show e6eb2dc:writer/CHECKPOINT.md`; its open decisions are copied at the end.)

## Try it

```
cd writer && make demo-r4     # goldens byte-identical, new unit tests, validate.py on the golden spools
```

## What was built

- **`src/prompts.rs`**: the shared prompt text in one place.
  - The house style was written out 3 times (`llm::HOUSE_STYLE`, inlined again in
    `llm::SYSTEM_PROMPT` because `concat!` needs a literal, and a variant in polish). Now one
    `house_style!()` literal feeds both `HOUSE_STYLE` and `SYSTEM_PROMPT`; polish's own wording
    is `POLISH_VOICE`. `llm::{HOUSE_STYLE, SYSTEM_PROMPT}` stay as re-exports.
  - Fragments: `NO_FLASH`, `WORKSHOP_REPO`, `BACK_ON_AIR`, `TELL_CHANGES`, `length()` /
    `about_length()` (the "at most N words (T seconds read aloud)" clause), `editor_note()`
    (was copied in `git-news --from` and `regenerate`), `with_people()`, `with_recent()`.
  - **One `Bulletin` builder** (head, length, about, lines, "Open like a 1930s newsreader...",
    hand-back). The news and merges prompt builders are merged onto it: `news_prompt`,
    the git roundup, `merge_prompt` and `merges_roundup_prompt` (merges.rs re-exports them as
    `single_prompt` / `roundup_prompt`), and also the inbox bulletin (`compose::prompt`) and
    the retro. Template texts and story ids are untouched.
- **`src/length.rs`**: `WORDS_PER_SECOND` (speak re-exports it), `words_for`, `seconds_for`,
  `estimate_seconds`, `default_target` (was polish's; news now takes its 18/20 s from it), the
  named defaults, and `roundup(base, per_item, items)` used by the git roundup, the merges
  roundup and `git-news --from`. The 4 copies of "words / 2.5, one decimal" (news, compose,
  desk measure, polish) are one function.
- **`src/script.rs`**: `Script`, `Source`, `Covers`, `Made`, `fresh_id`, `id_taken`, `label`,
  `write_fresh` moved out of news.rs (re-exported there, so callers are unchanged), plus:
  - `Script::new(id, kind, priority, now, ttl, target, text, sources)` with `.routine()`,
    `.covers()`, `.air_asap()`, `.title()`: the 8 struct literals in news, merges, routine,
    retro and weather use it.
  - **One writer `write_json(dir, id, &T)`** (pretty, trailing newline, atomic): the news
    scripts, the reminder (its own struct keeps its field order), the reminder retract rewrite
    and `git-news --from` / `regenerate` (sorted keys, as before) all go through it.
  - `fresh_slot` (cancel check, stage, mkdir, free id) and `Made::new` are shared by
    `write_fresh` and compose's write; `is_words_note` by both labelers. `reminder::present` is
    `script::present` (the same three places checked). The reminder's duplicate `Source` struct
    is gone.

## How it was tested (real output)

- `cargo test --test golden`: `prompts_match_their_golden_files` and
  `offline_scripts_match_their_golden_files` pass after every one of the 6 commits;
  `tests/golden/` is unchanged (no `UPDATE_GOLDEN`): every generator's prompt, system prompt and
  CLI flags, and every offline script, byte-identical.
- Full `cargo test` (built `--no-default-features --features calendar`): all green: 104 lib tests
  pass (100 before, +2 length, +3 prompts, the llm house-style test moved into prompts) and
  every integration test. `cargo clippy --all-targets`: clean.
- `validate.py` on every spool `make test` checks (test-news, test-watch, t3, t3b, t3c, cal,
  t3d, t3e, w1, w3) plus the golden spools: 31 directories, 0 errors.
- `make demo-r4`:
  ```
  test result: ok. 2 passed; 0 failed ...            (golden)
  test result: ok. 10 passed; 0 failed ...           (prompts, length, script, reminder, compose)
  35 files checked, 0 errors
  R4: goldens byte-identical (tests/golden unchanged)
  ```
- Not built here: the default `local-llm` feature (mistral.rs), to save disk. Its code
  (`src/llm/local.rs`, `tests/local_llm.rs`) uses only `llm::SYSTEM_PROMPT`, still exported.

## Behaviour notes

- Weather's `created_at` and `expires_at` now come from one `Utc::now()` read instead of two
  (they could differ by microseconds before).
- `merges::roundup_target(Some(t))` is written as `length::roundup(t, 5, n).max(t)`, the same
  values as before, including a configured length over 45 s.

## Decisions needed

None for R4. Next in the lane: R5 (split main.rs `run` into `cmd/*.rs`, one way to build `Gen`).

## Still open from L1

1. **cargo-deny licenses (done, please confirm).** The CI `deny` job runs with `--all-features`,
   and mistral.rs brings in 23 crates whose licenses `deny.toml` did not allow:
   - MPL-2.0: symphonia* (12 crates), cssparser, cssparser-macros, selectors, dtoa-short, option-ext;
   - BSD-2-Clause: rav1e, v_frame, av1-grain, Inflector;
   - 0BSD: recvmsg, doctest-file (both under interprocess);
   - NCSA: libfuzzer-sys.

   Fixed in the root `deny.toml` (outside `writer/`, so this is your call to keep or revert) with
   **per-crate `[licenses] exceptions`**, not global allows: only these 23 crates may use these
   licenses, and any new crate with one of them still fails. `unused-license-exception = "allow"`
   keeps player/ and voice/ quiet. MPL-2.0 is file-level copyleft, and we use those crates
   unmodified. Result: `make ci` is all PASS (24/24, deny:writer included), and
   `cargo deny --all-features ... check advisories` / `check bans licenses sources` pass for all
   three crates, as the GitHub `deny` job runs them. The alternative, excluding the feature from
   cargo-deny, would hide future license changes under mistral.rs.
2. **Memory.** RAM is the real limit. The peak footprint is about 5 GB for a 1.75 GB model,
   which is high because of the load-time copies. After the first cycle, unload keeps about
   1.85 GB. For L3 I recommend running the model in a short-lived child process
   (`radio-writer llm-serve`, exiting when idle), so the OS gets all of its memory back. The 4B
   model in L2 will need about 2x these numbers.
3. **mistral.rs weight.** It brings image, audio and video stacks: +60 MB binary, +90 s clean
   build, 1.7 GB target dir. The CI integration and release jobs (macOS) now build it. Do you want
   `local-llm` on by default on macOS, as asked, or opt-in until L4?
