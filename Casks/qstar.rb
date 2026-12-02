# Homebrew cask for QStar.
#   brew tap sathwik-e/qstar https://github.com/sathwik-e/ide
#   brew install --cask qstar
cask "qstar" do
  version "0.5.0"
  sha256 "9b1f398fe942c047536cdf45bec29775f123a5849d58d726dcce41ed259b326c"

  url "https://github.com/sathwik-e/ide/releases/download/v#{version}/QStar-#{version}-macos-arm64.zip"
  name "QStar"
  desc "Fast, native code editor written in Rust"
  homepage "https://github.com/sathwik-e/ide"

  depends_on arch: :arm64
  depends_on macos: ">= :monterey"

  app "QStar.app"
  # The `qstar` terminal command.
  binary "#{appdir}/QStar.app/Contents/Resources/qstar"

  # QStar isn't notarized yet; without this macOS refuses to open the
  # downloaded app.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/QStar.app"],
                   sudo: false
  end

  zap trash: [
    "~/Library/Application Support/qstar",
  ]
end
