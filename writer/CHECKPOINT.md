# Writer track: checkpoint L4 "the local model is the default writer"

Branch `track/llm-local-default` (from master). Only `writer/` changes. Nothing is pushed or
merged. (C2's checkpoint: `git show master:writer/CHECKPOINT.md`.)

## Try it

```
cd writer && make demo-l4    # ~1-4 min after the build (a cold model load can take ~40 s); silent, no voice
```

It needs the model (`radio-writer models download qwen3-4b`, 2.33 GiB, in
`~/.samurai-radio/models/llm/`). It shows the resolution table (`doctor`), ONE real local run
(one news script about this repo: the backend used, the headline, the words, the time taken,
the llm-serve memory), llm-serve exiting after its idle time, and a missing model falling back
to a stub signed-in claude, then to the templates. Everything runs in throwaway homes, and the
scripts are validated at the end.

## What was built

- **Who writes the words** (`src/llm/config.rs` `resolve`). The first match wins:
  1. `[writer.llm] backend = "local" | "claude" | "template"`;
  2. the old `[writer] use_claude`, **only when the file has it**: `true` = claude,
     `false` = templates;
  3. `$RADIO_WRITER_BACKEND` (new; a default for scripts, demos and tests, below the file);
  4. **`local`** (was: claude).

  `WatchSettings::use_claude` is now `Option<bool>` (absent = `None`). A config that never set
  it moves to the local model. An explicit `use_claude = false` stays templates, and an
  explicit `use_claude = true` stays claude.
- **The settings form**: `use_claude` ("Words by Claude", a bool) left the descriptor. The
  existing choice key `llm.backend` ("Words by": local / claude / template) is now the switch,
  with default `local` and new help text. The player needed no change: it renders the descriptor
  generically, writes only the key you change, and keeps keys it does not know (checked in
  `player/src/config.rs` `save_track` / `table_lines` and `form.rs`). When the writer re-renders
  a file that has `use_claude`, it keeps the key (with a comment). The one-shot migration from
  the old `config/writer.toml` carries over only `use_claude = false` (`true` was the old
  default). `desk --json` settings keep `use_claude` (true when claude writes) and add
  `words_by`.
- **Fallback** (`src/llm/avail.rs`, `llm::order` / `llm::chain`):
  - With no `fallback` set, the local model falls back to Claude, then the templates. Claude
    is used only if `claude auth status` says it is signed in (asked once per process, and only
    when needed). An explicit `fallback` list is kept as written; a `template` in it now ends the
    list (`fallback = ["template"]` = local, then templates, never claude).
  - Before a run: if the model file is missing, the model is unknown, or the build has no
    `local-llm`, the chain leaves the local model out. ONE line per run says so on stderr (and
    as a `check` progress event under `--json`), e.g.
    `radio-writer: local model missing: ~/.samurai-radio/models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf (get it, 2.33 GiB: radio-writer models download qwen3-4b); using Claude`
    or `...; using the templates (no signed-in Claude CLI)`. When PATH does not find
    `radio-writer`, the line shows this binary's own path instead (a Homebrew install keeps it
    in `libexec/samurai-radio/`). When no model can run, this line is also the script's template
    reason (instead of "offline").
  - During a run: when llm-serve cannot start, dies, or times out, the local model is off for
    the rest of that process (one line). Later jingles go straight to the next backend and never
    wait out another timeout. A cancel, or a cut or empty reply, does not switch it off. `eval`
    is not affected.
  - It never crashes: every path ends in the templates.
- **Polish** already followed the backend chain (`settings.llms()`). It now uses the local
  model by default and falls back the same way. Its error text says "polish needs a model (the
  local model or the Claude CLI)"; the wire code `no_claude` (exit 4) is unchanged. The player
  has no polish label with Claude in its name, so nothing was renamed there.
- **`doctor`**: `words by  local, claude (if signed in) (then the templates)`, plus a
  `fallback` line when the model is missing.
- **`watch`** start line: the chain this Mac can run (`words: local, claude`).
- **Docs in writer/**: the config comments (generated from the descriptor: `# backend = "local"`,
  the section comment), CLI help (`--offline`: "instead of a model (local or Claude)"), module
  docs (lib.rs, llm.rs, polish.rs, progress.rs).
- **Tests and old demos**: every test that runs the binary against a stub claude now sets
  `RADIO_WRITER_BACKEND=claude` next to `RADIO_WRITER_CLAUDE`. The nine stub-claude demos
  (`demo_cal`, `demo_cast_writer`, `demo_programs_writer`, `demo_l0`, `demo_t3c/d/e`, `demo_w1`,
  `demo_w3`) export it with a default of claude, so they still show the same things. No test
  loads the real model.

## How it was tested (real output)

- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`: clean.
- `cargo test`: 311 passed, 0 failed, 8 ignored (the real-model tests). New:
  - `llm::config::tests::resolution_table`: unset -> local; backend = claude / template /
    local; use_claude = true / false; backend wins over use_claude; the env default below the
    file; the template reasons.
  - `llm::tests::order_of_the_backends`, `missing_model_falls_back_to_claude_then_templates`,
    `missing_model_with_a_fake_path`. Covered: model there -> `[local, claude]` with no auth
    check; missing + signed in -> `[claude]` and "...; using Claude"; missing + not signed in ->
    templates; explicit fallbacks kept; the four explicit choices never look at the local
    model; a fake PATH with no claude, then with a fake signed-in one.
  - `llm::avail::tests`: `claude auth status` on a fake PATH (signed in, signed out, non-JSON,
    none), what switches the local model off, the "get it" text.
  - `tests/llm_default.rs` (the built binary, a throwaway `$RADIO_HOME` = no model, a fake
    PATH): with no backend set, origin claude with the one line (printed once); templates when
    claude is signed out (never asked) or absent; use_claude = true / false, backend = template,
    local + `fallback = ["template"]`; `doctor` shows the chain.
  - `tests/watch.rs`: the descriptor has no `use_claude`; `llm.backend` is "Words by",
    default local.
- `make test` (cargo test + the offline runs + contracts/validate.py): all OK.
- `make demo-l4`, one real run (16 GB Mac, 67% memory free, nothing else running):

```
== 1. who writes the words (radio-writer doctor, throwaway homes)
   nothing set                                      local, claude (if signed in) (then the templates)
   [writer] use_claude = true                       claude (then the templates)
   [writer] use_claude = false                      the templates
   [writer.llm] backend = "claude"                  claude (then the templates)
   backend = "template" + use_claude = true         the templates
   backend = "local", fallback = ["template"]       local (then the templates)

== 2. one REAL local run: git-news on samurai-radio, no backend configured
   backend used: local; fallback: none
   time taken: 45.7 s (the whole command: collect, model start and load, reply, checks, write)
   headline: Cast contract merged, thanks to <name>
   words:
     Flash! This just in from the Samurai workshop. The cast contract track has been merged. Thanks to <name>, who's done it again. Now the station speakers and scripts are fully linked. ... Back to the music.
   local-llm: loaded ~/.samurai-radio/models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf in 41.56 s (RSS 220 MB, peak 3367 MB)
   local-llm: reply 609 prompt + 63 completion tokens in 2.91 s (42.7 tok/s generate, 427 tok/s prompt; RSS 229 MB, peak 3367 MB)
   llm-serve still running after the command: no

== 3. llm-serve is short-lived: one request, stdin held open, --idle-secs 5
   reply ok: true; words: BREAKING NEWS: The Player Track has shipped a new volume knob this morning—adjust your listening levels with precision!
   local-llm: llm-serve exits (idle 5 s)
   wall time 9.35 s (the request, then 5 s idle; stdin stayed open for 20 s)
   peak RSS 5551 MB (llm-serve, /usr/bin/time -l)

== 4. the model missing (RADIO_HOME without models)
-- a signed-in claude on PATH (stub)
   radio-writer: local model missing: $T/miss-bin-in/models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf (get it, 2.33 GiB: ~/src/samurai-radio-wt/llm-local-default/writer/target/release/radio-writer models download qwen3-4b); using Claude
   origin: claude
-- no claude on PATH
   radio-writer: local model missing: $T/miss-bin-none/models/llm/Qwen3-4B-Instruct-2507-Q4_K_M.gguf (get it, 2.33 GiB: ...radio-writer models download qwen3-4b); using the templates (no signed-in Claude CLI)
   origin: template

== 5. validate
3 files checked, 0 errors
```

  (A real first name from the git history is replaced with <name> here.)
  (Since that run, the demo also prints the model name from the script:
  `backend used: local (model qwen3-4b-instruct-2507-q4_k_m)`.)

  Memory (point 4 of the task): llm-serve is still short-lived. It exits when the writer
  command ends (stdin closes). In the watch worker it exits after `idle_unload_secs` (default
  300 s), or at once when idle and the Mac has under `unload_below_free_pct` (30%) free. Peak RSS
  of llm-serve: 3367 MB by its own getrusage at the reply (run 2), and 5551 MB by
  `/usr/bin/time -l` over its whole life (run 3, warm page cache). Both include the 2.33 GiB
  model file mapped into memory (file-backed pages the OS can reclaim). The first load took
  41.6 s from a cold page cache; the second took about 3 s.

## Decisions needed

1. **Old configs.** As recommended: the default flips to local, an explicit `use_claude = true`
   still means claude, and `use_claude = false` still means templates. A config written by an
   older TUI with `use_claude = true` therefore keeps claude. Should those move to local too?
   (Then `use_claude = true` would be ignored.)
2. **Off for the rest of the run** after a start failure or timeout. For the watch worker that
   means until it restarts. The alternative is to retry the local model after a cooldown (for
   example 15 min).
3. **The 41.6 s cold first load** (page cache empty) fits in the 90 s timeout, but a slower Mac
   could time out and switch the local model off for the run. Should the first load get a
   higher `timeout_secs`, or should the worker warm the model when it starts?
4. **Peak RSS of ~3.4-5.5 GB** for llm-serve, next to the TTS voice on a 16 GB Mac. L3's guard
   (exit when idle and under 30% free) is unchanged; no new limit was added.
5. **`$RADIO_WRITER_BACKEND`** is a new env var (the default when the file names none). It makes
   the stub-claude tests and demos explicit. Keep it, or rename it?

### Outside writer/ (not edited; for their owners)

Lines that still say Claude writes the words, or that Claude is required:

- `README.md:14`: "the writer uses the Claude Code CLI you are already signed in to";
  `README.md:62`: the Claude Code CLI listed as the writer's need; `README.md:79`: doctor
  "checks mpv, ffmpeg, claude, the model" (the voice model).
- `docs/ABOUT.md:16-17`, `:31`: "has Claude ... write it up", "news written by Claude".
- `CONTRIBUTING.md:10`: the writer uses the `claude` CLI.
- `CLAUDE.md:33`: "The writer's LLM is the signed-in Claude Code CLI".
- `packaging/samurai-radio.sh:169-171`: doctor warns "Claude Code CLI not found: the writer
  cannot write news". `samurai-radio models` (lines 7, 99) downloads only the voice model.
  Proposal: `samurai-radio models` also runs `radio-writer models download qwen3-4b` (2.33
  GiB), and doctor runs `radio-writer doctor`. Until then, a Homebrew user sees the full
  libexec path in the fallback line.
- `packaging/tap/Formula/samurai-radio.rb:30-32`: caveats "The news writer uses the Claude Code
  CLI you are signed in to".
- `docs/ROADMAP.md:13-14`, `:58-59`: Claude polish / "ask Claude" (feature names; fine if the
  names stay).
- `contracts/README.md:117`: the `polish_timeout_s` comment says "Ask-Claude polish" (a feature
  name). No line in `contracts/` says Claude is the default backend.
