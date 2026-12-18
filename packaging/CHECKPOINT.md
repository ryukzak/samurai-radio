# Checkpoint: Homebrew packaging (track/release)

Install Samurai Radio with `brew install ryukzak/tap/samurai-radio`. This branch has everything
needed for that. Nothing was pushed, tagged or sent to GitHub.

Demo (one command; installs into a temp prefix, runs the installed `samurai-radio` from outside
the repo, renders one jingle silently if the model is found, uninstalls):

```sh
cd /Users/samurai/src/samurai-radio-wt/release && SILENT=1 make demo-install
```

## What was built

| File | What |
|---|---|
| `packaging/samurai-radio.sh` | The `samurai-radio` command (POSIX sh). Installed as `bin/samurai-radio`. It works outside the repo and follows Homebrew's symlink to find its install folder. |
| `packaging/station.sh` | Station voice, stings, 1930s AM sound and the jingle-library worker. A port of `integration/lib_audio.sh` and `render_library.sh` that needs no checkout, no `voice/spike/` and no python. Installed as `share/samurai-radio/lib/station.sh`. |
| `Makefile` | New targets `make install PREFIX=... [DESTDIR=...]`, `make uninstall` and `make build-release`. Respects `CARGO_TARGET_DIR`. |
| `packaging/homebrew/samurai-radio.rb` | The formula. This file is the source of truth. |
| `packaging/bump-formula.sh` | Writes the formula with a given version and sha256 into a tap checkout. Used by the release workflow and by hand. |
| `.github/workflows/release.yml` | Runs on each `v*` tag (see below). `ci.yml` is unchanged. |
| `packaging/demo_install.sh` | `make demo-install`: the demo above. |
| `packaging/tap/` | The exact files for the tap PR: `Formula/samurai-radio.rb`, `README.md`, `PR.md` (title, body, checks). |
| `README.md` | New section "Install (Homebrew)". |

### What gets installed

```
<prefix>/bin/samurai-radio
<prefix>/libexec/samurai-radio/{radio-player,radio-writer,radio-voice}
<prefix>/share/samurai-radio/lib/station.sh
<prefix>/share/samurai-radio/jingles/*.txt                 (6 jingles)
<prefix>/share/samurai-radio/ref/station-{B,D}.{wav,txt}, README.md
```

The install is 27 MB. Models are not installed. User data stays in `~/.samurai-radio`
(`RADIO_HOME`): models, spool, config, logs and `cache/jingles`.

### Commands

- `samurai-radio`, or `samurai-radio radio [ARGS]`: does what `make radio` does.
  - Creates the spool folders and opens the TUI.
  - Renders the jingle library in the background into `segments/library/` (segment v1 JSON, validated), then stops it when you quit the TUI.
  - Sets `RADIO_HOME`, `RADIO_VOICE_MODELS`, `RADIO_VOICE_REF`, `RADIO_WRITER_BIN`, `RADIO_VOICE_BIN` and `PATH`.
  - If the model is missing, it says so and opens the TUI without jingles. `NO_RENDER=1` skips the library.
- `samurai-radio models`: downloads Qwen3-TTS 0.6B Base and the speech tokenizer. It uses the same pinned revision and file list as `voice/scripts/fetch_models.sh base`.
  - Downloads into `$RADIO_VOICE_MODELS`, by default `~/.samurai-radio/models`.
  - Prints the size first and skips files it already has.
  - Refuses if less than 5 GB would remain free on that disk. `SAMURAI_RADIO_MIN_FREE_GB` overrides the limit; it is only used for testing.
- `samurai-radio jingle`: lists the jingles. `jingle NAME...`, `jingle all` and `jingle --text "..." [--sting chime|flash|none]` render and play.
  - Env: `VOICE=B|D`, `SILENT=1` (mpv `--ao=null`), `FRESH=1`, `TEMPO`.
- `samurai-radio doctor`: checks the three binaries, mpv/ffmpeg/ffprobe, the `claude` CLI, the data folder, the station voice, the model and the terminal size (170x60 hint).
  - Missing binaries, tools or data are FAIL and exit 1.
  - A missing model, a missing `claude` or a small terminal is only a warning.
- `samurai-radio --version`: prints `samurai-radio 0.1.0`. The version comes from `player/Cargo.toml` at install time.

## How it was tested (real output)

### 0. Lint (the same tools and versions that `ci.yml` uses)

The first version of this branch broke two lint checks. Both were fixed in `b4fe39a`:
- actionlint SC2337 in `release.yml`: `grep -q` at the end of a pipe. It is now `grep -F ... >/dev/null`.
- shellcheck SC1087 (error) twice in `packaging/station.sh`: `"$_jf[$_k]..."`. It is now `"${_jf}[$_k]..."`.

Output after the fix (shellcheck 0.12.0 and actionlint 1.7.12, both from `/opt/homebrew/bin`):

```
$ actionlint; echo rc=$?                       # all workflows, ci.yml and release.yml
rc=0
$ shellcheck packaging/*.sh; echo rc=$?
rc=0
$ ci/run.sh shell actions
sh-syntax        PASS
shellcheck       FAIL
actionlint       PASS
$ ruby -c packaging/homebrew/samurai-radio.rb      # and packaging/tap/Formula/samurai-radio.rb
Syntax OK
$ ci/run.sh hygiene
hygiene          PASS
```

`shellcheck` still fails, but not because of this branch:
- `git ls-files '*.sh' | xargs shellcheck -f gcc` gives 25 findings on this branch. A `git archive master` copy gives the same 25 findings. `diff` of the two outputs is empty.
- All of them are in `integration/`, `ci/run.sh` and `voice/scripts/`. The only error is master's SC2148 in `integration/lib_audio.sh`. The others are info or warning.
- So `ci.yml`'s shell job fails on master too, and this branch adds nothing to it. `packaging/` is clean.

### 1. `make install` into a temp prefix, run from a folder outside the repo

Rerun after the lint fixes, as one command, from the scratchpad (outside the repo). The rendered
jingle goes through `station.sh`'s `join_wavs`, which is the code changed for SC1087:

```
$ cd <scratchpad> && SILENT=1 RADIO_VOICE_MODELS=/Users/samurai/src/samurai-radio-wt/voice/voice/models \
    make -C /Users/samurai/src/samurai-radio-wt/release demo-install
== make install PREFIX=/var/folders/.../samurai-radio-demo.5TjN3T/prefix
installed samurai-radio 0.1.0 into /var/folders/.../samurai-radio-demo.5TjN3T/prefix. Next: samurai-radio doctor
== samurai-radio --version
samurai-radio 0.1.0
== samurai-radio doctor
samurai-radio 0.1.0 doctor
  ok    radio-player       .../prefix/libexec/samurai-radio/radio-player
  ok    radio-writer       .../prefix/libexec/samurai-radio/radio-writer
  ok    radio-voice        .../prefix/libexec/samurai-radio/radio-voice
  ok    mpv                /opt/homebrew/bin/mpv
  ok    ffmpeg             /opt/homebrew/bin/ffmpeg
  ok    ffprobe            /opt/homebrew/bin/ffprobe
  ok    claude             /opt/homebrew/bin/claude (the writer needs it signed in: run 'claude' once)
  ok    data               .../prefix/share/samurai-radio
  ok    station voice      .../prefix/share/samurai-radio/ref
  ok    voice model        /Users/samurai/src/samurai-radio-wt/voice/voice/models
  ok    RADIO_HOME         .../home
  warn  terminal           no tty: the TUI is laid out for 170x60
ready: run 'samurai-radio'
== samurai-radio jingle
Jingles (voice B). Play one: samurai-radio jingle NAME   or any text: samurai-radio jingle --text "..."
  back-to-music  And now, back to the music....
  intro          Good evening, ladies and gentlemen! This is Samurai Radio, coming to y...
  news-flash     Flash! News from the Samurai workshop. The player track has landed on ...
  station-id     You are listening to Samurai Radio. The finest sounds of the machine a...
  top-of-hour    It is the top of the hour on Samurai Radio. Stay tuned, keep your buil...
  weather        The workshop weather report! Clear skies over master, scattered warnin...
== SILENT=1 samurai-radio jingle station-id (about a minute)
rendering station-id (about a minute)...
on air [station-id]: You are listening to Samurai Radio. The finest sounds of the machine age, broadcast from a laptop near you!
file: /var/folders/.../home/cache/jingles/station-id-B.wav
== make uninstall
uninstalled
rc=0
```

`demo_install.sh` no longer looks for models in a sibling worktree path. It uses
`RADIO_VOICE_MODELS`, else `voice/models` in the checkout, else `~/.samurai-radio/models`.

Earlier, more detailed run (before the lint fixes; the launcher has not changed since):

The prefix was under the scratchpad. A symlink `linkbin/samurai-radio -> ../prefix/bin/samurai-radio`
copied Homebrew's link. I set `RADIO_HOME` to a temp dir.

```
$ samurai-radio --version
samurai-radio 0.1.0
$ samurai-radio doctor
samurai-radio 0.1.0 doctor
  ok    radio-player       .../proof/prefix/libexec/samurai-radio/radio-player
  ok    radio-writer       .../proof/prefix/libexec/samurai-radio/radio-writer
  ok    radio-voice        .../proof/prefix/libexec/samurai-radio/radio-voice
  ok    mpv                /opt/homebrew/bin/mpv
  ok    ffmpeg             /opt/homebrew/bin/ffmpeg
  ok    ffprobe            /opt/homebrew/bin/ffprobe
  ok    claude             /opt/homebrew/bin/claude (the writer needs it signed in: run 'claude' once)
  ok    data               .../proof/prefix/share/samurai-radio
  ok    station voice      .../proof/prefix/share/samurai-radio/ref
  warn  voice model        missing in .../proof/home/models: run 'samurai-radio models' (~2.5 GB)
  ok    RADIO_HOME         .../proof/home
  warn  terminal           no tty: the TUI is laid out for 170x60
ready: run 'samurai-radio'
exit=0
$ samurai-radio jingle
Jingles (voice B). Play one: samurai-radio jingle NAME   or any text: samurai-radio jingle --text "..."
  back-to-music  And now, back to the music....
  intro          Good evening, ladies and gentlemen! This is Samurai Radio, coming to y...
  news-flash     Flash! News from the Samurai workshop. The player track has landed on ...
  station-id     You are listening to Samurai Radio. The finest sounds of the machine a...
  top-of-hour    It is the top of the hour on Samurai Radio. Stay tuned, keep your buil...
  weather        The workshop weather report! Clear skies over master, scattered warnin...
$ samurai-radio jingle intro            # no model yet
samurai-radio: voice model missing in .../proof/home/models (run: samurai-radio models)
exit=1
```

Silent renders with the real model (`RADIO_VOICE_MODELS=/Users/samurai/src/samurai-radio-wt/voice/voice/models`):

```
$ SILENT=1 samurai-radio jingle intro
rendering intro (about 20-40 s)...      # message now says "about a minute"
on air [intro]: Good evening, ladies and gentlemen! This is Samurai Radio, coming to you from the workshop, with music, news, and the occasional miracle of engineering.
file: .../proof/home/cache/jingles/intro-B.wav
SILENT=1 samurai-radio jingle intro  3.05s user 8.02s system 17% cpu 1:02.41 total
exit=0
$ SILENT=1 samurai-radio jingle --text "Extra, extra! Samurai Radio now installs with Homebrew." --sting flash
rendering custom jingle (about 20-40 s)...
on air: Extra, extra! Samurai Radio now installs with Homebrew.
file: .../proof/home/cache/jingles/custom.wav
exit=0
$ ffprobe ... intro-B.wav
sample_rate=44100
channels=1
duration=10.262993
```

`samurai-radio models` was tested two ways. Neither downloaded anything.

```
$ samurai-radio models                  # model already there
Qwen3-TTS 0.6B Base + speech tokenizer (Apache-2.0, Hugging Face, revision 5d83992)
into: /Users/samurai/src/samurai-radio-wt/voice/voice/models
download size: ~0 MB (full set ~2.5 GB)
disk free now: 118 GB
have .../0.6b-base/config.json
... (11 "have" lines)
1.7G	.../0.6b-base
651M	.../speech_tokenizer
voice model ready. Try: samurai-radio jingle intro
$ SAMURAI_RADIO_MIN_FREE_GB=200 samurai-radio models      # empty models dir
Qwen3-TTS 0.6B Base + speech tokenizer (Apache-2.0, Hugging Face, revision 5d83992)
into: .../proof/home2/models
download size: ~2518 MB (full set ~2.5 GB)
disk free now: 118 GB
samurai-radio: refusing: the download would leave less than 200 GB free
exit=1
```

I ran the library worker on two jingles, one with a chime and one with a flash, and checked its
output against the contract:

```
rendering news-flash
rendering station-id
library ready
lib-news-flash-B.segment.json  lib-news-flash-B.wav  lib-station-id-B.segment.json  lib-station-id-B.wav
$ python3 contracts/validate.py .../home3/segments/library
2 files checked, 0 errors
```

I opened the TUI with `samurai-radio`, under a pseudo-terminal sized 170x60, and sent `q`:
- It drew the episode list ("EPISODES", "Episode 80: Nicolas Tilly", ...) and exited 0.
- The library worker had started (`logs/library.log`: "rendering back-to-music").
- After the TUI quit, no `radio-voice clone` process was left.

`make uninstall PREFIX=...` removed `bin/samurai-radio`, `libexec/samurai-radio` and
`share/samurai-radio`, and left the `RADIO_HOME` data alone. It leaves the empty `PREFIX/bin`,
`libexec` and `share` folders, since a prefix like `/usr/local` is shared with other software.

### 2. The formula, simulated by hand

I could not run `brew install`, because brew is owned by another macOS user on this machine.
Instead I ran the formula's steps myself:

1. Made the tag-style tarball: `git archive --prefix=samurai-radio-0.1.0/ HEAD`. It is 1.7 MB. Its sha256 here is `6c7a7380...`; GitHub's tag tarball will differ, so fill the real one after tagging.
2. Unpacked it in a temp dir.
3. Set `CARGO_HOME=$PWD/cargo`, `CARGO_TARGET_DIR=$PWD/target` and `PATH=/opt/homebrew/bin:/usr/bin:/bin`.
4. Ran `make install PREFIX=<tmp>/Cellar/samurai-radio/0.1.0`. It exited 0 in 1:25 from a cold cargo cache. The build dir needed 307 MB (cargo) plus 1.2 GB (target), then I deleted it.
5. Linked `bin/samurai-radio` the way brew does, and ran the `test do` steps with a fresh empty `HOME`:

```
$ samurai-radio --version   (test do 1)
samurai-radio 0.1.0
$ libexec/samurai-radio/radio-voice settings --schema | grep track   (test do 2)
  "track": "voice",
$ samurai-radio doctor
  ... all ok; warn voice model (missing in <HOME>/.samurai-radio/models), warn terminal (no tty)
ready: run 'samurai-radio'
exit=0
```

### 3. Release helper

`packaging/bump-formula.sh <dir> 0.1.0 <sha>` writes `Formula/samurai-radio.rb`. Compared with
the source formula, the only changed line is `sha256` (the url is already v0.1.0). A bad sha256
is refused with exit 2.

## Release steps (you run these)

1. Review and merge `track/release` into `master`.
2. Add the remote and push master:
   `git remote add origin git@github.com:ryukzak/samurai-radio.git` (if not added yet), then `git push -u origin master`.
3. Optional: create the secret `HOMEBREW_TAP_TOKEN` in ryukzak/samurai-radio (Settings > Secrets and variables > Actions).
   - It is a fine-grained PAT, resource owner ryukzak, repository ryukzak/homebrew-tap only, permission Contents: Read and write.
   - Without it, the workflow still releases. It prints the sha256 and the bump command.
4. Tag: `git tag v0.1.0 && git push origin v0.1.0`. The tag must match the `version` in all three `Cargo.toml` files, or the workflow stops.
   - The workflow `Release` runs `make install`, the test steps, `doctor` and `jingle` on macos-14.
   - It then creates the GitHub release (notes only, no binaries) and prints the tarball sha256.
   - The formula only reaches the tap through the PR in step 6.
5. Fill in the sha256 in the tap copy, using the sha256 from the workflow log or from:
   ```sh
   sha=$(curl -sfL https://github.com/ryukzak/samurai-radio/archive/refs/tags/v0.1.0.tar.gz | shasum -a 256 | cut -d' ' -f1)
   packaging/bump-formula.sh packaging/tap 0.1.0 "$sha"
   ```
6. Open the tap PR:
   - Clone ryukzak/homebrew-tap and create branch `samurai-radio`.
   - Copy in `packaging/tap/Formula/samurai-radio.rb` and `packaging/tap/README.md`.
   - Commit, push, and use `packaging/tap/PR.md` for the title and body.
   - Run the checks listed in PR.md: `brew install --build-from-source`, `brew test`, `brew audit`.
7. On later `v*` tags with the token set, the workflow commits the bumped formula straight to the tap's default branch, as wtf's workflow does. It does not open a PR.
   - The sha256 step runs under `bash` with pipefail, so a failed download fails the step.
   - It also refuses the sha256 of empty input (`e3b0c442...`), so a broken hash is never pushed. wtf's workflow has neither guard.

The first release's formula is added by hand in step 6. The workflow only pushes when the formula
changes. For 0.1.0 with the token set, it could push the formula before the PR is merged. Either
leave the secret unset until the PR is merged, or merge the PR right away.

## Decisions

### Made here (say if you want otherwise)

1. **Formula, not Cask.**
   - Samurai Radio is a CLI with no `.app`, so the reason wtf builds in a cask preflight does not apply: avoiding quarantine of an app bundle.
   - A formula builds from source in `install`, in the owner's style: rust as a build dependency, `CARGO_HOME` and target inside the build dir, network for crates.io.
   - A formula also links `bin/`, depends directly on the `mpv` and `ffmpeg` formulae, has `caveats`, and gets `brew test`.
   - The tap gets a `Formula/` folder next to `Casks/`, and the install command is `brew install ryukzak/tap/samurai-radio` (no `--cask`).
2. **`depends_on macos: :sonoma`**, copied from wtf. It has not been tested on older systems; lower it if you like.
3. **Secret name `HOMEBREW_TAP_TOKEN`**, the same as wtf (the task said TAP_TOKEN; that is the env name inside the step, as in wtf). Later tags push straight to the tap, like wtf, not through a PR.
4. **No binaries attached to the GitHub release.** Users build from the tag tarball, and the workflow builds and runs `make install` on that tag first.
5. **Python and the voice spike folder are no longer needed at runtime.** The installed jingle path clones the station voice from `share/samurai-radio/ref/station-$VOICE.wav` and `.txt`, which `voice/ref/` already has. It does not use `voice/spike/blind/.key.csv`. `make jingle` and `make radio` in the repo are unchanged.

### Needed from you

1. **License.** The repo has none yet (`ci/PUBLISHING.md`, item 1), so the formula has no `license` line and `brew audit --strict` will mention it. Once one is chosen, add `license "<SPDX>"` to `packaging/homebrew/samurai-radio.rb` and to the tap copy.
2. Choose when to set `HOMEBREW_TAP_TOKEN` (see the note under the release steps).

### Proposed changes to tracks (not made: they are outside this track)

1. **voice: defaults that work outside the repo.**
   - `tts::default_models_dir()` and `render::ref_dir()` fall back to `env!("CARGO_MANIFEST_DIR")`. That is the build dir, which Homebrew deletes after the build.
   - Workaround: the launcher always sets `RADIO_VOICE_MODELS` and `RADIO_VOICE_REF`, so `radio-voice` works when started by `samurai-radio` or by the TUI it opens. Run directly from `libexec/`, it would not find the model.
   - Proposal: fall back to `$RADIO_HOME/models`, and to `<exe>/../../share/samurai-radio/ref`, when the manifest-dir path does not exist.
2. **voice: `scripts/fetch_models.sh` could take the target dir from `RADIO_VOICE_MODELS`.** It currently does `cd voice/; MODELS=models`. Then `samurai-radio models` could share the script instead of copying its pinned revisions. Today, a revision bump must be made in both places.
3. **integration:** `make radio` and `make jingle` could become thin wrappers over `packaging/samurai-radio.sh`. Then the repo and the installed station would run one code path, and there would be no python in `render_library.sh`. This is for the orchestrator to decide.
