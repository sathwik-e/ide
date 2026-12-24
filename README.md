<p align="center"><img src="assets/icon.png" width="140" alt="QStar icon"></p>

<h1 align="center">QStar</h1>

<p align="center"><em>everything from the cosmos</em></p>

<p align="center">A fast, quiet, native code editor written in Rust. No built-in AI, no clutter, and every tool you reach for is already inside it.</p>

<p align="center"><sub>macOS 12+ · Apple silicon and Intel · Windows 10 and 11 (64-bit) · Linux Mint 21+ and Ubuntu 22.04+ (64-bit) · <a href="#not-notarized">not notarized by Apple</a> · <a href="#windows">not code-signed on Windows</a></sub></p>

<p align="center"><img src="docs/img/editor.webp" width="880" alt="QStar with a small Rust project open: the Explorer on the left, main.rs in the editor with rust-analyzer's colors, and the program's output in the terminal below."></p>

---

The interface uses translucent, blurred chrome with the editor, terminal and tools on solid cards so code stays crisp. A single action bar holds everything you reach for: the project switcher, labeled **Run**, **Preview** and branch buttons, and toggles for the terminal, inspector, browser, HTTP client and assistant.

Built on [GPUI](https://github.com/zed-industries/zed) (Zed's GPU-accelerated UI framework) and [GPUI Kit](https://github.com/longbridge/gpui-kit). The UI is rendered on the GPU (Metal on macOS, DirectX on Windows, Vulkan or OpenGL on Linux), and the terminal, browser and HTTP client are all native parts of the app, not plugins.

## Measured performance

Measured on an Apple M4 (16 GB), macOS 27.2.1, QStar 0.9.6. Every number comes from [`script/bench.sh`](script/bench.sh); the full output, with the machine, versions and commit, is in [docs/bench/macos-apple-m4.md](docs/bench/macos-apple-m4.md).

| | |
| --- | --- |
| From `main()` to the first frame on screen | **288 ms** |
| Typing in a 12,000-line Rust file: the frame each keystroke draws (median / p99 / slowest of 190) | **1.65 ms** / 3.15 ms / 9.9 ms |
| Typing, every frame drawn meanwhile, language server updates included (median / p99 / slowest of 975) | **1.13 ms** / 2.23 ms / 9.9 ms |
| Paging through all 12,000 lines, per frame (median / p99 / slowest of 527) | **5.3 ms** / 7.2 ms / 9.0 ms |
| Idle for 10 s, nothing focused | 1 frame drawn, 43 ms of CPU |
| Memory, 20 s after opening the same folder and 12,000-line file | **QStar 218 MB** (2 processes) · VS Code 1,096 MB (11 processes) |
| Size on disk (both universal apps, Apple silicon and Intel) | **QStar 181 MB** · VS Code 1,609 MB |

How it's measured:

- **Frames** are whole frames as GPUI times them (`Window::draw`: building the UI, layout and painting), recorded by `qstar --bench` while it presses Page Down/Up through the file and types 30 lines in the middle of it, a key every 25 ms. rust-analyzer is running and semantic highlighting is on (67,986 names colored), so it's the editor under real load, not an empty window. At 120 Hz a frame has 8.3 ms.
- **A keystroke's frame** is counted only when that key's 25 ms drew one frame: keys during which rust-analyzer's answer also arrived and drew a frame of its own are left out, so the row is keystrokes alone. The other typing row counts every frame drawn while typing, the number earlier versions of this page showed (2.3 ms when 0.9.6 was first measured).
- **Coloring is put off in 0.9.6.** In a file this large it colors new text only after 150 ms without a key, and this test types faster than that, so the typing times leave that work out. Since 0.9.7 it colors as you type; those times, with that work included, are in [docs/zed-comparison.md](docs/zed-comparison.md).
- **Idle**: with the cursor blinking in the editor, QStar draws 50 frames in 10 s and uses 274 ms of CPU: the blink, plus a burst of frames in the first 2 s after the typing stops. With nothing focused it draws 1 frame in 10 s.
- **Memory** is macOS's footprint (what Activity Monitor shows) of each app and every process it started, shared memory counted once, measured the same way for both apps from outside. VS Code 1.148.0 runs with a fresh, throwaway profile: no extensions, telemetry off. QStar's count includes the shell of its docked terminal. Language servers aren't counted for either app (neither starts one for Go without gopls installed).
- Numbers move a little between runs: in two runs on this Mac, the keystroke-frame median was 1.58 and 1.65 ms, QStar's memory 217 and 218 MB and VS Code's 1,330 and 1,096 MB. The table is one complete run.
- VS Code is compared only on memory and size here, because these frame times come from inside QStar. A later test watched the screen from outside, the same way for QStar, Zed and VS Code: see [docs/zed-comparison.md](docs/zed-comparison.md).

Run it yourself on a Mac (it stops only the processes it started, and doesn't touch your settings or extensions):

```sh
cargo build --release && script/bench.sh results.md
```

## One-click language setup

Press Run in any project. If the language isn't on your computer, QStar asks once, then downloads it from its publisher, checks it, and runs your code. Completions, errors and the debugger come with it. It all goes in QStar's own folder and needs no administrator password, except for the C tools on macOS and Linux, which come from the system. **Setup: Set Up Languages…** lists the languages, their size, and a button to remove each. How it works and what is still untested: [docs/language-setup.md](docs/language-setup.md).

## Development tool setup

On first launch, **Development tools** checks which commands are available on your PATH. Read the list, then choose **Install or update all** or continue to the welcome tour. To check again, open **Setup: Review Development Tools** in the command palette.

The button opens a local terminal in your home directory. It asks the package managers for their latest available versions of the named packages, including those already installed. Package channels can fix a major or minor version. This can change shared tools, download several GB, require administrator approval or affect other projects. The review does not start installations on its own. The editor and file operations work independently of external compilers.

| System | Main packages | Requirements |
|---|---|---|
| Windows | Python and WinLibs GCC/G++ | WinGet from Microsoft App Installer |
| macOS | Python and Apple Command Line Tools | Homebrew for formulae and casks, Apple installer for compilers |
| Linux | Python 3 and build-essential | APT and sudo on Ubuntu or Linux Mint |

Language utilities also use npm, Cargo, Go, RubyGems, .NET or pip where listed. Some tools have no managed package for the platform. Those appear as **Separate setup**. Operating system entries stay under OS management. Check terminal messages for missing managers, repository errors or a requested restart. Restart QStar and review again after any PATH changes. A command found on PATH does not guarantee that it is configured for your project.

The full command list lives in [tool_catalog.tsv](src/tool_catalog.tsv). A dot means the entry is omitted on that platform. A dash means separate setup. The catalogue does not install project dependencies, extensions, credentials or services.

## In pictures

Made from the running app by [`script/screenshots.sh`](script/screenshots.sh), which drives QStar through each scene and captures its window.

<p align="center"><img src="docs/img/type-hierarchy.webp" width="880" alt="Show Type Hierarchy: Subtypes on a C++ struct Shape lists Square and Circle with their files and lines, from clangd."><br><sub><b>Type hierarchy</b> from clangd: what extends <code>Shape</code>.</sub></p>

<p align="center"><img src="docs/img/change-peek.webp" width="880" alt="An inline peek under a changed line shows the old and new versions of the line, with Stage and Revert buttons."><br><sub><b>Changes inline</b>: click the bar beside a changed line to see what it was, and stage or revert just that change.</sub></p>

<p align="center"><img src="docs/img/terminal-find.webp" width="880" alt="Find in the terminal, with both matches of the word low highlighted in the program's output and 2 of 2 shown."><br><sub><b>Find in the terminal</b>, through the output and scrollback.</sub></p>

## What's inside

| Feature | How you use it |
| --- | --- |
| **Editor** with syntax highlighting for ~200 languages | Tree-sitter grammars for 35 common languages (with folding), plus Sublime grammars for everything else. Any text file opens and edits. |
| **Welcome tour** | On first launch a two-minute walkthrough shows every major feature with its shortcut (writing code, running and previewing, git and teamwork, finding your way), lets you pick a theme, accent, glass or solid window, code colors, font and size (each applies as you click), turns the AI assistant on and walks through getting and saving a key, and shows where every other setting lives. Steps slide in from the side they come from, with spring-driven progress (← → or Enter move between them; Reduce Motion is respected). Take it again any time: Help → *Welcome Tour*, or *Help: Welcome Tour* in the palette. |
| **Minimal code colors** | Settings → Theme → *Code colors* → **Minimal** (or *Toggle Minimal Code Colors* in the palette). Only comments, strings and constants get color; keywords, names, types and operators use the text color, so color points at what you scan for. Comments are lifted from the usual dim grey so they read as text. Works with every built-in theme and the Custom theme (hand-written JSON themes keep their own colors). |
| **Rainbow indent guides** | On by default. Each indent depth gets its own color. Toggle from the palette. |
| **File badges** | Small colored type tags (`RS`, `PY`, `TS`…) in the explorer, tabs and quick open, or classic file-icon artwork (Settings → File badges). |
| **Inspector** | `⌥⌘I`. File details (language, lines, size, indentation, git status), a clickable outline and the file's problems. |
| **Integrated terminal** | `⌘J`. A real terminal (Alacritty's emulator core) with 256-color and true color, selection, scrollback and multiple tabs. **Split Terminal** (`⌘\` in a terminal, the columns button in the panel, or the palette) opens a second shell beside the one in front, with a draggable divider. **Find** (`⌘F`; Linux and Windows `Ctrl+Shift+F`) searches the output and scrollback with every match highlighted, `Enter` / `⇧Enter` to step. ⌘-click (Ctrl-click) a web address to open it, or a `file:line:col` (also `file(line,col)` and Python tracebacks) to open the file there. |
| **Code Runner** | `⌘R` or `⌃⌥N`, or **Run** in the action bar. Runs the current file in the terminal (so programs can read input): about 80 languages by extension, scripts with a `#!` shebang, executables, and project files (Makefile, Dockerfile, package.json, Cargo.toml, go.mod, Package.swift, Gradle, Maven, mix, Deno, Gemfile, requirements.txt). HTML goes to Live Server, Markdown to the preview. A file that belongs to a project runs through the project's own build (CMake, Make, Cargo, Go, .NET, Maven, Gradle, npm, a Python environment). If a toolchain is missing, QStar offers to set it up, or shows the install command. Override any language in settings. |
| **Run tests** | `⌥⌘T` (Linux and Windows: `Ctrl+Alt+Shift+T`) runs the test at the cursor; **Run → Run Tests in File** runs every test in the file. `⌘.` inside a test offers both, and the breadcrumbs show a **Run test** button while the cursor is in one. Finds pytest and unittest tests, Rust `#[test]` functions (`cargo test`, module path included), Go `TestXxx` functions and Vitest, Jest or `node --test` cases, and runs them in the terminal from the right folder (the one with `pyproject.toml`, `Cargo.toml`, `package.json`…). On an SSH server or in a container they run there. |
| **Prettier** | `⇧⌥F`. Uses a project-local Prettier, then global, then `npx`. Native formatters for Rust, Python (ruff/black), Go, C/C++, Swift, Zig, Lua and more. Optional format-on-save. |
| **Live Server** | **Go Live** in the status bar (or `⌥L`, the title-bar button, right-click an HTML file → *Open with Live Server*, ⌘R on an HTML file, or `qstar --live page.html`). Serves the folder on port 5500 (next free port if taken), opens in the built-in browser or your default browser (Settings → Live Server). Saving HTML/JS reloads the page; saving CSS swaps stylesheets in place without a reload. The status bar shows **Port 5500** while running; click it to stop. |
| **Built-in browser** | `⇧⌘B`. Desktop, iPhone, Pixel and iPad views with the matching user agent and viewport, rotation, auto-fit scaling, and Web Inspector. |
| **HTTP client** (Thunder Client-style) | `⌥⌘H`. Method, URL, headers, JSON body and Bearer auth. Pretty-printed, highlighted responses with status, time and size, plus request history. |
| **Optional AI** | Off by default. Turn it on in the welcome tour, in Settings → Assistant, or from the palette (*AI: Set Up Assistant*) with your own key for **Claude**, **ChatGPT** or **Gemini**. Answers stream in a side panel (⌘I), and the open file is included as context unless you switch that off. The key stays in `settings.json` on this Mac (readable only by you, never synced), and nothing is sent until you ask. Links in answers open only if they're web or mail links. |
| **AI inline suggestions** | Off until you turn them on (Settings → Assistant, or *AI: Toggle Inline Suggestions*). With the assistant set up, grey code appears at the cursor when you pause; `Tab` accepts it, `Esc` dismisses it. Each pause sends the code around the cursor to the provider you chose. |
| **Code intelligence (LSP)** | Uses language servers already on your machine: rust-analyzer, pyright/basedpyright/pylsp, typescript-language-server, gopls, clangd and sourcekit-lsp (both ship with Xcode), html/css/json servers, lua, zig, bash, java, ruby, php, yaml, toml, kotlin, dart, svelte, C#, Haskell, Elixir. You get completions, hover docs, go to definition (`F12` / ⌘-click), live errors and warnings, and:<br>• **Find All References** (`⇧F12`): every use of the name under the cursor, across the project, in a list you can filter and jump from.<br>• **Rename Symbol** (`F2`): renames it everywhere the server finds it. Open tabs change in the editor (one undo puts a tab back, and nothing is saved for you); files that aren't open change on disk.<br>• **Quick Fix** (`⌘.` / `Ctrl+.`): the server's fixes and refactorings for the cursor, such as adding a missing import or `;`. Put the cursor on the squiggle.<br>• **Parameter hints**: typing `(` or `,` in a call shows the function's parameters, with the one you're typing in bold. `Esc` hides them; `⇧⌘Space` brings them back.<br>• **Go to Implementation** (`⌘F12`), **Go to Type Definition**, **Show Call Hierarchy** (`⇧⌥H`, the functions that call this one), **Show Outgoing Calls** (what this one calls), **Show Type Hierarchy: Supertypes / Subtypes** (what a class extends, and what extends it) and **Go to Symbol in Workspace** (`⌘T`; without a language server it searches the project's files itself).<br>• **Format Selection** (`⌘K ⌘F`), **inlay hints** (the types the server infers, at the end of the line) and highlights on the other uses of the name under the cursor, each with a switch in Settings.<br>• **Semantic highlighting**: names are colored by what the server says they are (parameter, type, macro, enum member…), on top of the syntax colors. Settings → Editor → *Semantic highlighting*.<br>• **Rename a file** in the Explorer and the server updates what refers to it.<br>• **Web addresses** in any file underline when you hold ⌘ (Ctrl) and open in your browser on click.<br>Rename, references, Quick Fix and parameter hints are also in **Edit** and in the editor's right-click menu. |
| **Problems panel** | `⇧⌘M`, or the error/warning counts in the status line. Click an entry to jump to it. Errors from the last Unreal build are listed too. |
| **Source control** | `⌃⇧G`. Changed files with status, click for a diff (syntax highlighted), stage/unstage per file or all, discard (with confirmation), commit (`⌘↩`, commits all when nothing is staged), pull, push, ahead/behind counts. |
| **Branches, history, stash** | The branch in the status bar or in Source Control opens a branch picker: pick one to switch (a remote branch is checked out tracking it), or type a new name to create it. **Git: Merge Branch into Current…**, **Git: View History** and **View File History** (a commit opens as a diff tab), **Git: Stash Changes…** (new files included), **Apply / Pop / Drop Stash…** and **Git: Fetch**, all in the command palette and as buttons in Source Control. Switching, merging and stashing wait until open files are saved. |
| **GitHub** | Through the GitHub CLI (`gh`), so QStar never handles a token. *GitHub: Pull Requests…* lists open pull requests: show one's changes in a diff tab, read its conversation, check out its branch or open it on GitHub. *GitHub: Issues…* lists and reads issues. *Create Pull Request…* (pushes the branch first) and *Create Issue…*. If `gh` is missing or signed out, QStar says what to run. |
| **Merge conflicts** | A merge (or rebase, cherry-pick, revert) that stops on conflicts lists the files under **Merge Conflicts** in Source Control, with a banner holding **Next Conflict** and **Abort**. Clicking a file opens it at its first conflict; `⌘.` there keeps the current change, the incoming one or both (one undo puts the conflict back). Stage each file when it's done; committing with an empty message uses git's merge message. |
| **Editing** | `⌘/` toggle comment · `⌥↑/↓` move line · `⇧⌥↑/↓` duplicate line · `⇧⌘K` delete line · `⌘D` select next occurrence · `⌥⌘↑/↓` add cursor · `⌘F` / `⌥⌘F` find and replace. Trim trailing whitespace and insert a final newline on save. |
| **Snippets** | Short words that become code: type `for`, `fn`, `class`… and pick the snippet from the completion list, then `Tab` through its fields. Built-in snippets for common languages, your own in VS Code's format (*Snippets: Configure User Snippets* opens the file for the current language), and snippets from language servers, including the imports they add. |
| **Emmet** | In HTML, JSX and CSS, abbreviations like `ul>li.item*3`, `a[href]` or `m10` expand from the completion list or with *Emmet: Expand Abbreviation*. |
| **Vim mode** | Off by default: Settings → Editor → *Vim mode*, or *Vim: Toggle Vim Mode*. Normal, Insert, Visual and Visual Line modes with motions, counts, operators and text objects, registers shared with the clipboard, `.` repeat, undo and redo, `/` and `?` search, and `:w`, `:q`, `:wq`, `:42`, `:s` and `:%s`. The caret is a block in Normal mode and the status bar shows the mode. |
| **Minimap and sticky scroll** | The minimap shows the whole file in miniature beside the editor; click or drag it to scroll. Sticky scroll keeps the lines that open the function, class or block you're in pinned at the top (up to four); click one to go there. Both on by default, with switches in Settings → Editor. |
| **Tabs** | A single click in the Explorer opens a **preview tab** (a dashed outline) that the next click reuses; editing it or double-clicking keeps it (Settings → *Preview tabs*). **Pin** a tab to keep it at the front; pins are remembered per folder. Right-click a tab: Close, Close Others, Close to the Right, Close Saved, Close All, Pin, Keep Open, Copy Path, Copy Relative Path, Reveal in Explorer, Split Right. The bulk closes leave unsaved and pinned tabs open. |
| **Explorer** | Drag a file or folder onto a folder to move it (a file row drops into its folder). Moving or renaming asks the language server first, so imports and `mod` lines follow (rust-analyzer, TypeScript and others that support it); open tabs follow too. |
| **Workflow** | Tabs restore per project · `⇧⌘T` reopens a closed tab · open files reload when changed on disk · drag files or folders onto the window · `⌘=` `⌘-` `⌘0` zoom · `⌘K Z` zen mode · `⌘K ⌘S` keyboard shortcuts. |
| **Your own shortcuts** | *Preferences: Keyboard Shortcuts (keybindings.json)* opens `keybindings.json` in the settings folder. Each entry gives a command (named as in the palette) a key, like `{ "key": "cmd-shift-d", "command": "Duplicate Line" }`; a `-` before the command takes a shortcut away, and `"when": "editor"` or `"terminal"` limits where it works. Saving applies it, and the palette shows the new keys. |
| **Interface size** | Settings → Typography → *Interface size* (17 by default), or *View: Increase / Decrease / Reset Interface Size*, makes menus, panels and buttons bigger or smaller as you change it. |
| **Language** | Settings → Typography → *Language*: English, Español, Français, Deutsch, Português (Brasil), 日本語, 简体中文 or हिन्दी, or the computer's language. Menus, the command palette, Settings and the welcome tour change at once, and the palette still finds commands by their English names. The translations are machine-made and haven't been checked by native speakers yet; corrections are welcome in `locales/`. |
| **Accessibility** | VoiceOver, Narrator and Orca hear every button, tab, file, palette row and status item by name, with shortcuts read out in words, and can open the menu behind any menu button. Reduced motion follows the system setting. |
| **Tasks** | `⌥⌘R` runs project tasks: npm/yarn/pnpm/bun scripts, Cargo, Go, Swift, Make, just, Deno, pytest, docker compose, and UnrealBuildTool for each target of an Unreal project. |
| **Go to symbol** | `⇧⌘O`, or `@` in the palette. Works instantly with or without a language server. |
| **Breadcrumbs** | Above the editor: the file's folders, its name and the class and function around the cursor. A folder opens Go to File inside it; the name or a symbol opens Go to Symbol. Turn them off in Settings → Editor. |
| **Markdown preview** | `⇧⌘V`. Live side-by-side preview. |
| **Open anything** | `⌘O` opens files or folders. Finder double-click, "Open With", dropping on the Dock icon, dragging onto the window and `open -a QStar <files>` all work. Built-in viewers for PDF, SVG, images (including HEIC/TIFF), audio and video (streamed), fonts (specimen page), Jupyter notebooks, CSV/TSV tables, Word/RTF/Pages documents, Word, Excel, PowerPoint and OpenDocument files (QStar's own readers, on every system; older formats through LibreOffice when it's installed) and archives (zip/tar/7z listing). Text in UTF-8, UTF-8 BOM and UTF-16 decodes automatically; anything else opens in a hex viewer with *Open as Text* and *Open with Default App*. |
| **Performance** | A keystroke's whole frame takes 1.65 ms (median) in a 12,000-line file with a language server running, on an Apple M4 ([how it's measured](#measured-performance)). Tabs you haven't looked at for 5 minutes go to sleep: the editor is dropped and reopened at the same cursor position when you return (Settings → Sleep inactive tabs). Rendering is GPU-accelerated through Metal, DirectX or Vulkan. |
| **Multiple windows** | `⇧⌘N` (File → New Window) opens another window with its own workspace, terminals and language servers, starting on the welcome page with **Open Folder…** / **Open File…**. Recent folders, tabs and bookmarks are shared across windows. Files opened from Finder or the terminal go to the window you used last; a folder gets a new window unless that window is empty (and a folder that's already open brings its window forward). Every window comes back at launch, with its folder, tabs and position. |
| **Multi-folder workspaces** | *Workspace: Add Folder to Workspace…* puts more folders beside the open one, each as its own section in the explorer. Go to File and Find in Files cover all of them, and language servers see them too. The first folder stays the one for git, the terminal and tasks. Remove one from its section's menu; the list is remembered per folder. |
| **Notebooks** | Python notebooks (`.ipynb`) run in their tab: **Run All**, **Run** on each code cell, Interrupt, Restart and Clear Outputs. Each notebook has its own Python (the project's virtual environment when it has one) that keeps variables between cells; printed text, values, matplotlib figures and errors are saved into the notebook in the standard format. |
| **Split editor** | `⌘\` puts the current tab on the other side (with one tab, the right side opens empty and the next file goes there). Drag tabs between sides or along a tab bar to reorder. `⌘1` / `⌘2` focus a side, `⌃Tab` cycles the focused side's tabs, and closing a side's last tab closes the split. |
| **Debugger** | `F5` debugs the current file: **Python** (debugpy), **JavaScript/TypeScript** (js-debug) and **Rust, C, C++** (lldb-dap from the Xcode tools; Rust builds with Cargo first and shows `Vec`, `String`, `Option`… as values), **Go** (Delve), **Java** (Eclipse's language server with Microsoft's java-debug; Maven, Gradle or loose files; the language server needs a JDK 25 or newer installed) and **C#** (netcoredbg, after `dotnet build`). Click left of a line number or press `F9` for a breakpoint. `F10` step over, `F11` step into, `⇧F11` step out, `F5` continue, `F6` pause, `⇧F5` stop, `⇧⌘F5` restart. The **Debug** panel shows the call stack, breakpoints, variables (expandable) and a debug console that evaluates expressions in the selected frame. Breakpoints follow your edits and are remembered. If an adapter is missing, the panel offers to install it into QStar's own folder. *Debug: Attach to Process…* attaches LLDB to a running program; stopping detaches and leaves it running. |
| **Unreal Engine C++** | Open a folder with a `.uproject`: QStar finds its engine and offers to set up code completion (clangd with the compile database Unreal's build tool writes, so `UCLASS`, `UPROPERTY`, `GENERATED_BODY` and engine headers resolve). Unreal's macros and types get colors of their own, in every theme, plus an *Unreal* theme. Build, clean, generate project files and launch the editor from the palette, with build errors in Problems; attach the debugger to a running editor or game, or launch the editor under it. See [Unreal Engine](#unreal-engine). |
| **Inline git changes** | Click a change marker in the gutter (or `⌥F5` / `⇧⌥F5` for the next / previous change) to see what the last commit had there, with **Revert** to put it back (one undo step) or **Stage** to stage just that change, keeping the rest of the file unstaged. |
| **Unsaved changes** | Quitting, or closing a window, with unsaved files asks first: **Save All**, **Don't Save** or **Cancel** (Esc). |
| **Updates** | QStar looks for a new release 10 seconds after launch and every 6 hours. When there is one, QStar installs it in the background and offers **Restart** (the next launch uses it either way); with Settings → Updates → *Install updates automatically* off, a notice and the status bar offer **Update** instead. Either way a Homebrew install updates through `brew upgrade`, any other copy downloads the release and checks its SHA-256 before replacing itself (on Windows, QStar.exe is swapped for the release's after its checksum and version are checked). **Restart** reopens your windows as they were (it waits while files have unsaved changes). QStar → Check for Updates… checks now; Settings → Updates turns automatic checks off. |
| **Settings Sync** | Settings → Sync. Settings and custom themes follow you to your other computers through iCloud Drive or any folder they keep in sync (Dropbox, OneDrive, Google Drive, Nextcloud, Syncthing): *Choose…* in Settings, or *Settings Sync: Choose Sync Folder…*. Works on macOS, Windows and Linux. API keys stay on each computer. |
| **`qstar` terminal command** | QStar menu → *Install 'qstar' Command in PATH* (or the palette). Then `qstar .` opens the current folder, `qstar file.py:12:5` opens at a line and column, `qstar -n` opens a new window, `qstar notes.md` opens a tab for a file that doesn't exist yet, `qstar --help` lists everything. Installs to `/usr/local/bin` (macOS asks for your password), or on Windows as `qstar.cmd` in your WindowsApps folder (already on PATH), and never overwrites someone else's `qstar`. |
| **Command palette / quick open** | `⌘P` for files (fuzzy), `>` for commands, `@` for symbols, `:` to go to a line, and `name:line` (like `cart.py:42`) to open a file at a line. `⇧⌘P` opens directly into commands. |
| **Find in files** | `⇧⌘F`. Respects `.gitignore`. |
| **Themes & customization** | 23 built-in themes (Orion, Nebula, Aurora, Midnight, Supernova, Andromeda, Event Horizon, Quasar, Mars, Saturn, Neptune, Pulsar, Titan, Galaxy, Comet, Unreal, Lunar, Polaris, Quasar Light, Cosmic Latte, Solstice, High Contrast Dark and High Contrast Light; the two Quasar themes are black and white, like the icon, and the high-contrast ones meet WCAG AAA and stay opaque under glass), a **Custom theme** editor with color pickers for every UI and syntax color, drop-in JSON themes, accent colors, Glass/Solid window with Clear/Frosted/Tinted strength, fonts and sizes. All in Settings (gear in the title bar, or `⌘,`), applied instantly. |
| **Your own extensions** | Write tools in any language (Python, Node, shell, Rust…) and they appear in the palette, on keys, and on save/open. *Extensions: Create New Extension…* scaffolds a working one; *Install from Git URL…* adds someone else's. See [Extensions](#extensions-make-your-own-tools). |
| **Remote SSH** | *Remote-SSH: Connect to Host…* picks a host from `~/.ssh/config` (or `user@host:port`) and a folder. The folder is mirrored locally so editing, search, git and language servers run at full speed; every save uploads immediately, and terminals and **Run** execute on the server. One shared SSH connection, so you sign in once. A save that can't be uploaded is kept and sent before anything is pulled from the server. Renaming, new files and folders, and **Move to Trash** in the file list happen on the server too; a deleted file goes to the server's Trash (`~/.local/share/Trash`), where it can be restored. |
| **Dev Containers** | Projects with `.devcontainer/devcontainer.json` offer **Reopen in Container**. QStar builds or pulls the image, starts the container with your folder mounted, forwards ports, runs `postCreateCommand` / `postStartCommand`, and terminals and **Run** then execute inside it. Rebuild and Stop from the palette. |
| **Live Share** | *Live Share: Share This Folder* copies an invite link (`qstar://ip:port/token`); others run *Live Share: Join Session…* and edit the same files with you in real time. Edits merge conflict-free with CRDTs (Yjs). |
| **Built-in extensions** | Native versions of the most popular VS Code extensions, each switchable in Settings → Extensions (see below). |
| **Word wrap** | One click on **Wrap** in the status bar, `⌥Z`, or the Settings switch. |

## Built-in extensions

These are part of the editor, not plugins, so they start instantly and never need updating. `qstar --selftest-ext` drives every one of them through real editors and prints PASS/FAIL.

| Extension | What it does |
| --- | --- |
| **Error Lens** | Each line's most serious error or warning is shown at the end of that line, tinted by severity. |
| **Git blame** (GitLens-style) | Rest the cursor on a line to see who last changed it, when, and the commit message. Unsaved edits are accounted for; your own lines say "You". |
| **Git gutter** | Added (green), modified (blue) and deleted (red) lines against the last commit, in the gutter and on the scrollbar. Refreshes after commits and checkouts. |
| **TODO Highlight + TODO Tree** | `TODO`, `FIXME`, `BUG`, `HACK`, `NOTE` (and `FIX:` / `XXX:`) in comments are highlighted and marked on the scrollbar. The **TODOs** panel (next to Problems) lists every one in the project; click to jump. |
| **Color Highlight** | `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, `hsl()` and `hsla()` are painted in their own color, with readable text on top. |
| **Bracket pair colors** | `()`, `[]` and `{}` are colored by depth; strings and comments are skipped; unmatched brackets turn red. |
| **Auto Rename Tag** | Edit an HTML/XML/JSX/Vue/Svelte tag name and its partner follows as you type, including deleting the whole name and retyping it. One undo reverts both. |
| **Auto Close Tag** | Typing `>` inserts the closing tag (not for void elements, generics like `Array<string>`, or tags already closed). In HTML/XML, typing `</` completes the innermost open tag. |
| **Path IntelliSense** | Inside a string starting with `./`, `../`, `~/` or `/`, completions list the files and folders there. In `import`s, `.js`/`.ts` extensions are dropped. |
| **Bookmarks** | `⌥⌘K` toggles a bookmark, `⌥⌘L` / `⌥⌘J` jump to the next / previous one. They show in the gutter, on the scrollbar and in the Inspector, follow your edits, and are remembered per file. |
| **EditorConfig** | `.editorconfig` files set indentation (`indent_style`, `indent_size`, `tab_width`), `trim_trailing_whitespace` and `insert_final_newline`, with full glob support. |
| **Text tools** | From the palette: sort lines (natural order), reverse lines, remove duplicate lines, and convert to UPPERCASE, lowercase, Title Case, camelCase, PascalCase, snake_case, kebab-case or CONSTANT_CASE. |

## Extensions (make your own tools)

An extension is a folder in `~/Library/Application Support/qstar/extensions/` with an `extension.json`:

```json
{
  "name": "word-count",
  "display_name": "Word Count",
  "version": "0.1.0",
  "description": "Counts words in the file or selection",
  "commands": [
    { "id": "count", "title": "Word Count: Count Words", "run": "python3 main.py", "key": "cmd-alt-w" }
  ],
  "hooks": { "on_save": "python3 main.py --save", "on_open": null },
  "languages": []
}
```

`run` is a shell line, run in the extension's folder, so a tool can be written in anything. QStar sends a JSON request on stdin:

```json
{ "event": "command", "command": "count", "root": "/path/to/project", "file": "/path/to/file.py",
  "language": "python", "text": "…whole file…", "selection": { "start": 10, "end": 42, "text": "…" },
  "line": 3, "column": 5 }
```

and reads actions from stdout:

```json
{ "actions": [
  { "type": "replace_selection", "text": "…" },
  { "type": "notify", "message": "142 words", "level": "info" }
] }
```

| Action | Does |
| --- | --- |
| `replace_selection` `{text}` | Replaces the selection (inserts at the cursor if nothing is selected) |
| `insert` `{text}` | Inserts at the cursor |
| `replace_document` `{text}` | Replaces the whole file |
| `notify` `{message, level?, title?}` | Notification; level `info`, `success`, `warning` or `error` |
| `open_file` `{path, line?}` | Opens a file (relative to the project) |
| `show_output` `{text, language?}` | Opens the text in a new tab |
| `run_in_terminal` `{command}` | Runs a command in a new terminal |
| `open_url` `{url, external?}` | Opens the built-in browser (or your default browser) |
| `copy` `{text}` | Copies to the clipboard |

Printing plain text instead of JSON shows it as a notification, so `echo "hello"` is already a working tool. Edits are skipped if the file changed while the tool ran. Commands time out after 30 seconds. Hooks (`on_save`, `on_open`) run quietly; their errors go to the log. `languages` limits hooks to some languages.

Palette commands: **Create New Extension…** (a working starter you can edit), **Install from Git URL…**, **Run Extension Command…**, **Enable / Disable…**, **Uninstall…** (to the Trash), **Reload** (after editing `extension.json`), **Open Extensions Folder**.

Extensions run with your permissions, like any program you install: only install ones you trust.

## Unreal Engine

QStar is enough to write, build and debug the C++ of an Unreal Engine 5 project; you don't need to work in Xcode or Visual Studio. Unreal still compiles with their compilers: Xcode on the Mac, Visual Studio's C++ build tools on Windows.

**Opening a project.** Open the folder that holds `YourGame.uproject`. QStar reads its `EngineAssociation`:
- A version like `5.8` means an Epic Games Launcher install: wherever `LauncherInstalled.dat` says, or `UE_5.8` in `/Users/Shared/Epic Games` or `C:\Program Files\Epic Games`.
- An id means a source build, registered in `~/Library/Application Support/Epic/UnrealEngine/Install.ini` (Mac) or in the registry under `HKCU\Software\Epic Games\Unreal Engine\Builds` (Windows).
- With no association, QStar uses the engine the project sits in, else the only one installed. If there are several, it asks.

**Code completion.** Click **Set Up** on the notice, or run *Unreal: Set Up Code Completion*. UnrealBuildTool runs Unreal's header tool and writes its compile database. QStar then writes its own copy, `Intermediate/QStar/compile_commands.json`, with every file's flags written out, so later builds and Cleans don't break it. Nothing is added to your sources or the project's root. clangd then restarts with that database. It indexes in the background with half your cores, and the first pass over the engine headers takes a while (the index is kept on disk). It never adds `#include`s by itself. Headers in the project and the engine open as C++. Set it up again after you add a module or change a `*.Build.cs`.

**Syntax colors.** In C++ files, Unreal's names get colors of their own, in every built-in theme and the Custom theme:
- Reflection macros (`UCLASS`, `USTRUCT`, `UENUM`, `UINTERFACE`, `UPROPERTY`, `UFUNCTION`, `UMETA`, `UPARAM`, `GENERATED_BODY`) are bold, in the theme's accent color for tags.
- Their specifiers (`BlueprintReadWrite`, `EditAnywhere`, `Category`, `meta = (...)`) are quieter than the macro. Strings in them keep the string color.
- Engine macros (`UE_LOG`, `TEXT`, `check`, `ensure`, `verify`, `DECLARE_*_DELEGATE*`, `FORCEINLINE`, `UE_DEPRECATED`, `YOURGAME_API`) get a color between the tag color and the text.
- Unreal's type names (`AActor`, `UObject`, `FVector`, `TArray`, `EAxis`, `IInterface`, `SWidget`) and `int32`, `uint8` and the like are colored as types.

The built-in **Unreal** theme (Settings → Theme) is a dark theme made for this: orange macros, teal types and grey-blue specifiers. With Minimal code colors these use the text color like other names. Hand-written JSON themes fall back to their `keyword`, `function` and `attribute` colors, or can set `keyword.reflection`, `function.macro` and `attribute.specifier`.

**Building.** These commands run in the terminal:

| Command | What it runs |
| --- | --- |
| *Unreal: Build Editor* | UnrealBuildTool for `<Name>Editor`, Development, this platform (`Build.sh` / `Build.bat` from the engine) |
| *Unreal: Build Game* | the same for the game target |
| *Unreal: Clean Editor Build* | the editor target with `-Clean` |
| *Unreal: Generate Project Files* | an Xcode workspace or Visual Studio solution, if you still want one |
| *Unreal: Launch Editor* | `UnrealEditor YourGame.uproject`, with its log in the terminal |

Run Task (`⌥⌘R`) also lists Build and Clean for every target in `Source/*.Target.cs`. Every build QStar starts logs to `Intermediate/QStar/Build.log`. Errors and warnings from it go to Problems: clang, MSVC and Unreal Header Tool messages, each clickable. A notice says when the build succeeds or fails.

**Debugging.** These use lldb-dap, and Unreal's LLDB formatters for `FString`, `TArray` and others load automatically:
- *Debug: Attach to Unreal Editor or Game…* lists the running editors (yours first) and game builds, and leaves out Unreal's helper processes.
- *Unreal: Launch Editor with Debugger* starts the editor under the debugger.

Breakpoints you set in your sources bind once your module loads. Stopping an attached session detaches and leaves the editor running. With a debugger attached, Unreal breaks in by itself at failed `ensure`s and a few other checks (on the Mac, for example, once while its Python plugin starts); press `F5` to go on. Development builds are optimized, so some locals can show as unavailable.

`qstar --selftest-unreal` drives all of this against the installed engine: it writes a small C++ project to a temporary folder, sets up completion, builds it with errors and without, attaches to a running editor and stops at a breakpoint, and launches the editor under the debugger. Then it runs Launch Editor, Generate Project Files, Build Game and Clean, and checks that completion still works after the Clean.

**Windows.** The same commands use `Build.bat` and `UnrealEditor.exe`, and engines are found through the launcher's list and the registry. Attaching needs lldb-dap from LLVM on your `PATH`. The compile database is generated with clang, so it needs Unreal's supported clang installed. The Windows side is covered by unit tests but hasn't been run on a Windows PC yet.

## Remote SSH, Dev Containers and Live Share

**Remote SSH.** The server needs `sh` and `tar` (`rsync` is used when available). QStar connects with your SSH keys and agent. If the server needs a password or passphrase, the error notification has **Sign In in Terminal**: sign in once there, and QStar reuses that connection (ControlMaster) for 30 minutes after it's last used. Windows' OpenSSH can't share a connection, so there each step connects on its own with your key, and **Sign In in Terminal** adds your SSH key to the server instead (making one if you have none); you type the password that one time. The status bar shows `SSH: host`; click it for New Terminal, Pull, Push All and Disconnect. Large generated folders (`node_modules`, `target`, `.venv`…) aren't mirrored; change the list with `"remote_exclude"` in settings.json. Renames, new files and deletes in the file list are done on the server as well (a delete moves the item to the server's freedesktop Trash, `~/.local/share/Trash`, with a `.trashinfo` recording where it was); if that fails you get a notification, and the next pull brings the folder back in line with the server.

**Dev Containers.** Needs Docker Desktop, OrbStack or Colima. Supported `devcontainer.json` fields: `image`, `build` (`dockerfile`, `context`, `args`, `target`), `workspaceFolder`, `forwardPorts`, `postCreateCommand`, `postStartCommand`, `remoteUser` / `containerUser`, `containerEnv`, `mounts`, `runArgs`, `privileged`, `capAdd`, and the `${localWorkspaceFolder}`-style variables. Docker Compose configs and Dev Container *Features* aren't supported yet. The config comes with the project, so when it asks for more than a plain container (privileged mode, extra capabilities, mounts, `runArgs`, lifecycle commands, values copied from your Mac's environment with `${localEnv:…}`, or build files from outside the project) QStar lists those and waits for **Start Container**. Containers are named `qstar-<project>-<hash>` and kept between sessions; **Rebuild Container** recreates it.

**Live Share.** Works on the same network (or across a VPN such as Tailscale). Traffic is encrypted and authenticated with a key derived from the invite link (ChaCha20-Poly1305), and the link itself never crosses the network, so treat the link like a password. Text files are shared; guests see the host's project tree (and can open, edit and save only those files), and each file syncs when opened. A guest's save asks the host to write the file. A guest's copy of the host's files runs nothing on its own: no language servers, git, gutter or blame (a Rust language server would build the host's `build.rs`), and no `.git` folder is accepted from a host. Set your display name with `"collab_name"` in settings.json.

## Keyboard

On Windows and Linux, `⌘` is Ctrl and `⌥` is Alt (QStar's own labels say so there). In the terminal, Ctrl keys go to the shell; copy and paste with Ctrl+Shift+C / Ctrl+V, or Ctrl+C while text is selected.

| | |
|---|---|
| `⌘O` open folder · `⇧⌘O` open file · `⌘N` new file · `⇧⌘N` new window | `⌘S` save · `⌥⌘S` save all · `⌘W` close tab |
| `⌘P` go to file · `⇧⌘P` commands · `⌃G` go to line | `⌘B` sidebar · `⇧⌘E` explorer · `⇧⌘F` search |
| `⌘J` terminal · `⌃⇧\`` new terminal | `⌘R` run file · `⌥L` Live Server · `⇧⌥F` format |
| `⇧⌘B` browser · `⌥⌘H` HTTP client · `⌘I` AI (when enabled) | `⌃Tab` / `⌃⇧Tab` switch tabs · `⌥Z` word wrap · `⌘,` settings |
| `⌥⌘K` toggle bookmark · `⌥⌘L` / `⌥⌘J` next / previous bookmark | `⌥⌘I` inspector · `⇧⌘M` problems |
| `⌘\` split editor · `⌘1` / `⌘2` focus left / right · `⌘K ⌘\` close split | `⌥F5` / `⇧⌥F5` next / previous git change |
| `F5` debug / continue · `F9` breakpoint · `F10` / `F11` / `⇧F11` step | `F6` pause · `⇧F5` stop · `⇧⌘F5` restart |
| `F12` definition · `⌘F12` implementation · `⇧F12` references · `F2` rename | `⌘T` symbol in workspace · `⇧⌥H` call hierarchy · `⌘K ⌘F` format selection |
| `⌘.` quick fix · `Tab` accept an AI suggestion | `⌘\` in a terminal: split terminal · `⌘F` in a terminal: find |

Change any of these in `keybindings.json` (see *Your own shortcuts* above).

## Settings

`⌘,` opens the Settings tab. Everything else lives in `~/Library/Application Support/qstar/settings.json` (*Edit settings.json* in Settings). Saving that file applies it too. The file is created with permissions `600`, since it can hold API keys.

```jsonc
{
  "theme": "Orion",                // any built-in, "Custom", or a theme from the themes folder
  "glass": true,                   // translucent, blurred window chrome
  "glass_strength": "frosted",     // "clear" | "frosted" | "tinted"
  "custom_theme": { "dark": true, "background": "#0e0f13", "accent": "#8ab4ff", "...": "..." },
  "accent": "",                    // "" = theme accent, or a hex like "#4fd8b8"
  "editor_font": "JetBrains Mono",
  "font_size": 14.0,
  "terminal_font_size": 14.0,
  "ui_size": 17.0,                 // menus, panels and buttons
  "language": "system",            // or "en", "es", "fr", "de", "pt-BR", "ja", "zh-CN", "hi"
  "line_numbers": true,
  "file_icons": "tags",            // "tags" | "icons"
  "tab_size": 4,                   // default; each file's own indentation is detected
  "soft_wrap": false,
  "vim_mode": false,
  "minimap": true,
  "sticky_scroll": true,
  "format_on_save": false,
  "auto_save": false,
  "sleep_inactive_tabs": true,
  "sleep_after_minutes": 5.0,
  "rainbow_indent": true,
  "breadcrumbs": true,       // the file's folders and the function you're in, above the editor
  "live_server_port": 5500,
  "live_server_browser": "built-in", // or "external"
  "extensions": {                  // all on by default
    "error_lens": true, "git_blame": true, "git_gutter": true,
    "todo_highlight": true, "color_highlight": true, "bracket_colors": true,
    "auto_rename_tag": true, "auto_close_tag": true,
    "path_intellisense": true, "editorconfig": true,
    "snippets": true, "emmet": true, "inlay_hints": true, "symbol_highlight": true
  },
  "sync": false,                   // share settings and themes through iCloud Drive or a synced folder
  "check_for_updates": true,       // look for new releases shortly after launch and every 6 hours
  "auto_update": true,             // install them right away, in the background
  "disabled_user_extensions": [],  // your extensions that are installed but off
  "remote_exclude": ["node_modules", "target", ".venv", "venv", "__pycache__", ".next", "dist", "build", ".cache"],
  "collab_name": "",               // name shown in Live Share (defaults to your login name)
  "runner_clear_before_run": true,
  "runner_save_before_run": true,
  "runner_executor_map": { "py": "uv run $file" },   // $file $dir $fileName $fileNameWithoutExt
  "ai": {
    "enabled": false,
    "inline_suggestions": false,   // grey suggestions as you type; Tab accepts
    "provider": "anthropic",       // "openai" | "gemini"
    "anthropic": { "api_key": "", "model": "claude-opus-5-5" },
    "openai":    { "api_key": "", "model": "gpt-5" },
    "gemini":    { "api_key": "", "model": "gemini-2.5-pro" }
  }
}
```

## Custom themes

Pick **Custom** in Settings and set any color, or click *Start from …* to copy the current theme and tweak it. To share or hand-write themes, put a GPUI Kit theme-set `.json` in `~/Library/Application Support/qstar/themes/` (*Open themes folder* in Settings). It shows up in the gallery.

## Install

QStar runs on **macOS 12 Monterey or later**, natively on both **Apple silicon and Intel** Macs (the app is universal), on **Windows 10 (1809 or later) and Windows 11**, 64-bit, and on **Linux Mint 21 or later and Ubuntu 22.04 or later**, 64-bit (x86_64).

With [Homebrew](https://brew.sh):

```bash
brew tap sathwik-e/qstar https://github.com/sathwik-e/qstar
```

Homebrew 7 only loads casks from taps you have trusted, so allow this one cask:

```bash
brew trust --cask sathwik-e/qstar/qstar
```

```bash
brew install --cask qstar
```

If you installed QStar before its repository was renamed from `ide` to `qstar`, updates stop with "Refusing to load cask … from untrusted tap": Homebrew trusted the old address. Run the same `brew trust` line once, then `brew upgrade --cask qstar`.

That installs QStar.app and the `qstar` terminal command. QStar offers new versions itself (see Updates above); `brew upgrade --cask qstar` also works. Releases are built and tested by GitHub Actions when a `v*` tag is pushed (`.github/workflows/release.yml`); `script/publish-release.sh vX.Y.Z` then publishes them and updates `Casks/qstar.rb`.

Or download `QStar-<version>-macos-universal.zip` from [Releases](https://github.com/sathwik-e/qstar/releases). Read the next section first: macOS will block it.

### Windows

Download `QStar-<version>-windows-x64-setup.exe` from [Releases](https://github.com/sathwik-e/qstar/releases) and run it. It installs QStar for your user account (no administrator prompt) into `%LOCALAPPDATA%\Programs\QStar`, adds it to the Start Menu, installs the `qstar` command, and adds **Open with QStar** to the right-click menu of files and folders (a checkbox; a desktop shortcut is another). QStar updates itself there. Uninstall it from **Settings → Apps** like any other app; your settings stay in `%APPDATA%\qstar`. Running Setup again repairs or upgrades it, and closes a running QStar first. If you'd rather not install anything, `QStar-<version>-windows-x64.zip` holds the same `QStar.exe`: put it in a folder you can write to and run it.

QStar.exe isn't code-signed (that needs a paid certificate), so the first time you open it Windows SmartScreen says "Windows protected your PC". Click **More info → Run anyway**. Compare the download with its `.sha256` first if you like: `Get-FileHash QStar-*-setup.exe`.

On Windows, the terminal is Windows PowerShell; Run uses Windows commands (`python`, `gcc`, `.exe` outputs) and offers `winget install …` for missing tools; Settings Sync goes through iCloud for Windows' iCloud Drive folder. Double-clicking a file or using **Open with** sends it to the QStar that's already open.

### Linux

One command installs QStar, and running it again updates it:

```bash
wget -4 -qO- https://raw.githubusercontent.com/sathwik-e/qstar/main/script/install.sh | bash
```

It downloads the latest `QStar-<version>-linux-x64.tar.gz` from [Releases](https://github.com/sathwik-e/qstar/releases), checks it against its `.sha256`, puts QStar in `~/.local/share/qstar`, adds it to the app menu (**Programming → QStar**, and **Open With** for text files) and adds the `qstar` command in `~/.local/bin`. Nothing goes outside your home folder, so it needs no password, unless a system library QStar uses (GTK and WebKitGTK, which Linux Mint mostly has already) is missing: then it installs that with `sudo apt`. QStar updates itself after that. To remove it (your settings in `~/.config/qstar` stay):

```bash
wget -4 -qO- https://raw.githubusercontent.com/sathwik-e/qstar/main/script/install.sh | bash -s -- --uninstall
```

On Linux, the terminal is your login shell (bash on Linux Mint), Run offers `sudo apt install …` for missing tools, opening files from the file manager or the `qstar` command sends them to the QStar that's already open, and **Show in Files** selects a file in Nemo (or your file manager). Settings Sync isn't available on Linux: it goes through iCloud Drive. Every release is installed with this script and started in Linux Mint 21.3 and 22.3 before it's published.

## Not notarized

**QStar is not notarized by Apple, and there are no plans to notarize it.** Notarization needs a paid Apple Developer ID. QStar is signed *ad hoc* instead: the signature proves the app hasn't changed since it was built, but not who built it. So macOS's Gatekeeper treats QStar as software from an unidentified developer. Here is what that means for each way of getting it:

| How you got QStar | What happens |
| --- | --- |
| **Homebrew** | Opens normally. The cask removes macOS's quarantine flag after installing, which is the cask trusting the download for you. Homebrew has already checked the zip against the SHA-256 in `Casks/qstar.rb`, and `brew install` prints a note saying this. |
| **Zip from Releases** | macOS refuses to open it ("Apple could not verify 'QStar' is free of malware…"). Move QStar.app to Applications, try to open it once, then go to **System Settings → Privacy & Security** and click **Open Anyway**. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/QStar.app`. (On macOS 15 and later, right-click → Open no longer gets past this.) |
| **QStar's own updates** | No prompt. QStar downloads the release itself, checks its SHA-256 against the release's `.sha256` file and runs `codesign --verify` before it replaces anything. |
| **Built from source** | No prompt: macOS doesn't quarantine apps you build yourself. |

If you'd rather not take a built app on trust, compare the zip with its `.sha256` on the release (`shasum -a 256 QStar-*.zip`), or [build QStar yourself](#build).

## Security

What QStar does to keep a folder, a web page or a file you open from running code on your Mac:

- **Git settings that come with a folder don't run.** A `.git/config` inside a downloaded archive can name programs (an fsmonitor hook, hooks, filter drivers, an external diff, textconv, a transport). QStar's own background git (status, diffs, the gutter, blame) switches those off, so opening a folder never runs them. Filters a repository defines for itself (git-crypt, nbstripout…) are held back until you click **Allow for This Repository** in the Git panel, which lists them; changed settings are held back again. Git commands you start yourself (stage, commit, discard) behave like git in Terminal, including the repository's own filters and hooks, and every path is a file name, never a pattern (discarding a file named `*` discards only that file).
- **Links open only if they're web or mail links**, in AI answers, the Markdown preview and the browser's *Open in default browser*. A `file://` link or another app's URL could launch a program.
- **Live Server** answers only this Mac (`localhost` / `127.0.0.1`, and a web page that rebinds its own domain to your Mac is refused), serves only files inside the open folder, and doesn't follow links that lead out of it.
- **The document viewer runs no scripts.** PDFs, notebooks, Word files and the rest are shown with scripts and network access blocked, and *Open with default app* only opens document types the viewer shows.
- **Tools found by walking up from a file** (a project's own Prettier, a `Cargo.toml` to debug) are used only if they belong to you, never one another user left in `/tmp` or `/Users/Shared`.
- **Run (⌘R)** quotes every file and folder name it puts in a command, whatever the name contains.
- **Secrets stay on this Mac.** API keys live in `settings.json` (readable only by you), Settings Sync never sends them (or anything named like a key, token, secret or password), and the HTTP client's history keeps no credential headers.

**Limits.** Opening a folder still starts its language server, and some of them run project code by design (rust-analyzer runs build scripts, a TypeScript server can load the project's own TypeScript). Formatting, Run and Debug run the project's tools and code. QStar has no restricted mode for untrusted folders yet, so open folders you trust. Extensions run with your permissions, like any program you install.

## Compatibility

Files QStar writes keep working in later versions. That covers:

- **`settings.json`**: every key keeps its name and meaning. If a value can't be read (a typo, say), only that value goes back to its default: the rest of the file, API keys included, is kept, and the original is saved next to it as `settings.json.unreadable-<time>` before anything overwrites it. The same goes for `session.json` (recent folders, tabs, bookmarks, breakpoints, windows).
- **Older and newer QStar side by side**: settings an older version doesn't know are kept when it saves, so Settings Sync between Macs on different versions doesn't wipe them.
- **Extensions**: `extension.json` and the stdin/stdout protocol (every request field and action type). An extension that asks for an action this version doesn't have gets that one action skipped, not its whole reply.
- **Themes**: JSON theme files, and the names of the built-in themes (a renamed theme keeps answering to its old name).

`compat/<version>/` holds sample files in each release's formats, with values changed from the defaults so a setting that silently resets can't pass, and `cargo test` (run by CI on every push, and before every release) loads all of them, writes them back out and fails if any key or value was lost. A folder is never edited once its release ships. When a release adds or changes anything in these files, add a folder for it:

```bash
QSTAR_COMPAT_OUT=compat/v0.7.0 cargo test write_compat_fixtures -- --ignored
```

## Build

Requires Rust (stable) and Xcode command-line tools on macOS. On Windows: Rust (stable, MSVC) with Visual Studio's C++ build tools and the Windows SDK; build there, since GPUI compiles its DirectX shaders with the SDK's `fxc.exe` (cross-compiling from a Mac doesn't work). `.github/workflows/windows.yml` builds, tests and packages the Windows zip and Setup (Inno Setup, `script/windows/qstar.iss`), then installs, starts and uninstalls the Setup; every release runs it. On Linux (Ubuntu 22.04 or Linux Mint 21 and later): Rust (stable) and `sudo apt install build-essential pkg-config cmake clang libwebkit2gtk-4.1-dev libgtk-3-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libfontconfig1-dev libfreetype6-dev libvulkan-dev libssl-dev libzstd-dev libasound2-dev`; `.github/workflows/linux.yml` builds the tarball, installs it with `script/install.sh` and starts it in Linux Mint.

```bash
cargo run --release -- /path/to/project
```

```bash
./script/bundle-macos.sh        # builds target/release/bundle/QStar.app (universal; QSTAR_NATIVE=1 for this Mac only)
```

```bash
./script/release-macos.sh       # the release zip in dist/, and updates the cask
```

```bash
cargo test
```

CI (`.github/workflows/ci.yml`) runs the tests on every push to `main` and every pull request, and a release isn't published unless they pass.

## Layout

```
src/
  main.rs          app bootstrap, theme, fonts
  workspace.rs     window layout, tabs, actions, keybindings, menus
  explorer.rs      file tree with watcher and file operations
  lsp.rs           language server client (JSON-RPC over stdio) + editor providers
  git.rs           source control panel and git operations
  editing.rs       editor commands (comment, move/duplicate/delete line, …)
  tasks.rs         project task detection
  symbols.rs       symbol outline for go to symbol and the breadcrumbs
  testing.rs       finds tests in a file and the command that runs them
  palette.rs       quick open / commands / go to line
  search.rs        find in files
  terminal.rs      terminal emulator view (alacritty_terminal)
  runner.rs        Code Runner: extensions, shebangs, project files, install hints
  viewer.rs        document viewers (PDF, media, fonts, notebooks, tables, docs, archives)
  ui.rs            shared UI pieces (file badges)
  cli.rs           the `qstar` terminal command (launcher script + installer)
  instance.rs      Windows: one QStar at a time; later launches hand over their files
  opener.rs        routes Finder/`qstar` requests to windows; saves the window layout
  dap.rs           Debug Adapter Protocol client (stdio or TCP)
  debug.rs         picks and installs debug adapters, builds before debugging
  unreal.rs        Unreal Engine: engines, .uproject, UnrealBuildTool lines, build problems, processes
  sync.rs          Settings Sync through iCloud Drive
  update.rs        Update checks and installs (GitHub releases, Homebrew)
  ext/             built-in extensions: lexer, brackets, todos, colors, tags,
                   paths, editorconfig, git_lines (blame, gutter), text_tools
  workspace_ext.rs wires the extensions into editors; in-app self-test
  workspace_split.rs   split editor (two tab groups, tab drag and drop)
  workspace_peek.rs    inline git change peek with Revert
  workspace_debug.rs   debugger: breakpoints, session, Debug panel
  workspace_selftest.rs `--selftest-features`: drives split, peek, gutter clicks and debugging
  formatter.rs     Prettier and native formatters
  live_server.rs   static server with live reload
  browser.rs       embedded WebView with device emulation
  http_client.rs   HTTP client panel
  ai.rs            optional Claude / ChatGPT / Gemini chat
  plugins.rs       user extensions: manifests, stdin/stdout protocol, scaffold, git install
  remote.rs        Remote SSH: ssh_config hosts, mirror pull/push, remote terminal and Run lines
  devcontainer.rs  devcontainer.json parsing, docker build/run/exec
  collab.rs        Live Share: CRDT documents (yrs) and the TCP host/guest protocol
  workspace_prompt.rs  pickers and text prompts in the palette
  workspace_code.rs    find references, rename, quick fixes, parameter hints
  workspace_git.rs     branches, history, stash, merge conflicts; `--selftest-git`
  workspace_tests.rs   run the test at the cursor or the file's; `--selftest-tests`
  workspace_plugins.rs user extensions in the window (palette, keys, hooks, actions)
  workspace_remote.rs  SSH and dev container sessions (terminals, Run, status bar)
  workspace_collab.rs  Live Share sessions (sharing, joining, syncing editors)
  workspace_unreal.rs  Unreal projects in the window (completion setup, builds, attach); `--selftest-unreal`
  icons.rs         file icons and language detection
  themes.rs        theme engine: palettes → full themes, custom + user themes
  settings.rs      settings and session persistence
  settings_view.rs Settings tab
  tour.rs          first-launch welcome tour
script/
  bundle-macos.sh  builds QStar.app
  release-macos.sh release zip + Homebrew cask update
  publish-release.sh publishes a tag's built zips as a GitHub release, updates the cask
  install.sh       installs, updates or removes QStar on Linux (the one-line install)
  windows/qstar.iss the Windows Setup (Inno Setup)
  icon.py          draws the app icon (python3 script/icon.py; needs numpy + Pillow)
Casks/qstar.rb     Homebrew cask
build.rs           Windows: embeds QStar.exe's icon (assets/windows/QStar.ico) and version
compat/            files from each release that must keep loading (see Compatibility)
vendor/
  gpui-base        GPUI Kit base, patched: rainbow indent guides, public batch edits,
                   end-of-line annotations, linked edits that keep the cursor and undo as one,
                   gutter clicks, breakpoint dots and a hover dot in the gutter
  gpui-component   GPUI Kit components, patched: tree-sitter + syntect highlighting, transparent root
```

## License

QStar is free software, licensed under the [GNU General Public License v3.0 or later](LICENSE). You can use, study, change and share it. If you share a modified version, it must stay under the GPL, with its source code available.

The license doesn't cover the QStar name or logo: please don't use them for a modified version.

Copyright © 2026 Sathwik Elaprolu.

## Credits and licenses

- GPUI Kit (`gpui-base`, `gpui-component`, `gpui-webview`): Apache-2.0, © Longbridge. Vendored copies carry their license and are marked where patched.
- File icons: [vscode-icons](https://github.com/vscode-icons/vscode-icons). Code is MIT, icon artwork is CC BY-SA 4.0 (see `assets/icons/files/`).
- JetBrains Mono: SIL Open Font License 1.1 (`assets/fonts/OFL.txt`).
- Lucide icons (via GPUI Kit): ISC.
