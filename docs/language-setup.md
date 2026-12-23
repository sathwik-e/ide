# One-click language setup

Open a project, press Run, and it works. If a language's tools are missing, QStar asks once, downloads them from their publishers, checks them, and carries on with what you asked for. There are no environment variables to set and no JSON to edit.

## What was wrong before

A review of the code and the tools' own documentation, for 15 languages on macOS, Windows and Linux Mint, found 24 causes of failed first runs. It was done by reading, not on clean machines. The ones that affected the most people:

| Cause | What people saw | Now |
|---|---|---|
| Installing needed Homebrew, winget or apt first | A command that itself failed | QStar brings the tools |
| Completions needed a second, separate install | No completions and no message | They come with the language |
| QStar remembered that a tool was missing | "Not installed" after installing it, until a restart | It looks again each time |
| Run treated every file as a program of its own | Compile errors in C, C++, Java and C# projects | Run uses the project's build: CMake, Make, Cargo, Go, .NET, Maven, Gradle, npm or a Python environment |
| macOS and Windows ship stand-ins for missing tools | An unrelated dialog, or the Microsoft Store | Stand-ins count as missing |
| Tests, tasks and debugging didn't check for tools | A raw shell error | They ask too |

## Why QStar downloads tools itself

| | QStar's own folder | Homebrew | winget | apt |
|---|---|---|---|---|
| Works on a new computer | Yes | Needs installing first, with an administrator password | On Windows 11 and current Windows 10 | Yes |
| Administrator rights | No | For its first setup | For some packages | Always |
| Versions | The ones QStar was tested with | Newest | Newest | Often years old |
| Changes other programs | No | Yes, shared | Yes, shared | Yes, shared |
| Removing it | One button deletes a folder | Per package | Per package | Per package |

Tools you already have always come first, in QStar's terminals too. QStar only offers its own when none are found.

## What it installs

Set up a language from the question that appears when something is missing, from the status bar, or from **Setup: Set Up Languages…** in the command palette, which also removes them.

| Language | What you get | Source |
|---|---|---|
| JavaScript, TypeScript, HTML, CSS, JSON, YAML, Svelte, shell | Node.js, language servers, Prettier, tsx, pnpm, Yarn | nodejs.org, npmjs.com |
| Python | Python 3.13, basedpyright, Ruff, debugpy | python-build-standalone, pypi.org |
| Go | Go, gopls, Delve | go.dev |
| Java | Temurin JDK 25, Eclipse JDT language server | adoptium.net, eclipse.org |
| C# | .NET 10 SDK, csharp-ls | microsoft.com, nuget.org |
| Rust | Rust, Cargo, rust-analyzer, rustfmt, Clippy | rust-lang.org |
| C and C++ on Windows | GCC, clangd, LLDB | winlibs.com |
| PowerShell | PowerShell 7 | github.com/PowerShell |
| Lua | lua-language-server | github.com/LuaLS |

On macOS and Linux, C and C++ come from the system: Apple's command line tools through Apple's own installer, or `build-essential` through apt. Both are for the whole computer, and the question says so. Debugging Go on a Mac needs Apple's tools as well. The Node.js version needs macOS 13.5 or newer, and Go needs macOS 13. PHP, Kotlin and SQL aren't covered; for those QStar shows the install command or the official page.

## How it stays safe

- Nothing is downloaded before you agree. The question names the size, the source and what changes.
- Addresses, sizes and checksums are fixed in [src/kits](../src/kits) when QStar is built. No setting or project file can change them. A file that doesn't match is thrown away.
- npm packages install from a lock file with checksums and can't run code while installing. Python packages need a listed checksum and must be ready-made wheels. Go checks its modules against Go's public checksum database.
- A download that fails or is cancelled leaves nothing behind. Two windows never install at the same time.
- When a new QStar brings a newer version, yours keeps working until you press Update. Older Pythons stay until you press Remove, because projects' `.venv` folders are made from them.
- Usage reports of .NET and PowerShell are switched off for the copies QStar installs.
- Only programs started from QStar see the tools. They live in `~/.qstar/tools` (macOS), `~/.local/share/qstar/tools` (Linux) or `%LOCALAPPDATA%\QStar\tools` (Windows).

`script/update-kits.py` moves the versions forward. Review its diff like any other change.

## What is tested

The installer's checks run against a local server with made-up archives: wrong checksum, wrong size, a cut-off download, a missing file, cancelling, a half-finished folder, four installs at once, a folder with a space in its name, an archive without its programs, and replacing an old version. The Windows version is compile-checked.

**Not tested yet:** the real downloads, and anything on a clean Windows or Linux Mint computer.
