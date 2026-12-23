# Before going public: decisions for the maintainer

Nothing here is decided by the CI track. Each item needs a yes/no or a choice from you before the
repository is made public. Facts were checked on master at e262f4e (2026-12-18).

## 1. License for this repository

- [ ] **Pick a license** (no `LICENSE` file is added until you choose). Typical choices for a
      hobby Rust project: MIT, Apache-2.0, or the Rust-style dual `MIT OR Apache-2.0`.
- [ ] Make the crates agree with it. Today `player/Cargo.toml` and `voice/Cargo.toml` already say
      `license = "MIT"` (a track decision, with no LICENSE file behind it), and `writer/Cargo.toml`
      has no `license` and no `publish = false` (cargo-deny fails on it, see KNOWN_ISSUES.md).
- [ ] Decide whether any docs need a different license (e.g. CC-BY for `docs/`), or none.

## 2. Third-party material

- [ ] **Music (music for programming, musicforprogramming.net): All Rights Reserved.** The player
      only streams episodes from the publisher's own RSS/MP3 URLs; nothing is downloaded into the
      repo or redistributed. Keep it that way. Check: `player/tests/data/mfp-rss-trimmed.xml` is a
      trimmed copy of the public RSS feed (titles, links, the publisher's contact address). Decide
      whether a trimmed feed sample is acceptable to publish, or replace it with a synthetic feed.
- [ ] **Qwen3-TTS weights (Apache-2.0)** are downloaded by `voice/scripts/fetch_models.sh` from
      Hugging Face at pinned revisions into gitignored `voice/models/`. Never committed (CI fails on
      tracked `*.safetensors` / `models/`). README states the license and sizes. Decide whether the
      README should also carry the model's attribution/NOTICE text.
- [ ] **qwen3-tts-rs license gap.** `voice/` depends on the git crate TrevorS/qwen3-tts-rs (pinned
      rev 711ceee). Its `Cargo.toml` says `license = "MIT"` and its README says "MIT License", but
      the repository has no LICENSE file at that rev (verified in the cargo checkout). MIT requires
      the copyright notice to travel with copies; we do not copy its code into the repo (cargo fetches
      it), so the risk is low, but choose one:
      (a) ask upstream to add a LICENSE file (cleanest), (b) accept it as is and keep the documented
      exception in `deny.toml` `[sources]`, (c) switch to `qwen_tts` on crates.io (MIT OR Apache-2.0,
      with a LICENSE file; the voice track evaluated it in V1 as a fallback).
- [ ] **Fixture audio made with macOS `say`.** `contracts/fixtures/segments/*.m4a` are placeholder
      speech from the macOS `say` command (contracts/README.md). Apple's macOS license limits how
      system voice output may be used and redistributed. Decide: replace them with our own
      Qwen3-TTS announcer renders or with synthetic tones before publishing.
- [ ] **Rust dependencies**: all permissive (MIT, Apache-2.0, BSD-3-Clause, ISC, Zlib, Unicode-3.0,
      CDLA-Permissive-2.0 for the Mozilla CA list). `cargo deny` enforces this in CI; nothing to
      decide unless you want a stricter list.

## 3. The voice

- [ ] **Voice reference clips are our own generated voice**: `voice/ref/station-C.wav` (762 KB,
      the default station voice, Kenta), `station-G.wav` (653 KB, the second host, Kaede),
      `station-B.wav` (439 KB, the station voice until VM1) and `station-D.wav` (520 KB,
      alternative). Per `voice/ref/README.md` all are unprocessed takes designed from trait-only
      text descriptions with Qwen3-TTS 1.7B VoiceDesign (`voice/texts/`); every broadcast is
      cloned from them. No real person's or character's voice was used. Confirm you are fine
      publishing them (they are what makes `make radio` speak from a fresh clone), and under which
      license (the repo's, or e.g. CC-BY for the audio).
- [ ] Keep the "original voice, never clone a real person" rule in the README (it is there now).

## 4. Internal names and data

The project was built for one company's office radio; several tracked files carry its name and
public data. All of it is public on GitHub or the company's site, but publishing it under a new
repo is your call.

- [ ] `writer/tests/data/github.json`: a sanitized recording of public HealthSamurai GitHub data
      (repo names, PR titles, ~10 GitHub logins of real contributors). Emails and tokens removed.
- [ ] `writer/tests/data/blog.xml`: the Health Samurai blog RSS, author emails redacted but author
      names kept (e.g. real employee names in `<author>`).
- [ ] `writer/tests/data/writer.toml`, `writer/Makefile` (`FIXTURE_REPOS`), `writer/src/setup.rs`,
      `writer/src/fixtures.rs`, `writer/tests/offline.rs`: HealthSamurai org and repo names.
- [ ] `contracts/fixtures/scripts/*.json`, `contracts/fixtures/segments/fx-002-roundup.segment.json`:
      news text about Aidbox / HealthSamurai.
- [ ] `docs/ABOUT.md` and `docs/HISTORY.md`: the hackathon card and build history ("The soundtrack
      to life at Health Samurai", Health Samurai Hackathon 2026).
- [ ] Old root README said "for Health Samurai ... a little office gossip" (rewritten in this branch).
- [ ] Absolute paths with the local user name (`/Users/<you>/src/samurai-radio`) in
      `docs/voice-research.md` and `writer/CHECKPOINT.md` (hygiene check prints them as warnings).
- [ ] `CLAUDE.md` and the `*/CHECKPOINT.md` reports describe the agent-driven workflow and link a
      private claude.ai artifact (the plan). Decide: keep (it documents how the project was built),
      trim, or move to a wiki.
- [ ] Git history: everything above is also in history. If you remove something for privacy, it
      must be removed from history too (e.g. `git filter-repo`), or publish a fresh squashed history.

Choice to make: keep the company references (it is a company project, published by the company),
or genericize them (replace fixtures with synthetic orgs/repos/names) before publishing.

## 5. Repository settings

- [ ] **Visibility**: public or private. GitHub-hosted macOS runners are free for public repos;
      for a private repo they bill at 10x the Linux rate. This CI runs player and voice clippy/test
      on `macos-14` (Metal and mpv); about 4 macOS jobs per push.
- [ ] Owner: personal account or the company org (gitleaks' own GitHub Action needs a paid license
      for orgs; this workflow runs the gitleaks container image directly, so no license is needed).
- [ ] Branch protection on `master`: require the "CI ok" check, require PRs.
- [ ] Optional hardening: pin each action to a commit SHA, add Dependabot for `github-actions` and
      `cargo` (three directories), enable GitHub secret scanning and push protection.
- [ ] Repo description, topics, and whether to enable Issues/Discussions.

## Already done by the CI track

- CI blocks tracked files over 5 MB, model weights, `.env`/keys, and token-shaped strings
  (`ci/hygiene.sh`), and runs gitleaks over the full history.
- No secrets were found in tracked files at e262f4e (the one `ghp_...` string is a deliberate fake
  in a writer test, shorter than a real token, allowlisted by exact value in `.gitleaks.toml`).
- Largest tracked file: 520 KB (`voice/ref/station-D.wav`); no blob over 5 MB in history.
