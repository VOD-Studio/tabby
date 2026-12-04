# The Homebrew formula of tabby, for the tap VOD-Studio/homebrew-tabby
# (`brew install vod-studio/tabby/tabby-mihomo`), using the GitHub release
# binaries. Run `make brew` after the release is published to update the
# version and checksums. The name distinguishes it from the Tabby terminal.
class TabbyMihomo < Formula
  desc "Terminal UI for the mihomo (Clash.Meta) kernel"
  homepage "https://github.com/VOD-Studio/tabby"
  license "MIT"

  release = "0.5.1"
  version release
  release_url = "#{homepage}/releases/download/v#{release}/tabby-#{release}"

  on_macos do
    depends_on macos: :monterey

    on_arm do
      url "#{release_url}-aarch64-apple-darwin.tar.gz"
      sha256 "02960ec17a802666cda9cee555a72cddefd501b379c60ff9b60451fede2b5a66"
    end
    on_intel do
      url "#{release_url}-x86_64-apple-darwin.tar.gz"
      sha256 "7db5888cdfec95722ce45bd89dae07f26711f88ada0f45fbb3c417da15c20067"
    end
  end

  on_linux do
    on_arm do
      url "#{release_url}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "9c9d2c25ce281d6a809a1df9cc5bed740987b0664feab124f7223b83ed00d1d6"
    end
    on_intel do
      url "#{release_url}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "2d46b9ed0378bc00ec344752a8fafe5ee9a9cbd78a54241fa6a196154f1549d4"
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
