# Known CI failures (as of master 6f059ee, 2026-12-18)

The CI track does not edit product code. Each failure below is left failing on purpose, so it stays
visible in CI and `make ci` until the owning track fixes it. None of them is `continue-on-error`.

| Check | player | writer | voice |
|---|---|---|---|
| `cargo fmt --check` | pass | **FAIL** (203 hunks, 21 files) | **FAIL** (28 hunks, 5 files) |
| `cargo clippy --all-targets -- -D warnings` | pass | pass | pass |
| build (release) | pass | pass | pass |
| test | pass (86 tests, mpv silent) | pass (cargo test + offline run validated) | pass (21 unit tests) |
| `cargo deny` licenses/bans/sources | not run locally | **expected FAIL** (see 2) | not run locally |
| `cargo deny` advisories | not run locally | not run locally | not run locally |

"Not run locally": the cargo-deny, shellcheck, actionlint and gitleaks binaries were not available
on the dev machine (installing them was not approved in this session); the first GitHub Actions
run will give the real result.

## 1. rustfmt: writer and voice are not formatted

Both crates use the default rustfmt style (no `rustfmt.toml`); the code was written with longer
lines. No single `max_width` fixes it: 120 would fix most of voice but break player (143 hunks).

Fix (owning track, one commit, no behaviour change):

```sh
cd writer && cargo fmt && cargo test     # track/writer
cd voice  && cargo fmt && cargo test     # track/voice
```

Files that differ (hunks per file), from `cargo fmt --check` on master:

writer (203 hunks):
`src/blog.rs` 12, `src/collect.rs` 3, `src/config.rs` 5, `src/filter.rs` 5, `src/fixtures.rs` 1,
`src/gh.rs` 7, `src/github.rs` 28, `src/gitlog.rs` 23, `src/lib.rs` 1, `src/llm.rs` 4,
`src/main.rs` 7, `src/news.rs` 6, `src/paths.rs` 1, `src/preview.rs` 6, `src/score.rs` 4,
`src/setup.rs` 26, `src/speak.rs` 16, `src/store.rs` 3, `src/util.rs` 1, `tests/git_news.rs` 11,
`tests/offline.rs` 33.

voice (28 hunks):
`src/audio.rs` 4, `src/main.rs` 8, `src/radio.rs` 3, `src/text.rs` 7, `src/tts.rs` 6.

The current track branches are further along and also fail (working trees on 2026-12-18:
track/writer 284 hunks, track/voice 101 hunks), so the fix is best done on the track branches
right before their next merge.

## 2. cargo-deny licenses: writer has no license metadata

`writer/Cargo.toml` has neither `license = "..."` nor `publish = false`. cargo-deny ignores our
own crates only when they are unpublished (`[licenses.private] ignore = true`), so `radio-writer`
is reported as unlicensed. player and voice have `license = "MIT"` and `publish = false`.

Fix (track/writer): add `publish = false`, and `license = "<the repo license>"` once the
maintainer picks one (ci/PUBLISHING.md, item 1). Predicted by evaluating every package's license
expression in `cargo tree --target all` against `deny.toml`'s allow list; every other package in
all three crates passes.

## 3. Not failing, but watch

- Unmaintained transitive crates: `paste` 1.0.15 (voice, via candle's gemm) and `fxhash` 0.2.1
  (writer, via inquire) have RustSec "unmaintained" notices. `deny.toml` sets
  `unmaintained = "workspace"`, so only direct dependencies fail; these two are reported, not
  fatal. If the advisories job flags them anyway, add them to `[advisories] ignore` with a reason.
- Duplicate versions (yoke 0.7/0.8, webpki-roots 0.26/1.0, ...): `multiple-versions = "warn"`.
- shellcheck has never run on `integration/*.sh`, `voice/scripts/*.sh`, `player/demo/*.sh`; the
  first CI run may flag warnings there (owners: orchestrator for `integration/`, the tracks for
  theirs). `sh -n` / `bash -n` syntax checks pass for all 13 scripts.
- `writer`'s `make test` reads this repo's own git history (`git-news --repo ..`); CI checks out
  with `fetch-depth: 0` for that. A CI checkout has no other local branches or worktrees, so it
  sees fewer events than a dev machine; the test only requires valid output.
- GitHub's macOS runners have no usable Metal GPU: the voice crate builds with the `metal`
  feature there, but nothing in its unit tests touches the GPU or the model.
