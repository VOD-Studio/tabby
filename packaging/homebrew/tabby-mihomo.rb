# The Homebrew formula of tabby, for the tap VOD-Studio/homebrew-tabby
# (`brew install vod-studio/tabby/tabby-mihomo`), using the GitHub release
# binaries. Run `make brew` after the release is published to update the
# version and checksums. The name distinguishes it from the Tabby terminal.
class TabbyMihomo < Formula
  desc "Terminal UI for the mihomo (Clash.Meta) kernel"
  homepage "https://github.com/VOD-Studio/tabby"
  license "MIT"

  release = "0.6.0"
  version release
  release_url = "#{homepage}/releases/download/v#{release}/tabby-#{release}"

  on_macos do
    depends_on macos: :monterey

    on_arm do
      url "#{release_url}-aarch64-apple-darwin.tar.gz"
      sha256 "12d41d5550bfb87d4d03dfe4ec4d53d6a010343cd4943784fc4832cede82c42f"
    end
    on_intel do
      url "#{release_url}-x86_64-apple-darwin.tar.gz"
      sha256 "154b05027ff0861c61035bf0077f57640ebc73a890dda1bb3269368d8a41597c"
    end
  end

  on_linux do
    on_arm do
      url "#{release_url}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "715ea64b5300edf3793a0b0447bc53f6058b398763f35bbd21751aae570c8274"
    end
    on_intel do
      url "#{release_url}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "62a1de5772b795bc9179d8add04a02f5d022e159f7f728fe996f7f74f59dad1a"
    end
  end

  def install
    bin.install "bin/tabby"
    prefix.install "share"
  end

  def caveats
    <<~EOS
      tabby downloads the mihomo kernel itself on first start, or runs the one
      on your PATH (`brew install mihomo`), which Homebrew then keeps up to date.
    EOS
  end

  test do
    assert_equal "tabby #{version}", shell_output("#{bin}/tabby -V").strip
    assert_predicate share/"licenses/tabby/THIRD-PARTY-LICENSES", :file?
  end
end
