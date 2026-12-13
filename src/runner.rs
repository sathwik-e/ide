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

fn by_extension(ext: &str) -> Option<Runner> {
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
fn by_file_name(name: &str) -> Option<Runner> {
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

fn expand(template: &str, path: &Path) -> Option<String> {
    let dir = path.parent()?.to_string_lossy().to_string();
    let dir_name = path
        .parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().to_lowercase().replace(' ', "-"))
        .unwrap_or_else(|| "app".into());
    let file_name = path.file_name()?.to_string_lossy().to_string();
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let file = path.to_string_lossy().to_string();
    // One pass over the template, longest placeholder first at each `$`, so
    // `$file` doesn't eat `$fileName`. A substituted value is never scanned
    // again: a file or folder named `$file;…` must not be expanded a second
    // time, outside its quotes.
    let values = [
        ("$fileNameWithoutExt", stem),
        ("$fileName", file_name),
        ("$dirName", dir_name),
        ("$dir", dir),
        ("$file", file),
    ];
    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match values.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(&shell_quote(value));
                rest = &rest[name.len()..];
            }
            None => {
                out.push('$');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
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

/// macOS ships stand-in `java`/`javac` commands in /usr/bin that only print
/// "Unable to locate a Java Runtime" until a JDK is installed.
fn is_placeholder(tool: &str) -> bool {
    match tool {
        "java" | "javac" => !std::process::Command::new("/usr/libexec/java_home")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false),
        _ => false,
    }
}

fn ext_of(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Decide how to run `path`. `None` means nothing sensible is known.
pub fn plan(path: &Path, overrides: &BTreeMap<String, String>) -> Option<RunPlan> {
    let ext = ext_of(path);
    if let Some(template) = overrides.get(&ext) {
        return expand(template, path).map(RunPlan::Command);
    }
    match ext.as_str() {
        "html" | "htm" | "xhtml" => return Some(RunPlan::Live),
        "md" | "markdown" | "mdx" => return Some(RunPlan::Preview),
        _ => {}
    }
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if let Some((template, _, _)) = by_file_name(&name) {
        return expand(template, path).map(RunPlan::Command);
    }
    if let Some((template, _, _)) = by_extension(&ext) {
        return expand(template, path).map(RunPlan::Command);
    }
    if let Some(words) = shebang(path) {
        // Each word quoted, so the line runs the interpreter it names and
        // nothing else (`;`, `$(…)` or `|` in it stay plain text).
        let words: Vec<String> = words.iter().map(|w| shell_quote(w)).collect();
        return Some(RunPlan::Command(format!("{} {}", words.join(" "), shell_quote(&path.to_string_lossy()))));
    }
    if is_executable(path) {
        return Some(RunPlan::Command(shell_quote(&path.to_string_lossy())));
    }
    if OPEN_EXTERNALLY.contains(&ext.as_str()) {
        return Some(RunPlan::OpenExternally);
    }
    None
}

/// Run's command for a file on a server or in a container. Those may have
/// no bash (Alpine and other BusyBox images), so the default `.sh` runner
/// uses bash where it exists and sh otherwise. Every other command, and a
/// runner set in settings, is used as it is.
pub fn for_remote(path: &Path, command: String) -> String {
    let default_sh = by_extension("sh").and_then(|(template, _, _)| expand(template, path));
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
    let ok = plan(path, overrides).is_some();
    if let Ok(mut map) = cache.lock() {
        if map.len() > 512 {
            map.clear();
        }
        map.insert(path.to_path_buf(), (Instant::now(), ok));
    }
    ok
}

/// If the runner for `path` needs a tool that isn't installed, say which
/// and how to get it. Overrides are trusted as-is.
pub fn missing_tool(path: &Path, overrides: &BTreeMap<String, String>, find: impl Fn(&str) -> Option<PathBuf>) -> Option<MissingTool> {
    let ext = ext_of(path);
    if overrides.contains_key(&ext) {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let (_, tool, install) = by_file_name(&name).or_else(|| by_extension(&ext))?;
    if find(tool).is_some() && !is_placeholder(tool) {
        return None;
    }
    Some(MissingTool { tool, install })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    #[test]
    fn expands_placeholders_and_quotes_paths() {
        let cmd = command_for(Path::new("/tmp/my dir/main.c"), &none()).unwrap();
        assert_eq!(cmd, "cd '/tmp/my dir' && cc main.c -o main && ./main");
        assert_eq!(command_for(Path::new("/tmp/a.py"), &none()).unwrap(), "python3 -u /tmp/a.py");
    }

    #[test]
    fn placeholders_in_file_and_folder_names_stay_quoted() {
        // A name that contains a placeholder must not be expanded again.
        let cmd = command_for(Path::new("/tmp/$file;touch pwned;/$file;id;.dot"), &none()).unwrap();
        assert_eq!(
            cmd,
            "cd '/tmp/$file;touch pwned;' && dot -Tsvg '$file;id;.dot' -o '$file;id;'.svg && open '$file;id;'.svg"
        );
        let cmd = command_for(Path::new("/x/$dirName $fileName.c"), &none()).unwrap();
        assert_eq!(cmd, "cd /x && cc '$dirName $fileName.c' -o '$dirName $fileName' && ./'$dirName $fileName'");
        let mut map = BTreeMap::new();
        map.insert("txt".to_string(), "echo $fileName $dir $5 $".to_string());
        assert_eq!(command_for(Path::new("/a b/$file.txt"), &map).unwrap(), "echo '$file.txt' '/a b' $5 $");
    }

    #[test]
    fn shebang_words_are_quoted() {
        let dir = std::env::temp_dir().join(format!("qstar-shebang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("tool");
        std::fs::write(&script, "#!/usr/bin/env python3;touch pwned\nprint(1)\n").unwrap();
        let cmd = command_for(&script, &none()).unwrap();
        // Each word on its own: `python3;touch` is just a (missing) program name.
        assert!(cmd.starts_with("'python3;touch' pwned "), "{cmd}");
        std::fs::write(&script, "#!/bin/bash -e\necho hi\n").unwrap();
        assert!(command_for(&script, &none()).unwrap().starts_with("/bin/bash -e "));
        // Variables and options set through env still reach env.
        std::fs::write(&script, "#!/usr/bin/env -S NODE_OPTIONS=--max-old-space-size=4096 node\n").unwrap();
        assert!(command_for(&script, &none()).unwrap().starts_with("env 'NODE_OPTIONS=--max-old-space-size=4096' node "));
        std::fs::write(&script, "#!/usr/bin/env -i python3\n").unwrap();
        assert!(command_for(&script, &none()).unwrap().starts_with("env -i python3 "));
        // A -S meant for the interpreter (python3 -S: no site) is kept.
        std::fs::write(&script, "#!/usr/bin/env python3 -S\n").unwrap();
        assert!(command_for(&script, &none()).unwrap().starts_with("python3 -S "));
        // And the quoted line really runs.
        std::fs::write(&script, "#!/usr/bin/env -S QSTAR_T=ok sh\necho \"$QSTAR_T\"\n").unwrap();
        let cmd = command_for(&script, &none()).unwrap();
        let out = std::process::Command::new("/bin/sh").args(["-c", &cmd]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok", "{cmd}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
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
            let out = std::process::Command::new("/bin/sh").env("PATH", path).args(["-c", &remote]).output().unwrap();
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
        assert_eq!(command_for(Path::new("/p/Makefile"), &none()).unwrap(), "cd /p && make");
        assert_eq!(command_for(Path::new("/p/Cargo.toml"), &none()).unwrap(), "cd /p && cargo run");
        assert_eq!(command_for(Path::new("/p/My App/Dockerfile"), &none()).unwrap(), "cd '/p/My App' && docker build -t my-app .");
    }

    #[test]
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
        let missing = missing_tool(Path::new("/x/a.kt"), &none(), |_| None).unwrap();
        assert_eq!(missing.tool, "kotlinc");
        assert!(missing.install.contains("kotlin"));
        assert!(missing_tool(Path::new("/x/a.kt"), &none(), |_| Some(PathBuf::from("/bin/x"))).is_none());
    }

    #[test]
    fn covers_many_languages() {
        for ext in [
            "py", "js", "ts", "rb", "php", "pl", "lua", "sh", "r", "jl", "c", "cpp", "rs", "go", "swift", "java", "kt",
            "scala", "dart", "cs", "hs", "ml", "clj", "ex", "erl", "nim", "zig", "cr", "f90", "cob", "adb", "rkt", "lisp",
            "wasm", "sql", "tex", "dot", "ipynb", "odin", "gleam", "raku",
        ] {
            assert!(by_extension(ext).is_some(), "no runner for .{ext}");
        }
    }
}

#[cfg(test)]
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
            let tool_missing = missing_tool(&path, &BTreeMap::new(), crate::formatter::find_tool).is_some();
            if tool_missing {
                continue;
            }
            let out = std::process::Command::new("/bin/bash")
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
