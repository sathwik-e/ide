//! Which debug adapter debugs a file, how to start it, what to build first,
//! and installing the adapters QStar manages itself:
//!
//! | Language            | Adapter                         | Comes from              |
//! |---------------------|---------------------------------|-------------------------|
//! | Python              | debugpy                         | installed by QStar (venv) or your Python |
//! | JavaScript / TypeScript | js-debug (`pwa-node`)       | installed by QStar (GitHub release) |
//! | Rust, C, C++        | lldb-dap                        | Xcode Command Line Tools |
//! | Go                  | Delve (`dlv dap`)               | installed by QStar (`go install`) or your PATH |
//! | C#                  | netcoredbg                      | installed by QStar (GitHub release) or your PATH |

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
};

use serde_json::{Value, json};

use crate::{formatter::find_tool, project::{csproj, project_venv, venv_python}, settings::Settings};

/// How to reach the adapter.
#[derive(Clone, Debug, PartialEq)]
pub enum Adapter {
    /// A process speaking DAP on stdio.
    Stdio { program: PathBuf, args: Vec<String> },
    /// A server listening on a port; `{port}` in `args` is replaced.
    Server { program: PathBuf, args: Vec<String> },
    /// Java: a jdtls QStar starts (with `java`) on `project`, whose
    /// java-debug plugin opens the adapter for `file`'s main class.
    Jdtls { java: PathBuf, project: PathBuf, file: PathBuf },
}

/// Something to compile before debugging; its output is the program.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub kind: BuildKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BuildKind {
    /// `cargo build --message-format=json…`: pick the artifact for `file`.
    Cargo { file: PathBuf },
    /// A single-file compile writing `output`.
    Single { output: PathBuf },
    /// `dotnet build`: the program is the `… -> path.dll` it reports.
    Dotnet,
    /// launch.json's `preLaunchTask` (a shell line); the program is the
    /// configuration's own.
    Task { label: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// "Python", "Node.js", "LLDB".
    pub name: &'static str,
    pub adapter_id: &'static str,
    pub adapter: Adapter,
    /// Launch arguments; for builds, `program` is filled in afterwards.
    pub config: Value,
    pub build: Option<Build>,
    pub cwd: PathBuf,
    /// "launch", or "attach" to a running process (which stopping the
    /// debugger then leaves running).
    pub request: &'static str,
    /// What's debugged, when it isn't the focused file ("UnrealEditor
    /// (pid 4242)"); Restart repeats the plan rather than debugging a file.
    pub target: Option<String>,
}

/// What's missing to debug a file, and whether QStar can install it.
#[derive(Clone, Debug, PartialEq)]
pub enum Missing {
    Debugpy,
    JsDebug,
    Delve,
    Netcoredbg,
    Jdtls,
    Tool(&'static str, &'static str),
    Unsupported(String),
    /// Something about a launch.json configuration, said as is.
    Config(String),
}

impl Missing {
    pub fn message(&self) -> String {
        match self {
            Missing::Debugpy => "Debugging Python needs debugpy. QStar can install it in its own folder (nothing changes in your Python).".into(),
            Missing::JsDebug => "Debugging JavaScript and TypeScript needs the js-debug adapter. QStar can download it from its GitHub releases (about 10 MB).".into(),
            Missing::Delve => "Debugging Go needs Delve. QStar can install it with go install (into its own folder).".into(),
            Missing::Netcoredbg => "Debugging C# needs netcoredbg. QStar can download it from its GitHub releases (about 4 MB).".into(),
            Missing::Jdtls => "Debugging Java needs the Eclipse Java language server and Microsoft's java-debug plugin. QStar can download them into its own folder (about 50 MB).".into(),
            Missing::Tool(tool, hint) if tool.starts_with("JDK") => hint.to_string(),
            Missing::Tool(tool, hint) => format!("Debugging needs {tool}. {hint}"),
            Missing::Config(message) => message.clone(),
            Missing::Unsupported(lang) => format!("QStar can't debug {lang} files yet. Debugging works for Python, JavaScript, TypeScript, Rust, C, C++, Go, C# and Java."),
        }
    }

    /// The language QStar can set up to get the tool.
    pub fn kit(&self) -> Option<&'static crate::kits::Kit> {
        let Missing::Tool(tool, _) = self else { return None };
        let tool = match *tool {
            "Node.js" => "node",
            "Python 3" => "python3",
            "Go" => "go",
            ".NET SDK" => "dotnet",
            "cargo" | "rustc" => "cargo",
            "clang" | "lldb-dap" => "cc",
            t if t.starts_with("JDK") => "java",
            _ => return None,
        };
        crate::kits::for_tool(tool).filter(|k| !k.installed())
    }

    pub fn installable(&self) -> bool {
        matches!(self, Missing::Debugpy | Missing::JsDebug | Missing::Delve | Missing::Netcoredbg | Missing::Jdtls)
    }
}

/// Languages with a debugger, by the editor's language name.
pub fn supports(language: &str) -> bool {
    matches!(language, "python" | "javascript" | "typescript" | "tsx" | "jsx" | "rust" | "c" | "cpp" | "go" | "csharp" | "java")
}

pub fn adapters_dir() -> PathBuf {
    Settings::dir().join("adapters")
}

fn debugpy_venv() -> PathBuf {
    adapters_dir().join("debugpy")
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// Delve: QStar's own copy, then PATH, then Go's default bin folder.
fn dlv() -> Option<PathBuf> {
    let own = adapters_dir().join("delve").join(exe("dlv"));
    if own.is_file() {
        return Some(own);
    }
    find_tool("dlv").or_else(|| {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        let p = PathBuf::from(home).join("go").join("bin").join(exe("dlv"));
        p.is_file().then_some(p)
    })
}

/// netcoredbg: QStar's own copy, then PATH.
fn netcoredbg() -> Option<PathBuf> {
    let own = adapters_dir().join("netcoredbg").join("netcoredbg").join(exe("netcoredbg"));
    if own.is_file() { Some(own) } else { find_tool("netcoredbg") }
}

/// The assembly `dotnet build` reports (`  App -> /path/bin/Debug/net8.0/App.dll`).
pub fn dotnet_output(stdout: &str) -> Option<PathBuf> {
    stdout
        .lines()
        .filter_map(|l| l.split_once(" -> ").map(|(_, p)| p.trim()))
        .filter(|p| p.ends_with(".dll"))
        .last()
        .map(PathBuf::from)
}

fn js_debug_server() -> PathBuf {
    adapters_dir().join("js-debug").join("js-debug").join("src").join("dapDebugServer.js")
}

/// lldb-dap from the Xcode tools (or PATH). On Linux, LLVM's packages name
/// it after their version (`lldb-dap-18`), and before LLVM 18 it was
/// `lldb-vscode` (same protocol).
fn lldb_dap() -> Option<PathBuf> {
    // Only a found one is remembered: it may be installed while QStar runs.
    static FOUND: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    if found.as_ref().is_none_or(|p| !p.is_file()) {
        *found = if !cfg!(target_os = "macos") {
            find_tool("lldb-dap").or_else(linux_lldb_dap).or_else(windows_lldb_dap)
        } else if crate::util::apple_tools() {
            crate::util::cmd("xcrun")
                .args(["-f", "lldb-dap"])
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
                .filter(|p| p.is_file())
                .or_else(|| find_tool("lldb-dap"))
        } else {
            find_tool("lldb-dap")
        };
    }
    found.clone()
}

/// LLVM's Windows installer doesn't add itself to PATH unless told to.
fn windows_lldb_dap() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("ProgramFiles")?).join("LLVM").join("bin").join("lldb-dap.exe");
    (cfg!(windows) && p.is_file()).then_some(p)
}

/// A C or C++ compiler for debugging: clang, else what the system has.
fn c_compiler(cpp: bool) -> Option<PathBuf> {
    let names: &[&str] = if cpp { &["clang++", "g++", "c++"] } else { &["clang", "gcc", "cc"] };
    names.iter().find_map(|n| find_tool(n)).or_else(|| {
        let p = PathBuf::from(std::env::var_os("ProgramFiles")?).join("LLVM").join("bin").join(exe(names[0]));
        (cfg!(windows) && p.is_file()).then_some(p)
    })
}

/// The newest LLDB adapter that Debian, Ubuntu or Mint packages installed:
/// `lldb-dap-N` or `lldb-vscode-N` on PATH, or in /usr/lib/llvm-N/bin.
fn linux_lldb_dap() -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    (11..=30).rev().find_map(|n| {
        ["lldb-dap", "lldb-vscode"].into_iter().find_map(|name| {
            find_tool(&format!("{name}-{n}")).or_else(|| {
                let p = PathBuf::from(format!("/usr/lib/llvm-{n}/bin/{name}"));
                p.is_file().then_some(p)
            })
        })
    })
    .or_else(|| find_tool("lldb-vscode"))
}

/// Where lldb-dap and clang come from.
const NATIVE_TOOLS_HINT: &str = if cfg!(windows) {
    "Install LLVM: winget install -e --id LLVM.LLVM"
} else if cfg!(target_os = "linux") {
    "Install LLDB and Clang: sudo apt install lldb clang"
} else {
    "Install the Xcode Command Line Tools: xcode-select --install"
};

/// Python 3 on PATH. Windows installs it as `python`; its `python3` (and an
/// uninstalled `python`) is usually only the Microsoft Store stand-in.
pub fn system_python() -> Option<PathBuf> {
    if !cfg!(windows) {
        return find_tool("python3");
    }
    ["python", "python3"].into_iter().find_map(|name| {
        crate::util::path_candidates(name)
            .into_iter()
            .find(|p| p.is_file() && !crate::runner::is_store_python_stub(p))
    })
}

fn python_has_debugpy(python: &Path) -> bool {
    crate::util::cmd(python)
        .args(["-c", "import debugpy"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The nearest folder at or above `file` containing `name`, up to `stop`.
/// Only a folder and file that are yours: building a `Cargo.toml` another
/// user left in `/tmp` would run their build script as you.
fn find_up(file: &Path, name: &str, stop: Option<&Path>) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        let candidate = d.join(name);
        if candidate.is_file() && crate::util::owned_by_me(d) && crate::util::owned_by_me(&candidate) {
            return Some(d.to_path_buf());
        }
        if Some(d) == stop {
            break;
        }
        dir = d.parent();
    }
    None
}

/// Rust pretty-printers for lldb (Vec, String, Option… as values).
fn rust_init_commands() -> Vec<String> {
    let Some(rustc) = find_tool("rustc") else { return Vec::new() };
    let Ok(out) = crate::util::cmd(rustc).args(["--print", "sysroot"]).env("PATH", crate::util::login_path()).output() else {
        return Vec::new();
    };
    let etc = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()).join("lib/rustlib/etc");
    let (lookup, commands) = (etc.join("lldb_lookup.py"), etc.join("lldb_commands"));
    let mut init = Vec::new();
    if lookup.is_file() {
        // Recent toolchains register everything when the script is imported;
        // older ones also ship a command file that adds the summaries.
        init.push(format!("command script import \"{}\"", lookup.display()));
        if commands.is_file() {
            init.push(format!("command source -s 0 \"{}\"", commands.display()));
        }
    }
    init
}

/// Cargo flags that build the target `file` belongs to.
/// The name of the program in `src/main.rs`, when the package has others
/// too and cargo would ask which one.
fn main_program(package: &Path) -> Option<String> {
    let manifest = std::fs::read_to_string(package.join("Cargo.toml")).ok()?;
    // Each table's header with its plain `key = "text"` lines.
    let mut tables: Vec<(&str, Vec<(&str, &str)>)> = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            tables.push((line.split('#').next().unwrap_or("").trim(), Vec::new()));
        } else if let (Some((_, keys)), Some((key, value))) = (tables.last_mut(), line.split_once('='))
            && let Some(text) = value.trim().strip_prefix(['"', '\'']).and_then(|v| v.split(['"', '\'']).next())
        {
            keys.push((key.trim(), text));
        }
    }
    let get = |keys: &[(&str, &str)], name: &str| keys.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
    let bins: Vec<_> = tables.iter().filter(|(t, _)| *t == "[[bin]]").collect();
    if bins.is_empty() && !package.join("src/bin").is_dir() {
        return None;
    }
    let named = bins.iter().find(|(_, keys)| get(keys, "path").as_deref() == Some("src/main.rs")).and_then(|(_, keys)| get(keys, "name"));
    named.or_else(|| tables.iter().find(|(t, _)| *t == "[package]").and_then(|(_, keys)| get(keys, "name")))
}

pub fn cargo_target_args(package: &Path, file: &Path) -> Vec<String> {
    let Ok(rel) = file.strip_prefix(package) else { return Vec::new() };
    let parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let stem = |s: &str| s.trim_end_matches(".rs").to_string();
    match parts.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["src", "bin", name] => vec!["--bin".into(), stem(name)],
        ["src", "bin", dir, "main.rs"] => vec!["--bin".into(), dir.to_string()],
        ["src", "bin", dir, _, ..] if package.join("src/bin").join(dir).join("main.rs").is_file() => vec!["--bin".into(), dir.to_string()],
        ["examples", name] => vec!["--example".into(), stem(name)],
        ["examples", dir, "main.rs"] => vec!["--example".into(), dir.to_string()],
        ["src", ..] if package.join("src/main.rs").is_file() => main_program(package).map_or_else(Vec::new, |name| vec!["--bin".into(), name]),
        _ => Vec::new(),
    }
}

/// Pick the executable from `cargo build --message-format=json` output:
/// the one built from `file`, else the only binary, else the first.
pub fn cargo_executable(json_lines: &str, file: &Path) -> Option<PathBuf> {
    let mut found: Vec<(PathBuf, PathBuf)> = Vec::new();
    for line in json_lines.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v["reason"] != "compiler-artifact" {
            continue;
        }
        let Some(exe) = v["executable"].as_str() else { continue };
        let src = PathBuf::from(v["target"]["src_path"].as_str().unwrap_or_default());
        found.push((PathBuf::from(exe), src));
    }
    found
        .iter()
        .find(|(_, src)| src == file)
        .or_else(|| (found.len() == 1).then(|| &found[0]))
        .or(found.first())
        .map(|(exe, _)| exe.clone())
}

/// How to debug `file` (in the editor's `language`).
pub fn plan(file: &Path, language: &str, root: Option<&Path>) -> Result<Plan, Missing> {
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let cwd = root.map(Path::to_path_buf).filter(|r| file.starts_with(r)).unwrap_or(dir.clone());
    let path = file.to_string_lossy().to_string();
    match language {
        "python" => {
            let hint = if cfg!(windows) {
                "Install it from python.org or with winget install -e --id Python.Python.3.14."
            } else if cfg!(target_os = "linux") {
                "Install it with: sudo apt install python3 python3-venv"
            } else {
                "Install it from python.org or with Homebrew."
            };
            let python = project_venv(file, root).or_else(system_python).ok_or(Missing::Tool("Python 3", hint))?;
            let qstar_python = venv_python(&debugpy_venv());
            let adapter_python = if python_has_debugpy(&qstar_python) {
                qstar_python
            } else if let Some(ours) = crate::kits::python_tool("python") {
                ours
            } else if python_has_debugpy(&python) {
                python.clone()
            } else {
                return Err(Missing::Debugpy);
            };
            Ok(Plan {
                name: "Python",
                adapter_id: "debugpy",
                adapter: Adapter::Stdio { program: adapter_python, args: vec!["-m".into(), "debugpy.adapter".into()] },
                config: json!({
                    "name": "QStar: Python",
                    "type": "python",
                    "request": "launch",
                    "program": path,
                    "cwd": cwd,
                    "python": python,
                    "console": "internalConsole",
                    "redirectOutput": true,
                    "justMyCode": true,
                    "showReturnValue": true,
                }),
                build: None,
                cwd,
                request: "launch",
                target: None,
            })
        }
        "javascript" | "typescript" | "tsx" | "jsx" => {
            let node_hint = if cfg!(windows) {
                "Install it from nodejs.org or with winget install -e --id OpenJS.NodeJS.LTS."
            } else if cfg!(target_os = "linux") {
                "Install it from nodejs.org, or with: sudo apt install nodejs"
            } else {
                "Install it from nodejs.org or with Homebrew (brew install node)."
            };
            let node = find_tool("node").ok_or(Missing::Tool("Node.js", node_hint))?;
            let server = js_debug_server();
            if !server.is_file() {
                return Err(Missing::JsDebug);
            }
            Ok(Plan {
                name: "Node.js",
                adapter_id: "pwa-node",
                adapter: Adapter::Server {
                    program: node.clone(),
                    // Run the server, but exit when QStar closes our stdin
                    // (QStar quit or crashed), so it never lingers.
                    args: vec![
                        "-e".into(),
                        "process.stdin.on('end',()=>process.exit(0));process.stdin.resume();require(process.argv[1])".into(),
                        server.to_string_lossy().to_string(),
                        "{port}".into(),
                        "127.0.0.1".into(),
                    ],
                },
                config: json!({
                    "name": "QStar: Node.js",
                    "type": "pwa-node",
                    "request": "launch",
                    "program": path,
                    "cwd": cwd,
                    "runtimeExecutable": node,
                    "console": "internalConsole",
                    "outputCapture": "std",
                    "sourceMaps": true,
                    "skipFiles": ["<node_internals>/**"],
                }),
                build: None,
                cwd,
                request: "launch",
                target: None,
            })
        }
        "rust" | "c" | "cpp" => {
            let lldb = lldb_dap().ok_or(Missing::Tool("lldb-dap", NATIVE_TOOLS_HINT))?;
            let out_dir = std::env::temp_dir().join("qstar-debug");
            let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "program".into());
            let output = out_dir.join(&stem);
            let (build, cwd, init) = if language == "rust" {
                let init = rust_init_commands();
                match find_up(file, "Cargo.toml", None) {
                    Some(package) => {
                        let cargo = find_tool("cargo").ok_or(Missing::Tool("cargo", "Install Rust from rustup.rs."))?;
                        let mut args = vec!["build".into(), "--message-format=json-render-diagnostics".into()];
                        args.extend(cargo_target_args(&package, file));
                        let cwd = root.filter(|r| package.starts_with(r)).map(Path::to_path_buf).unwrap_or(package.clone());
                        (Build { program: cargo, args, cwd: package, kind: BuildKind::Cargo { file: file.to_path_buf() } }, cwd, init)
                    }
                    None => {
                        let rustc = find_tool("rustc").ok_or(Missing::Tool("rustc", "Install Rust from rustup.rs."))?;
                        let args = vec!["-g".into(), "-o".into(), output.to_string_lossy().to_string(), path.clone()];
                        (Build { program: rustc, args, cwd: dir.clone(), kind: BuildKind::Single { output: output.clone() } }, cwd, init)
                    }
                }
            } else {
                // The program's other files and their folders, as Run finds them.
                let parts = crate::project::c_parts(file);
                let cpp = language == "cpp" || parts.sources.iter().any(|s| s.extension().is_none_or(|e| e != "c"));
                let cc = c_compiler(cpp).ok_or(Missing::Tool("clang", NATIVE_TOOLS_HINT))?;
                let mut args = vec!["-g".into(), "-O0".into()];
                if cpp {
                    args.push("-std=c++20".into());
                }
                args.extend(parts.include.iter().flat_map(|i| ["-I".to_string(), i.to_string_lossy().to_string()]));
                args.extend(["-o".into(), output.to_string_lossy().to_string(), path.clone()]);
                args.extend(parts.sources.iter().map(|s| s.to_string_lossy().to_string()));
                if cfg!(target_os = "linux") {
                    args.push("-lm".into());
                }
                (Build { program: cc, args, cwd: dir.clone(), kind: BuildKind::Single { output: output.clone() } }, cwd, Vec::new())
            };
            Ok(Plan {
                name: "LLDB",
                adapter_id: "lldb-dap",
                adapter: Adapter::Stdio { program: lldb, args: Vec::new() },
                config: json!({
                    "name": "QStar: LLDB",
                    "type": "lldb-dap",
                    "request": "launch",
                    "program": "",
                    "args": [],
                    "cwd": cwd,
                    "stopOnEntry": false,
                    "initCommands": init,
                }),
                build: Some(build),
                cwd,
                request: "launch",
                target: None,
            })
        }
        "go" => {
            let go_hint = if cfg!(windows) {
                "Install it from go.dev or with winget install -e --id GoLang.Go."
            } else if cfg!(target_os = "linux") {
                "Install it from go.dev, or with: sudo apt install golang-go"
            } else {
                "Install it from go.dev or with Homebrew (brew install go)."
            };
            find_tool("go").ok_or(Missing::Tool("Go", go_hint))?;
            if cfg!(target_os = "macos") && !crate::util::apple_tools() {
                // Delve starts programs through Apple's debugserver.
                return Err(Missing::Tool("clang", "Debugging Go on a Mac needs Apple's command line tools (xcode-select --install)."));
            }
            let dlv = dlv().ok_or(Missing::Delve)?;
            // In a module, debug the file's package; otherwise the file alone.
            let module = find_up(file, "go.mod", None);
            let program = if module.is_some() { dir.to_string_lossy().to_string() } else { path.clone() };
            let cwd = module.filter(|m| root.is_none_or(|r| m.starts_with(r))).unwrap_or(cwd);
            Ok(Plan {
                name: "Delve",
                adapter_id: "go",
                adapter: Adapter::Server { program: dlv, args: vec!["dap".into(), "--check-go-version=false".into(), "--listen=127.0.0.1:{port}".into()] },
                config: json!({
                    "name": "QStar: Go",
                    "type": "go",
                    "request": "launch",
                    "mode": "debug",
                    "program": program,
                    "cwd": cwd,
                    "stopOnEntry": false,
                }),
                build: None,
                cwd,
                request: "launch",
                target: None,
            })
        }
        "csharp" => {
            let dotnet_hint = if cfg!(windows) {
                "Install the .NET SDK: winget install -e --id Microsoft.DotNet.SDK.10"
            } else if cfg!(target_os = "linux") {
                "Install the .NET SDK: sudo apt install dotnet-sdk-10.0"
            } else {
                "Install the .NET SDK from dot.net or with Homebrew (brew install --cask dotnet-sdk)."
            };
            let dotnet = find_tool("dotnet").ok_or(Missing::Tool(".NET SDK", dotnet_hint))?;
            let project = csproj(file, root).ok_or(Missing::Tool("a C# project", "Debugging C# needs a .csproj in the file's folder or above it (dotnet new console makes one)."))?;
            let netcoredbg = netcoredbg().ok_or(Missing::Netcoredbg)?;
            let project_dir = project.parent().map(Path::to_path_buf).unwrap_or(dir.clone());
            let args = vec!["build".into(), project.to_string_lossy().to_string(), "-c".into(), "Debug".into(), "-nologo".into(), "-v:m".into()];
            Ok(Plan {
                name: ".NET",
                adapter_id: "coreclr",
                adapter: Adapter::Stdio { program: netcoredbg, args: vec!["--interpreter=vscode".into()] },
                config: json!({
                    "name": "QStar: .NET",
                    "type": "coreclr",
                    "request": "launch",
                    "program": "",
                    "args": [],
                    "cwd": project_dir,
                    "stopAtEntry": false,
                    "console": "internalConsole",
                }),
                build: Some(Build { program: dotnet, args, cwd: project_dir.clone(), kind: BuildKind::Dotnet }),
                cwd: project_dir,
                request: "launch",
                target: None,
            })
        }
        "java" => {
            let java = crate::java_debug::find_java(crate::java_debug::MIN_JAVA).ok_or(Missing::Tool("JDK 25", crate::java_debug::jdk_hint()))?;
            crate::java_debug::launcher().ok_or(Missing::Jdtls)?;
            let project = crate::java_debug::project_root(file, root);
            Ok(Plan {
                name: "Java",
                adapter_id: "java",
                adapter: Adapter::Jdtls { java, project: project.clone(), file: file.to_path_buf() },
                // mainClass, classPaths… come from jdtls when the session starts.
                config: json!({
                    "name": "QStar: Java",
                    "type": "java",
                    "request": "launch",
                    "cwd": project,
                    "console": "internalConsole",
                    "stopOnEntry": false,
                }),
                build: None,
                cwd: project,
                request: "launch",
                target: None,
            })
        }
        other => Err(Missing::Unsupported(if other.is_empty() { "these".into() } else { other.to_string() })),
    }
}

/// Run `line` in the platform's shell before debugging (a launch.json
/// `preLaunchTask`).
pub fn task_build(label: &str, line: &str, cwd: &Path) -> Build {
    let (program, args) = if cfg!(windows) {
        (find_tool("pwsh").unwrap_or_else(|| PathBuf::from("powershell")), vec!["-NoProfile".to_string(), "-Command".to_string(), line.to_string()])
    } else {
        (PathBuf::from("/bin/sh"), vec!["-c".to_string(), line.to_string()])
    };
    Build { program, args, cwd: cwd.to_path_buf(), kind: BuildKind::Task { label: label.to_string() } }
}

/// netcoredbg for a launch.json `coreclr` configuration (its program built
/// by a task beforehand).
fn coreclr_plan(cwd: &Path) -> Result<Plan, Missing> {
    let netcoredbg = netcoredbg().ok_or(Missing::Netcoredbg)?;
    Ok(Plan {
        name: ".NET",
        adapter_id: "coreclr",
        adapter: Adapter::Stdio { program: netcoredbg, args: vec!["--interpreter=vscode".into()] },
        config: json!({ "type": "coreclr", "request": "launch", "cwd": cwd, "console": "internalConsole", "stopAtEntry": false }),
        build: None,
        cwd: cwd.to_path_buf(),
        request: "launch",
        target: None,
    })
}

/// `p` against `folder` when relative.
fn absolute(folder: &Path, p: &str) -> PathBuf {
    let p = PathBuf::from(p);
    if p.is_absolute() { p } else { folder.join(p) }
}

/// A launch.json configuration (variables already filled in) as a plan:
/// the debugger QStar would use for that kind of program, with the
/// configuration's own settings over QStar's. `active` is the focused file
/// and its language (Java finds the main class from it).
pub fn plan_from_launch(config: &Value, folder: &Path, active: Option<(&Path, &str)>) -> Result<Plan, Missing> {
    let name = config["name"].as_str().unwrap_or("launch.json").to_string();
    let ty = config["type"].as_str().unwrap_or("");
    let request = if config["request"].as_str() == Some("attach") { "attach" } else { "launch" };
    let program = config["program"].as_str().filter(|p| !p.is_empty()).map(|p| absolute(folder, p));
    let cwd = config["cwd"].as_str().filter(|c| !c.is_empty()).map(|c| absolute(folder, c)).unwrap_or_else(|| folder.to_path_buf());
    let (mut plan, adapter_type) = match ty {
        "python" | "debugpy" => (plan(&program.clone().unwrap_or_else(|| folder.join("__main__.py")), "python", Some(folder))?, "python"),
        "node" | "pwa-node" => (plan(&program.clone().unwrap_or_else(|| folder.join("index.js")), "javascript", Some(folder))?, "pwa-node"),
        "go" => {
            let file = program.clone().map(|p| if p.is_dir() { p.join("main.go") } else { p }).unwrap_or_else(|| folder.join("main.go"));
            (plan(&file, "go", Some(folder))?, "go")
        }
        "lldb" | "lldb-dap" | "codelldb" | "cppdbg" | "rust-lldb" => {
            if request == "attach" {
                let pid = config["pid"]
                    .as_u64()
                    .or_else(|| config["processId"].as_u64())
                    .or_else(|| config["pid"].as_str().or(config["processId"].as_str()).and_then(|p| p.trim().parse().ok()))
                    .ok_or_else(|| Missing::Config(format!("\u{201c}{name}\u{201d} attaches, but gives no process id (pid).")))?;
                (attach_plan(pid as u32, &name, &cwd, None)?, "lldb-dap")
            } else {
                let program = program.clone().ok_or_else(|| Missing::Config(format!("\u{201c}{name}\u{201d} gives no program to launch.")))?;
                let args: Vec<String> = config["args"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                (launch_plan(&program, &args, &cwd, None)?, "lldb-dap")
            }
        }
        "coreclr" => (coreclr_plan(&cwd)?, "coreclr"),
        "java" => match active {
            Some((file, "java")) => (plan(file, "java", Some(folder))?, "java"),
            _ => return Err(Missing::Config(format!("Open the Java file with main, then start \u{201c}{name}\u{201d}."))),
        },
        "" => return Err(Missing::Config(format!("\u{201c}{name}\u{201d} in launch.json has no type."))),
        other => {
            return Err(Missing::Config(format!(
                "QStar can't run \u{201c}{name}\u{201d}: launch configurations of type \u{201c}{other}\u{201d} aren't supported yet. It runs python, node, lldb, codelldb, cppdbg, go, coreclr and java ones."
            )));
        }
    };
    let user = config.as_object().cloned().unwrap_or_default();
    let mut merged = plan.config.as_object().cloned().unwrap_or_default();
    for (k, v) in &user {
        if !matches!(k.as_str(), "type" | "preLaunchTask" | "postDebugTask" | "presentation" | "internalConsoleOptions" | "serverReadyAction") {
            merged.insert(k.clone(), v.clone());
        }
    }
    merged.insert("type".into(), json!(adapter_type));
    merged.insert("request".into(), json!(request));
    merged.insert("cwd".into(), json!(cwd));
    match adapter_type {
        // QStar shows the program's output in its debug console.
        "python" | "pwa-node" => {
            merged.insert("console".into(), json!("internalConsole"));
            if !user.contains_key("program") {
                merged.remove("program");
            }
            if request == "attach" {
                merged.remove("python");
                merged.remove("runtimeExecutable");
            }
        }
        "lldb-dap" => {
            if let Some(stop) = user.get("stopAtEntry") {
                merged.insert("stopOnEntry".into(), stop.clone());
            }
            // codelldb's env is an object, cppdbg's an array of {name, value};
            // lldb-dap takes "NAME=value" strings.
            let env: Vec<String> = match user.get("env").or(user.get("environment")) {
                Some(Value::Object(m)) => m.iter().map(|(k, v)| format!("{k}={}", v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect(),
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(|e| match e {
                        Value::String(s) => Some(s.clone()),
                        Value::Object(o) => Some(format!("{}={}", o.get("name")?.as_str()?, o.get("value").and_then(Value::as_str).unwrap_or(""))),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            merged.remove("environment");
            if env.is_empty() {
                merged.remove("env");
            } else {
                merged.insert("env".into(), json!(env));
            }
            if let Some(p) = &program {
                merged.insert("program".into(), json!(p));
            }
        }
        _ => {}
    }
    plan.config = Value::Object(merged);
    plan.request = request;
    plan.cwd = cwd;
    plan.build = None;
    plan.target = Some(name);
    Ok(plan)
}

fn lldb_missing() -> Missing {
    if cfg!(target_os = "macos") {
        Missing::Tool("lldb-dap", "Install the Xcode Command Line Tools: xcode-select --install")
    } else if cfg!(target_os = "linux") {
        Missing::Tool("lldb-dap", "Install LLDB: sudo apt install lldb")
    } else {
        Missing::Tool("lldb-dap", "Install LLVM (it includes lldb-dap) and make sure lldb-dap is on your PATH.")
    }
}

/// LLDB commands that load an engine's data formatters (FString, TArray…).
fn formatter_commands(formatters: Option<&Path>) -> Vec<String> {
    formatters.map(|f| vec![format!("command script import \"{}\"", f.to_string_lossy().replace('\\', "/"))]).unwrap_or_default()
}

/// Attach LLDB to process `pid` (named `name`). Breakpoints bind once the
/// process's modules load; detaching leaves the process running.
pub fn attach_plan(pid: u32, name: &str, cwd: &Path, formatters: Option<&Path>) -> Result<Plan, Missing> {
    let lldb = lldb_dap().ok_or_else(lldb_missing)?;
    Ok(Plan {
        name: "LLDB",
        adapter_id: "lldb-dap",
        adapter: Adapter::Stdio { program: lldb, args: Vec::new() },
        config: json!({
            "name": format!("QStar: attach to {name}"),
            "type": "lldb-dap",
            "request": "attach",
            "pid": pid,
            "initCommands": formatter_commands(formatters),
        }),
        build: None,
        cwd: cwd.to_path_buf(),
        request: "attach",
        target: Some(format!("{name} (pid {pid})")),
    })
}

/// Launch `program` with `args` under LLDB (no build step).
pub fn launch_plan(program: &Path, args: &[String], cwd: &Path, formatters: Option<&Path>) -> Result<Plan, Missing> {
    let lldb = lldb_dap().ok_or_else(lldb_missing)?;
    let name = program.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Ok(Plan {
        name: "LLDB",
        adapter_id: "lldb-dap",
        adapter: Adapter::Stdio { program: lldb, args: Vec::new() },
        config: json!({
            "name": format!("QStar: {name}"),
            "type": "lldb-dap",
            "request": "launch",
            "program": program,
            "args": args,
            "cwd": cwd,
            "stopOnEntry": false,
            "initCommands": formatter_commands(formatters),
        }),
        build: None,
        cwd: cwd.to_path_buf(),
        request: "launch",
        target: Some(name),
    })
}

/// Run a build, streaming its messages to `log`; returns the program to debug.
pub fn run_build(build: &Build, log: &smol::channel::Sender<String>) -> Result<PathBuf, String> {
    if let BuildKind::Single { output } = &build.kind
        && let Some(dir) = output.parent()
    {
        let _ = std::fs::create_dir_all(dir);
    }
    match &build.kind {
        BuildKind::Task { label } => {
            let _ = log.try_send(format!("> {label}: {}", build.args.last().cloned().unwrap_or_default()));
        }
        _ => {
            let _ = log.try_send(format!("$ {} {}", build.program.file_name().unwrap_or_default().to_string_lossy(), build.args.join(" ")));
        }
    }
    let mut command = crate::util::cmd(&build.program);
    if matches!(build.kind, BuildKind::Dotnet) {
        // .NET's first run would make an HTTPS certificate (a keychain
        // prompt nobody sees) and print a welcome banner.
        command.env("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false").env("DOTNET_NOLOGO", "1").env("DOTNET_CLI_TELEMETRY_OPTOUT", "1");
    }
    let mut child = command
        .args(&build.args)
        .current_dir(&build.cwd)
        .env("PATH", crate::util::login_path())
        .envs(crate::kits::env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't start the build: {e}"))?;
    let stderr = child.stderr.take();
    let log2 = log.clone();
    let errors = std::thread::spawn(move || {
        if let Some(stderr) = stderr {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = log2.try_send(line);
            }
        }
    });
    let mut stdout = String::new();
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match build.kind {
                BuildKind::Cargo { .. } => {
                    stdout.push_str(&line);
                    stdout.push('\n');
                }
                BuildKind::Dotnet => {
                    stdout.push_str(&line);
                    stdout.push('\n');
                    let _ = log.try_send(line);
                }
                BuildKind::Single { .. } | BuildKind::Task { .. } => {
                    let _ = log.try_send(line);
                }
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let _ = errors.join();
    if !status.success() {
        if let BuildKind::Task { label } = &build.kind {
            return Err(format!("The task \u{201c}{label}\u{201d} failed ({status}), so debugging didn't start."));
        }
        return Err("The build failed. Fix the errors above and start again.".into());
    }
    match &build.kind {
        BuildKind::Task { .. } => Ok(PathBuf::new()),
        BuildKind::Single { output } => Ok(output.clone()),
        BuildKind::Cargo { file } => cargo_executable(&stdout, file)
            .ok_or_else(|| "The build produced no program to run (is this a library? Open the file with main).".to_string()),
        BuildKind::Dotnet => dotnet_output(&stdout).ok_or_else(|| "The build didn't say which program it made.".to_string()),
    }
}

/// Install debugpy into QStar's own virtualenv.
pub fn install_debugpy(log: &smol::channel::Sender<String>) -> Result<(), String> {
    let python = system_python().ok_or("Python 3 isn't installed.")?;
    let venv = debugpy_venv();
    let _ = std::fs::remove_dir_all(&venv);
    std::fs::create_dir_all(adapters_dir()).map_err(|e| e.to_string())?;
    let run = |program: &Path, args: &[&str]| -> Result<(), String> {
        let _ = log.try_send(format!("$ {} {}", program.display(), args.join(" ")));
        let out = crate::util::cmd(program)
            .args(args)
            .env("PATH", crate::util::login_path())
            .output()
            .map_err(|e| e.to_string())?;
        for line in String::from_utf8_lossy(&out.stdout).lines().chain(String::from_utf8_lossy(&out.stderr).lines()) {
            let _ = log.try_send(line.to_string());
        }
        if out.status.success() { Ok(()) } else { Err(format!("{} failed", program.display())) }
    };
    let venv_s = venv.to_string_lossy().to_string();
    // Debian, Ubuntu and Mint leave venv (and pip) out of their python3.
    run(&python, &["-m", "venv", &venv_s]).map_err(|e| {
        if cfg!(target_os = "linux") { format!("{e}. Install Python's venv module: sudo apt install python3-venv") } else { e }
    })?;
    let vpy = venv_python(&venv);
    run(&vpy, &["-m", "pip", "install", "--disable-pip-version-check", "--quiet", "debugpy"])?;
    if !python_has_debugpy(&vpy) {
        return Err("debugpy didn't install.".into());
    }
    Ok(())
}

/// Download the latest js-debug release and unpack it.
pub fn install_js_debug(log: &smol::channel::Sender<String>) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into();
    let _ = log.try_send("Looking up the latest js-debug release…".into());
    let release: Value = agent
        .get("https://api.github.com/repos/microsoft/vscode-js-debug/releases/latest")
        .header("User-Agent", "QStar")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("couldn't reach GitHub: {e}"))?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
    let asset = release["assets"]
        .as_array()
        .and_then(|a| {
            a.iter().find(|x| {
                let n = x["name"].as_str().unwrap_or_default();
                n.starts_with("js-debug-dap-") && n.ends_with(".tar.gz")
            })
        })
        .ok_or("The release has no js-debug-dap download.")?;
    let url = asset["browser_download_url"].as_str().ok_or("No download link.")?;
    let name = asset["name"].as_str().unwrap_or("js-debug.tar.gz");
    let _ = log.try_send(format!("Downloading {}…", name.chars().take(80).collect::<String>()));
    let mut body = agent
        .get(url)
        .header("User-Agent", "QStar")
        .call()
        .map_err(|e| format!("download failed: {e}"))?
        .into_body();
    let bytes = body.with_config().limit(200 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
    let dir = adapters_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // A fixed name: the one in the release listing isn't a path to trust.
    let archive = dir.join("js-debug-download.tar.gz");
    std::fs::write(&archive, &bytes).map_err(|e| e.to_string())?;
    let staging = dir.join("js-debug.new");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let _ = log.try_send("Unpacking…".into());
    let tar = if cfg!(windows) { "tar" } else { "/usr/bin/tar" };
    let status = crate::util::cmd(tar)
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&staging)
        .status()
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&archive);
    if !status.success() || !staging.join("js-debug/src/dapDebugServer.js").is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("The download didn't contain the debug server.".into());
    }
    let target = dir.join("js-debug");
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    let _ = log.try_send(format!("Installed js-debug {}.", release["tag_name"].as_str().unwrap_or_default()));
    Ok(())
}

/// Install Delve with `go install` into QStar's own folder.
pub fn install_delve(log: &smol::channel::Sender<String>) -> Result<(), String> {
    let go = find_tool("go").ok_or("Go isn't installed.")?;
    let bin = adapters_dir().join("delve");
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let _ = log.try_send("$ go install github.com/go-delve/delve/cmd/dlv@latest".into());
    let out = crate::util::cmd(go)
        .args(["install", "github.com/go-delve/delve/cmd/dlv@latest"])
        .env("GOBIN", &bin)
        .env("PATH", crate::util::login_path())
        .output()
        .map_err(|e| e.to_string())?;
    for line in String::from_utf8_lossy(&out.stdout).lines().chain(String::from_utf8_lossy(&out.stderr).lines()) {
        let _ = log.try_send(line.to_string());
    }
    if !out.status.success() || !bin.join(exe("dlv")).is_file() {
        return Err("Delve didn't install.".into());
    }
    let _ = log.try_send("Installed Delve.".into());
    Ok(())
}

/// The netcoredbg download for this computer.
fn netcoredbg_asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("netcoredbg-osx-arm64.zip"),
        ("macos", _) => Some("netcoredbg-osx-amd64.tar.gz"),
        ("linux", "aarch64") => Some("netcoredbg-linux-arm64.tar.gz"),
        ("linux", _) => Some("netcoredbg-linux-amd64.tar.gz"),
        ("windows", _) => Some("netcoredbg-win64.zip"),
        _ => None,
    }
}

/// Download netcoredbg's latest release and unpack it.
pub fn install_netcoredbg(log: &smol::channel::Sender<String>) -> Result<(), String> {
    let want = netcoredbg_asset().ok_or("netcoredbg has no download for this computer.")?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(120))).build().into();
    let _ = log.try_send("Looking up the latest netcoredbg release…".into());
    let release: Value = agent
        .get("https://api.github.com/repos/Samsung/netcoredbg/releases/latest")
        .header("User-Agent", "QStar")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("couldn't reach GitHub: {e}"))?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())?;
    let asset = release["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(want)))
        .ok_or_else(|| format!("The latest release has no {want}."))?;
    let url = asset["browser_download_url"].as_str().ok_or("No download link.")?;
    let _ = log.try_send(format!("Downloading {want}…"));
    let mut body = agent.get(url).header("User-Agent", "QStar").call().map_err(|e| format!("download failed: {e}"))?.into_body();
    let bytes = body.with_config().limit(100 * 1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
    let dir = adapters_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let archive = dir.join(if want.ends_with(".zip") { "netcoredbg-download.zip" } else { "netcoredbg-download.tar.gz" });
    std::fs::write(&archive, &bytes).map_err(|e| e.to_string())?;
    let staging = dir.join("netcoredbg.new");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let _ = log.try_send("Unpacking…".into());
    // bsdtar (macOS, Windows) reads zips too; Linux gets a .tar.gz.
    let tar = if cfg!(windows) { "tar" } else { "/usr/bin/tar" };
    let status = crate::util::cmd(tar).arg("-xf").arg(&archive).arg("-C").arg(&staging).status().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&archive);
    if !status.success() || !staging.join("netcoredbg").join(exe("netcoredbg")).is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("The download didn't contain netcoredbg.".into());
    }
    let target = dir.join("netcoredbg");
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    let _ = log.try_send(format!("Installed netcoredbg {}.", release["tag_name"].as_str().unwrap_or_default()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn finds_the_dotnet_assembly() {
        let out = "  Determining projects to restore...\n  All projects are up-to-date for restore.\n  App -> /p/bin/Debug/net8.0/App.dll\n";
        assert_eq!(dotnet_output(out), Some(PathBuf::from("/p/bin/Debug/net8.0/App.dll")));
        assert_eq!(dotnet_output("Build FAILED."), None);
    }

    #[core::prelude::v1::test]
    fn plans_go_and_csharp() {
        let dir = std::env::temp_dir().join(format!("qstar-dbgplan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("App.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>").unwrap();
        let file = dir.join("src").join("Program.cs");
        assert_eq!(csproj(&file, Some(&dir)), Some(dir.join("App.csproj")));
        match plan(&file, "csharp", Some(&dir)) {
            Ok(p) => {
                assert_eq!(p.adapter_id, "coreclr");
                assert!(matches!(p.build, Some(Build { kind: BuildKind::Dotnet, .. })));
            }
            Err(m) => assert!(matches!(m, Missing::Netcoredbg | Missing::Tool(".NET SDK", _)), "{m:?}"),
        }
        match plan(&dir.join("main.go"), "go", Some(&dir)) {
            Ok(p) => assert_eq!(p.config["program"], json!(dir.join("main.go"))),
            Err(m) => assert!(matches!(m, Missing::Delve | Missing::Tool("Go", _)), "{m:?}"),
        }
        assert!(supports("go") && supports("csharp"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Windows: Python is found as `python` (not the Store stand-in), and a
    /// virtualenv's interpreter is `Scripts\python.exe`.
    #[core::prelude::v1::test]
    #[cfg(windows)]
    fn finds_python_and_virtualenvs_on_windows() {
        let python = system_python().expect("the Windows runner has Python");
        assert!(!crate::runner::is_store_python_stub(&python), "{}", python.display());
        let dir = std::env::temp_dir().join(format!("qstar-venv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let venv = dir.join(".venv");
        let ok = crate::util::cmd(&python).args(["-m", "venv"]).arg(&venv).status().unwrap().success();
        assert!(ok);
        assert!(venv_python(&venv).is_file());
        assert_eq!(project_venv(&dir.join("a.py"), Some(&dir)), Some(venv_python(&venv)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[core::prelude::v1::test]
    fn cargo_targets_for_files() {
        let pkg = Path::new("/p");
        assert!(cargo_target_args(pkg, Path::new("/p/src/main.rs")).is_empty());
        assert_eq!(cargo_target_args(pkg, Path::new("/p/src/bin/tool.rs")), vec!["--bin", "tool"]);
        assert_eq!(cargo_target_args(pkg, Path::new("/p/src/bin/srv/main.rs")), vec!["--bin", "srv"]);
        assert_eq!(cargo_target_args(pkg, Path::new("/p/examples/demo.rs")), vec!["--example", "demo"]);
        assert!(cargo_target_args(pkg, Path::new("/p/src/lib.rs")).is_empty());
    }

    #[core::prelude::v1::test]
    fn picks_the_cargo_artifact() {
        let out = r#"{"reason":"compiler-artifact","target":{"kind":["lib"],"src_path":"/p/src/lib.rs"},"executable":null}
{"reason":"compiler-artifact","target":{"kind":["bin"],"src_path":"/p/src/main.rs"},"executable":"/p/target/debug/p"}
{"reason":"compiler-artifact","target":{"kind":["bin"],"src_path":"/p/src/bin/t.rs"},"executable":"/p/target/debug/t"}
{"reason":"build-finished","success":true}"#;
        assert_eq!(cargo_executable(out, Path::new("/p/src/bin/t.rs")), Some(PathBuf::from("/p/target/debug/t")));
        assert_eq!(cargo_executable(out, Path::new("/p/src/other.rs")), Some(PathBuf::from("/p/target/debug/p")));
        assert_eq!(cargo_executable("", Path::new("/p/src/main.rs")), None);
    }

    #[core::prelude::v1::test]
    fn plans_by_language() {
        assert!(matches!(plan(Path::new("/x/a.md"), "markdown", None), Err(Missing::Unsupported(_))));
        if lldb_dap().is_some() && find_tool("clang").is_some() {
            let p = plan(Path::new("/x/a.c"), "c", None).unwrap();
            assert_eq!(p.adapter_id, "lldb-dap");
            assert!(matches!(p.build, Some(Build { kind: BuildKind::Single { .. }, .. })));
            assert_eq!((p.request, p.target.as_deref()), ("launch", None));
        }
    }

    #[core::prelude::v1::test]
    fn plans_attaching_and_launching() {
        if lldb_dap().is_none() {
            assert!(matches!(attach_plan(1, "x", Path::new("/"), None), Err(Missing::Tool("lldb-dap", _))));
            return;
        }
        let f = Path::new("/UE/Engine/Extras/LLDBDataFormatters/UEDataFormatters_2ByteChars.py");
        let p = attach_plan(4242, "UnrealEditor", Path::new("/p"), Some(f)).unwrap();
        assert_eq!((p.request, p.config["request"].as_str(), p.config["pid"].as_u64()), ("attach", Some("attach"), Some(4242)));
        assert_eq!(p.target.as_deref(), Some("UnrealEditor (pid 4242)"));
        assert_eq!(p.config["initCommands"][0], format!("command script import \"{}\"", f.display()));
        let l = launch_plan(Path::new("/UE/UnrealEditor"), &["/p/Q.uproject".into()], Path::new("/p"), None).unwrap();
        assert_eq!((l.request, l.config["args"][0].as_str(), l.target.as_deref()), ("launch", Some("/p/Q.uproject"), Some("UnrealEditor")));
        assert!(l.build.is_none());
    }
}
