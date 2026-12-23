//! The project a file belongs to, and how to run it. Run on `Program.cs`
//! means `dotnet run`, on a file of a Cargo package `cargo run`, on a C file
//! under a CMakeLists.txt a CMake build. A file in no project runs alone
//! (see `runner`).
//!
//! Only files that belong to you count: a `Cargo.toml` another user left in
//! `/tmp` could run their build script as you.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use crate::runner::Shell;

/// How to run a file as part of its project.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Where the command runs.
    pub dir: PathBuf,
    pub command: String,
    /// The program it needs.
    pub tool: &'static str,
    /// Packages the project lists that aren't there yet.
    pub prepare: Option<Prepare>,
}

/// Getting a project's packages. They come from the internet and may run
/// code while installing, so QStar asks first.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepare {
    /// "the packages in package.json"
    pub what: String,
    pub command: String,
}

fn mine(path: &Path) -> bool {
    crate::util::owned_by_me(path)
}

/// The folders at and above `file`'s, nearest first, up to `root` (the open
/// folder) or, for a file outside it, up to your home folder. Projects
/// around the open folder count too (`my-app/src` opened alone), but your
/// home folder itself never does: a stray `~/package.json` isn't a project.
fn above<'a>(file: &'a Path, root: Option<&'a Path>) -> impl Iterator<Item = &'a Path> {
    let home = dirs::home_dir();
    file.ancestors().skip(1).take_while(move |d| (Some(*d) == root || home.as_deref() != Some(*d)) && mine(d))
}

/// The nearest folder with one of `names`, and which it has.
fn find<'a>(file: &'a Path, root: Option<&'a Path>, names: &[&'static str]) -> Option<(&'a Path, &'static str)> {
    above(file, root).find_map(|d| names.iter().find(|n| has(d, n)).map(|n| (d, *n)))
}

fn has(dir: &Path, name: &str) -> bool {
    let p = dir.join(name);
    p.is_file() && mine(&p)
}

fn read(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() <= 4 * 1024 * 1024 => std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The C# project at or above `file`.
pub fn csproj(file: &Path, root: Option<&Path>) -> Option<PathBuf> {
    above(file, root).find_map(|d| {
        let mut found: Vec<PathBuf> =
            std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "csproj") && p.is_file() && mine(p)).collect();
        found.sort();
        found.into_iter().next()
    })
}

/// A virtualenv's interpreter: `bin/python`, or `Scripts\python.exe` on Windows.
pub fn venv_python(venv: &Path) -> PathBuf {
    if cfg!(windows) { venv.join("Scripts").join("python.exe") } else { venv.join("bin").join("python") }
}

/// The Python of the project's own virtualenv (`.venv`, `venv` or `env`).
pub fn project_venv(file: &Path, root: Option<&Path>) -> Option<PathBuf> {
    above(file, root).find_map(|d| {
        [".venv", "venv", "env"].iter().map(|v| d.join(v)).find(|v| mine(v)).map(|v| venv_python(&v)).filter(|p| p.is_file())
    })
}

pub const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

fn words(shell: Shell, w: &[&str]) -> String {
    shell.words(&w.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

fn step(dir: &Path, command: String, tool: &'static str) -> Option<Step> {
    Some(Step { dir: dir.to_path_buf(), command, tool, prepare: None })
}

/// How to run `file` as part of its project; None when it's in none.
pub fn plan(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let name = file.file_name()?.to_string_lossy().to_lowercase();
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dir = file.parent()?;
    match name.as_str() {
        "package.json" => return package_json(dir, shell),
        "cmakelists.txt" => return cmake(file, root, shell),
        "pom.xml" => return maven(dir, None, shell),
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => return gradle(file, root, shell),
        "requirements.txt" | "pyproject.toml" => {
            let p = python_packages(dir, &name, shell)?;
            return step(dir, p.command, PYTHON);
        }
        _ => {}
    }
    match ext.as_str() {
        "csproj" => step(dir, words(shell, &["dotnet", "run", "--project", &file.to_string_lossy()]), "dotnet"),
        "cs" => csharp(file, root, shell),
        "rs" => rust(file, root, shell),
        "go" => go(file, root, shell),
        "c" | "cpp" | "cc" | "cxx" | "c++" | "h" | "hpp" | "hh" => cmake(file, root, shell).or_else(|| make_run(file, root, shell)).or_else(|| c_files(file, shell)),
        "java" | "kt" => {
            let (d, build) = find(file, root, &["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"])?;
            if build == "pom.xml" { maven(d, Some(file), shell) } else { gradle(file, root, shell) }
        }
        "py" | "pyw" => python(file, root, shell),
        "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "tsx" | "jsx" | "vue" | "svelte" | "astro" | "html" | "htm" => web(file, root, shell, &ext),
        _ => None,
    }
}

fn csharp(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    if let Some(project) = csproj(file, root) {
        return step(project.parent()?, words(shell, &["dotnet", "run", "--project", &project.to_string_lossy()]), "dotnet");
    }
    // Without a project: `dotnet run file.cs` (.NET 10 and later), unless
    // the older `dotnet script` is installed.
    let path = file.to_string_lossy();
    let line = if crate::formatter::find_tool("dotnet-script").is_some() { words(shell, &["dotnet", "script", &path]) } else { words(shell, &["dotnet", "run", &path]) };
    step(file.parent()?, line, "dotnet")
}

fn has_main(text: &str, start: &str) -> bool {
    text.lines().any(|l| l.trim_start().trim_start_matches("pub ").trim_start_matches("async ").starts_with(start))
}

fn rust(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let (package, _) = find(file, root, &["Cargo.toml"])?;
    let rel: Vec<String> = file.strip_prefix(package).ok()?.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let args = crate::debug::cargo_target_args(package, file);
    match rel.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["tests", name] => return step(package, words(shell, &["cargo", "test", "--test", name.trim_end_matches(".rs")]), "cargo"),
        ["benches", name] => return step(package, words(shell, &["cargo", "bench", "--bench", name.trim_end_matches(".rs")]), "cargo"),
        ["src" | "examples", ..] | ["build.rs"] => {}
        // A script that only happens to lie in the package's folder.
        _ if has_main(&read(file), "fn main(") => return None,
        _ => {}
    }
    let mut w = vec!["cargo", "run"];
    w.extend(args.iter().map(String::as_str));
    step(package, words(shell, &w), "cargo")
}

fn go(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let (module, _) = find(file, root, &["go.mod"])?;
    let dir = file.parent()?;
    if file.file_name()?.to_string_lossy().ends_with("_test.go") {
        return step(dir, "go test -v .".into(), "go");
    }
    let is_main = read(file).lines().any(|l| l.split_whitespace().take(2).eq(["package", "main"]));
    // A library's file runs the module's program, if it has one at the top.
    let dir = if is_main { dir } else { module };
    step(dir, words(shell, &["go", "run", "."]), "go")
}

// ---------------------------------------------------------------- C and C++

/// `add_executable(name …)`: the first program a CMakeLists.txt names.
fn cmake_program(text: &str) -> Option<String> {
    let text: String = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let argument = |command: &str| {
        let lower = text.to_ascii_lowercase();
        let mut from = 0;
        while let Some(at) = lower[from..].find(command).map(|i| i + from) {
            from = at + command.len();
            let own_word = !lower[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            if let Some(inside) = text[from..].trim_start().strip_prefix('(').filter(|_| own_word) {
                return inside.split(|c: char| c.is_whitespace() || c == ')').find(|w| !w.is_empty()).map(|w| w.trim_matches('"').to_string());
            }
        }
        None
    };
    let name = argument("add_executable")?;
    let name = if matches!(name.as_str(), "${PROJECT_NAME}" | "${CMAKE_PROJECT_NAME}") { argument("project")? } else { name };
    name.chars().all(|c| c.is_alphanumeric() || "_-.+".contains(c)).then_some(name)
}

fn cmake(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let lists: Vec<&Path> = above(file, root).filter(|d| has(d, "CMakeLists.txt")).collect();
    let top = *lists.last()?;
    let build = format!("cmake -S . -B build{} && cmake --build build", if shell == Shell::Posix { " -DCMAKE_BUILD_TYPE=Debug -DCMAKE_EXPORT_COMPILE_COMMANDS=ON" } else { "" });
    let mut steps: Vec<String> = build.split(" && ").map(str::to_string).collect();
    let texts: Vec<(&Path, String)> = lists.iter().map(|d| (*d, read(&d.join("CMakeLists.txt")))).collect();
    let moved = texts.iter().any(|(_, t)| t.contains("RUNTIME_OUTPUT_DIRECTORY"));
    // The program of the nearest list that has one, where CMake puts it.
    if let Some((rel, program)) = texts.iter().find_map(|(d, t)| Some((d.strip_prefix(top).ok()?.to_path_buf(), cmake_program(t)?))).filter(|_| !moved) {
        steps.push(match shell {
            Shell::Posix => words(shell, &[&format!("./{}", Path::new("build").join(rel).join(&program).display())]),
            // Visual Studio's build goes in a Debug folder, Ninja's doesn't.
            Shell::PowerShell => {
                let at = |dir: &str| {
                    let p = std::iter::once("build".to_string()).chain(rel.iter().map(|p| p.to_string_lossy().to_string())).chain((!dir.is_empty()).then(|| dir.to_string())).chain([format!("{program}.exe")]).collect::<Vec<_>>().join("\\");
                    crate::runner::ps_quote(&format!(".\\{p}"))
                };
                format!("if (Test-Path -LiteralPath {d}) {{ & {d} }} else {{ & {n} }}", d = at("Debug"), n = at(""))
            }
        });
    }
    step(top, shell.steps(&steps), "cmake")
}

/// A Makefile with a `run` target.
fn make_run(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let (dir, name) = find(file, root, &["Makefile", "makefile", "GNUmakefile"])?;
    let runs = read(&dir.join(name)).lines().any(|l| l.strip_prefix("run").is_some_and(|r| r.trim_start().starts_with(':') && !r.trim_start().starts_with(":=")));
    if runs { step(dir, words(shell, &["make", "run"]), "make") } else { None }
}

/// The other files a C or C++ program needs, found by its own `#include
/// "…"` lines: `greet.h` beside it or in `include` brings that folder and
/// `greet.c` (beside it, beside the header, or in `src`).
#[derive(Debug, Default, PartialEq)]
pub struct Parts {
    pub sources: Vec<PathBuf>,
    pub include: Vec<PathBuf>,
}

pub fn c_parts(file: &Path) -> Parts {
    let mut parts = Parts::default();
    let Some(dir) = file.parent() else { return parts };
    let up = dir.parent().filter(|_| dir.file_name().is_some_and(|n| n == "src"));
    let mut seen: BTreeSet<PathBuf> = BTreeSet::from([file.to_path_buf()]);
    let mut todo = vec![file.to_path_buf()];
    while let Some(at) = todo.pop() {
        if seen.len() > 400 {
            break;
        }
        let here = at.parent().unwrap_or(dir).to_path_buf();
        for line in read(&at).lines() {
            let Some(name) = line.trim_start().strip_prefix('#').map(str::trim_start).and_then(|l| l.strip_prefix("include")).map(str::trim_start).and_then(|l| l.strip_prefix('"')).and_then(|l| l.split('"').next())
            else {
                continue;
            };
            let folders = [Some(here.clone()), Some(dir.to_path_buf()), Some(dir.join("include")), up.map(|u| u.join("include")), up.map(Path::to_path_buf)];
            let Some(folder) = folders.into_iter().flatten().find(|f| f.join(name).is_file()) else { continue };
            let header = folder.join(name);
            // The compiler looks in the including file's own folder itself.
            if folder != here && !parts.include.contains(&folder) {
                parts.include.push(folder);
            }
            if !seen.insert(header.clone()) {
                continue;
            }
            let beside = header.parent().map(Path::to_path_buf);
            let stem = header.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let source = [beside, Some(dir.to_path_buf()), Some(dir.join("src"))].into_iter().flatten().find_map(|f| {
                ["c", "cpp", "cc", "cxx"].iter().map(|e| f.join(format!("{stem}.{e}"))).find(|p| p.is_file())
            });
            if let Some(source) = source.filter(|s| seen.insert(s.clone())) {
                parts.sources.push(source.clone());
                todo.push(source);
            }
            todo.push(header);
        }
    }
    parts.sources.sort();
    parts
}

fn c_files(file: &Path, shell: Shell) -> Option<Step> {
    let ext = file.extension()?.to_string_lossy().to_lowercase();
    if ext.starts_with('h') {
        return None;
    }
    let parts = c_parts(file);
    let text = read(file);
    let math = cfg!(target_os = "linux") && ext == "c" && text.contains("<math.h>");
    if parts == Parts::default() && !math {
        return None;
    }
    let dir = file.parent()?;
    let show = |p: &Path| p.strip_prefix(dir).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| p.to_string_lossy().to_string());
    let cpp = ext != "c" || parts.sources.iter().any(|s| s.extension().is_none_or(|e| e != "c"));
    let tool = match (cfg!(windows), cpp) {
        (true, true) => "g++",
        (true, false) => "gcc",
        (false, true) => "c++",
        (false, false) => "cc",
    };
    let stem = file.file_stem()?.to_string_lossy().to_string();
    let program = if cfg!(windows) { format!("{stem}.exe") } else { stem };
    let mut w = vec![tool.to_string()];
    if cpp {
        w.push("-std=c++20".into());
    }
    w.extend(parts.include.iter().flat_map(|i| ["-I".to_string(), show(i)]));
    w.push(show(file));
    w.extend(parts.sources.iter().map(|s| show(s)));
    w.extend(["-o".to_string(), program.clone()]);
    if math {
        w.push("-lm".into());
    }
    let run = words(shell, &[&if shell == Shell::Posix { format!("./{program}") } else { format!(".\\{program}") }]);
    step(dir, shell.steps(&[shell.words(&w), run]), tool)
}

// ------------------------------------------------------------ Java, Kotlin

/// The class to start for a Java or Kotlin file with a `main`.
fn main_class(file: &Path) -> Option<String> {
    let text = read(file);
    let kotlin = file.extension()?.eq_ignore_ascii_case("kt");
    let found = if kotlin { has_main(&text, "fun main(") } else { text.contains(" main(") && text.contains("static void main") };
    if !found {
        return None;
    }
    let package = text.lines().find_map(|l| l.trim().strip_prefix("package ")).map(|p| p.trim().trim_end_matches(';').trim().to_string());
    let stem = file.file_stem()?.to_string_lossy().to_string();
    let class = if kotlin {
        let mut c = stem.chars();
        format!("{}{}Kt", c.next()?.to_uppercase(), c.as_str())
    } else {
        stem
    };
    let name = package.map_or(class.clone(), |p| format!("{p}.{class}"));
    name.chars().all(|c| c.is_alphanumeric() || "._$".contains(c)).then_some(name)
}

/// The only class with a `main` in a Maven project's sources.
fn only_main(dir: &Path) -> Option<String> {
    let mut mains = Vec::new();
    let mut todo = vec![dir.join("src/main/java"), dir.join("src/main/kotlin")];
    let mut looked = 0;
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            looked += 1;
            if looked > 2000 || mains.len() > 1 {
                return None;
            }
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) { todo.push(p) } else { mains.extend(main_class(&p)) }
        }
    }
    if mains.len() == 1 { mains.pop() } else { None }
}

/// The project's own `mvnw` or `gradlew`, which fetches the right version
/// itself and needs only Java.
fn wrapper(dir: &Path, name: &str, shell: Shell) -> Option<String> {
    let file = if shell == Shell::PowerShell { format!("{name}.{}", if name == "mvnw" { "cmd" } else { "bat" }) } else { name.to_string() };
    if !has(dir, &file) {
        return None;
    }
    // Through sh: a downloaded project may have lost the executable bit.
    Some(if shell == Shell::PowerShell { format!(".\\{file}") } else { format!("sh ./{file}") })
}

fn maven(dir: &Path, file: Option<&Path>, shell: Shell) -> Option<Step> {
    let (program, tool) = wrapper(dir, "mvnw", shell).map_or(("mvn".to_string(), "mvn"), |w| (w, "java"));
    let main = file.and_then(main_class).or_else(|| only_main(dir));
    let mut line = format!("{program} -q compile exec:java");
    if let Some(main) = main {
        line.push(' ');
        // Quoted: PowerShell splits an unquoted -Da.b=c at the dot.
        line.push_str(&if shell == Shell::PowerShell { format!("'-Dexec.mainClass={main}'") } else { format!("-Dexec.mainClass={}", shell.quote(&main)) });
    }
    step(dir, line, tool)
}

fn gradle(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let (module, _) = find(file, root, &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"])?;
    // The wrapper and settings are at the top of a project with modules.
    let top = above(file, root).find(|d| has(d, "settings.gradle") || has(d, "settings.gradle.kts") || has(d, "gradlew")).unwrap_or(module);
    let (program, tool) = wrapper(top, "gradlew", shell).map_or(("gradle".to_string(), "gradle"), |w| (w, "java"));
    let task = match module.strip_prefix(top) {
        Ok(rel) if !rel.as_os_str().is_empty() => format!(":{}:run", rel.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join(":")),
        _ => "run".into(),
    };
    step(top, format!("{program} --console=plain -q {}", shell.quote(&task)), tool)
}

// ------------------------------------------------------------------ Python

fn python(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let cwd = root.filter(|r| file.starts_with(r)).or(file.parent())?;
    let path = file.to_string_lossy();
    if let Some(python) = project_venv(file, root) {
        return step(cwd, words(shell, &[&python.to_string_lossy(), "-u", &path]), "");
    }
    let (dir, name) = find(file, root, &["requirements.txt"])?;
    let venv = venv_python(&dir.join(".venv"));
    let prepare = python_packages(dir, name, shell);
    Some(Step { dir: cwd.to_path_buf(), command: words(shell, &[PYTHON, "-u", &path]), tool: PYTHON, prepare: prepare.map(|p| Prepare { command: shell.steps(&[shell.in_dir(dir, &p.command), shell.in_dir(cwd, &words(shell, &[&venv.to_string_lossy(), "-u", &path]))]), ..p }) })
}

/// Install a project's Python packages into its own `.venv`, made if
/// there's none, so nothing reaches the system's Python (which refuses on
/// Linux Mint and with Homebrew).
fn python_packages(dir: &Path, list: &str, shell: Shell) -> Option<Prepare> {
    let existing = [".venv", "venv", "env"].iter().map(|v| dir.join(v)).find(|v| venv_python(v).is_file() && mine(v));
    let mut steps = Vec::new();
    let venv = existing.unwrap_or_else(|| {
        steps.push(words(shell, &[PYTHON, "-m", "venv", ".venv"]));
        dir.join(".venv")
    });
    let python = venv_python(&venv);
    let python = python.strip_prefix(dir).unwrap_or(&python).to_string_lossy().to_string();
    let python = if cfg!(windows) { format!(".\\{python}") } else { python };
    let mut install = vec![python.as_str(), "-m", "pip", "install", "--disable-pip-version-check"];
    if list == "requirements.txt" { install.extend(["-r", "requirements.txt"]) } else { install.extend(["-e", "."]) }
    steps.push(words(shell, &install));
    Some(Prepare { what: format!("the packages in {list}"), command: shell.steps(&steps) })
}

// --------------------------------------------------------------- JavaScript

struct Package {
    json: serde_json::Value,
    /// `npm`, `pnpm`, `yarn` or `bun`, by the lock file.
    manager: &'static str,
}

impl Package {
    fn read(dir: &Path) -> Option<Self> {
        let json = serde_json::from_str(&read(&dir.join("package.json"))).ok()?;
        let manager = [("bun.lock", "bun"), ("bun.lockb", "bun"), ("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn")]
            .iter()
            .find(|(lock, _)| dir.join(lock).is_file())
            .map_or("npm", |(_, m)| *m);
        Some(Self { json, manager })
    }

    fn script(&self, names: &[&'static str]) -> Option<&'static str> {
        names.iter().find(|n| self.json["scripts"][**n].is_string()).copied()
    }

    fn needs(&self, name: &str) -> bool {
        ["dependencies", "devDependencies"].iter().any(|k| self.json[*k].get(name).is_some())
    }

    /// The install to offer when the project's packages aren't there. A
    /// workspace's packages may be in a folder above.
    fn prepare(&self, dir: &Path, run: &str, shell: Shell) -> Option<Prepare> {
        let lists = ["dependencies", "devDependencies"].iter().any(|k| self.json[*k].as_object().is_some_and(|o| !o.is_empty()));
        let there = dir.ancestors().take(6).any(|d| d.join("node_modules").is_dir()) || dir.join(".pnp.cjs").is_file();
        (lists && !there).then(|| Prepare {
            what: "the packages in package.json".into(),
            command: shell.steps(&[format!("{} install", self.manager), run.to_string()]),
        })
    }
}

fn package_json(dir: &Path, shell: Shell) -> Option<Step> {
    let package = Package::read(dir)?;
    let line = match package.script(&["start", "dev", "serve"]) {
        Some(script) => format!("{} run {script}", package.manager),
        None => {
            let main = package.json["main"].as_str().map(str::to_string).or_else(|| ["index.js", "main.js", "server.js", "app.js", "src/index.js"].iter().find(|f| dir.join(f).is_file()).map(|f| f.to_string()))?;
            words(shell, &["node", &main])
        }
    };
    Some(Step { dir: dir.to_path_buf(), tool: package.manager, prepare: package.prepare(dir, &line, shell), command: line })
}

/// A page or component runs its project's dev server; a script runs alone,
/// after its packages are there.
fn web(file: &Path, root: Option<&Path>, shell: Shell, ext: &str) -> Option<Step> {
    let (dir, _) = find(file, root, &["package.json"])?;
    let package = Package::read(dir)?;
    let page = matches!(ext, "tsx" | "jsx" | "vue" | "svelte" | "astro") || (matches!(ext, "html" | "htm") && file.parent() == Some(dir) && package.needs("vite"));
    if page {
        let script = package.script(&["dev", "start", "serve"])?;
        let line = format!("{} run {script}", package.manager);
        return Some(Step { dir: dir.to_path_buf(), tool: package.manager, prepare: package.prepare(dir, &line, shell), command: line });
    }
    if matches!(ext, "html" | "htm") {
        return None;
    }
    let path = file.to_string_lossy();
    let cwd = root.filter(|r| file.starts_with(r)).unwrap_or(dir);
    let (line, tool) = if ext.ends_with("ts") && crate::formatter::find_tool("tsx").is_some() {
        (words(shell, &["tsx", &path]), "tsx")
    } else if ext.ends_with("ts") {
        (words(shell, &["npx", "--yes", "tsx", &path]), "npx")
    } else { (words(shell, &["node", &path]), "node") };
    let prepare = package.prepare(dir, &line, shell).map(|p| Prepare { command: shell.steps(&[shell.in_dir(dir, &format!("{} install", package.manager)), shell.in_dir(cwd, &line)]), ..p });
    Some(Step { dir: cwd.to_path_buf(), command: line, tool, prepare })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            // A space and a quote, as real folders have.
            let dir = std::env::temp_dir().join(format!("qstar project's {name} {}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for (path, text) in files {
                let p = dir.join(path);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            Self(dir)
        }

        fn plan(&self, file: &str) -> Option<Step> {
            plan(&self.0.join(file), Some(&self.0), Shell::Posix)
        }

        fn command(&self, file: &str) -> (PathBuf, String) {
            let s = self.plan(file).unwrap_or_else(|| panic!("no plan for {file}"));
            (s.dir.strip_prefix(&self.0).unwrap().to_path_buf(), s.command)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at(dir: &str, command: &str) -> (PathBuf, String) {
        (PathBuf::from(dir), command.to_string())
    }

    #[test]
    fn rust_files_run_their_package() {
        let f = Folder::new(
            "rust",
            &[
                ("app/Cargo.toml", ""),
                ("app/src/main.rs", "mod greet;\nfn main() {}"),
                ("app/src/greet.rs", ""),
                ("app/src/bin/tool.rs", "fn main() {}"),
                ("app/examples/demo.rs", "fn main() {}"),
                ("app/tests/api.rs", ""),
                ("app/scripts/once.rs", "fn main() {}"),
                ("alone.rs", "fn main() {}"),
            ],
        );
        assert_eq!(f.command("app/src/main.rs"), at("app", "cargo run"));
        assert_eq!(f.command("app/src/greet.rs"), at("app", "cargo run"));
        assert_eq!(f.command("app/src/bin/tool.rs"), at("app", "cargo run --bin tool"));
        assert_eq!(f.command("app/examples/demo.rs"), at("app", "cargo run --example demo"));
        assert_eq!(f.command("app/tests/api.rs"), at("app", "cargo test --test api"));
        assert_eq!(f.plan("app/scripts/once.rs"), None, "a script that isn't part of the package runs alone");
        assert_eq!(f.plan("alone.rs"), None);
    }

    #[test]
    fn go_and_csharp_and_java_projects() {
        let f = Folder::new(
            "more",
            &[
                ("go/go.mod", "module x"),
                ("go/cmd/srv/main.go", "// about\npackage main\n"),
                ("go/lib/a.go", "package lib\n"),
                ("cs/App/App.csproj", "<Project/>"),
                ("cs/App/Program.cs", ""),
                ("mvn/pom.xml", ""),
                ("mvn/src/main/java/com/x/Main.java", "package com.x;\nclass Main { public static void main(String[] a) {} }"),
                ("mvn/src/main/java/com/x/Util.java", "package com.x;\nclass Util {}"),
                ("gr/settings.gradle", ""),
                ("gr/gradlew", ""),
                ("gr/app/build.gradle.kts", ""),
                ("gr/app/src/main/kotlin/App.kt", "fun main() {}"),
            ],
        );
        assert_eq!(f.command("go/cmd/srv/main.go"), at("go/cmd/srv", "go run ."));
        assert_eq!(f.command("go/lib/a.go"), at("go", "go run ."));
        let (dir, line) = f.command("cs/App/Program.cs");
        assert_eq!(dir, Path::new("cs/App"));
        assert!(line.starts_with("dotnet run --project '") && line.ends_with("App.csproj'"), "{line}");
        assert_eq!(f.command("cs/App/App.csproj").1, line);
        let main = at("mvn", "mvn -q compile exec:java -Dexec.mainClass=com.x.Main");
        assert_eq!(f.command("mvn/src/main/java/com/x/Main.java"), main);
        assert_eq!(f.command("mvn/src/main/java/com/x/Util.java"), main, "a file without main starts the project's");
        assert_eq!(f.command("mvn/pom.xml"), main);
        let run = f.plan("gr/app/src/main/kotlin/App.kt").unwrap();
        assert_eq!((run.dir.as_path(), run.command.as_str(), run.tool), (f.0.join("gr").as_path(), "sh ./gradlew --console=plain -q :app:run", "java"));
    }

    #[test]
    fn cmake_programs() {
        assert_eq!(cmake_program("project(hello C)\n# add_executable(no no.c)\nadd_executable( app main.c)").as_deref(), Some("app"));
        assert_eq!(cmake_program("Project(\"hello\" C)\nADD_EXECUTABLE(${PROJECT_NAME} a.c)").as_deref(), Some("hello"));
        assert_eq!(cmake_program("add_executable(${X} a.c)"), None);
        assert_eq!(cmake_program("my_add_executable(x)\nadd_library(y)"), None);
        let f = Folder::new("cmake", &[("CMakeLists.txt", "project(x)\nadd_subdirectory(app)"), ("app/CMakeLists.txt", "add_executable(demo main.c)"), ("app/main.c", "")]);
        assert_eq!(f.command("app/main.c"), at("", "cmake -S . -B build -DCMAKE_BUILD_TYPE=Debug -DCMAKE_EXPORT_COMPILE_COMMANDS=ON && cmake --build build && ./build/app/demo"));
        let line = plan(&f.0.join("CMakeLists.txt"), Some(&f.0), Shell::PowerShell).unwrap().command;
        assert_eq!(line, "cmake -S . -B build; if ($?) { cmake --build build }");
        let line = plan(&f.0.join("app/main.c"), Some(&f.0), Shell::PowerShell).unwrap().command;
        assert!(line.ends_with("if (Test-Path -LiteralPath .\\build\\app\\Debug\\demo.exe) { & .\\build\\app\\Debug\\demo.exe } else { & .\\build\\app\\demo.exe } } }"), "{line}");
    }

    #[test]
    fn scripts_and_packages() {
        let f = Folder::new(
            "web",
            &[
                ("vite/package.json", r#"{"scripts":{"dev":"vite"},"devDependencies":{"vite":"7"}}"#),
                ("vite/pnpm-lock.yaml", ""),
                ("vite/index.html", ""),
                ("vite/src/App.tsx", ""),
                ("vite/src/util.ts", ""),
                ("node/package.json", r#"{"main":"app.js"}"#),
                ("node/app.js", ""),
                ("page/index.html", ""),
                ("page/a.js", ""),
            ],
        );
        for page in ["vite/index.html", "vite/src/App.tsx", "vite/package.json"] {
            let s = f.plan(page).unwrap();
            assert_eq!((s.command.as_str(), s.tool), ("pnpm run dev", "pnpm"), "{page}");
            assert_eq!(s.prepare.unwrap().command, "pnpm install && pnpm run dev");
        }
        let s = f.plan("vite/src/util.ts").unwrap();
        assert!(s.command.contains("tsx '") && s.prepare.is_some());
        std::fs::create_dir(f.0.join("vite/node_modules")).unwrap();
        assert_eq!(f.plan("vite/package.json").unwrap().prepare, None, "installed already");
        let s = f.plan("node/package.json").unwrap();
        assert_eq!((s.command.as_str(), s.prepare), ("node app.js", None));
        assert_eq!(f.plan("page/index.html"), None);
        assert_eq!(f.plan("page/a.js"), None);
    }

    #[test]
    fn python_uses_the_projects_environment() {
        let f = Folder::new("py", &[("requirements.txt", "requests"), ("pkg/a.py", ""), ("b/.keep", "")]);
        let s = f.plan("pkg/a.py").unwrap();
        assert!(s.command.starts_with(PYTHON) && s.dir == f.0);
        let line = s.prepare.unwrap().command;
        assert!(line.contains(".venv") && line.contains("pip install") && line.contains("-r requirements.txt"), "{line}");
        let python = venv_python(&f.0.join(".venv"));
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, "").unwrap();
        let s = f.plan("pkg/a.py").unwrap();
        assert!(s.command.contains(".venv") && s.prepare.is_none() && s.tool.is_empty());
        assert!(!f.plan("requirements.txt").unwrap().command.contains("-m venv"), "it's there already");
    }

    #[test]
    fn a_server_never_gets_this_computers_paths() {
        let f = Folder::new("remote", &[("Cargo.toml", ""), ("src/main.rs", "fn main() {}")]);
        let plan = crate::runner::plan_remote(&f.0.join("src/main.rs"), "/srv/app/src/main.rs", &Default::default());
        let Some(crate::runner::RunPlan::Command(line)) = plan else { panic!("no plan") };
        assert!(line.contains("/srv/app") && !line.contains("qstar project"), "{line}");
    }

    #[test]
    fn your_own_command_wins() {
        let f = Folder::new("own", &[("Cargo.toml", ""), ("src/main.rs", "fn main() {}")]);
        let file = f.0.join("src/main.rs");
        let own = std::collections::BTreeMap::from([("rs".to_string(), "echo mine".to_string())]);
        let p = crate::runner::plan_here(&file, Some(&f.0), &own).unwrap();
        assert_eq!((p.plan, p.tool), (crate::runner::RunPlan::Command("echo mine".into()), None));
        let p = crate::runner::plan_here(&file, Some(&f.0), &Default::default()).unwrap();
        assert_eq!((p.plan, p.tool), (crate::runner::RunPlan::Command("cargo run".into()), Some("cargo")));
    }

    #[cfg(unix)]
    #[test]
    fn real_projects_run() {
        let f = Folder::new(
            "real",
            &[
                ("c/main.c", "#include <stdio.h>\n#include \"greet.h\"\nint main(void) { puts(greet()); return 0; }"),
                ("c/greet.h", "const char *greet(void);"),
                ("c/greet.c", "#include \"greet.h\"\n#include \"deep.h\"\nconst char *greet(void) { return word(); }"),
                ("c/include/deep.h", "const char *word(void);"),
                ("c/src/deep.c", "#include \"deep.h\"\nconst char *word(void) { return \"hello from c\"; }"),
                ("c/other.c", "int main(void) { return 1; }"),
                ("rs/Cargo.toml", "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
                ("rs/src/main.rs", "mod greet;\nfn main() { println!(\"{}\", greet::word()); }"),
                ("rs/src/greet.rs", "pub fn word() -> &'static str { \"hello from rust\" }"),
                ("js/package.json", r#"{"scripts":{"start":"node a.js"}}"#),
                ("js/a.js", "console.log('hello from js')"),
            ],
        );
        for (file, want) in [("c/main.c", "hello from c"), ("rs/src/greet.rs", "hello from rust"), ("js/package.json", "hello from js")] {
            let s = f.plan(file).unwrap();
            if crate::formatter::find_tool(s.tool).is_none() {
                continue;
            }
            let line = Shell::Posix.in_dir(&s.dir, &s.command);
            let out = crate::util::cmd("/bin/bash").args(["-c", &line]).env("PATH", crate::util::login_path()).env("CARGO_NET_OFFLINE", "true").output().unwrap();
            assert!(String::from_utf8_lossy(&out.stdout).contains(want), "{line}\n{}", String::from_utf8_lossy(&out.stderr));
        }
    }
}
