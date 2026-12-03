> [!WARNING]
> **QStar is not notarized by Apple.** It is signed ad hoc, without an Apple Developer ID, so macOS can't confirm who built it.
>
> - **Homebrew** (`brew install --cask qstar`): the cask removes macOS's quarantine flag for you, so QStar opens normally. Homebrew still checks the download against the checksum in the cask.
> - **Downloaded the zip yourself:** macOS will refuse to open it ("Apple could not verify…"). Move QStar.app to Applications, try to open it once, then go to **System Settings → Privacy & Security → Open Anyway**. Or run `xattr -dr com.apple.quarantine /Applications/QStar.app`.
>
> Compare the zip with the `.sha256` file below (`shasum -a 256 QStar-*.zip`), or build QStar from source. Details: [Not notarized](https://github.com/sathwik-e/ide#not-notarized).
>
> Apple silicon (M1 or later) and macOS 12 or later only. There is no Intel build.
