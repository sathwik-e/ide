> [!WARNING]
> **QStar is not notarized by Apple.** It is signed ad hoc, without an Apple Developer ID, so macOS can't confirm who built it.
>
> - **Homebrew** (`brew install --cask qstar`): the cask removes macOS's quarantine flag for you, so QStar opens normally. Homebrew still checks the download against the checksum in the cask.
> - **Downloaded the zip yourself:** macOS will refuse to open it ("Apple could not verify…"). Move QStar.app to Applications, try to open it once, then go to **System Settings → Privacy & Security → Open Anyway**. Or run `xattr -dr com.apple.quarantine /Applications/QStar.app`.
>
> Compare the zip with the `.sha256` file below (`shasum -a 256 QStar-*.zip`), or build QStar from source. Details: [Not notarized](https://github.com/sathwik-e/qstar#not-notarized).
>
> Runs on macOS 12 or later, natively on both Apple silicon and Intel Macs (one universal app). The `-macos-arm64.zip` is the same file under its old name, for copies of QStar before 0.7.3 to update from.

> [!NOTE]
> **Windows:** download `QStar-<version>-windows-x64-setup.exe` and run it. It installs QStar for you (no administrator needed) with a Start Menu entry, the `qstar` command and **Open with QStar** in the right-click menu; uninstall it from **Settings → Apps**. QStar updates itself after that. For Windows 10 (1809 or later) and 11, 64-bit. It isn't code-signed, so SmartScreen says "Windows protected your PC" the first time: click **More info → Run anyway**. Check it with `Get-FileHash QStar-*-setup.exe` against its `.sha256`. The `-windows-x64.zip` is the same QStar.exe without an installer. Details: [Windows](https://github.com/sathwik-e/qstar#windows).

> [!NOTE]
> **Linux:** `QStar-<version>-linux-x64.tar.gz` is for 64-bit Linux Mint 21 or later and Ubuntu 22.04 or later. Install or update it with one command: `wget -4 -qO- https://raw.githubusercontent.com/sathwik-e/qstar/main/script/install.sh | bash`. It checks the download against its `.sha256`, adds QStar to the app menu and the `qstar` command, and asks for your password only if system libraries are missing. Details: [Linux](https://github.com/sathwik-e/qstar#linux).
