//! Code Runner: works out how to run any file — by extension, by shebang,
//! by executable bit, or by project file — and runs it in the integrated
//! terminal (so programs can read stdin). Per-extension overrides live in
//! settings. When the needed toolchain isn't installed, it says what to
//! install instead of failing in the terminal.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// What "run" means for a file.
#[derive(Debug, Clone, PartialEq)]
pub enum RunPlan {
    /// A shell command line, run in the terminal.
    Command(String),
    /// Serve with Live Server and open it (HTML).
    Live,
    /// Show the rendered preview (Markdown).
    Preview,
    /// Hand to the default macOS app (documents, media).
    OpenExternally,
}

/// The program a runner needs and how to install it when it's missing.
#[derive(Debug, Clone, PartialEq)]
pub struct MissingTool {
    pub tool: &'static str,
    pub install: &'static str,
}

/// (command template, required tool, install hint)
type Runner = (&'static str, &'static str, &'static str);

fn posix_by_extension(ext: &str) -> Option<Runner> {
    Some(match ext {
        // scripting
        "py" | "pyw" => ("python3 -u $file", "python3", "brew install python"),
        "js" | "mjs" | "cjs" => ("node $file", "node", "brew install node"),
        "ts" | "mts" | "cts" | "tsx" | "jsx" => ("npx --yes tsx $file", "npx", "brew install node"),
        "rb" => ("ruby $file", "ruby", "brew install ruby"),
        "php" => ("php $file", "php", "brew install php"),
        "pl" | "pm" => ("perl $file", "perl", "brew install perl"),
        "raku" | "rakumod" | "p6" => ("raku $file", "raku", "brew install rakudo-star"),
        "lua" => ("lua $file", "lua", "brew install lua"),
        "luau" => ("luau $file", "luau", "brew install luau"),
        "sh" | "bash" => ("bash $file", "bash", ""),
        "zsh" => ("zsh $file", "zsh", ""),
        "fish" => ("fish $file", "fish", "brew install fish"),
        "nu" => ("nu $file", "nu", "brew install nushell"),
        "ps1" => ("pwsh -File $file", "pwsh", "brew install powershell"),
        "awk" => ("awk -f $file", "awk", ""),
        "tcl" => ("tclsh $file", "tclsh", "brew install tcl-tk"),
        "r" => ("Rscript $file", "Rscript", "brew install r"),
        "jl" => ("julia $file", "julia", "brew install julia"),
        "applescript" | "scpt" => ("osascript $file", "osascript", ""),
        "coffee" => ("npx --yes coffee $file", "npx", "brew install node"),
        "groovy" => ("groovy $file", "groovy", "brew install groovy"),
        "hy" => ("hy $file", "hy", "pip install hy"),
        "ipynb" => (
            "jupyter nbconvert --to notebook --execute --stdout $file > /dev/null && echo 'Notebook ran successfully'",
            "jupyter",
            "pip install jupyter",
        ),
        // compiled to a temp binary in the file's folder
        "c" => ("cd $dir && cc $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt", "cc", "xcode-select --install"),
        "cpp" | "cc" | "cxx" | "c++" => (
            "cd $dir && c++ -std=c++20 $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt",
            "c++",
            "xcode-select --install",
        ),
        "m" => ("cd $dir && cc -framework Foundation $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt", "cc", "xcode-select --install"),
        "mm" => ("cd $dir && c++ -framework Foundation $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt", "c++", "xcode-select --install"),
        "rs" => ("cd $dir && rustc $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt", "rustc", "brew install rustup && rustup-init"),
        "go" => ("go run $file", "go", "brew install go"),
        "swift" => ("swift $file", "swift", "xcode-select --install"),
        "java" => ("java $file", "java", "brew install --cask temurin"),
        "kt" => (
            "cd $dir && kotlinc $fileName -include-runtime -d $fileNameWithoutExt.jar && java -jar $fileNameWithoutExt.jar",
            "kotlinc",
            "brew install kotlin",
        ),
        "kts" => ("kotlinc -script $file", "kotlinc", "brew install kotlin"),
        "scala" | "sc" => ("scala-cli run $file", "scala-cli", "brew install Virtuslab/scala-cli/scala-cli"),
        "dart" => ("dart run $file", "dart", "brew install dart-sdk"),
        "cs" | "csx" => ("dotnet script $file", "dotnet", "brew install dotnet && dotnet tool install -g dotnet-script"),
        "fs" | "fsx" => ("dotnet fsi $file", "dotnet", "brew install dotnet"),
        "hs" | "lhs" => ("runghc $file", "runghc", "brew install ghc"),
        "ml" => ("ocaml $file", "ocaml", "brew install ocaml"),
        "clj" | "cljc" => ("clojure -M $file", "clojure", "brew install clojure"),
        "ex" | "exs" => ("elixir $file", "elixir", "brew install elixir"),
        "erl" => ("escript $file", "escript", "brew install erlang"),
        "gleam" => ("cd $dir && gleam run", "gleam", "brew install gleam"),
        "nim" => ("nim compile --verbosity:0 --hints:off --run $file", "nim", "brew install nim"),
        "zig" => ("zig run $file", "zig", "brew install zig"),
        "cr" => ("crystal $file", "crystal", "brew install crystal"),
        "v" => ("v run $file", "v", "brew install vlang"),
        "odin" => ("odin run $file -file", "odin", "brew install odin"),
        "d" => ("cd $dir && dmd -run $fileName", "dmd", "brew install dmd"),
        "pas" | "pp" => ("cd $dir && fpc -v0 $fileName && ./$fileNameWithoutExt", "fpc", "brew install fpc"),
        "f" | "f90" | "f95" | "f03" | "for" => (
            "cd $dir && gfortran $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt",
            "gfortran",
            "brew install gcc",
        ),
        "cob" | "cbl" => ("cd $dir && cobc -x $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt", "cobc", "brew install gnucobol"),
        "adb" | "ada" => ("cd $dir && gnatmake -q $fileName && ./$fileNameWithoutExt", "gnatmake", "brew install gnat"),
        "rkt" => ("racket $file", "racket", "brew install --cask racket"),
        "scm" | "ss" => ("guile $file", "guile", "brew install guile"),
        "lisp" | "lsp" | "cl" => ("sbcl --script $file", "sbcl", "brew install sbcl"),
        "el" => ("emacs --script $file", "emacs", "brew install emacs"),
        "s" | "asm" => ("cd $dir && cc $fileName -o $fileNameWithoutExt && ./$fileNameWithoutExt", "cc", "xcode-select --install"),
        "ll" => ("lli $file", "lli", "brew install llvm"),
        "wat" | "wasm" => ("wasmtime $file", "wasmtime", "brew install wasmtime"),
        "sol" => ("solc --bin $file", "solc", "brew install solidity"),
        "vala" => ("vala $file", "vala", "brew install vala"),
        // data & documents
        "sql" => ("sqlite3 :memory: < $file", "sqlite3", ""),
        "json" => ("python3 -m json.tool $file", "python3", "brew install python"),
        "tex" => ("cd $dir && latexmk -pdf -interaction=nonstopmode $fileName && open $fileNameWithoutExt.pdf", "latexmk", "brew install --cask mactex-no-gui"),
        "dot" | "gv" => ("cd $dir && dot -Tsvg $fileName -o $fileNameWithoutExt.svg && open $fileNameWithoutExt.svg", "dot", "brew install graphviz"),
        "puml" | "plantuml" => ("cd $dir && plantuml -tsvg $fileName && open $fileNameWithoutExt.svg", "plantuml", "brew install plantuml"),
        "mmd" => ("cd $dir && npx --yes -p @mermaid-js/mermaid-cli mmdc -i $fileName -o $fileNameWithoutExt.svg && open $fileNameWithoutExt.svg", "npx", "brew install node"),
        "http" | "rest" => ("cat $file", "cat", ""),
        _ => return None,
    })
}

/// Project files that have a natural "run".
fn posix_by_file_name(name: &str) -> Option<Runner> {
    Some(match name {
        "makefile" | "gnumakefile" => ("cd $dir && make", "make", "xcode-select --install"),
        "justfile" => ("cd $dir && just", "just", "brew install just"),
        "dockerfile" => ("cd $dir && docker build -t $dirName .", "docker", "brew install --cask docker"),
        "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => {
            ("cd $dir && docker compose up", "docker", "brew install --cask docker")
        }
        "package.json" => ("cd $dir && npm start", "npm", "brew install node"),
        "cargo.toml" => ("cd $dir && cargo run", "cargo", "brew install rustup && rustup-init"),
        "go.mod" => ("cd $dir && go run .", "go", "brew install go"),
        "package.swift" => ("cd $dir && swift run", "swift", "xcode-select --install"),
        "build.gradle" | "build.gradle.kts" => ("cd $dir && gradle run", "gradle", "brew install gradle"),
        "pom.xml" => ("cd $dir && mvn -q exec:java", "mvn", "brew install maven"),
        "mix.exs" => ("cd $dir && mix run", "mix", "brew install elixir"),
        "deno.json" | "deno.jsonc" => ("cd $dir && deno task start", "deno", "brew install deno"),
        "gemfile" => ("cd $dir && bundle install", "bundle", "brew install ruby"),
        "requirements.txt" => ("cd $dir && python3 -m pip install -r requirements.txt", "python3", "brew install python"),
        _ => return None,
    })
}

// Linux: the same commands as the Mac's, but files open with `xdg-open`,
// Mac-only languages have no runner, and the hints are apt commands for
// Linux Mint and Ubuntu.
fn linux_by_extension(ext: &str) -> Option<Runner> {
    let runner = match ext {
        "applescript" | "scpt" | "m" | "mm" => return None,
        "tex" => (
            "cd $dir && latexmk -pdf -interaction=nonstopmode $fileName && xdg-open $fileNameWithoutExt.pdf",
            "latexmk",
            "",
        ),
        "dot" | "gv" => ("cd $dir && dot -Tsvg $fileName -o $fileNameWithoutExt.svg && xdg-open $fileNameWithoutExt.svg", "dot", ""),
        "puml" | "plantuml" => ("cd $dir && plantuml -tsvg $fileName && xdg-open $fileNameWithoutExt.svg", "plantuml", ""),
        "mmd" => (
            "cd $dir && npx --yes -p @mermaid-js/mermaid-cli mmdc -i $fileName -o $fileNameWithoutExt.svg && xdg-open $fileNameWithoutExt.svg",
            "npx",
            "",
        ),
        _ => posix_by_extension(ext)?,
    };
    Some(for_linux(runner))
}

fn for_linux((template, tool, mac_hint): Runner) -> Runner {
    (template, tool, linux_hint(tool, mac_hint))
}

/// How to install `tool` on Linux Mint or Ubuntu. Tools that aren't in
/// their package lists (or whose packaged version is too old to help) get
/// no hint rather than a wrong one; pip installs stay as they are.
pub fn linux_hint(tool: &str, mac_hint: &'static str) -> &'static str {
    match tool {
        "python3" => "sudo apt install python3",
        "node" | "npx" | "npm" => "sudo apt install nodejs npm",
        "ruby" => "sudo apt install ruby",
        "bundle" => "sudo apt install ruby-bundler",
        "php" => "sudo apt install php-cli",
        "perl" => "sudo apt install perl",
        "raku" => "sudo apt install rakudo",
        "lua" => "sudo apt install lua5.4",
        "zsh" => "sudo apt install zsh",
        "fish" => "sudo apt install fish",
        "tclsh" => "sudo apt install tcl",
        "Rscript" => "sudo apt install r-base",
        "groovy" => "sudo apt install groovy",
        "cc" | "c++" | "make" => "sudo apt install build-essential",
        "gfortran" => "sudo apt install gfortran",
        "rustc" | "cargo" => "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
        "go" => "sudo apt install golang-go",
        "java" | "javac" => "sudo apt install default-jdk",
        "dotnet" => "sudo apt install dotnet-sdk-8.0",
        "runghc" => "sudo apt install ghc",
        "ocaml" => "sudo apt install ocaml",
        "clojure" => "sudo apt install clojure",
        "elixir" | "mix" => "sudo apt install elixir",
        "escript" => "sudo apt install erlang",
        "fpc" => "sudo apt install fpc",
        "cobc" => "sudo apt install gnucobol",
        "gnatmake" => "sudo apt install gnat",
        "racket" => "sudo apt install racket",
        "guile" => "sudo apt install guile-3.0",
        "sbcl" => "sudo apt install sbcl",
        "emacs" => "sudo apt install emacs",
        "vala" => "sudo apt install valac",
        "sqlite3" => "sudo apt install sqlite3",
        "latexmk" => "sudo apt install latexmk texlive-latex-recommended",
        "dot" => "sudo apt install graphviz",
        "plantuml" => "sudo apt install plantuml",
        "docker" => "sudo apt install docker.io docker-compose-v2",
        "mvn" => "sudo apt install maven",
        _ if mac_hint.starts_with("pip ") => mac_hint,
        _ => "",
    }
}

// Windows: commands for PowerShell (QStar's terminal there), Windows
// program names (`python`, `gcc`, `.exe` outputs) and winget installs.
// Steps joined by ` && ` run only while the previous one succeeded; each
// word holding a placeholder is quoted as a whole (`$fileNameWithoutExt.exe`
// becomes `'my app.exe'`).
const WINGET_NODE: &str = "winget install -e --id OpenJS.NodeJS.LTS";
const WINGET_PYTHON: &str = "winget install -e --id Python.Python.3.14";
const WINGET_GCC: &str = "winget install -e --id BrechtSanders.WinLibs.POSIX.UCRT";
const WINGET_RUST: &str = "winget install -e --id Rustlang.Rustup";
const WINGET_DOTNET: &str = "winget install -e --id Microsoft.DotNet.SDK.10";
const WINGET_DOCKER: &str = "winget install -e --id Docker.DockerDesktop";

fn windows_by_extension(ext: &str) -> Option<Runner> {
    Some(match ext {
        // scripting
        "py" | "pyw" => ("python -u $file", "python", WINGET_PYTHON),
        "js" | "mjs" | "cjs" => ("node $file", "node", WINGET_NODE),
        "ts" | "mts" | "cts" | "tsx" | "jsx" => ("npx --yes tsx $file", "npx", WINGET_NODE),
        "rb" => ("ruby $file", "ruby", "winget install -e --id RubyInstallerTeam.Ruby.3.4"),
        "php" => ("php $file", "php", "winget install -e --id PHP.PHP.8.4"),
        "pl" | "pm" => ("perl $file", "perl", "winget install -e --id StrawberryPerl.StrawberryPerl"),
        "lua" => ("lua $file", "lua", "winget install -e --id DEVCOM.Lua"),
        "sh" | "bash" => ("bash $file", "bash", "winget install -e --id Git.Git"),
        "nu" => ("nu $file", "nu", "winget install -e --id Nushell.Nushell"),
        "ps1" => ("powershell -NoProfile -ExecutionPolicy Bypass -File $file", "powershell", ""),
        "r" => ("Rscript $file", "Rscript", "winget install -e --id RProject.R"),
        "jl" => ("julia $file", "julia", "winget install -e --id Julialang.Julia"),
        "coffee" => ("npx --yes coffee $file", "npx", WINGET_NODE),
        "ipynb" => (
            "jupyter nbconvert --to notebook --execute --stdout $file > $null && Write-Output 'Notebook ran successfully'",
            "jupyter",
            "pip install jupyter",
        ),
        // compiled to a program in the file's folder
        "c" => ("Set-Location -LiteralPath $dir && gcc $fileName -o $fileNameWithoutExt.exe && .\\$fileNameWithoutExt.exe", "gcc", WINGET_GCC),
        "cpp" | "cc" | "cxx" | "c++" => (
            "Set-Location -LiteralPath $dir && g++ -std=c++20 $fileName -o $fileNameWithoutExt.exe && .\\$fileNameWithoutExt.exe",
            "g++",
            WINGET_GCC,
        ),
        "rs" => ("Set-Location -LiteralPath $dir && rustc $fileName -o $fileNameWithoutExt.exe && .\\$fileNameWithoutExt.exe", "rustc", WINGET_RUST),
        "go" => ("go run $file", "go", "winget install -e --id GoLang.Go"),
        "swift" => ("swift $file", "swift", "winget install -e --id Swift.Toolchain"),
        "java" => ("java $file", "java", "winget install -e --id EclipseAdoptium.Temurin.21.JDK"),
        "kt" => (
            "Set-Location -LiteralPath $dir && kotlinc $fileName -include-runtime -d $fileNameWithoutExt.jar && java -jar $fileNameWithoutExt.jar",
            "kotlinc",
            "",
        ),
        "kts" => ("kotlinc -script $file", "kotlinc", ""),
        "scala" | "sc" => ("scala-cli run $file", "scala-cli", "winget install -e --id VirtusLab.ScalaCLI"),
        "dart" => ("dart run $file", "dart", "winget install -e --id Google.DartSDK"),
        "cs" | "csx" => ("dotnet script $file", "dotnet", "winget install -e --id Microsoft.DotNet.SDK.8; dotnet tool install -g dotnet-script"),
        "fs" | "fsx" => ("dotnet fsi $file", "dotnet", WINGET_DOTNET),
        "hs" | "lhs" => ("runghc $file", "runghc", ""),
        "ml" => ("ocaml $file", "ocaml", "winget install -e --id OCaml.opam"),
        "clj" | "cljc" => ("clojure -M $file", "clojure", ""),
        "ex" | "exs" => ("elixir $file", "elixir", ""),
        "erl" => ("escript $file", "escript", "winget install -e --id Erlang.ErlangOTP"),
        "gleam" => ("Set-Location -LiteralPath $dir && gleam run", "gleam", "winget install -e --id Gleam.Gleam"),
        "nim" => ("nim compile --verbosity:0 --hints:off --run $file", "nim", "winget install -e --id nim.nim"),
        "zig" => ("zig run $file", "zig", "winget install -e --id zig.zig"),
        "rkt" => ("racket $file", "racket", "winget install -e --id Racket.Racket"),
        "lisp" | "lsp" | "cl" => ("sbcl --script $file", "sbcl", "winget install -e --id SBCL.SBCL"),
        "el" => ("emacs --script $file", "emacs", "winget install -e --id GNU.Emacs"),
        "ll" => ("lli $file", "lli", "winget install -e --id LLVM.LLVM"),
        "wat" | "wasm" => ("wasmtime $file", "wasmtime", "winget install -e --id BytecodeAlliance.Wasmtime"),
        // data & documents
        "sql" => ("Get-Content -Raw -LiteralPath $file | sqlite3 :memory:", "sqlite3", "winget install -e --id SQLite.SQLite"),
        "json" => ("python -m json.tool $file", "python", WINGET_PYTHON),
        "tex" => (
            "Set-Location -LiteralPath $dir && latexmk -pdf -interaction=nonstopmode $fileName && Invoke-Item -LiteralPath $fileNameWithoutExt.pdf",
            "latexmk",
            "winget install -e --id MiKTeX.MiKTeX",
        ),
        "dot" | "gv" => (
            "Set-Location -LiteralPath $dir && dot -Tsvg $fileName -o $fileNameWithoutExt.svg && Invoke-Item -LiteralPath $fileNameWithoutExt.svg",
            "dot",
            "winget install -e --id Graphviz.Graphviz",
        ),
        "mmd" => (
            "Set-Location -LiteralPath $dir && npx --yes -p @mermaid-js/mermaid-cli mmdc -i $fileName -o $fileNameWithoutExt.svg && Invoke-Item -LiteralPath $fileNameWithoutExt.svg",
            "npx",
            WINGET_NODE,
        ),
        "http" | "rest" => ("Get-Content -LiteralPath $file", "powershell", ""),
        _ => return None,
    })
}

fn windows_by_file_name(name: &str) -> Option<Runner> {
    Some(match name {
        "makefile" | "gnumakefile" => ("Set-Location -LiteralPath $dir && make", "make", "winget install -e --id ezwinports.make"),
        "justfile" => ("Set-Location -LiteralPath $dir && just", "just", "winget install -e --id Casey.Just"),
        "dockerfile" => ("Set-Location -LiteralPath $dir && docker build -t $dirName .", "docker", WINGET_DOCKER),
        "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => {
            ("Set-Location -LiteralPath $dir && docker compose up", "docker", WINGET_DOCKER)
        }
        "package.json" => ("Set-Location -LiteralPath $dir && npm start", "npm", WINGET_NODE),
        "cargo.toml" => ("Set-Location -LiteralPath $dir && cargo run", "cargo", WINGET_RUST),
        "go.mod" => ("Set-Location -LiteralPath $dir && go run .", "go", "winget install -e --id GoLang.Go"),
        "package.swift" => ("Set-Location -LiteralPath $dir && swift run", "swift", "winget install -e --id Swift.Toolchain"),
        "build.gradle" | "build.gradle.kts" => ("Set-Location -LiteralPath $dir && gradle run", "gradle", ""),
        "pom.xml" => ("Set-Location -LiteralPath $dir && mvn -q exec:java", "mvn", ""),
        "mix.exs" => ("Set-Location -LiteralPath $dir && mix run", "mix", ""),
        "deno.json" | "deno.jsonc" => ("Set-Location -LiteralPath $dir && deno task start", "deno", "winget install -e --id DenoLand.Deno"),
        "gemfile" => ("Set-Location -LiteralPath $dir && bundle install", "bundle", "winget install -e --id RubyInstallerTeam.Ruby.3.4"),
        "requirements.txt" => ("Set-Location -LiteralPath $dir && python -m pip install -r requirements.txt", "python", WINGET_PYTHON),
        _ => return None,
    })
}

/// The shell a command line is written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// sh, bash or zsh: QStar's terminal on macOS, SSH servers, containers.
    Posix,
    /// Windows PowerShell 5.1 (QStar's terminal on Windows). Lines written
    /// for it also work in PowerShell 7.
    PowerShell,
}

impl Shell {
    /// The shell of QStar's own terminal on this computer.
    pub const LOCAL: Shell = if cfg!(windows) { Shell::PowerShell } else { Shell::Posix };

    fn by_extension(self, ext: &str) -> Option<Runner> {
        match self {
            Shell::Posix if cfg!(target_os = "linux") => linux_by_extension(ext),
            Shell::Posix => posix_by_extension(ext),
            Shell::PowerShell => windows_by_extension(ext),
        }
    }

    fn by_file_name(self, name: &str) -> Option<Runner> {
        match self {
            Shell::Posix if cfg!(target_os = "linux") => posix_by_file_name(name).map(for_linux),
            Shell::Posix => posix_by_file_name(name),
            Shell::PowerShell => windows_by_file_name(name),
        }
    }

    /// One word, quoted only when it needs it.
    pub fn quote(self, s: &str) -> String {
        match self {
            Shell::Posix => shell_quote(s),
            Shell::PowerShell => ps_quote(s),
        }
    }

    /// A line that runs `words` as one command (the first is the program).
    pub fn words(self, words: &[String]) -> String {
        let quoted: Vec<String> = words.iter().map(|w| self.quote(w)).collect();
        let line = quoted.join(" ");
        // PowerShell reads a quoted first word as a string, not a command.
        if self == Shell::PowerShell && line.starts_with('\'') { format!("& {line}") } else { line }
    }

    /// `cd` into `dir`, as a whole line.
    pub fn cd(self, dir: &Path) -> String {
        let dir = dir.to_string_lossy();
        match self {
            Shell::Posix => format!("cd '{}'", dir.replace('\'', "'\\''")),
            Shell::PowerShell => format!("Set-Location -LiteralPath {}", ps_quote_always(&dir)),
        }
    }

    /// `command`, run in `dir` (and not at all if `dir` can't be entered).
    pub fn in_dir(self, dir: &Path, command: &str) -> String {
        match self {
            Shell::Posix => format!("{} && {command}", self.cd(dir)),
            Shell::PowerShell => format!("{}; if ($?) {{ {command} }}", self.cd(dir)),
        }
    }

    /// A line that runs `program` with exactly `args`, whatever characters
    /// they hold. PowerShell 5.1 drops double quotes inside arguments it
    /// hands to programs, so there the arguments go after `--%` (passed on
    /// as written) in the quoting Windows programs read. After `--%`
    /// PowerShell still expands `%NAME%` when NAME is an environment
    /// variable; the lines QStar builds never contain one.
    pub fn program(self, program: &str, args: &[String]) -> String {
        match self {
            Shell::Posix => std::iter::once(shell_quote(program)).chain(args.iter().map(|a| shell_quote(a))).collect::<Vec<_>>().join(" "),
            Shell::PowerShell => {
                let mut line = format!("& {} --%", ps_quote_always(program));
                for a in args {
                    line.push(' ');
                    line.push_str(&windows_arg_quote(a));
                }
                line
            }
        }
    }

    /// `steps` one after another, each only if the one before succeeded.
    pub fn steps(self, steps: &[String]) -> String {
        match self {
            Shell::Posix => steps.join(" && "),
            Shell::PowerShell => {
                let mut steps = steps.iter().rev();
                let last = steps.next().cloned().unwrap_or_default();
                steps.fold(last, |inner, step| format!("{step}; if ($?) {{ {inner} }}"))
            }
        }
    }

    fn expand(self, template: &str, path: &Path) -> Option<String> {
        match self {
            Shell::Posix => expand(template, path),
            Shell::PowerShell => expand_powershell(template, path),
        }
    }
}

/// Characters PowerShell reads as a single quote: ' and the curly ones.
const PS_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

fn ps_quote_always(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if PS_QUOTES.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Quote for PowerShell: inside '…' nothing is special except the quote
/// itself, which is doubled.
pub(crate) fn ps_quote(s: &str) -> String {
    let plain = !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "\\/._:-".contains(c));
    if plain { s.to_string() } else { ps_quote_always(s) }
}

/// Quote one argument the way Windows programs split their command line
/// (CommandLineToArgvW and the C runtime): in "…", with backslashes
/// doubled only where they come before a quote.
pub(crate) fn windows_arg_quote(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '\n', '"']) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        // Backslashes count double only right before a quote.
        let n = if c == '"' { slashes * 2 + 1 } else { slashes };
        out.extend(std::iter::repeat_n('\\', n));
        out.push(c);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

const OPEN_EXTERNALLY: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "key", "pages", "numbers", "odt", "ods", "odp", "rtf",
    "epub", "mp3", "wav", "flac", "m4a", "aac", "ogg", "mp4", "mov", "m4v", "mkv", "avi", "webm", "app", "dmg",
    "pkg", "zip", "psd", "sketch", "fig", "ai", "blend", "stl", "obj",
];

pub(crate) fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+,:@".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The values of `$file`, `$dir` and the other placeholders for `path`,
/// longest name first (so `$file` doesn't eat `$fileName`).
fn placeholders(path: &Path) -> Option<[(&'static str, String); 5]> {
    let dir = path.parent()?.to_string_lossy().to_string();
    let dir_name = path
        .parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().to_lowercase().replace(' ', "-"))
        .unwrap_or_else(|| "app".into());
    let file_name = path.file_name()?.to_string_lossy().to_string();
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let file = path.to_string_lossy().to_string();
    Some([
        ("$fileNameWithoutExt", stem),
        ("$fileName", file_name),
        ("$dirName", dir_name),
        ("$dir", dir),
        ("$file", file),
    ])
}

/// Replace the placeholders in `template` with `quote(value)`, in one pass:
/// a substituted value is never scanned again, so a file or folder named
/// `$file;…` can't be expanded a second time, outside its quotes. Also says
/// whether anything was replaced.
fn substitute(template: &str, values: &[(&'static str, String)], quote: impl Fn(&str) -> String) -> (String, bool) {
    let mut out = String::with_capacity(template.len() + 64);
    let mut replaced = false;
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match values.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(&quote(value));
                rest = &rest[name.len()..];
                replaced = true;
            }
            None => {
                out.push('$');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    (out, replaced)
}

fn expand(template: &str, path: &Path) -> Option<String> {
    Some(substitute(template, &placeholders(path)?, shell_quote).0)
}

/// A template as a PowerShell line. Each word holding a placeholder is
/// quoted as a whole, and steps joined by ` && ` (which Windows PowerShell
/// lacks) become `a; if ($?) { b }`.
fn expand_powershell(template: &str, path: &Path) -> Option<String> {
    let values = placeholders(path)?;
    let steps: Vec<String> = template
        .split(" && ")
        .map(|step| {
            let words: Vec<String> = step
                .split(' ')
                .filter(|w| !w.is_empty())
                .enumerate()
                .map(|(i, word)| {
                    let (text, replaced) = substitute(word, &values, str::to_string);
                    if !replaced {
                        return text;
                    }
                    let quoted = ps_quote(&text);
                    if i == 0 && quoted.starts_with('\'') { format!("& {quoted}") } else { quoted }
                })
                .collect();
            words.join(" ")
        })
        .collect();
    let mut steps = steps.into_iter().rev();
    let last = steps.next()?;
    Some(steps.fold(last, |inner, step| format!("{step}; if ($?) {{ {inner} }}")))
}

/// The command a shebang line names, as words: `#!/usr/bin/env python3` →
/// `python3`; `#!/bin/bash -e` → `/bin/bash -e`. Through `env`, `env` stays
/// in front when the line sets variables or passes env options
/// (`#!/usr/bin/env -S NODE_OPTIONS=… node`), since only env understands
/// those; a leading `-S` (env's "split the rest") is dropped either way.
fn shebang(path: &Path) -> Option<Vec<String>> {
    use std::io::Read;
    let mut head = [0u8; 256];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let first = head[..n].split(|b| *b == b'\n').next()?;
    let line = std::str::from_utf8(first).ok()?.strip_prefix("#!")?.trim();
    let mut parts = line.split_whitespace();
    let program = parts.next()?;
    let mut rest: Vec<&str> = parts.collect();
    if !program.ends_with("/env") {
        return Some(std::iter::once(program).chain(rest).map(String::from).collect());
    }
    if rest.first() == Some(&"-S") {
        rest.remove(0);
    }
    let first = *rest.first()?;
    let words = if first.contains('=') || first.starts_with('-') { std::iter::once("env").chain(rest).collect() } else { rest };
    Some(words.into_iter().map(String::from).collect())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Windows has no executable bit: a program is an .exe/.bat/.cmd/.com,
/// and those have no extension runner.
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file() && matches!(ext_of(path).as_str(), "exe" | "bat" | "cmd" | "com")
}

/// Whether the `tool` found at `found` is only a stand-in for a missing one.
/// macOS ships `java`/`javac` commands in /usr/bin that only print "Unable
/// to locate a Java Runtime" until a JDK is installed. Windows has `python`
/// and `python3` commands that only open the Microsoft Store until Python
/// is installed from there.
fn is_placeholder(tool: &str, found: &Path) -> bool {
    if cfg!(target_os = "macos") && matches!(tool, "java" | "javac") && found.starts_with("/usr/bin") {
        return !crate::util::cmd("/usr/libexec/java_home")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    }
    if cfg!(windows) && tool.starts_with("python") {
        return is_store_python_stub(found);
    }
    false
}

/// The Store's `python.exe` stand-ins live in …\Microsoft\WindowsApps; a
/// Python installed from the Store sits beside them in a
/// `PythonSoftwareFoundation.Python.3.x_…` folder.
pub(crate) fn is_store_python_stub(found: &Path) -> bool {
    let Some(dir) = found.parent() else { return false };
    if !dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("WindowsApps")) {
        return false;
    }
    let installed = std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            // `Python.3.x_…`, or python.org's install manager, `PythonManager_…`.
            .any(|e| e.file_name().to_string_lossy().starts_with("PythonSoftwareFoundation.Python"))
    });
    !installed
}

fn ext_of(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Decide how to run `path` in QStar's own terminal. `None` means nothing
/// sensible is known.
pub fn plan(path: &Path, overrides: &BTreeMap<String, String>) -> Option<RunPlan> {
    plan_as(path, path, overrides, Shell::LOCAL)
}

/// How Run runs a file on this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub plan: RunPlan,
    /// Where the command runs, if not in the open folder.
    pub dir: Option<PathBuf>,
    /// The program it needs.
    pub tool: Option<&'static str>,
    /// Packages of the project to get first, once you agree.
    pub prepare: Option<crate::project::Prepare>,
}

/// Decide how to run `path` on this computer: as part of the project it
/// belongs to (`root` is the open folder), else on its own. A command you
/// set for its extension always wins.
pub fn plan_here(path: &Path, root: Option<&Path>, overrides: &BTreeMap<String, String>) -> Option<Planned> {
    let yours = overrides.contains_key(&ext_of(path));
    if !yours && let Some(step) = crate::project::plan(path, root, Shell::LOCAL) {
        return Some(Planned {
            plan: RunPlan::Command(step.command),
            dir: Some(step.dir),
            tool: Some(step.tool).filter(|t| !t.is_empty()),
            prepare: step.prepare,
        });
    }
    let mut plan = plan(path, overrides)?;
    // An installed tsx starts at once; npx would fetch one first.
    if !yours && let RunPlan::Command(line) = &mut plan && line.starts_with("npx --yes tsx ") && crate::formatter::find_tool("tsx").is_some() {
        line.replace_range(.."npx --yes ".len(), "");
    }
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let tool = Shell::LOCAL.by_file_name(&name).or_else(|| Shell::LOCAL.by_extension(&ext_of(path))).map(|(_, tool, _)| tool);
    let tool = tool.filter(|_| !yours && matches!(plan, RunPlan::Command(_)));
    Some(Planned { plan, dir: None, tool, prepare: None })
}

/// Decide how to run the local file `path`, which is `there` on an SSH
/// server or in a container: a POSIX command naming `there`.
pub fn plan_remote(path: &Path, there: &str, overrides: &BTreeMap<String, String>) -> Option<RunPlan> {
    plan_as(path, Path::new(there), overrides, Shell::Posix)
}

#[cfg(test)]
fn plan_for(path: &Path, overrides: &BTreeMap<String, String>, shell: Shell) -> Option<RunPlan> {
    plan_as(path, path, overrides, shell)
}

/// Plan for the file at `path` (read for its #! line), naming it `shown`
/// in the command.
fn plan_as(path: &Path, shown: &Path, overrides: &BTreeMap<String, String>, shell: Shell) -> Option<RunPlan> {
    let ext = ext_of(path);
    if let Some(template) = overrides.get(&ext) {
        return shell.expand(template, shown).map(RunPlan::Command);
    }
    match ext.as_str() {
        "html" | "htm" | "xhtml" => return Some(RunPlan::Live),
        "md" | "markdown" | "mdx" => return Some(RunPlan::Preview),
        _ => {}
    }
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if let Some((template, _, _)) = shell.by_file_name(&name) {
        return shell.expand(template, shown).map(RunPlan::Command);
    }
    if let Some((template, _, _)) = shell.by_extension(&ext) {
        return shell.expand(template, shown).map(RunPlan::Command);
    }
    if let Some(mut words) = shebang(path) {
        if shell == Shell::PowerShell {
            words = windows_interpreter(words)?;
        }
        // Each word quoted, so the line runs the interpreter it names and
        // nothing else (`;`, `$(…)` or `|` in it stay plain text).
        words.push(shown.to_string_lossy().to_string());
        return Some(RunPlan::Command(shell.words(&words)));
    }
    if is_executable(path) {
        return Some(RunPlan::Command(shell.words(&[shown.to_string_lossy().to_string()])));
    }
    if OPEN_EXTERNALLY.contains(&ext.as_str()) {
        return Some(RunPlan::OpenExternally);
    }
    None
}

/// A shebang's interpreter as Windows names it: `/usr/bin/python3 -u` is
/// `python -u`; settings that only `env` understands are dropped.
fn windows_interpreter(words: Vec<String>) -> Option<Vec<String>> {
    let mut words = words.into_iter();
    let mut program = words.next()?;
    if program == "env" {
        // `env -i`, `env -S …` or `env NAME=value prog`: keep just `prog …`.
        program = words.by_ref().find(|w| !w.starts_with('-') && !w.contains('='))?;
    }
    let name = program.rsplit('/').next().unwrap_or(&program).to_string();
    let name = if name == "python3" { "python".to_string() } else { name };
    Some(std::iter::once(name).chain(words).collect())
}

/// Run's command for a file on a server or in a container. Those may have
/// no bash (Alpine and other BusyBox images), so the default `.sh` runner
/// uses bash where it exists and sh otherwise. Every other command, and a
/// runner set in settings, is used as it is.
pub fn for_remote(path: &Path, command: String) -> String {
    let default_sh = posix_by_extension("sh").and_then(|(template, _, _)| expand(template, path));
    if ext_of(path) != "sh" || default_sh.as_deref() != Some(command.as_str()) {
        return command;
    }
    // `sh -c`, so it works whatever the server's login shell is.
    format!(
        "sh -c {} sh {}",
        shell_quote("if command -v bash >/dev/null 2>&1; then exec bash \"$1\"; else exec sh \"$1\"; fi"),
        shell_quote(&path.to_string_lossy())
    )
}

/// The shell command for `path`, if running it means a command.
#[cfg(test)]
pub fn command_for(path: &Path, overrides: &BTreeMap<String, String>) -> Option<String> {
    match plan(path, overrides)? {
        RunPlan::Command(c) => Some(c),
        _ => None,
    }
}

pub fn can_run(path: &Path, overrides: &BTreeMap<String, String>) -> bool {
    // Called every frame by the title bar: cache per path so files with no
    // known extension aren't re-read for a shebang on each frame.
    use std::{collections::HashMap, sync::{Mutex, OnceLock}, time::{Duration, Instant}};
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, bool)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(map) = cache.lock() {
        if let Some((at, ok)) = map.get(path) {
            if at.elapsed() < Duration::from_secs(5) {
                return *ok;
            }
        }
    }
    let ok = plan(path, overrides).is_some() || is_project_file(path);
    if let Ok(mut map) = cache.lock() {
        if map.len() > 512 {
            map.clear();
        }
        map.insert(path.to_path_buf(), (Instant::now(), ok));
    }
    ok
}

/// Files that mean a whole project and have no command of their own above.
fn is_project_file(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    ext_of(path) == "csproj" || matches!(name.as_str(), "cmakelists.txt" | "pyproject.toml" | "settings.gradle" | "settings.gradle.kts")
}

/// If `tool`, needed to run `path`, isn't installed: how to get it.
pub fn missing_tool(tool: &'static str, path: &Path, find: impl Fn(&str) -> Option<PathBuf>) -> Option<MissingTool> {
    if find(tool).is_some_and(|found| !is_placeholder(tool, &found)) {
        return None;
    }
    let install = install_hint(tool).unwrap_or_else(|| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let shell = Shell::LOCAL;
        shell.by_file_name(&name).or_else(|| shell.by_extension(&ext_of(path))).filter(|(_, t, _)| *t == tool).map_or("", |(_, _, hint)| hint)
    });
    Some(MissingTool { tool, install })
}

const RUSTUP: &str = "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh";

/// The one place that says how to install the tools Run, tests, tasks and
/// the debugger share, so they agree on versions. None: see the tables above.
pub fn install_hint(tool: &str) -> Option<&'static str> {
    let (windows, mac, linux) = match tool {
        "python3" | "python" => (WINGET_PYTHON, "xcode-select --install", "sudo apt install python3 python3-venv"),
        "node" | "npm" | "npx" => (WINGET_NODE, "brew install node", "sudo apt install nodejs npm"),
        "python3-venv" => ("", "", "sudo apt install python3-venv"),
        "pnpm" => ("npm.cmd install --global pnpm", "brew install pnpm", "npm install --global --prefix ~/.local pnpm"),
        "yarn" => ("npm.cmd install --global yarn", "brew install yarn", "npm install --global --prefix ~/.local yarn"),
        "bun" => ("winget install -e --id Oven-sh.Bun", "brew install oven-sh/bun/bun", ""),
        "cargo" | "rustc" => (WINGET_RUST, RUSTUP, RUSTUP),
        "java" | "javac" => ("winget install -e --id EclipseAdoptium.Temurin.25.JDK", "brew install --cask temurin", "sudo apt install openjdk-25-jdk"),
        "dotnet" => (WINGET_DOTNET, "brew install --cask dotnet-sdk", "sudo apt install dotnet-sdk-10.0"),
        "go" => ("winget install -e --id GoLang.Go", "brew install go", "sudo apt install golang-go"),
        "cmake" => ("winget install -e --id Kitware.CMake", "brew install cmake", "sudo apt install cmake build-essential"),
        "mvn" => ("", "brew install maven", "sudo apt install maven"),
        "gradle" => ("", "brew install gradle", ""),
        "gcc" | "g++" | "cc" | "c++" => (WINGET_GCC, "xcode-select --install", "sudo apt install build-essential"),
        _ => return None,
    };
    Some(if cfg!(windows) {
        windows
    } else if crate::util::MAC {
        mac
    } else {
        linux
    })
}

/// The official page to get `tool` from, for the ones without a command.
pub fn download_page(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "kotlinc" => "https://kotlinlang.org/docs/command-line.html",
        "gradle" => "https://gradle.org/install/",
        "mvn" => "https://maven.apache.org/install.html",
        "pwsh" => "https://learn.microsoft.com/powershell/scripting/install/installing-powershell",
        "bun" => "https://bun.sh",
        "deno" => "https://deno.com",
        "brew" => "https://brew.sh",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command for a POSIX shell (macOS, Linux, SSH, containers).
    fn posix(path: &Path, overrides: &BTreeMap<String, String>) -> Option<String> {
        match plan_for(path, overrides, Shell::Posix)? {
            RunPlan::Command(c) => Some(c),
            _ => None,
        }
    }

    fn none() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    #[test]
    fn expands_placeholders_and_quotes_paths() {
        let cmd = posix(Path::new("/tmp/my dir/main.c"), &none()).unwrap();
        assert_eq!(cmd, "cd '/tmp/my dir' && cc main.c -o main && ./main");
        assert_eq!(posix(Path::new("/tmp/a.py"), &none()).unwrap(), "python3 -u /tmp/a.py");
    }

    #[test]
    fn placeholders_in_file_and_folder_names_stay_quoted() {
        // A name that contains a placeholder must not be expanded again.
        let cmd = posix(Path::new("/tmp/$file;touch pwned;/$file;id;.dot"), &none()).unwrap();
        let open = if cfg!(target_os = "linux") { "xdg-open" } else { "open" };
        assert_eq!(
            cmd,
            format!("cd '/tmp/$file;touch pwned;' && dot -Tsvg '$file;id;.dot' -o '$file;id;'.svg && {open} '$file;id;'.svg")
        );
        let cmd = posix(Path::new("/x/$dirName $fileName.c"), &none()).unwrap();
        assert_eq!(cmd, "cd /x && cc '$dirName $fileName.c' -o '$dirName $fileName' && ./'$dirName $fileName'");
        let mut map = BTreeMap::new();
        map.insert("txt".to_string(), "echo $fileName $dir $5 $".to_string());
        assert_eq!(posix(Path::new("/a b/$file.txt"), &map).unwrap(), "echo '$file.txt' '/a b' $5 $");
    }

    #[test]
    fn shebang_words_are_quoted() {
        let dir = std::env::temp_dir().join(format!("qstar-shebang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tool");
        std::fs::write(&script, "#!/usr/bin/env python3;touch pwned\nprint(1)\n").unwrap();
        let cmd = posix(&script, &none()).unwrap();
        // Each word on its own: `python3;touch` is just a (missing) program name.
        assert!(cmd.starts_with("'python3;touch' pwned "), "{cmd}");
        std::fs::write(&script, "#!/bin/bash -e\necho hi\n").unwrap();
        assert!(posix(&script, &none()).unwrap().starts_with("/bin/bash -e "));
        // Variables and options set through env still reach env.
        std::fs::write(&script, "#!/usr/bin/env -S NODE_OPTIONS=--max-old-space-size=4096 node\n").unwrap();
        assert!(posix(&script, &none()).unwrap().starts_with("env 'NODE_OPTIONS=--max-old-space-size=4096' node "));
        std::fs::write(&script, "#!/usr/bin/env -i python3\n").unwrap();
        assert!(posix(&script, &none()).unwrap().starts_with("env -i python3 "));
        // A -S meant for the interpreter (python3 -S: no site) is kept.
        std::fs::write(&script, "#!/usr/bin/env python3 -S\n").unwrap();
        assert!(posix(&script, &none()).unwrap().starts_with("python3 -S "));
        // And the quoted line really runs (where there's a /bin/sh).
        #[cfg(unix)]
        {
            std::fs::write(&script, "#!/usr/bin/env -S QSTAR_T=ok sh\necho \"$QSTAR_T\"\n").unwrap();
            let cmd = posix(&script, &none()).unwrap();
            let out = crate::util::cmd("/bin/sh").args(["-c", &cmd]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok", "{cmd}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(unix)]
    fn sh_files_on_servers_fall_back_to_sh_without_bash() {
        let dir = std::env::temp_dir().join(format!("qstar-remote-sh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        let no_bash = dir.join("no-bash");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&no_bash).unwrap();
        for d in [&bin, &no_bash] {
            std::os::unix::fs::symlink("/bin/sh", d.join("sh")).unwrap();
        }
        // A stand-in bash that says it ran.
        std::fs::write(bin.join("bash"), "#!/bin/sh\necho \"bash ran $1\"\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("bash"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = dir.join("my script.sh");
        std::fs::write(&script, "echo \"sh ran\"\n").unwrap();

        let local = command_for(&script, &none()).unwrap();
        assert_eq!(local, format!("bash '{}'", script.display()));
        let remote = for_remote(&script, local);
        assert!(remote.starts_with("sh -c "), "{remote}");
        let run = |path: &Path| {
            let out = crate::util::cmd("/bin/sh").env("PATH", path).args(["-c", &remote]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(run(&bin), format!("bash ran {}", script.display()));
        assert_eq!(run(&no_bash), "sh ran");

        // Other files, .bash files and runners from settings are left alone.
        assert_eq!(for_remote(Path::new("/x/a.py"), "python3 -u /x/a.py".into()), "python3 -u /x/a.py");
        assert_eq!(for_remote(Path::new("/x/a.bash"), "bash /x/a.bash".into()), "bash /x/a.bash");
        assert_eq!(for_remote(Path::new("/x/a.sh"), "dash /x/a.sh".into()), "dash /x/a.sh");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn powershell_commands_for_windows() {
        let ps = |path: &str| match plan_for(Path::new(path), &none(), Shell::PowerShell) {
            Some(RunPlan::Command(c)) => c,
            other => panic!("{path}: {other:?}"),
        };
        assert_eq!(ps("/tmp/a.py"), "python -u /tmp/a.py");
        // Steps run only while the previous one worked, and a quoted
        // program needs `&` to be run.
        assert_eq!(
            ps("/tmp/my app/it's.c"),
            "Set-Location -LiteralPath '/tmp/my app'; if ($?) { gcc 'it''s.c' -o 'it''s.exe'; if ($?) { & '.\\it''s.exe' } }"
        );
        assert_eq!(ps("/p/main.rs"), "Set-Location -LiteralPath /p; if ($?) { rustc main.rs -o main.exe; if ($?) { .\\main.exe } }");
        // Placeholders in names stay inside their quotes; curly quotes too.
        assert_eq!(ps("/x/$file;calc.py"), "python -u '/x/$file;calc.py'");
        assert_eq!(ps("/x/\u{2019}x.py"), "python -u '/x/\u{2019}\u{2019}x.py'");
        assert_eq!(ps("/d/q.sql"), "Get-Content -Raw -LiteralPath /d/q.sql | sqlite3 :memory:");
        assert_eq!(ps("/d/a b/Makefile"), "Set-Location -LiteralPath '/d/a b'; if ($?) { make }");
        // Windows has no python3 or /usr/bin; settings only env reads go.
        let dir = std::env::temp_dir().join(format!("qstar-ps-shebang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tool");
        std::fs::write(&script, "#!/usr/bin/env -S PYTHONUTF8=1 python3 -u\nprint(1)\n").unwrap();
        let cmd = match plan_for(&script, &none(), Shell::PowerShell) {
            Some(RunPlan::Command(c)) => c,
            other => panic!("{other:?}"),
        };
        // (Words from a #! line starting with - are quoted: harmless, and
        // PowerShell can't mistake one for `--%`.)
        assert_eq!(cmd, format!("python '-u' {}", ps_quote(&script.to_string_lossy())));
        std::fs::write(&script, "#!/bin/bash\necho hi\n").unwrap();
        assert!(matches!(plan_for(&script, &none(), Shell::PowerShell), Some(RunPlan::Command(c)) if c.starts_with("bash ")));
        let _ = std::fs::remove_dir_all(dir);
        // An override is written for PowerShell there.
        let mut map = BTreeMap::new();
        map.insert("py".to_string(), "uv run $file && Write-Output done".to_string());
        assert_eq!(
            plan_for(Path::new("/x/my a.py"), &map, Shell::PowerShell),
            Some(RunPlan::Command("uv run '/x/my a.py'; if ($?) { Write-Output done }".into()))
        );
        // Every POSIX runner that makes sense on Windows has a twin.
        for ext in ["py", "js", "ts", "rb", "php", "pl", "lua", "sh", "r", "jl", "c", "cpp", "rs", "go", "java", "kt", "dart", "cs", "zig", "sql", "json", "ps1"] {
            assert!(windows_by_extension(ext).is_some(), "no Windows runner for .{ext}");
        }
    }

    #[test]
    fn lines_for_each_shell() {
        let dir = Path::new("/w/it's here");
        assert_eq!(Shell::Posix.in_dir(dir, "make"), "cd '/w/it'\\''s here' && make");
        assert_eq!(Shell::PowerShell.in_dir(dir, "make"), "Set-Location -LiteralPath '/w/it''s here'; if ($?) { make }");
        assert_eq!(Shell::PowerShell.cd(Path::new("/w/x")), "Set-Location -LiteralPath '/w/x'");
        let args: Vec<String> = ["-t", "me@box", "cd '/a b' && exec \"$SHELL\" -l"].iter().map(|s| s.to_string()).collect();
        assert_eq!(Shell::Posix.program("ssh", &args), "ssh -t me@box 'cd '\\''/a b'\\'' && exec \"$SHELL\" -l'");
        assert_eq!(
            Shell::PowerShell.program("C:\\Windows\\System32\\OpenSSH\\ssh.exe", &args),
            "& 'C:\\Windows\\System32\\OpenSSH\\ssh.exe' --% -t me@box \"cd '/a b' && exec \\\"$SHELL\\\" -l\""
        );
        assert_eq!(Shell::PowerShell.words(&["C:\\My Tools\\x.exe".into(), "a".into()]), "& 'C:\\My Tools\\x.exe' a");
    }

    #[test]
    fn windows_argument_quoting() {
        let q = windows_arg_quote;
        assert_eq!(q("plain"), "plain");
        assert_eq!(q("C:\\dir\\"), "C:\\dir\\");
        assert_eq!(q(""), "\"\"");
        assert_eq!(q("a b"), "\"a b\"");
        assert_eq!(q("dir with space\\"), "\"dir with space\\\\\"");
        assert_eq!(q("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(q("a\\\"b"), "\"a\\\\\\\"b\"");
        assert_eq!(q("back\\slash x"), "\"back\\slash x\"");
    }

    #[test]
    fn overrides_win_and_unknown_is_none() {
        let mut map = BTreeMap::new();
        map.insert("py".to_string(), "uv run $file".to_string());
        assert_eq!(command_for(Path::new("/x/a.py"), &map).unwrap(), "uv run /x/a.py");
        assert!(plan(Path::new("/x/a.unknownext"), &none()).is_none());
    }

    #[test]
    fn plans_special_files() {
        assert_eq!(plan(Path::new("/x/index.html"), &none()), Some(RunPlan::Live));
        assert_eq!(plan(Path::new("/x/README.md"), &none()), Some(RunPlan::Preview));
        assert_eq!(plan(Path::new("/x/report.pdf"), &none()), Some(RunPlan::OpenExternally));
        assert_eq!(posix(Path::new("/p/Makefile"), &none()).unwrap(), "cd /p && make");
        assert_eq!(posix(Path::new("/p/Cargo.toml"), &none()).unwrap(), "cd /p && cargo run");
        assert_eq!(posix(Path::new("/p/My App/Dockerfile"), &none()).unwrap(), "cd '/p/My App' && docker build -t my-app .");
    }

    #[test]
    #[cfg(unix)]
    fn runs_by_shebang_and_executable_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("qstar-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tool");
        std::fs::write(&script, "#!/usr/bin/env -S python3 -u\nprint(1)\n").unwrap();
        assert_eq!(command_for(&script, &none()).unwrap(), format!("python3 -u {}", script.display()));
        let bin = dir.join("prog");
        std::fs::write(&bin, [0u8, 1, 2]).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(command_for(&bin, &none()).unwrap(), bin.display().to_string());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reports_missing_toolchains() {
        let (file, tool, hint) = if cfg!(windows) {
            ("/x/a.go", "go", "GoLang.Go")
        } else if cfg!(target_os = "linux") {
            ("/x/a.go", "go", "sudo apt install golang-go")
        } else {
            ("/x/a.kt", "kotlinc", "kotlin")
        };
        let missing = missing_tool(tool, Path::new(file), |_| None).unwrap();
        assert_eq!(missing.tool, tool);
        assert!(missing.install.contains(hint), "{}", missing.install);
        assert!(missing_tool(tool, Path::new(file), |_| Some(PathBuf::from("/bin/x"))).is_none());
    }

    #[test]
    fn covers_many_languages() {
        for ext in [
            "py", "js", "ts", "rb", "php", "pl", "lua", "sh", "r", "jl", "c", "cpp", "rs", "go", "swift", "java", "kt",
            "scala", "dart", "cs", "hs", "ml", "clj", "ex", "erl", "nim", "zig", "cr", "f90", "cob", "adb", "rkt", "lisp",
            "wasm", "sql", "tex", "dot", "ipynb", "odin", "gleam", "raku",
        ] {
            assert!(posix_by_extension(ext).is_some(), "no runner for .{ext}");
        }
    }
}

#[cfg(all(test, unix))]
mod real_runs {
    use super::*;

    /// Runs real programs with the exact generated commands, for every
    /// toolchain installed on this machine. Missing toolchains are skipped.
    #[test]
    fn runs_real_programs() {
        let dir = std::env::temp_dir().join(format!("qstar real runs {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples: &[(&str, &str)] = &[
            ("hello.py", "print('hello from python')"),
            ("hello.js", "console.log('hello from js')"),
            ("hello.c", "#include <stdio.h>\nint main(void){puts(\"hello from c\");return 0;}"),
            ("hello.cpp", "#include <iostream>\nint main(){std::cout<<\"hello from c++\\n\";}"),
            ("hello.rs", "fn main(){println!(\"hello from rust\");}"),
            ("hello.swift", "print(\"hello from swift\")"),
            ("hello.rb", "puts 'hello from ruby'"),
            ("hello.pl", "print \"hello from perl\\n\";"),
            ("hello.sh", "echo hello from bash"),
            ("hello.lua", "print('hello from lua')"),
            ("hello.php", "<?php echo \"hello from php\\n\";"),
            ("hello.go", "package main\nimport \"fmt\"\nfunc main(){fmt.Println(\"hello from go\")}"),
            ("hello.java", "class Hello{public static void main(String[] a){System.out.println(\"hello from java\");}}"),
            ("hello.sql", "select 'hello from sql';"),
            ("data.json", "{\"hello\":\"from json\"}"),
            #[cfg(target_os = "macos")]
            ("hello.m", "#import <Foundation/Foundation.h>\nint main(){@autoreleasepool{printf(\"hello from objc\\n\");}return 0;}"),
            ("script", "#!/usr/bin/env python3\nprint('hello from shebang')"),
        ];
        let mut ran = Vec::new();
        for (name, code) in samples {
            let path = dir.join(name);
            std::fs::write(&path, code).unwrap();
            let Some(RunPlan::Command(cmd)) = plan(&path, &BTreeMap::new()) else {
                panic!("no run plan for {name}");
            };
            let tool = plan_here(&path, None, &BTreeMap::new()).unwrap().tool;
            let tool_missing = tool.is_some_and(|t| missing_tool(t, &path, crate::formatter::find_tool).is_some());
            if tool_missing {
                continue;
            }
            let out = crate::util::cmd("/bin/bash")
                .args(["-c", &cmd])
                .env("PATH", crate::util::login_path())
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            let expect = if *name == "data.json" { "from json" } else { "hello from" };
            assert!(
                out.status.success() && stdout.contains(expect),
                "{name}: `{cmd}` → status {:?}\nstdout: {stdout}\nstderr: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            ran.push(*name);
        }
        eprintln!("ran for real: {}", ran.join(", "));
        assert!(ran.len() >= 5, "expected several toolchains on a dev Mac, ran {ran:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Windows: the commands Run and QStar's terminal lines produce, run in
/// real Windows PowerShell 5.1 with real toolchains (the CI Windows runner
/// has Python, Node, GCC, Go, Rust and Java).
#[cfg(all(test, windows))]
pub(crate) mod windows_runs {
    use super::*;

    /// Run `line` in Windows PowerShell, as typed into QStar's terminal.
    pub(crate) fn powershell(line: &str, cwd: &Path) -> (String, String) {
        use base64::Engine as _;
        let utf16: Vec<u8> = line.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
        let out = crate::util::cmd("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded])
            .current_dir(cwd)
            .output()
            .unwrap();
        (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    }

    /// Whether Windows PowerShell can parse `line` (without running it).
    pub(crate) fn parses(line: &str) -> bool {
        let check = format!(
            "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseInput({}, [ref]$null, [ref]$e); $e.Count",
            ps_quote_always(line)
        );
        powershell(&check, &std::env::temp_dir()).0.trim() == "0"
    }

    fn scratch(name: &str) -> PathBuf {
        // A ' and [ ] in the folder name: PowerShell quoting and wildcards.
        let dir = std::env::temp_dir().join(format!("qstar {name}'s [1] {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn runs_real_programs_in_powershell() {
        let dir = scratch("run");
        let samples: &[(&str, &str, &str)] = &[
            ("hello.py", "print('hello from python')", "hello from python"),
            ("hello.js", "console.log('hello from js')", "hello from js"),
            ("hello.c", "#include <stdio.h>\nint main(void){puts(\"hello from c\");return 0;}", "hello from c"),
            ("hello.cpp", "#include <iostream>\nint main(){std::cout<<\"hello from c++\\n\";}", "hello from c++"),
            ("hello.rs", "fn main(){println!(\"hello from rust\");}", "hello from rust"),
            ("hello.go", "package main\nimport \"fmt\"\nfunc main(){fmt.Println(\"hello from go\")}", "hello from go"),
            ("Hello.java", "class Hello{public static void main(String[] a){System.out.println(\"hello from java\");}}", "hello from java"),
            ("hello.rb", "puts 'hello from ruby'", "hello from ruby"),
            ("hello.ps1", "Write-Output 'hello from powershell'", "hello from powershell"),
            ("data.json", "{\"hello\":\"from json\"}", "from json"),
            ("it's mine.py", "print('hello from a quoted name')", "hello from a quoted name"),
            ("script", "#!/usr/bin/env python3\nprint('hello from shebang')", "hello from shebang"),
        ];
        let mut ran = Vec::new();
        for (name, code, expect) in samples {
            let path = dir.join(name);
            std::fs::write(&path, code).unwrap();
            let Some(RunPlan::Command(cmd)) = plan(&path, &BTreeMap::new()) else { panic!("no run plan for {name}") };
            let tool = plan_here(&path, None, &BTreeMap::new()).unwrap().tool;
            if tool.is_some_and(|t| missing_tool(t, &path, crate::formatter::find_tool).is_some()) {
                eprintln!("skipped {name}: its toolchain isn't installed");
                continue;
            }
            // As Run types it: in the project folder, then the command.
            let line = Shell::LOCAL.in_dir(&dir, &cmd);
            let (stdout, stderr) = powershell(&line, &std::env::temp_dir());
            assert!(stdout.contains(expect), "{name}: `{line}`\nstdout: {stdout}\nstderr: {stderr}");
            ran.push(*name);
        }
        eprintln!("ran for real: {}", ran.join(", "));
        for needed in ["hello.py", "hello.js", "hello.ps1", "it's mine.py"] {
            assert!(ran.contains(&needed), "{needed} should run on the Windows runner; ran {ran:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_step_stops_the_rest() {
        let dir = scratch("steps");
        let line = Shell::PowerShell.in_dir(&dir.join("missing"), "Write-Output 'should not run'");
        let (stdout, _) = powershell(&line, &std::env::temp_dir());
        assert!(!stdout.contains("should not run"), "{stdout}");
        let line = Shell::PowerShell.in_dir(&dir, "(Get-Location).Path");
        // Compared as real paths: the temp folder may come as an 8.3 short name.
        use crate::util::Canonical as _;
        let got = PathBuf::from(powershell(&line, &std::env::temp_dir()).0.trim());
        assert_eq!(got.canon().unwrap(), dir.canon().unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Lines for ssh and docker pass every argument through unchanged.
    #[test]
    fn program_lines_pass_arguments_exactly() {
        let python = crate::formatter::find_tool("python").expect("python on the Windows runner");
        let args: Vec<String> = [
            "-c",
            "import sys, json; print(json.dumps(sys.argv[1:]))",
            "a b",
            "it's",
            "say \"hi\" to $HOME",
            "pi|pe & semi; <in> >out",
            "C:\\dir with space\\",
            "back\\slash",
            "exec \"${SHELL:-/bin/sh}\" -lc 'cd /a && ls'",
            "--%",
            "",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let line = Shell::PowerShell.program(&python.to_string_lossy(), &args);
        assert!(parses(&line), "{line}");
        let (stdout, stderr) = powershell(&line, &std::env::temp_dir());
        let got: Vec<String> = serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("{e}: {stdout} {stderr}\n{line}"));
        assert_eq!(got, args[2..].to_vec(), "{line}");
    }
}
