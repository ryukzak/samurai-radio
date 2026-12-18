# ryukzak/tap

Homebrew packages by ryukzak.

    brew install --cask ryukzak/tap/wtf
    brew install ryukzak/tap/samurai-radio

| Package | What |
| ------- | ---- |
| `wtf` (cask) | [wtf](https://github.com/ryukzak/wtf), a Git client for reviewing what AI agents did. Built on your Mac from source. |
| `wtf@<line>` (cask) | The last release of an older line, such as `wtf@0.1` for 0.1.x. Lines are minors before 1.0, majors after. |
| `samurai-radio` (formula) | [Samurai Radio](https://github.com/ryukzak/samurai-radio), a local 1930s AM radio station in your terminal: music, plus AI-written news read by an original announcer voice. Apple Silicon only. Built on your Mac from source. After installing, run `samurai-radio models` once (~2.5 GB voice model). |
| `samurai-radio@<line>` (formula) | The last release of an older line, such as `samurai-radio@0.0` for 0.0.x. Keg-only: run it as `$(brew --prefix samurai-radio@0.0)/bin/samurai-radio`. |

To stay on a line, instead of the latest release:

    brew uninstall --cask wtf
    brew install --cask ryukzak/tap/wtf@0.1

The release workflow in ryukzak/wtf updates `Casks/wtf.rb` on each `v*` tag, and keeps the old line's cask as `Casks/wtf@<line>.rb` when a release starts a new one.

The release workflow in ryukzak/samurai-radio updates `Formula/samurai-radio.rb` on each `v*` tag, and keeps the old line's formula as `Formula/samurai-radio@<line>.rb` when a release starts a new one.
