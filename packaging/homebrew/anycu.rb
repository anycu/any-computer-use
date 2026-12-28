# The cask of AnyCU's own tap. The version and the checksum here are placeholders: scripts/cask.sh fills them in for a
# release, and docs/releasing.md says where the finished file goes.
cask "anycu" do
  version "0.0.0"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"

  url "https://github.com/anycu/any-computer-use/releases/download/v#{version}/AnyCU.zip"
  name "AnyCU"
  desc "Computer use for any agent, in the background"
  homepage "https://github.com/anycu/any-computer-use"

  # Not the tags: one exists before its release is published, and a pre-release has one too.
  livecheck do
    url :url
    strategy :github_latest
  end

  auto_updates true
  depends_on arch: :arm64
  depends_on macos: ">= :tahoe"

  app "AnyCU.app"

  # Not notarized by Apple, so macOS would refuse to open it. Homebrew has checked the checksum by now.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/AnyCU.app"], must_succeed: false
  end

  uninstall quit: "io.github.anycu.mac"

  zap trash: [
    "~/Library/Application Support/AnyCU",
    "~/Library/Preferences/io.github.anycu.mac.plist",
  ]

  caveats <<~EOS
    AnyCU is signed with its own certificate and not notarized by Apple. This cask
    removes the quarantine mark, so macOS does not check the app when it first opens.
    How to check it yourself:
      https://github.com/anycu/any-computer-use/blob/main/docs/releasing.md#check-a-download

    Before you uninstall, open AnyCU and choose Settings > Advanced > Uninstall AnyCU...
    It takes AnyCU out of your agents' settings, which Homebrew can't do.
  EOS
end
