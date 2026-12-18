# PR for ryukzak/homebrew-tap

Files to add or replace in the tap (copy them from this folder):

- `Formula/samurai-radio.rb` (new; the tap's first formula). Fill its sha256 first:
  `scripts/bump-formula.sh packaging/tap 0.0.1 <sha256>` (see packaging/CHECKPOINT.md).
- `README.md` (adds the install line and a `samurai-radio` row; the table header becomes "Package").

Branch name: `samurai-radio`

## Title

samurai-radio 0.0.1 (new formula)

## Body

Adds `samurai-radio`, a local 1930s AM radio station for the terminal: music, plus short
AI-written news read by an original announcer voice rendered on the Mac (Qwen3-TTS on
Candle/Metal).

    brew install ryukzak/tap/samurai-radio
    samurai-radio models    # once: the voice model, ~2.5 GB, into ~/.samurai-radio/models
    samurai-radio doctor
    samurai-radio

- A Formula, not a Cask: it is a command-line program with no .app, so there is no quarantine to
  avoid by building in preflight; a formula builds from source in `install`, links
  `bin/samurai-radio`, declares its formula dependencies directly and gets `brew test`.
- Built from the v0.0.1 source tarball with Rust (build dependency), like `wtf`. `CARGO_HOME` and
  `CARGO_TARGET_DIR` stay inside the build dir; the crates come from crates.io (pinned by each
  crate's Cargo.lock), so the build needs the network.
- Apple Silicon and macOS Sonoma or newer (the voice uses Metal). Runtime dependencies: `mpv`, `ffmpeg`.
- The voice model is not installed by the formula (2.5 GB, Apache-2.0, Hugging Face): the
  caveats tell the user to run `samurai-radio models`, which refuses if less than 5 GB would remain.
- `test do`: `samurai-radio --version` and `radio-voice settings --schema` (no model, no network).
- From now on the release workflow in ryukzak/samurai-radio bumps `Formula/samurai-radio.rb` on
  each `v*` tag (secret `HOMEBREW_TAP_TOKEN`), as ryukzak/wtf does for its cask. When a release
  starts a new line (0.0 -> 0.1), it keeps the old one as `Formula/samurai-radio@0.0.rb`
  (keg-only versioned formula).

Checks before merging:

- [ ] `brew install --build-from-source ryukzak/tap/samurai-radio` (from this branch)
- [ ] `brew test samurai-radio`
- [ ] `brew audit --strict --formula ryukzak/tap/samurai-radio`
