# Known CI failures (updated at master 5cf20a1, 2026-12-18)

The CI track does not edit product code. Each failure below is left failing on purpose, so it stays
visible in CI and `make ci` until the owning track fixes it. None of them is `continue-on-error`.

| Check | player | writer | voice |
|---|---|---|---|
| `cargo fmt --check` | pass | pass (fixed in 5cf20a1) | pass (fixed in 5cf20a1) |
| `cargo clippy --all-targets -- -D warnings` | pass | pass | pass (fixed in 5cf20a1) |
| build (release) | pass | pass | pass |
| test | pass (86, mpv silent) | pass (38 + offline runs validated) | pass (43, 1 ignored: needs weights) |
| `cargo deny` licenses/bans/sources | not run locally | not run locally (`publish = false` added in 5cf20a1) | not run locally |
| `cargo deny` advisories | not run locally | not run locally | not run locally |

"Not run locally": the cargo-deny, shellcheck, actionlint and gitleaks binaries were not available
on the dev machine (installing them was not approved in this session); the first GitHub Actions
run will give the real result.

Local toolchain: rustc/cargo 1.100.1 (Homebrew). CI uses the current stable, so a newer clippy
can add lints that fail later without any code change (see CHECKPOINT decisions).

## 1. rustfmt: writer and voice are not formatted

Both crates use the default rustfmt style (no `rustfmt.toml`); the code was written with longer
lines. No single `max_width` fixes it: 120 would fix most of voice but break player (143 hunks).

Fix (owning track, one commit, no behaviour change):

```sh
cd writer && cargo fmt && make test     # track/writer
cd voice  && cargo fmt && make test     # track/voice
```

Files that differ (hunks per file), from `cargo fmt --check` on master e262f4e:

writer (284 hunks): `src/blog.rs` 12, `src/collect.rs` 3, `src/config.rs` 5, `src/filter.rs` 5,
`src/fixtures.rs` 1, `src/gh.rs` 7, `src/github.rs` 28, `src/gitlog.rs` 23, `src/lib.rs` 1,
`src/llm.rs` 4, `src/main.rs` 12, `src/news.rs` 10, `src/paths.rs` 1, `src/preview.rs` 6,
`src/score.rs` 4, `src/settings.rs` 8, `src/setup.rs` 26, `src/speak.rs` 17, `src/status.rs` 1,
`src/store.rs` 3, `src/util.rs` 1, `src/watch.rs` 31, `tests/git_news.rs` 12, `tests/offline.rs` 33,
`tests/watch.rs` 30.

voice (98 hunks): `build.rs` 1, `src/audio.rs` 4, `src/config.rs` 10, `src/main.rs` 13,
`src/radio.rs` 4, `src/render.rs` 16, `src/script.rs` 17, `src/status.rs` 1, `src/stings.rs` 6,
`src/text.rs` 8, `src/tts.rs` 6, `src/watch.rs` 6, `tests/render_fixture.rs` 6.

## 2. clippy -D warnings: voice (2 errors, new in V2)

```
error: called `Iterator::last` on a `DoubleEndedIterator`; this will needlessly iterate the entire iterator
  --> src/render.rs:95:5   (stderr.lines().filter_map(..).last())
  = note: `-D clippy::double-ended-iterator-last` implied by `-D warnings`
  help: replace `.last()` with `.next_back()`

error: match expression looks like `matches!` macro
  --> src/watch.rs:104:30  (.filter(|(p, s)| match failed.get(&s.id) { Some(t) if *t == mtime(p) => false, _ => true }))
  = note: `-D clippy::match-like-matches-macro` implied by `-D warnings`
  help: .filter(|(p, s)| !matches!(failed.get(&s.id), Some(t) if *t == mtime(p)))
```

Fix (track/voice): apply both suggestions (`cargo clippy --fix` does it), then `make test`.

## 3. cargo-deny licenses: writer has no license metadata

`writer/Cargo.toml` has neither `license = "..."` nor `publish = false`. cargo-deny ignores our
own crates only when they are unpublished (`[licenses.private] ignore = true`), so `radio-writer`
is reported as unlicensed. player and voice have `license = "MIT"` and `publish = false`.

Fix (track/writer): add `publish = false`, and `license = "<the repo license>"` once the
maintainer picks one (ci/PUBLISHING.md, item 1). This is a prediction: every package's license
expression in `cargo tree --target all` was evaluated against `deny.toml`'s allow list, and every
other package in all three crates passes.

## 4. Not failing, but watch

- Unmaintained transitive crates: `paste` 1.0.15 (voice, via candle's gemm) and `fxhash` 0.2.1
  (writer, via inquire) have RustSec "unmaintained" notices. `deny.toml` sets
  `unmaintained = "workspace"`, so only direct dependencies fail; these two are reported, not
  fatal. If the advisories job flags them anyway, add them to `[advisories] ignore` with a reason.
- Duplicate versions (yoke 0.7/0.8, webpki-roots 0.26/1.0, ...): `multiple-versions = "warn"`.
- shellcheck has never run on the tracked scripts (`integration/*.sh`, `voice/scripts/*.sh`,
  `player/demo/*.sh`, `writer/*.sh`, `ci/*.sh`); the first CI run may flag warnings (owners:
  orchestrator for `integration/`, the tracks for theirs). `sh -n` / `bash -n` pass for all.
- writer's tests read this repo's own git history (`git-news --repo ..`) and run `radio-writer
  watch` as a child process with signals; CI checks out with `fetch-depth: 0`. A CI checkout has
  no other local branches or worktrees, so it sees fewer events than a dev machine. These tests
  have only run on macOS so far; the CI job runs them on Ubuntu.
- voice: `tests/render_fixture.rs` runs the real model when weights exist in `voice/models/`;
  `build.rs` marks it `#[ignore]` otherwise (always the case in CI and in this worktree). The
  render unit test needs `ffmpeg` (installed by the CI job). GitHub's macOS runners have no usable
  Metal GPU; nothing in the non-ignored tests touches it.
