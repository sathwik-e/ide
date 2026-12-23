# Homebrew cask for QStar.
#   brew tap sathwik-e/qstar https://github.com/sathwik-e/qstar
#   brew install --cask qstar
cask "qstar" do
  version "0.9.6"
  sha256 "3a35d0df46e4fb425b365f650ae83dd047e61f2cb550b9aee37478d88b311ea0"

  url "https://github.com/sathwik-e/qstar/releases/download/v#{version}/QStar-#{version}-macos-universal.zip"
  name "QStar"
  desc "Fast, native code editor written in Rust"
  homepage "https://github.com/sathwik-e/qstar"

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

  caveats <<~EOS
    QStar is not notarized by Apple: it is signed ad hoc, without an Apple
    Developer ID. This cask removes macOS's quarantine flag from QStar.app
    so it opens; Homebrew has already checked the download's SHA-256.
    Details: https://github.com/sathwik-e/qstar#not-notarized
  EOS
end
