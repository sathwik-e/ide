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

/// The same for something in a folder [`above`] already accepted. Windows
/// can't tell owners apart outside your profile, so there the folder decides.
fn mine_inside(path: &Path) -> bool {
    cfg!(windows) || mine(path)
}

/// The folders at and above `file`'s, nearest first, up to `root` (the open
/// folder) or, for a file outside it, up to your home folder. Projects
/// around the open folder count too (`my-app/src` opened alone), but your
/// home folder itself never does: a stray `~/package.json` isn't a project.
fn above<'a>(file: &'a Path, root: Option<&'a Path>) -> impl Iterator<Item = &'a Path> {
    let home = dirs::home_dir();
    file.ancestors().skip(1).take_while(move |d| {
        // On Windows a project may lie outside your profile (`D:\\app`): the
        // folder you opened is yours to trust.
        let opened = cfg!(windows) && root.is_some_and(|r| d.starts_with(r));
        (Some(*d) == root || home.as_deref() != Some(*d)) && (opened || mine(d))
    })
}

/// The nearest folder with one of `names`, and which it has.
fn find<'a>(file: &'a Path, root: Option<&'a Path>, names: &[&'static str]) -> Option<(&'a Path, &'static str)> {
    above(file, root).find_map(|d| names.iter().find(|n| has(d, n)).map(|n| (d, *n)))
}

fn has(dir: &Path, name: &str) -> bool {
    let p = dir.join(name);
    p.is_file() && mine_inside(&p)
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
            std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "csproj") && p.is_file() && mine_inside(p)).collect();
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
    above(file, root).find_map(venv_in).map(|v| venv_python(&v))
}

/// The working virtualenv in `dir`: its interpreter is there, and so is the
/// Python it was made from.
fn venv_in(dir: &Path) -> Option<PathBuf> {
    [".venv", "venv", "env"].iter().map(|v| dir.join(v)).find(|v| {
        let home = read(&v.join("pyvenv.cfg")).lines().find_map(|l| Some(PathBuf::from(l.split_once('=').filter(|(k, _)| k.trim() == "home")?.1.trim())));
        venv_python(v).is_file() && mine_inside(v) && home.is_none_or(|h| h.is_dir())
    })
}

/// QStar's marks in a virtualenv it fills: the list being installed, then
/// the one that was. Without them (you made it), it counts as ready.
const PART: &str = ".qstar-part";
const DONE: &str = ".qstar-packages";

/// Whether QStar's install in `venv` was cut short, or the list has changed.
fn unfinished(venv: &Path, dir: &Path) -> bool {
    venv.join(PART).is_file() || (venv.join(DONE).is_file() && read(&venv.join(DONE)) != read(&dir.join("requirements.txt")))
}

/// Linux Mint and Ubuntu leave out the part of Python that makes
/// virtualenvs, until `python3-venv` is installed.
fn system_lacks_venv() -> bool {
    cfg!(target_os = "linux")
        && crate::formatter::find_tool("python3").is_some_and(|p| p.starts_with("/usr/bin"))
        && !std::fs::read_dir("/usr/lib").into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("python3") && e.path().join("ensurepip").is_dir())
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
        "package.json" => return package_json(dir, root, shell),
        "cmakelists.txt" => return cmake(file, root, shell),
        "pom.xml" => return maven(dir, None, file, root, shell),
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => return gradle(file, root, shell),
        "requirements.txt" | "pyproject.toml" => {
            let (p, tool) = python_packages(dir, &name, shell)?;
            return step(dir, p.command, tool);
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
            if build == "pom.xml" { maven(d, Some(file), file, root, shell) } else { gradle(file, root, shell) }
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
    // the older `dotnet script` is installed. .NET prepares such a file for
    // publishing as native code, and to do that downloads a package before
    // the first run. Running it has no use for that.
    let path = file.to_string_lossy();
    let line = if crate::formatter::find_tool("dotnet-script").is_some() { words(shell, &["dotnet", "script", &path]) } else { format!("dotnet run --property:PublishAot=false {}", shell.quote(&path)) };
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

/// Each `add_executable(name source…)` in a CMakeLists.txt.
fn cmake_programs(text: &str) -> Vec<(String, Vec<String>)> {
    let text: String = text.lines().map(|l| l.split('#').next().unwrap_or("")).collect::<Vec<_>>().join("\n");
    let lower = text.to_ascii_lowercase();
    let calls = |command: &str| {
        let mut found: Vec<Vec<String>> = Vec::new();
        let mut from = 0;
        while let Some(at) = lower[from..].find(command).map(|i| i + from) {
            from = at + command.len();
            let own_word = !lower[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            if let Some(inside) = text[from..].trim_start().strip_prefix('(').filter(|_| own_word) {
                found.push(inside.split(')').next().unwrap_or("").split_whitespace().map(|w| w.trim_matches('"').to_string()).collect());
            }
        }
        found
    };
    let project = calls("project").into_iter().next().and_then(|w| w.into_iter().next());
    calls("add_executable")
        .into_iter()
        .filter_map(|mut words| {
            let name = if words.is_empty() { return None } else { words.remove(0) };
            let name = if matches!(name.as_str(), "${PROJECT_NAME}" | "${CMAKE_PROJECT_NAME}") { project.clone()? } else { name };
            (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "_-.+".contains(c)) && !words.iter().any(|w| w == "IMPORTED" || w == "ALIAS")).then_some((name, words))
        })
        .collect()
}

/// The program to start for `file`: the one it's a source of, else the
/// first of the nearest list (`texts` goes from the nearest up).
fn cmake_program(texts: &[(&Path, String)], file: &Path) -> Option<(PathBuf, String)> {
    let name = file.file_name()?.to_string_lossy().to_string();
    let all: Vec<(&Path, String, Vec<String>)> = texts.iter().flat_map(|(d, t)| cmake_programs(t).into_iter().map(|(n, w)| (*d, n, w))).collect();
    let uses = |words: &[String]| words.iter().any(|w| w.rsplit(['/', '\\']).next() == Some(name.as_str()));
    all.iter().find(|(_, _, words)| uses(words)).or(all.first()).map(|(d, n, _)| (d.to_path_buf(), n.clone()))
}

/// CMake on Windows looks for Visual Studio and then for nmake, which comes
/// with it: name GCC's own make when only GCC is there.
pub fn cmake_generator(dir: &Path) -> &'static str {
    let studio = || {
        std::env::var_os("ProgramFiles(x86)").is_some_and(|p| Path::new(&p).join("Microsoft Visual Studio\\Installer\\vswhere.exe").is_file()) || crate::formatter::find_tool("cl").is_some()
    };
    // A build folder keeps the one it was made with.
    if !cfg!(windows) || dir.join("build").join("CMakeCache.txt").is_file() || std::env::var_os("CMAKE_GENERATOR").is_some() || studio() {
        return "";
    }
    if crate::formatter::find_tool("mingw32-make").is_some() { " -G 'MinGW Makefiles'" } else { "" }
}

fn cmake(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let lists: Vec<&Path> = above(file, root).filter(|d| has(d, "CMakeLists.txt")).collect();
    let top = *lists.last()?;
    let build = format!("cmake -S . -B build{}{} && cmake --build build", cmake_generator(top), if shell == Shell::Posix { " -DCMAKE_BUILD_TYPE=Debug -DCMAKE_EXPORT_COMPILE_COMMANDS=ON" } else { "" });
    let mut steps: Vec<String> = build.split(" && ").map(str::to_string).collect();
    let texts: Vec<(&Path, String)> = lists.iter().map(|d| (*d, read(&d.join("CMakeLists.txt")))).collect();
    let moved = texts.iter().any(|(_, t)| t.contains("RUNTIME_OUTPUT_DIRECTORY"));
    // Where CMake puts it: a folder per list.
    if let Some((rel, program)) = cmake_program(&texts, file).and_then(|(d, n)| Some((d.strip_prefix(top).ok()?.to_path_buf(), n))).filter(|_| !moved) {
        steps.push(match shell {
            Shell::Posix => words(shell, &[&format!("./{}", Path::new("build").join(rel).join(&program).display()).replace(std::path::MAIN_SEPARATOR, "/")]),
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

/// `a/../b` as `b`, so one file has one name.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if out.file_name().is_some() => drop(out.pop()),
            part => out.push(part),
        }
    }
    out
}

pub fn c_parts(file: &Path) -> Parts {
    let file = &tidy(file);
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
            let header = tidy(&folder.join(name));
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

/// `dir` has the pom.xml nearest to `from`; `file` is the class to start.
fn maven(dir: &Path, file: Option<&Path>, from: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    // The parent project that lists this one as a module, if any.
    let top = above(from, root).filter(|d| d != &dir && dir.starts_with(d) && read(&d.join("pom.xml")).contains("<module>")).last();
    let program = |at: &Path| wrapper(at, "mvnw", shell).map(|w| (w, "java"));
    let main = file.and_then(main_class).or_else(|| only_main(dir));
    // Quoted: PowerShell splits an unquoted -Da.b=c at the dot.
    let main = main.map_or(String::new(), |main| if shell == Shell::PowerShell { format!(" '-Dexec.mainClass={main}'") } else { format!(" -Dexec.mainClass={}", shell.quote(&main)) });
    if let Some((top, module)) = top.and_then(|t| Some((t, dir.strip_prefix(t).ok()?.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("/")))) {
        let (mvn, tool) = program(top).unwrap_or_else(|| ("mvn".to_string(), "mvn"));
        let module = shell.quote(&module);
        // The modules it uses are built and installed for it first: exec
        // would otherwise start in each of them.
        let build = format!("{mvn} -q -pl {module} -am {} install", if shell == Shell::PowerShell { "'-DskipTests'" } else { "-DskipTests" });
        return step(top, shell.steps(&[build, format!("{mvn} -q -pl {module} exec:java{main}")]), tool);
    }
    let (mvn, tool) = program(dir).unwrap_or_else(|| ("mvn".to_string(), "mvn"));
    step(dir, format!("{mvn} -q compile exec:java{main}"), tool)
}

fn gradle(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let (module, _) = find(file, root, &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"])?;
    // The wrapper and settings are at the top of a project with modules.
    let top = above(file, root).find(|d| has(d, "settings.gradle") || has(d, "settings.gradle.kts") || has(d, "gradlew")).unwrap_or(module);
    let (program, tool) = wrapper(top, "gradlew", shell).map_or(("gradle".to_string(), "gradle"), |w| (w, "java"));
    // Spring Boot has its own; `run` is the application plugin's.
    let build = read(&module.join("build.gradle")) + &read(&module.join("build.gradle.kts"));
    let boot = build.lines().any(|l| (l.contains("org.springframework.boot") || l.contains("plugins.spring.boot")) && !l.contains("apply false") && !l.contains("spring-boot-"));
    let run = if boot { "bootRun" } else { "run" };
    let task = match module.strip_prefix(top) {
        Ok(rel) if !rel.as_os_str().is_empty() => format!(":{}:{run}", rel.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join(":")),
        _ => run.into(),
    };
    step(top, format!("{program} --console=plain -q {}", shell.quote(&task)), tool)
}

// ------------------------------------------------------------------ Python

fn python(file: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let cwd = root.filter(|r| file.starts_with(r)).or(file.parent())?;
    let path = file.to_string_lossy();
    let ready = above(file, root).find_map(|d| Some((d, venv_in(d)?)));
    if let Some((dir, venv)) = ready.as_ref().filter(|(d, v)| !unfinished(v, d) || !has(d, "requirements.txt")) {
        let _ = dir;
        return step(cwd, words(shell, &[&venv_python(venv).to_string_lossy(), "-u", &path]), "");
    }
    let (dir, name) = find(file, root, &["requirements.txt"])?;
    let venv = ready.map_or_else(|| dir.join(".venv"), |(_, v)| v);
    let run = words(shell, &[&venv_python(&venv).to_string_lossy(), "-u", &path]);
    let alone = if venv_python(&venv).is_file() { run.clone() } else { words(shell, &[PYTHON, "-u", &path]) };
    // An environment that's switched on already has what you put in it.
    if ["VIRTUAL_ENV", "CONDA_PREFIX"].iter().any(|v| std::env::var_os(v).is_some()) {
        return step(cwd, alone, PYTHON);
    }
    let (install, tool) = python_packages(dir, name, shell)?;
    let prepare = Prepare { command: shell.steps(&[shell.in_dir(dir, &install.command), shell.in_dir(cwd, &run)]), ..install };
    Some(Step { dir: cwd.to_path_buf(), command: alone, tool, prepare: Some(prepare) })
}

/// Install a project's Python packages into its own `.venv`, made if
/// there's none, so nothing reaches the system's Python (which refuses on
/// Linux Mint and with Homebrew). Also the program that needs.
fn python_packages(dir: &Path, list: &str, shell: Shell) -> Option<(Prepare, &'static str)> {
    let mut steps = Vec::new();
    let mut tool = PYTHON;
    let venv = venv_in(dir).unwrap_or_else(|| {
        let mut python = PYTHON.to_string();
        if system_lacks_venv() && let Some(ours) = crate::kits::python() {
            if !ours.is_file() {
                tool = "python3-venv";
            }
            python = ours.to_string_lossy().to_string();
        }
        // One without a working Python is left from a failed try, or its
        // Python was removed.
        let clear = dir.join(".venv").exists().then_some("--clear");
        steps.push(words(shell, &[&[python.as_str(), "-m", "venv"][..], clear.as_slice(), &[".venv"]].concat()));
        dir.join(".venv")
    });
    let here = |p: &Path| {
        let p = p.strip_prefix(dir).unwrap_or(p).to_string_lossy().to_string();
        if cfg!(windows) { format!(".\\{p}") } else { p }
    };
    let python = here(&venv_python(&venv));
    let marks = |command: [&str; 2], from: &str, to: &str| words(shell, &[&command.iter().filter(|w| !w.is_empty()).copied().collect::<Vec<_>>()[..], &[from, to]].concat());
    let (part, done) = (here(&venv.join(PART)), here(&venv.join(DONE)));
    let mut install = vec![python.as_str(), "-m", "pip", "install", "--disable-pip-version-check"];
    if list == "requirements.txt" {
        install.extend(["-r", "requirements.txt"]);
        let posix = shell == Shell::Posix;
        steps.push(marks(if posix { ["cp", ""] } else { ["Copy-Item", ""] }, "requirements.txt", &part));
        steps.push(words(shell, &install));
        steps.push(marks(if posix { ["mv", "-f"] } else { ["Move-Item", "-Force"] }, &part, &done));
    } else {
        install.extend(["-e", "."]);
        steps.push(words(shell, &install));
    }
    Some((Prepare { what: format!("the packages in {list}"), command: shell.steps(&steps) }, tool))
}

// --------------------------------------------------------------- JavaScript

struct Package {
    json: serde_json::Value,
    /// `npm`, `pnpm`, `yarn` or `bun`, by the lock file.
    manager: &'static str,
    /// Where its packages are installed from: its own folder, or the top of
    /// the workspace it's in.
    top: PathBuf,
}

impl Package {
    fn read(dir: &Path, root: Option<&Path>) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_str(&read(&dir.join("package.json"))).ok()?;
        let lock = |d: &Path| {
            [("bun.lock", "bun"), ("bun.lockb", "bun"), ("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("package-lock.json", "npm")].iter().find(|(lock, _)| d.join(lock).is_file()).map(|(_, m)| *m)
        };
        let named = |json: &serde_json::Value| {
            let name = json["packageManager"].as_str()?.split('@').next()?.to_string();
            ["npm", "pnpm", "yarn", "bun"].into_iter().find(|m| *m == name)
        };
        let own = |d: &Path, json: &serde_json::Value| lock(d).or_else(|| named(json));
        if let Some(manager) = own(dir, &json) {
            return Some(Self { json, manager, top: dir.to_path_buf() });
        }
        let workspace = above(&dir.join("package.json"), root).skip(1).find_map(|d| {
            let up: serde_json::Value = serde_json::from_str(&read(&d.join("package.json"))).unwrap_or_default();
            (d.join("pnpm-workspace.yaml").is_file() || !up["workspaces"].is_null()).then(|| (own(d, &up).unwrap_or(if d.join("pnpm-workspace.yaml").is_file() { "pnpm" } else { "npm" }), d.to_path_buf()))
        });
        let (manager, top) = workspace.unwrap_or_else(|| ("npm", dir.to_path_buf()));
        Some(Self { json, manager, top })
    }

    fn script(&self, names: &[&'static str]) -> Option<&'static str> {
        names.iter().find(|n| self.json["scripts"][**n].is_string()).copied()
    }

    fn needs(&self, name: &str) -> bool {
        ["dependencies", "devDependencies"].iter().any(|k| self.json[*k].get(name).is_some())
    }

    /// The install to offer when the project's packages aren't there, then
    /// `run` in `cwd`. A package above may hold them.
    fn prepare(&self, dir: &Path, root: Option<&Path>, cwd: &Path, run: &str, shell: Shell) -> Option<Prepare> {
        let lists = ["dependencies", "devDependencies"].iter().any(|k| self.json[*k].as_object().is_some_and(|o| !o.is_empty()));
        let there = dir.join("node_modules").is_dir()
            || self.top.join(".pnp.cjs").is_file()
            || above(&dir.join("package.json"), root).skip(1).any(|d| d.join("node_modules").is_dir() && d.join("package.json").is_file());
        (lists && !there).then(|| Prepare {
            what: "the packages in package.json".into(),
            command: {
                let install = format!("{} install", self.manager);
                if self.top == dir && cwd == dir { shell.steps(&[install, run.to_string()]) } else { shell.steps(&[shell.in_dir(&self.top, &install), shell.in_dir(cwd, run)]) }
            },
        })
    }
}

fn package_json(dir: &Path, root: Option<&Path>, shell: Shell) -> Option<Step> {
    let package = Package::read(dir, root)?;
    let line = match package.script(&["start", "dev", "serve"]) {
        Some(script) => format!("{} run {script}", package.manager),
        None => {
            let main = package.json["main"].as_str().map(str::to_string).or_else(|| ["index.js", "main.js", "server.js", "app.js", "src/index.js"].iter().find(|f| dir.join(f).is_file()).map(|f| f.to_string()))?;
            words(shell, &["node", &main])
        }
    };
    Some(Step { dir: dir.to_path_buf(), tool: package.manager, prepare: package.prepare(dir, root, dir, &line, shell), command: line })
}

/// A page or component runs its project's dev server; a script runs alone,
/// after its packages are there.
fn web(file: &Path, root: Option<&Path>, shell: Shell, ext: &str) -> Option<Step> {
    let (dir, _) = find(file, root, &["package.json"])?;
    let package = Package::read(dir, root)?;
    let page = matches!(ext, "tsx" | "jsx" | "vue" | "svelte" | "astro") || (matches!(ext, "html" | "htm") && file.parent() == Some(dir) && package.needs("vite"));
    if page {
        let script = package.script(&["dev", "start", "serve"])?;
        let line = format!("{} run {script}", package.manager);
        return Some(Step { dir: dir.to_path_buf(), tool: package.manager, prepare: package.prepare(dir, root, dir, &line, shell), command: line });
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
    let prepare = package.prepare(dir, root, cwd, &line, shell);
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
                ("app/Cargo.toml", "[package]\nname = \"my-app\" # its name\n[dependencies]\nname = \"no\"\n"),
                ("one/Cargo.toml", "[package]\nname = \"one\"\n"),
                ("one/src/main.rs", "fn main() {}"),
                ("named/Cargo.toml", "[package]\nname = \"named\"\n[[bin]]\nname = \"other\"\npath = \"src/other.rs\"\n[[bin]]\npath = \"src/main.rs\"\nname = \"start\"\n"),
                ("named/src/main.rs", "fn main() {}"),
                ("app/src/bin/big/main.rs", "fn main() {}"),
                ("app/src/bin/big/part.rs", ""),
                ("app/src/main.rs", "mod greet;\nfn main() {}"),
                ("app/src/greet.rs", ""),
                ("app/src/bin/tool.rs", "fn main() {}"),
                ("app/examples/demo.rs", "fn main() {}"),
                ("app/tests/api.rs", ""),
                ("app/scripts/once.rs", "fn main() {}"),
                ("alone.rs", "fn main() {}"),
            ],
        );
        assert_eq!(f.command("one/src/main.rs"), at("one", "cargo run"));
        // Cargo won't choose between several programs.
        assert_eq!(f.command("app/src/main.rs"), at("app", "cargo run --bin my-app"));
        assert_eq!(f.command("app/src/greet.rs"), at("app", "cargo run --bin my-app"));
        assert_eq!(f.command("app/src/bin/big/part.rs"), at("app", "cargo run --bin big"));
        assert_eq!(f.command("named/src/main.rs"), at("named", "cargo run --bin start"));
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
                ("alone/tool.cs", ""),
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
        if crate::formatter::find_tool("dotnet-script").is_none() {
            let (_, line) = f.command("alone/tool.cs");
            assert!(line.starts_with("dotnet run --property:PublishAot=false ") && line.contains("tool.cs"), "{line}");
        }
        let (dir, line) = f.command("cs/App/Program.cs");
        assert_eq!(dir, Path::new("cs/App"));
        assert!(line.starts_with("dotnet run --project '") && line.ends_with("App.csproj'"), "{line}");
        assert_eq!(f.command("cs/App/App.csproj").1.replace('\\', "/"), line.replace('\\', "/"));
        let main = at("mvn", "mvn -q compile exec:java -Dexec.mainClass=com.x.Main");
        assert_eq!(f.command("mvn/src/main/java/com/x/Main.java"), main);
        assert_eq!(f.command("mvn/src/main/java/com/x/Util.java"), main, "a file without main starts the project's");
        assert_eq!(f.command("mvn/pom.xml"), main);
        let multi = Folder::new(
            "modules",
            &[
                ("pom.xml", "<modules><module>core</module><module>web</module></modules>"),
                ("mvnw", ""),
                ("web/pom.xml", ""),
                ("web/src/main/java/W.java", "class W { public static void main(String[] a) {} }"),
                ("boot/settings.gradle", ""),
                ("boot/build.gradle", "plugins { id 'org.springframework.boot' version '4.0.0' }"),
                ("boot/A.java", ""),
                ("lib/settings.gradle", ""),
                ("lib/build.gradle", "plugins { id 'org.springframework.boot' version '4.0.0' apply false }\ndependencies { implementation 'org.springframework.boot:spring-boot-starter' }"),
                ("lib/A.java", ""),
            ],
        );
        let s = multi.plan("web/src/main/java/W.java").unwrap();
        assert_eq!((s.dir.as_path(), s.tool), (multi.0.as_path(), "java"));
        assert_eq!(s.command, "sh ./mvnw -q -pl web -am -DskipTests install && sh ./mvnw -q -pl web exec:java -Dexec.mainClass=W");
        assert!(multi.command("boot/A.java").1.ends_with(" bootRun"));
        assert!(multi.command("lib/A.java").1.ends_with(" run"));
        let run = f.plan("gr/app/src/main/kotlin/App.kt").unwrap();
        assert_eq!((run.dir.as_path(), run.command.as_str(), run.tool), (f.0.join("gr").as_path(), "sh ./gradlew --console=plain -q :app:run", "java"));
    }

    #[test]
    fn cmake_programs() {
        let program = |text: &str, file: &str| cmake_program(&[(Path::new("/p"), text.to_string())], Path::new(file)).map(|(_, n)| n);
        let program = |text: &str, file: &str| program(text, file).unwrap_or_default();
        assert_eq!(program("project(hello C)\n# add_executable(no no.c)\nadd_executable( app main.c)", "/p/main.c"), "app");
        assert_eq!(program("Project(\"hello\" C)\nADD_EXECUTABLE(${PROJECT_NAME} a.c)", "/p/a.c"), "hello");
        assert_eq!(program("add_executable(${X} a.c)", "/p/a.c"), "");
        assert_eq!(program("my_add_executable(x)\nadd_library(y)", "/p/a.c"), "");
        // The one the file belongs to, else the first.
        let two = "add_executable(server server.c)\nadd_executable(client\n  src/client.c)";
        assert_eq!((program(two, "/p/src/client.c"), program(two, "/p/util.h")), ("client".to_string(), "server".to_string()));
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
        let mono = Folder::new(
            "mono",
            &[
                ("package.json", r#"{"packageManager":"pnpm@10.1.0"}"#),
                ("pnpm-workspace.yaml", ""),
                ("apps/web/package.json", r#"{"scripts":{"dev":"vite"},"dependencies":{"a":"workspace:*"}}"#),
                ("apps/web/App.tsx", ""),
                ("other/package.json", r#"{"packageManager":"yarn@4.0.0","scripts":{"dev":"vite"},"dependencies":{"a":"1"}}"#),
            ],
        );
        let s = mono.plan("apps/web/App.tsx").unwrap();
        assert_eq!((s.command.as_str(), s.tool), ("pnpm run dev", "pnpm"));
        let line = s.prepare.unwrap().command;
        assert!(line.contains("mono") && line.contains("' && pnpm install && cd '") && line.ends_with("apps/web' && pnpm run dev"), "{line}");
        assert_eq!(mono.plan("other/package.json").unwrap().tool, "yarn");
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
        // Its Python is gone: not a working environment.
        std::fs::write(f.0.join(".venv/pyvenv.cfg"), "home = /no/such/python/bin\n").unwrap();
        assert!(f.plan("pkg/a.py").unwrap().prepare.unwrap().command.contains("venv --clear"));
    }

    /// The real commands, with a list that needs no download.
    #[cfg(unix)]
    #[test]
    fn a_failed_package_install_is_offered_again() {
        if crate::formatter::find_tool(PYTHON).is_none() || system_lacks_venv() {
            return;
        }
        let f = Folder::new("pip", &[("requirements.txt", "./not-there"), ("a.py", "import sys; print('in', sys.prefix)")]);
        let sh = |line: &str| {
            let out = crate::util::cmd("/bin/bash").args(["-c", line]).env("PATH", crate::util::login_path()).env("PIP_NO_INDEX", "1").output().unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
        };
        let install = || f.plan("a.py").unwrap().prepare.expect("offered").command;
        let (ok, text) = sh(&install());
        assert!(!ok && venv_python(&f.0.join(".venv")).is_file(), "{text}");
        // Left half done: offered again, and this time it works and runs.
        std::fs::write(f.0.join("requirements.txt"), "# nothing\n").unwrap();
        let (ok, text) = sh(&install());
        assert!(ok && text.contains("/.venv"), "{text}");
        let s = f.plan("a.py").unwrap();
        assert!(s.prepare.is_none() && s.command.contains(".venv"));
        std::fs::write(f.0.join("requirements.txt"), "# changed\n").unwrap();
        assert!(f.plan("a.py").unwrap().prepare.is_some(), "the list changed since");
        // The Python it was made from was removed.
        let python = venv_python(&f.0.join(".venv"));
        for name in ["python", "python3"] {
            let link = python.with_file_name(name);
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink("/no/such/python3", &link).unwrap();
        }
        let (ok, text) = sh(&install());
        assert!(ok && text.contains("/.venv"), "{text}");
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
                ("up/main.c", "#include \"net/n.h\"\n#include \"lib/a.h\"\n#include <stdio.h>\nint main(void) { n(); puts(a()); return 0; }"),
                ("up/net/n.h", "void n(void);"),
                ("up/net/n.c", "#include \"n.h\"\n#include \"../lib/a.h\"\n#include \"../main.h\"\nvoid n(void) { a(); }"),
                ("up/main.h", ""),
                ("up/lib/a.h", "const char *a(void);"),
                ("up/lib/a.c", "#include \"a.h\"\nconst char *a(void) { return \"hello from up\"; }"),
                ("rs/Cargo.toml", "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
                ("rs/src/main.rs", "mod greet;\nfn main() { println!(\"{}\", greet::word()); }"),
                ("rs/src/greet.rs", "pub fn word() -> &'static str { \"hello from rust\" }"),
                ("js/package.json", r#"{"scripts":{"start":"node a.js"}}"#),
                ("js/a.js", "console.log('hello from js')"),
            ],
        );
        for (file, want) in [("c/main.c", "hello from c"), ("up/main.c", "hello from up"), ("rs/src/greet.rs", "hello from rust"), ("js/package.json", "hello from js")] {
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
