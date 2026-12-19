# Writer track: checkpoint R3 / L0 "The LLM seam"

Branch `track/r3` (from master `31828bf`). Only `writer/` changed. No contract change (the
`origin` values `local` / `local-polish` this prepares are already on master).

## Try it

```
cd writer && make demo-l0            # offline, silent, throwaway RADIO_HOME (~5 s after the build)
cd writer && make demo-l0 ONLINE=1   # plus one intro by the real claude
```

## What was built

- **One seam for the words: `trait Llm`** (`src/llm.rs`): `name`, `origin`, `timeout`,
  `complete(system, prompt, cancel)`. Backends:
  - `ClaudeCli`: the same `claude -p` argv and the same process-group kill as before (code left
    alone); `$RADIO_WRITER_CLAUDE` still picks the binary.
  - `Local`: a stub that errors "the local model is not built yet (L1)". L1 fills it in.
  - `Fake`: canned replies for tests, records every prompt.
  - The template is not a backend: it is what `Gen` falls back to (no backends, or all failed).
- **One envelope parser** (`llm::parse_result`): a reported error is a `ClaudeReported`, an
  unreadable envelope a typed `BadReply`. `polish` no longer parses the envelope itself; it maps
  those types to the same exit codes and messages as before (4 no_claude / rate_limited /
  claude_error, 5 malformed).
- **`Gen::text` returns `Words { text, origin, title, fallback }`.** The two mutex side channels
  (`Gen.fallback`, `Gen.title`, read with `take_fallback()` / `headline()`) are gone. Every
  generator returns `(script, Byline { origin, fallback })`; `Byline == Origin` compares, so
  old call shapes like `assert_eq!(o, Origin::Template)` still read the same.
- **`Gen` tries its `llms` in order** (an error or an unusable reply = the next one), then the
  template. With several backends the fallback reason lists each one's reason, joined by "; ".
- **`Gen::default()` is offline** (template words, no backends).
- **`[writer.llm]` in config.toml** (`src/llm/config.rs`), self-documented like
  `[writer.calendar]`: descriptor keys `llm.backend` (choice claude | local | template),
  `llm.fallback` (comma separated list), `llm.model`, `llm.timeout_secs` (default 90, as before),
  `llm.max_tokens`, `llm.temperature`, `llm.idle_unload_secs`. A fresh config.toml gets the
  commented section. The last four are only read by L1's local backend.
- **The old `use_claude` maps to it:** with no `backend` set, `use_claude = false` still means
  templates with the old reason "use_claude = false". A `backend` that is set wins. The key stays
  in the descriptor, so the TUI form and `settings --schema` keep their 18 flat keys.
- `polish` takes the same chain. Its `--json` done line now takes `origin` from the backend:
  `claude` as before, and `local-polish` for L1.

## How it was tested (real output)

- **R0 goldens are byte-identical**: `cargo test --test golden` (prompt argv per generator, and
  the offline scripts) passes with no golden file touched.
- `cargo test`: every test binary passes. That includes 9 new unit tests: `llm::config` (parse,
  ranges, the old-switch mapping, the section parses to the defaults), `news::words_tests`
  (offline default asks nobody, `Words` and headline from a reply, the next backend and then the
  template, local origin) and `polish::backend_tests` (polish through the seam, the error to
  exit-code mapping). `cargo clippy --all-targets` and `cargo fmt` are clean.
- The fake-CLI tests (`cli_protocol`, `merge_news_polish`, `headlines`, `names`, `watch`, `llm`)
  pass with their files unchanged. Two test files changed:
  - `tests/llm_phrase.rs`: it relied on `Gen::default()` being online. It now gives its fake
    CLI to the generator as the backend (`ClaudeCli::new(fake)`). The `set_var` is gone; the fake
    script and the assertions are unchanged.
  - `tests/config_weather.rs`: it looked for every dotted descriptor key under
    `[writer.calendar]`. It now looks under `[writer.<table>]`.
- `make demo-l0` (output from this branch):
  ```
  == 1. default config ([writer.llm] not set): words by claude, as today
     origin: claude | fallback_reason: None | title: Samurai Radio opens the evening
     claude calls: 1
  == 2. [writer.llm] backend = "template": templates, nothing calls out
  $ RADIO_WRITER_CLAUDE=/bin/false radio-writer intro --json
     origin: template | fallback_reason: llm backend = template | ...   claude calls: 0
  $ RADIO_WRITER_CLAUDE=<logging stub> radio-writer intro --json
     origin: template | fallback_reason: llm backend = template | ...   claude calls: 0
  $ RADIO_WRITER_CLAUDE=<logging stub> radio-writer polish ... --json
     {"code":"no_claude",...,"message":"polish needs the Claude CLI: llm backend = template in $T/home/config.toml"}
     exit 4; claude calls: 0
  == 3. the old switch: use_claude = false        -> template, "use_claude = false", 0 calls
  == 4. backend = "local" alone                   -> template, "the local model is not built yet (L1)"
        backend = "local", fallback = ["claude"]  -> origin claude, 1 call
  == 5. default config, claude fails              -> template, reason as today
  == 6. the self-documented [writer.llm] section, and the llm.* descriptor keys
  scripts written: 7
  7 files checked, 0 errors
  ```
  On this Mac `/bin/false` does not exist (only `/usr/bin/false`). The proof still holds: a
  call would have failed with "start /bin/false ...", as part 5 shows. Instead the reason is
  the configured one, and the logging stub records 0 calls.
- `settings --schema` validates against settings.v1 (`contracts/validate.py`).
- `make ci` (root): fmt, clippy, build, test and deny pass for all 3 crates (player test 156 s,
  writer 55 s, voice 19 s). g3 and e2e pass. So do contracts, schemas, actionlint, hygiene and
  gitleaks. The first run flagged shellcheck SC2012 (info) on demo_l0.sh's `ls | wc`; it now
  carries the same disable comment as demo_w1.sh, and `make ci-shell` passes.

## Decisions needed

1. **Reason wording for a template by configuration.** I used "llm backend = template". It
   shows in the script's `words:` note and in `fallback_reason`. The old "use_claude = false"
   stays for the old switch.
2. **Should `use_claude` leave the TUI form?** It is still in the descriptor, because removing
   it changes the 18-key `settings --schema` and the player's form. Once `llm.backend` has been
   seen working, it could go (a later cleanup).

Note: the `--json-progress` stage is named after the backend. It stays `claude` for claude;
L1 adds a `local` stage. The player does not read stage names (no match in player/src), so
nothing there changes.
