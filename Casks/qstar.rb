# Homebrew cask for QStar.
#   brew tap sathwik-e/qstar https://github.com/sathwik-e/ide
#   brew install --cask qstar
cask "qstar" do
  version "0.5.3"
  sha256 "56c33d40d3014d350171905201078c67989f23800935087a3ea6a5ab719f5794"

  url "https://github.com/sathwik-e/ide/releases/download/v#{version}/QStar-#{version}-macos-arm64.zip"
  name "QStar"
  desc "Fast, native code editor written in Rust"
  homepage "https://github.com/sathwik-e/ide"

  depends_on arch: :arm64
  depends_on macos: :monterey

  app "QStar.app"
  # The `qstar` terminal command.
  binary "#{appdir}/QStar.app/Contents/Resources/qstar"

  # QStar isn't notarized yet; without this macOS refuses to open the
  # downloaded app.
  postflight_steps do
    run "/usr/bin/xattr",
        args:           ["-dr", "com.apple.quarantine", "{{appdir}}/QStar.app"],
        must_succeed:   false,
        writable_paths: ["QStar.app"],
        writable_base:  :appdir
  end

  zap trash: "~/Library/Application Support/qstar"
end
