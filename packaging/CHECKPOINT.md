# Checkpoint: release 0.0.1, release script copied from ryukzak/wtf

The first release is **0.0.1**, released as it is. CI may be red at release time (cargo-deny
advisories); you said that is OK. Nothing was pushed, tagged or sent to GitHub. All work is on
`master`, in small commits.

## What changed

| File | What |
|---|---|
| `player/`, `writer/`, `voice/` `Cargo.toml` + `Cargo.lock` | Version `0.1.0` -> `0.0.1` (only the crate's own entry in each lock). The launcher's `--version` comes from `player/Cargo.toml` at `make install`, so it now says `samurai-radio 0.0.1`. |
| `scripts/release.sh` (new) | A copy of wtf's `scripts/release.sh`: same structure, messages, guards and `[y/N]` prompt. Adapted for three crates (see below). |
| `scripts/bump-formula.sh` (new; replaces `packaging/bump-formula.sh`) | A copy of wtf's `scripts/bump-cask.sh`, adapted to a formula (see below). |
| `packaging/homebrew/samurai-radio.rb` | Removed. `packaging/tap/Formula/samurai-radio.rb` is now the only copy, like wtf's cask that lives only in the tap. Its url points at `v0.0.1`. |
| `.github/workflows/release.yml` | Same shape as wtf's: check version (all three crates), build + install + test, `gh release create --generate-notes` (no assets), bump the formula with `HOMEBREW_TAP_TOKEN` and push to the tap. Calls `scripts/bump-formula.sh`. Keeps our `shell: bash` (pipefail) on the bump step and macos-latest (Apple Silicon). |
| `README.md` | New "Release" section. |
| `packaging/tap/PR.md`, `packaging/tap/README.md` | 0.0.1; `scripts/bump-formula.sh`; a `samurai-radio@<line>` row. |

### scripts/release.sh, compared with wtf's

Usage: `scripts/release.sh <major|minor|patch|X.Y.Z>`.

- The version is read from `player/Cargo.toml`. If `writer/` or `voice/` differ, it stops with "Versions differ: ...".
- These guards are kept as in wtf: on master, a clean tree, `git fetch` with HEAD equal to origin/master, and the tag must not exist locally or on origin.
- The checks run per crate, before the prompt: `cargo fmt --all --check`, `cargo clippy -q --all-targets --locked -- -D warnings` and `cargo test -q --locked`. wtf runs them with `--workspace`; we have no workspace.
- On `y` with a new version, it sets the version in the three `Cargo.toml` files and runs `cargo update -q -p radio-<crate>` in each crate. It commits the six files as "Release X.Y.Z", then tags and pushes master and the tag.
- If the version is already set ("Release 0.0.1 as it is"), it only tags and pushes, as in wtf.
- POSIX sh; shellcheck is clean.

### scripts/bump-formula.sh, compared with wtf's bump-cask.sh

Usage: `scripts/bump-formula.sh <tap dir> <version> <sha256>`. It edits `<tap dir>/Formula/samurai-radio.rb`.

- A formula has no `version` line, so the old version is read from the url's tag. The script rewrites the `url` tag and the `sha256` line.
- It uses the same `line()` rule as wtf: `0.x` before 1.0, the major after.
- When a release starts a new line and the old sha256 is a real one, it keeps the old formula as `Formula/samurai-radio@<line>.rb`. A real sha256 is 64 hex characters and not the all-zero placeholder our formula ships with.
  - The kept formula follows Homebrew's versioned-formula conventions: `class SamuraiRadioAT00` for 0.0, `keg_only :versioned_formula`, and no `head` (audit rejects head in versioned formulae).
  - Keg-only, so it needs no `conflicts_with`.
- Guards we added (wtf has none):
  - It refuses a version that is not X.Y.Z.
  - It refuses a sha256 that is not 64 hex characters.
  - It refuses the sha256 of empty input (`e3b0c442...`), which is what a failed download hashes to. That check moved from release.yml into the script.

## How it was tested (real output)

### Lint

```
$ shellcheck scripts/*.sh packaging/*.sh        # shellcheck 0.12.0
shellcheck exit 0
$ actionlint                                    # 1.7.12
actionlint exit 0
$ ruby -c packaging/tap/Formula/samurai-radio.rb
Syntax OK
```

### scripts/bump-formula.sh on a temp copy of packaging/tap

```
== bad sha
Not a sha256 of a tarball: 0000                    exit 1
Not a sha256 of a tarball: e3b0c44298fc...b855     exit 1
Not a sha256 of a tarball:                         exit 1
(tap copy unchanged)
== 0.0.1 (first; placeholder sha)
samurai-radio is 0.0.1          only the sha256 line changed
== same line 0.0.2
samurai-radio is 0.0.2          url .../v0.0.2.tar.gz, sha256 bbbb...; no versioned file
== new line 0.1.0
Kept 0.0.2 as samurai-radio@0.0
samurai-radio is 0.1.0
  diff samurai-radio.rb samurai-radio@0.0.rb:
    class SamuraiRadio -> class SamuraiRadioAT00; url v0.0.2 + old sha; head removed;
    + keg_only :versioned_formula
  ruby -c: Syntax OK (both)
== 1.0.0
Kept 0.1.0 as samurai-radio@0.1      class SamuraiRadioAT01; Syntax OK
== 1.2 (bad version)
Not a version: 1.2                   exit 1
== placeholder (all-zero) formula -> 0.1.0
samurai-radio is 0.1.0               no versioned file (nothing real to keep)
```

### scripts/release.sh in a throwaway clone with a local bare repo as origin (deleted afterwards)

The guards:

```
$ scripts/release.sh                 Usage: scripts/release.sh <major|minor|patch|X.Y.Z>   exit 1
$ scripts/release.sh 1.2             Not a version or major, minor, patch: 1.2            exit 1
(on a branch)                        Release from master.                                 exit 1
(README.md edited)                   Commit or stash your changes first.                  exit 1
(writer at 0.0.9)                    Versions differ: player/Cargo.toml has 0.0.1, writer/Cargo.toml has 0.0.9.
(one commit ahead)                   master and origin/master differ; pull or push first.
(local tag v0.0.1)                   v0.0.1 exists.
(tag only on origin)                 v0.0.1 exists on origin.
```

The full run: the checks (fmt, clippy, test for all three crates) took 1:47.

```
$ echo n | scripts/release.sh 0.0.1
Checking format, lints and tests
Release 0.0.1 as it is: commit, tag v0.0.1 and push, starting the release? [y/N] Nothing changed.
  (git status clean, no tag locally or on origin, HEAD unchanged)
$ echo y | scripts/release.sh 0.0.1
Release 0.0.1 as it is: commit, tag v0.0.1 and push, starting the release? [y/N] Pushed v0.0.1. Follow it with: gh run watch
  origin: refs/tags/v0.0.1 = master (no new commit)
$ echo y | scripts/release.sh patch
Release 0.0.1 -> 0.0.2: commit, tag v0.0.2 and push, starting the release? [y/N] Pushed v0.0.2. Follow it with: gh run watch
  origin: master = refs/tags/v0.0.2 = "Release 0.0.2"
   player/Cargo.lock | 2 +-   player/Cargo.toml | 2 +-
   voice/Cargo.lock  | 2 +-   voice/Cargo.toml  | 2 +-
   writer/Cargo.lock | 2 +-   writer/Cargo.toml | 2 +-
   each: -version = "0.0.1" / +version = "0.0.2"
```

### ci/run.sh player writer voice (in this checkout)

```
fmt:player PASS   clippy:player PASS   build:player PASS   test:player PASS   deny:player FAIL
fmt:writer PASS   clippy:writer PASS   build:writer PASS   test:writer PASS   deny:writer FAIL
fmt:voice  PASS   clippy:voice  PASS   build:voice  PASS   test:voice  PASS   deny:voice  FAIL
```

deny fails on advisories only (for example the zip crate, RUSTSEC-2026-0367/0368/0369; bans,
licenses and sources are ok). It is red from the start, which you said is OK.

## Release steps for 0.0.1 (you run these)

1. Push master: `git remote add origin git@github.com:ryukzak/samurai-radio.git` (if not added yet), then `git push -u origin master`.
2. Optional: add the secret `HOMEBREW_TAP_TOKEN` in ryukzak/samurai-radio (Settings > Secrets and variables > Actions).
   - It is a fine-grained PAT on ryukzak/homebrew-tap only, with Contents: Read and write.
   - Without it, the release still happens, and the last step prints the bump command.
3. Run `scripts/release.sh 0.0.1`. It runs the checks, then asks "Release 0.0.1 as it is: commit, tag v0.0.1 and push, starting the release? [y/N]". Answer `y`. It tags `v0.0.1` and pushes master and the tag. Then run `gh run watch`.
   - The Release workflow checks that the tag matches all three crates.
   - It runs `make install`, the formula's tests, `doctor` and `jingle` on macos-latest.
   - It creates the GitHub release with generated notes, and prints the tarball sha256.
4. Put the formula into the tap. For this first release, the tap has no `Formula/samurai-radio.rb` yet, so add it through the PR:
   ```sh
   sha=$(curl -sfL https://github.com/ryukzak/samurai-radio/archive/refs/tags/v0.0.1.tar.gz | shasum -a 256 | cut -d' ' -f1)
   scripts/bump-formula.sh packaging/tap 0.0.1 "$sha"
   ```
   - Then clone ryukzak/homebrew-tap and create branch `samurai-radio`.
   - Copy in `packaging/tap/Formula/samurai-radio.rb` and `packaging/tap/README.md`.
   - Open the PR with `packaging/tap/PR.md`, then run its checks (`brew install --build-from-source`, `brew test`, `brew audit`).
   - **If the token is already set,** the workflow's bump step clones the tap, but `Formula/samurai-radio.rb` is not there yet. `scripts/bump-formula.sh` would then fail (no file), so the step goes red and the release itself is unaffected. Either set the token after the tap PR is merged, or ignore that red step this once.
5. Later releases: `scripts/release.sh patch` (or `minor` / `X.Y.Z`). With the token set, the workflow commits the bumped formula straight to the tap. On a new line (0.0 -> 0.1), it also adds `Formula/samurai-radio@0.0.rb`.

## Decisions

### Made here (say if you want otherwise)

1. **One formula copy.** Removed `packaging/homebrew/samurai-radio.rb`. The tap's formula is the source of truth after the first PR, as wtf's cask is. `packaging/tap/Formula/` holds the copy for that PR.
2. **The kept old-line formula drops `head`** (Homebrew audit rule for versioned formulae) and is `keg_only :versioned_formula` instead of `conflicts_with`. wtf's casks use `conflicts_with`; formulae use keg-only.
3. **The all-zero placeholder sha256 does not count as released**, so the first bump never creates `samurai-radio@0.0` from the never-released template.
4. **The bump step clones the tap into `./tap`**, as wtf does. Before, it cloned into `$RUNNER_TEMP/tap`. It also lost its "already at version" early exit. A re-run on the same tag fails at `git commit` with nothing to commit, as wtf's does.
5. **Kept from ours, not in wtf:** `runs-on: macos-latest`, `persist-credentials: false`, the install and test steps, and `--verify-tag`.

### Needed from you

1. When to set `HOMEBREW_TAP_TOKEN` (see step 4).

### Proposed changes to tracks (not made: they are outside this task)

1. **voice:** `tts::default_models_dir()` and `render::ref_dir()` fall back to `CARGO_MANIFEST_DIR`, which Homebrew deletes after the build. The launcher sets `RADIO_VOICE_MODELS` and `RADIO_VOICE_REF`, so this only matters when `radio-voice` runs directly from `libexec/`.
2. **voice:** `scripts/fetch_models.sh` could take its target dir from `RADIO_VOICE_MODELS`, so `samurai-radio models` could share it.
