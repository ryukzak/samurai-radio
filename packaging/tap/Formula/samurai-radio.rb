class SamuraiRadio < Formula
  desc "Local 1930s AM radio station: music plus AI-written news in an original announcer voice"
  homepage "https://github.com/ryukzak/samurai-radio"
  url "https://github.com/ryukzak/samurai-radio/archive/refs/tags/v0.0.1.tar.gz"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  head "https://github.com/ryukzak/samurai-radio.git", branch: "master"
  license "BSD-3-Clause"

  # The voice renders on Metal (Candle); built and tested only on Apple Silicon.
  depends_on "rust" => :build
  depends_on arch: :arm64
  depends_on macos: :sonoma
  depends_on "ffmpeg"
  depends_on "mpv"

  def install
    # Built here, from source, like the rest of ryukzak/tap. Cargo's files stay in the build
    # dir, away from ~/.cargo; the crates come from crates.io (pinned by each Cargo.lock).
    ENV["CARGO_HOME"] = (buildpath/"cargo").to_s
    ENV["CARGO_TARGET_DIR"] = (buildpath/"target").to_s
    system "make", "install", "PREFIX=#{prefix}"
  end

  def caveats
    <<~EOS
      The announcer's voice model is not included. Download it once (~2.5 GB, Apache-2.0,
      from Hugging Face; refuses if less than 5 GB would remain free):
        samurai-radio models

      The news writer runs a local model (Qwen3-4B, ~2.3 GB; refuses if less than 12 GB would
      remain free). Download it once:
        radio-writer models download qwen3-4b
      Until then it uses the Claude Code CLI if you are signed in to it (optional, no paid API),
      else its offline templates.

      Then check and start the station (best in a 170x60 terminal):
        samurai-radio doctor
        samurai-radio

      Station data lives in ~/.samurai-radio (models, spool, settings); `brew uninstall` keeps it.
    EOS
  end

  test do
    assert_match "samurai-radio #{version}", shell_output("#{bin}/samurai-radio --version")
    assert_match(/"track":\s*"voice"/, shell_output("#{libexec}/samurai-radio/radio-voice settings --schema"))
  end
end
