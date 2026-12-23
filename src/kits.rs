//! One-click language setup. A kit is what a language needs to run, complete
//! and debug code: its runtime from the official publisher, and the tools
//! QStar talks to. Kits live in QStar's own folder and only QStar's programs
//! see them; nothing else on the computer changes, and removing one deletes
//! its folder.
//!
//! What a kit downloads is fixed at build time in `kits/`: the address, size
//! and checksum of each archive, npm's lock file, and pip's hashes. A file
//! that doesn't match is thrown away. `script/update-kits.py` updates them.

use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use serde::Deserialize;

const WINDOWS: bool = cfg!(windows);

/// This computer's name in kits.json.
fn system() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[derive(Deserialize)]
struct Manifest {
    parts: HashMap<String, Part>,
    packages: HashMap<String, u64>,
    go: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Part {
    version: String,
    files: HashMap<String, Vec<File>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct File {
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub sha512: String,
    pub size: u64,
}

fn manifest() -> &'static Manifest {
    static M: OnceLock<Manifest> = OnceLock::new();
    M.get_or_init(|| serde_json::from_str(include_str!("kits/kits.json")).expect("kits.json is checked by a test"))
}

const NPM_PACKAGE: &str = include_str!("kits/package.json");
const NPM_LOCK: &str = include_str!("kits/package-lock.json");
const PIP: &str = include_str!("kits/requirements.txt");

/// A language QStar can set up.
#[derive(Debug, PartialEq)]
pub struct Kit {
    pub id: &'static str,
    pub name: &'static str,
    /// Editor languages it serves.
    pub languages: &'static [&'static str],
    /// Programs it brings.
    pub tools: &'static [&'static str],
    /// What you get, for the dialog.
    pub about: &'static str,
    /// Where it comes from.
    pub source: &'static str,
    parts: &'static [&'static str],
    /// Compiling needs the system's C tools (a linker, headers).
    pub needs_c: bool,
    /// The oldest macOS its programs start on, as their publisher says.
    macos: (u32, u32),
}

/// This Mac's version; a very new one when it can't be told (and elsewhere).
fn macos() -> (u32, u32) {
    static VERSION: OnceLock<(u32, u32)> = OnceLock::new();
    *VERSION.get_or_init(|| {
        let unknown = (u32::MAX, 0);
        if !cfg!(target_os = "macos") {
            return unknown;
        }
        let out = crate::util::cmd("/usr/bin/sw_vers").arg("-productVersion").output().ok();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let mut parts = text.trim().split('.').map_while(|p| p.parse().ok());
        parts.next().map_or(unknown, |major| (major, parts.next().unwrap_or(0)))
    })
}

const KITS: &[Kit] = &[
    Kit {
        id: "node",
        name: "JavaScript and TypeScript",
        languages: &["javascript", "typescript", "tsx", "html", "css", "scss", "less", "json", "yaml", "bash", "svelte"],
        tools: &["node", "npm", "npx", "tsx", "pnpm", "yarn"],
        about: "Node.js, plus completions, errors and formatting for JavaScript, TypeScript, HTML, CSS, JSON and YAML, and completions for Svelte and shell scripts",
        source: "nodejs.org and npmjs.com",
        parts: &["node"],
        needs_c: false,
        macos: (13, 5),
    },
    Kit {
        id: "python",
        name: "Python",
        languages: &["python"],
        tools: &["python3", "python", "python3-venv"],
        about: "Python 3.13, plus completions, errors, formatting and the debugger",
        source: "python-build-standalone on GitHub and pypi.org",
        parts: &["python"],
        needs_c: false,
        macos: (11, 0),
    },
    Kit {
        id: "go",
        name: "Go",
        languages: &["go"],
        tools: &["go", "gofmt"],
        about: if cfg!(target_os = "macos") { "Go, plus completions and errors. Debugging also needs Apple's command line tools" } else { "Go, plus completions, errors and the debugger" },
        source: "go.dev",
        parts: &["go"],
        needs_c: false,
        macos: (13, 0),
    },
    Kit {
        id: "java",
        name: "Java",
        languages: &["java"],
        tools: &["java", "javac"],
        about: "Eclipse Temurin JDK 25, plus completions, errors and the debugger",
        source: "adoptium.net, eclipse.org and Maven Central",
        parts: &["java"],
        needs_c: false,
        macos: (11, 0),
    },
    Kit {
        id: "dotnet",
        name: "C#",
        languages: &["csharp"],
        tools: &["dotnet"],
        about: "The .NET 10 SDK, plus completions and errors",
        source: "microsoft.com and nuget.org",
        parts: &["dotnet", "csharp-ls"],
        needs_c: false,
        macos: (12, 0),
    },
    Kit {
        id: "rust",
        name: "Rust",
        languages: &["rust"],
        tools: &["cargo", "rustc"],
        about: "Rust and Cargo, plus completions, errors and formatting",
        source: "rust-lang.org",
        parts: &["rust"],
        // On Windows the toolchain brings its own linker.
        needs_c: !WINDOWS,
        macos: (11, 0),
    },
    Kit {
        id: "c",
        name: "C and C++",
        languages: &["c", "cpp"],
        tools: &["gcc", "g++", "cc", "c++", "make"],
        about: if cfg!(target_os = "macos") {
            "Apple's compiler, completions and debugger"
        } else {
            "GCC, plus completions, errors and the debugger"
        },
        source: "winlibs.com on GitHub",
        parts: &["winlibs"],
        needs_c: !WINDOWS,
        macos: (0, 0),
    },
    Kit {
        id: "powershell",
        name: "PowerShell",
        languages: &[],
        tools: &["pwsh"],
        about: "PowerShell 7",
        source: "github.com/PowerShell",
        parts: &["powershell"],
        needs_c: false,
        macos: (12, 0),
    },
    Kit {
        id: "lua",
        name: "Lua",
        languages: &["lua"],
        tools: &[],
        about: "Completions and errors for Lua",
        source: "github.com/LuaLS",
        parts: &["lua-ls"],
        needs_c: false,
        macos: (11, 0),
    },
];

/// The kits this computer can have.
pub fn all() -> impl Iterator<Item = &'static Kit> {
    KITS.iter().filter(|k| k.available())
}

pub fn for_language(language: &str) -> Option<&'static Kit> {
    all().find(|k| k.languages.contains(&language))
}

pub fn for_tool(tool: &str) -> Option<&'static Kit> {
    all().find(|k| k.tools.contains(&tool))
}

/// Where kits live. Never a path with a space in it: some tools can't run
/// from one (macOS's own "Application Support" is out).
pub fn root() -> PathBuf {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        // A test copy of QStar keeps to its own settings folder.
        if std::env::var_os("QSTAR_CONFIG_DIR").is_some() {
            return crate::settings::Settings::dir().join("tools");
        }
        let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        if WINDOWS {
            dirs::data_local_dir().unwrap_or(home).join("QStar").join("tools")
        } else if cfg!(target_os = "macos") {
            home.join(".qstar").join("tools")
        } else {
            home.join(".local/share/qstar/tools")
        }
    })
    .clone()
}

/// One folder of a kit, made once for a version and never changed after.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    /// Its folder's name, `node-26.15.1`: what comes before the last `-`
    /// stays the same between versions.
    folder: String,
    make: Make,
}

#[derive(Clone, Debug, PartialEq)]
enum Make {
    /// Unpack these archives, one over the other.
    Unpack(Vec<File>),
    /// `npm ci` with QStar's lock file.
    Npm,
    /// A virtualenv with QStar's hashed requirements.
    Pip,
    /// `go install` of the pinned tools.
    Go,
}

/// Something short that changes when `text` does.
fn mark(text: &str) -> String {
    hex(&ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref()[..5])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Kit {
    fn available(&self) -> bool {
        // C comes from the system's own tools everywhere but on Windows.
        macos() >= self.macos && ((self.id == "c" && !WINDOWS) || self.parts.iter().all(|p| manifest().parts[*p].files.contains_key(&system())))
    }

    /// Whether it brings a formatter for its languages.
    pub fn formats(&self) -> bool {
        matches!(self.id, "node" | "python" | "go" | "rust") || (self.id == "c" && WINDOWS)
    }

    fn pieces(&self) -> Vec<Piece> {
        let m = manifest();
        let mut pieces: Vec<Piece> = self
            .parts
            .iter()
            .filter_map(|p| {
                let part = &m.parts[*p];
                let version: String = part.version.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
                Some(Piece { folder: format!("{p}-{version}"), make: Make::Unpack(part.files.get(&system())?.clone()) })
            })
            .collect();
        match self.id {
            "node" => pieces.push(Piece { folder: format!("node_tools-{}", mark(NPM_LOCK)), make: Make::Npm }),
            // The environment points at its Python, so it goes with it.
            "python" => pieces.push(Piece { folder: format!("python_tools-{}", mark(&format!("{PIP}{}", pieces[0].folder))), make: Make::Pip }),
            "go" => pieces.push(Piece { folder: format!("go_tools-{}", mark(&format!("{}{}", go_tools().join(" "), pieces[0].folder))), make: Make::Go }),
            _ => {}
        }
        pieces
    }

    /// What it downloads, in bytes.
    pub fn size(&self) -> u64 {
        let m = manifest();
        self.pieces()
            .iter()
            .map(|p| match &p.make {
                Make::Unpack(files) => files.iter().map(|f| f.size).sum(),
                Make::Npm => m.packages["npm"],
                Make::Pip => m.packages["pip"],
                // About what go fetches to build them.
                Make::Go => 20_000_000,
            })
            .sum::<u64>()
            + if self.id == "java" && crate::java_debug::launcher().is_none() { 50_000_000 } else { 0 }
    }

    /// Whether it's there and works, in this version or an earlier one.
    pub fn installed(&self) -> bool {
        self.c_ready() && self.pieces().iter().all(|p| newest(&root(), &p.folder).is_some())
    }

    /// Whether you have this language's tools yourself.
    pub fn yours(&self) -> bool {
        self.tools.first().and_then(|t| crate::formatter::find_tool(t)).is_some_and(|p| !p.starts_with(root()))
    }

    /// The folders this QStar's versions go in.
    pub fn folders(&self) -> Vec<PathBuf> {
        self.pieces().iter().map(|p| root().join(&p.folder)).collect()
    }

    /// Whether it's there, but this QStar brings a newer one.
    pub fn outdated(&self) -> bool {
        self.installed() && !self.pieces().iter().all(|p| ready(&root().join(&p.folder)))
    }

    /// Whether the system has the C tools it builds on, which QStar can't
    /// bring: Apple's command line tools, or Linux's packages.
    pub fn c_ready(&self) -> bool {
        if !self.needs_c {
            return true;
        }
        if cfg!(target_os = "macos") {
            return crate::util::apple_tools();
        }
        crate::util::find_program("cc").is_some() && (self.id != "c" || crate::util::find_program("clangd").is_some())
    }

    /// What installs those on Linux, for a terminal that asks for a password.
    pub fn c_command(&self) -> &'static str {
        if self.id == "c" { "sudo apt install build-essential clangd lldb" } else { "sudo apt install build-essential" }
    }

    /// Whether QStar has put anything of it on this computer.
    pub fn removable(&self) -> bool {
        self.pieces().iter().any(|p| !versions(&root(), &p.folder).is_empty())
    }

    /// Delete its folders, older versions too. Takes a while: not for the
    /// thread that draws.
    pub fn remove(&self) -> Result<(), String> {
        // Given up at once when something is being set up.
        let _lock = lock(&root(), &AtomicBool::new(true)).map_err(|_| "Another language is being set up. Try again when it's done.".to_string())?;
        for piece in self.pieces() {
            for old in versions(&root(), &piece.folder) {
                delete(&old).map_err(|e| format!("couldn't delete {}: {e}", old.display()))?;
            }
        }
        crate::util::forget_tools();
        Ok(())
    }
}

fn go_tools() -> Vec<String> {
    let version = |m: &str| manifest().go[m].clone();
    vec![
        format!("golang.org/x/tools/gopls@{}", version("golang.org/x/tools/gopls")),
        format!("github.com/go-delve/delve/cmd/dlv@{}", version("github.com/go-delve/delve")),
    ]
}

const READY: &str = ".ready";

fn ready(dir: &Path) -> bool {
    dir.join(READY).is_file()
}

/// `folder` in `root` and its other versions.
fn versions(root: &Path, folder: &str) -> Vec<PathBuf> {
    let Some((name, _)) = folder.rsplit_once('-') else { return Vec::new() };
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().rsplit_once('-').is_some_and(|(n, _)| n == name))
        .map(|e| e.path())
        .collect()
}

/// `folder` if it's whole, else the last other version that is.
fn newest(root: &Path, folder: &str) -> Option<PathBuf> {
    let pinned = root.join(folder);
    if ready(&pinned) {
        return Some(pinned);
    }
    versions(root, folder).into_iter().filter(|d| ready(d)).max_by_key(|d| std::fs::metadata(d.join(READY)).and_then(|m| m.modified()).ok())
}

/// Windows refuses to rename a folder while a virus scanner still reads a
/// new file in it, or a program from it is just ending: wait that out.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let started = std::time::Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Err(e) if WINDOWS && e.kind() == std::io::ErrorKind::PermissionDenied && started.elapsed() < Duration::from_secs(30) => std::thread::sleep(Duration::from_millis(250)),
            done => return done,
        }
    }
}

/// Remove a folder. It's renamed first, so a half-deleted one is never
/// taken for a whole one.
fn delete(dir: &Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let gone = dir.with_file_name(format!(".old-{}-{}", dir.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let _ = std::fs::remove_dir_all(&gone);
    rename(dir, &gone)?;
    // What a running program still holds open on Windows goes next time.
    let _ = std::fs::remove_dir_all(&gone);
    Ok(())
}

// ------------------------------------------------------------- finding them

/// The folder name of a part in this version: `node` is `node-26.15.1`.
fn folder(name: &str) -> Option<&'static str> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| all().flat_map(|k| k.pieces()).filter_map(|p| Some((p.folder.rsplit_once('-')?.0.to_string(), p.folder.clone()))).collect());
    names.get(name).map(String::as_str)
}

/// The folder of a part, if installed.
fn part(name: &str) -> Option<PathBuf> {
    newest(&root(), folder(name)?)
}

/// The program folder inside a part.
fn bin(name: &str, dir: &Path) -> PathBuf {
    match name {
        "java" if cfg!(target_os = "macos") => dir.join("Contents/Home/bin"),
        "node" | "python" if WINDOWS => dir.to_path_buf(),
        "dotnet" | "powershell" | "go_tools" => dir.to_path_buf(),
        "node_tools" => dir.join("node_modules").join(".bin"),
        "python_tools" if WINDOWS => dir.join("Scripts"),
        _ => dir.join("bin"),
    }
}

/// The folders kits add to the PATH of what QStar starts. The Python tools'
/// own `python` must not hide the real one, so that folder isn't among them.
pub fn folders() -> Vec<(&'static str, PathBuf)> {
    ["node", "node_tools", "python", "go", "go_tools", "java", "dotnet", "rust", "winlibs", "powershell"]
        .into_iter()
        .filter_map(|name| Some((name, bin(name, &part(name)?))))
        .collect()
}

/// What programs of the kits need in the environment, for the ones that are
/// used (yours come first). Their makers' usage reports are off: QStar's
/// users never chose them.
pub fn env() -> Vec<(&'static str, std::ffi::OsString)> {
    let used = |tool: &str, name: &str| part(name).filter(|dir| crate::util::find_program(tool).is_some_and(|p| p.starts_with(dir)));
    let mut env: Vec<(&'static str, std::ffi::OsString)> = Vec::new();
    if std::env::var_os("JAVA_HOME").is_none() && used("java", "java").is_some() {
        env.extend(java_home().map(|h| ("JAVA_HOME", h.into())));
    }
    if let Some(dotnet) = used("dotnet", "dotnet") {
        if std::env::var_os("DOTNET_ROOT").is_none() {
            env.push(("DOTNET_ROOT", dotnet.into()));
        }
        // Its first run would also put a certificate for local web servers in
        // your keychain. `dotnet dev-certs https` makes one when you want it.
        env.extend([("DOTNET_CLI_TELEMETRY_OPTOUT", "1".into()), ("DOTNET_NOLOGO", "1".into()), ("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false".into())]);
    }
    if used("pwsh", "powershell").is_some() {
        env.push(("POWERSHELL_TELEMETRY_OPTOUT", "1".into()));
    }
    env
}

/// How to start a language server from a kit: the program, and the
/// arguments that come before the server's own. By full path, so an older
/// Node or Python of yours never runs it.
pub fn server(name: &str) -> Option<(PathBuf, Vec<String>)> {
    let script = |package: &str, file: &str| {
        let js = part("node_tools")?.join("node_modules").join(package).join(file);
        let node = bin("node", &part("node")?).join(if WINDOWS { "node.exe" } else { "node" });
        (js.is_file() && node.is_file()).then(|| (node, vec![js.to_string_lossy().to_string()]))
    };
    let program = |name: &str, file: &str| {
        let p = bin(name, &part(name)?).join(if WINDOWS { format!("{file}.exe") } else { file.to_string() });
        p.is_file().then(|| (p, Vec::new()))
    };
    match name {
        "vtsls" => script("@vtsls/language-server", "bin/vtsls.js"),
        "html" => script("vscode-langservers-extracted", "bin/vscode-html-language-server"),
        "css" => script("vscode-langservers-extracted", "bin/vscode-css-language-server"),
        "json" => script("vscode-langservers-extracted", "bin/vscode-json-language-server"),
        "bash-ls" => script("bash-language-server", "out/cli.js"),
        "yaml-ls" => script("yaml-language-server", "bin/yaml-language-server"),
        "svelte" => script("svelte-language-server", "bin/server.js"),
        "basedpyright" => program("python_tools", "basedpyright-langserver"),
        "gopls" => program("go_tools", "gopls"),
        "rust-analyzer" => program("rust", "rust-analyzer"),
        "clangd" => program("winlibs", "clangd"),
        "lua-ls" => program("lua-ls", "lua-language-server"),
        "csharp-ls" => {
            let dll = csharp_dll(&part("csharp-ls")?)?;
            let (dotnet, _) = program("dotnet", "dotnet")?;
            Some((dotnet, vec![dll.to_string_lossy().to_string()]))
        }
        _ => None,
    }
}

/// The program in csharp-ls's package: `tools/net10.0/any/….dll`, beside
/// the settings file that names it.
fn csharp_dll(package: &Path) -> Option<PathBuf> {
    let mut frameworks: Vec<PathBuf> = std::fs::read_dir(package.join("tools")).ok()?.flatten().map(|e| e.path().join("any")).collect();
    frameworks.sort();
    let dir = frameworks.into_iter().rev().find(|d| d.join("DotnetToolSettings.xml").is_file())?;
    let settings = std::fs::read_to_string(dir.join("DotnetToolSettings.xml")).ok()?;
    let entry = settings.split("EntryPoint=\"").nth(1)?.split('"').next()?;
    Some(dir.join(entry)).filter(|p| p.is_file() && !entry.contains(['/', '\\']))
}

/// Where the kit's own Python is, or will be once it's set up; None if this
/// computer can't have it.
pub fn python() -> Option<PathBuf> {
    let dir = part("python").or_else(|| Some(root().join(folder("python")?)))?;
    Some(bin("python", &dir).join(if WINDOWS { "python.exe" } else { "python3" }))
}

/// The Python with debugpy, and tools of the kit's environment.
pub fn python_tool(name: &str) -> Option<PathBuf> {
    let p = bin("python_tools", &part("python_tools")?).join(if WINDOWS { format!("{name}.exe") } else { name.to_string() });
    p.is_file().then_some(p)
}

/// The kit's JDK: the folder with `bin` and `release`.
pub fn java_home() -> Option<PathBuf> {
    let dir = part("java")?;
    Some(if cfg!(target_os = "macos") { dir.join("Contents/Home") } else { dir })
}

// -------------------------------------------------------------- installing

/// A kit being set up. Windows that ask for the same kit share one.
pub struct Job {
    pub kit: &'static Kit,
    done: AtomicU64,
    stage: Mutex<&'static str>,
    cancel: AtomicBool,
    result: Mutex<Option<Result<(), String>>>,
    /// The language works, but something for the editor couldn't be added.
    note: Mutex<Option<String>>,
}

pub const CANCELLED: &str = "Cancelled.";

impl Job {
    fn new(kit: &'static Kit) -> Self {
        Self { kit, done: AtomicU64::new(0), stage: Mutex::new("Starting"), cancel: AtomicBool::new(false), result: Mutex::new(None), note: Mutex::new(None) }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn note(&self) -> Option<String> {
        self.note.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// "Downloading 34%".
    pub fn progress(&self) -> String {
        if self.cancelled() {
            return "Cancelling".into();
        }
        let stage = *self.stage.lock().unwrap_or_else(|e| e.into_inner());
        if stage != DOWNLOADING {
            return stage.to_string();
        }
        let percent = self.done.load(Ordering::Relaxed) * 100 / self.kit.size().max(1);
        format!("{stage} {}%", percent.min(99))
    }

    pub fn result(&self) -> Option<Result<(), String>> {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn stage(&self, stage: &'static str) {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner()) = stage;
    }

    fn check(&self) -> Result<(), String> {
        if self.cancelled() { Err(CANCELLED.into()) } else { Ok(()) }
    }
}

const DOWNLOADING: &str = "Downloading";
const ADDING: &str = "Adding tools";

fn jobs() -> &'static Mutex<Vec<Arc<Job>>> {
    static JOBS: OnceLock<Mutex<Vec<Arc<Job>>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// The kits being set up now.
pub fn running() -> Vec<Arc<Job>> {
    jobs().lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|j| j.result().is_none()).cloned().collect()
}

/// Set `kit` up in the background, or join the set-up already going on.
/// Only call this once the user has agreed.
pub fn start(kit: &'static Kit) -> Arc<Job> {
    let mut jobs = jobs().lock().unwrap_or_else(|e| e.into_inner());
    jobs.retain(|j| j.result().is_none());
    if let Some(job) = jobs.iter().find(|j| j.kit == kit) {
        return job.clone();
    }
    let job = Arc::new(Job::new(kit));
    jobs.push(job.clone());
    let worker = job.clone();
    let spawned = std::thread::Builder::new().name(format!("kit-{}", kit.id)).spawn(move || {
        let result = wait_for_c(&worker).and_then(|()| install(&root(), &worker.kit.pieces(), &worker)).and_then(|()| finish(&worker));
        if let Err(e) = &result {
            log::warn!("setting up {}: {e}", worker.kit.name);
        }
        crate::util::forget_tools();
        *worker.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    });
    if let Err(e) = spawned {
        *job.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err(e.to_string()));
    }
    job
}

/// Apple's tools come through Apple's own installer: open it, and go on when
/// it's done. On Linux the window that asked has opened a terminal for it.
fn wait_for_c(job: &Job) -> Result<(), String> {
    if job.kit.c_ready() {
        return Ok(());
    }
    if cfg!(target_os = "macos") {
        crate::util::cmd("/usr/bin/xcode-select").arg("--install").stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| format!("couldn't open Apple's installer: {e}"))?;
    }
    job.stage(if cfg!(target_os = "macos") { "Waiting for Apple's installer" } else { "Waiting for the terminal" });
    while !job.kit.c_ready() {
        job.check()?;
        std::thread::sleep(Duration::from_millis(1000));
    }
    Ok(())
}

/// What a kit needs outside its own folders: jdtls, which the Java debugger
/// installs and completions share.
fn finish(job: &Job) -> Result<(), String> {
    if job.kit.id == "java" && crate::java_debug::launcher().is_none() {
        job.check()?;
        job.stage(ADDING);
        let (log, _keep) = smol::channel::unbounded();
        let done = crate::java_debug::install(&log, &|| job.cancelled());
        job.check()?;
        if let Err(e) = done {
            // Java itself is there: don't keep a program from running.
            *job.note.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        }
    }
    Ok(())
}

/// Held while `root` changes, so two copies of QStar don't install at once.
fn lock(root: &Path, cancel: &AtomicBool) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("couldn't make {}: {e}", root.display()))?;
    let file = std::fs::File::options().create(true).truncate(false).write(true).open(root.join(".lock")).map_err(|e| e.to_string())?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn install(root: &Path, pieces: &[Piece], job: &Job) -> Result<(), String> {
    job.stage("Waiting for another QStar window");
    let _lock = lock(root, &job.cancel)?;
    // What a crash or a power cut left behind. No one else is installing.
    for left in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = left.file_name().to_string_lossy().to_string();
        if [".new-", ".old-", ".get-"].iter().any(|p| name.starts_with(p)) {
            let _ = if left.path().is_dir() { std::fs::remove_dir_all(left.path()) } else { std::fs::remove_file(left.path()) };
        }
    }
    for piece in pieces {
        job.check()?;
        let target = root.join(&piece.folder);
        if ready(&target) {
            continue;
        }
        delete(&target).map_err(|e| format!("couldn't replace {}: {e}", target.display()))?;
        let made = match &piece.make {
            Make::Unpack(files) => unpack(root, &target, files, job),
            Make::Npm => npm(root, &target, job),
            Make::Pip => pip(root, &target, job),
            Make::Go => go(root, &target, job),
        };
        let made = made.and_then(|()| {
            // Last: from here on the folder counts as whole.
            std::fs::write(target.join(READY), "").map_err(|e| e.to_string())
        });
        if let Err(e) = made {
            let _ = delete(&target);
            job.check()?;
            // Without its editor tools a language still runs.
            if matches!(piece.make, Make::Unpack(_)) {
                return Err(e);
            }
            *job.note.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            continue;
        }
        // Virtualenvs made with an older Python link to its folder.
        if piece.folder.starts_with("python-") {
            continue;
        }
        for old in versions(root, &piece.folder).into_iter().filter(|p| *p != target) {
            let _ = delete(&old);
        }
    }
    Ok(())
}

/// Fetch `file` to `to`, keeping it only if its size and checksum match.
fn download(file: &File, to: &Path, job: &Job) -> Result<(), String> {
    job.stage(DOWNLOADING);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        // A lost connection ends it soon; a slow one may take its time.
        .timeout_per_read(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(6 * 3600)))
        .build()
        .into();
    let host = file.url.split('/').nth(2).unwrap_or_default().to_string();
    let mut body = agent.get(&file.url).header("User-Agent", "QStar").call().map_err(|e| format!("Couldn't download from {host}: {e}"))?.into_body().into_reader();
    let long = file.sha256.is_empty();
    let mut sum = ring::digest::Context::new(if long { &ring::digest::SHA512 } else { &ring::digest::SHA256 });
    let mut out = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut buffer = vec![0u8; 128 * 1024];
    let mut got = 0u64;
    loop {
        job.check()?;
        let n = body.read(&mut buffer).map_err(|e| format!("The download from {host} stopped: {e}"))?;
        if n == 0 {
            break;
        }
        got += n as u64;
        if got > file.size {
            return Err(format!("The download from {host} is larger than it should be, so nothing was installed."));
        }
        sum.update(&buffer[..n]);
        out.write_all(&buffer[..n]).map_err(|e| format!("couldn't save the download: {e}"))?;
        job.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    if got < file.size {
        return Err(format!("The download from {host} stopped early. Check your connection and try again."));
    }
    if hex(sum.finish().as_ref()) != if long { file.sha512.as_str() } else { file.sha256.as_str() } {
        return Err(format!("The download from {host} doesn't match its publisher's checksum, so nothing was installed."));
    }
    Ok(())
}

/// A file or folder of the install that goes when it ends, however it ends.
struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = if self.0.is_dir() { std::fs::remove_dir_all(&self.0) } else { std::fs::remove_file(&self.0) };
    }
}

fn unpack(root: &Path, target: &Path, files: &[File], job: &Job) -> Result<(), String> {
    let staging = Temp(root.join(format!(".new-{}", target.file_name().unwrap_or_default().to_string_lossy())));
    let whole = staging.0.join("whole");
    std::fs::create_dir_all(&whole).map_err(|e| e.to_string())?;
    for (i, file) in files.iter().enumerate() {
        // Named by its place, never by the address. bsdtar and Windows' tar
        // tell zip from tar.gz by the contents.
        let archive = Temp(root.join(format!(".get-{i}")));
        download(file, &archive.0, job)?;
        job.stage("Unpacking");
        let into = staging.0.join(format!("archive-{i}"));
        std::fs::create_dir_all(&into).map_err(|e| e.to_string())?;
        extract(&archive.0, &file.url, &into)?;
        let top = only_folder(&into);
        // Rust's archives each hold parts to lay over one another:
        // `rustc-1.0-x/rustc/{bin,lib}`, `cargo-1.0-x/cargo/bin`…
        if top.join("rust-installer-version").is_file() {
            for part in std::fs::read_dir(&top).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().join("manifest.in").is_file()) {
                overlay(&part.path(), &whole).map_err(|e| e.to_string())?;
            }
        } else {
            overlay(&top, &whole).map_err(|e| e.to_string())?;
        }
    }
    job.check()?;
    check_layout(target.file_name().and_then(|n| n.to_str()).and_then(|n| n.rsplit_once('-')).map_or("", |(n, _)| n), &whole)?;
    rename(&whole, target).map_err(|e| format!("couldn't move the tools into place: {e}"))
}

/// See that an unpacked part holds the programs it's for, where [`bin`]
/// looks for them, and that they may be run (PowerShell's archive leaves
/// that to you).
fn check_layout(name: &str, dir: &Path) -> Result<(), String> {
    let bin = bin(name, dir);
    let programs: &[&str] = match name {
        "node" => &["node"],
        "python" => &[if WINDOWS { "python" } else { "python3" }],
        "go" => &["go", "gofmt"],
        "java" => &["java", "javac"],
        "dotnet" => &["dotnet"],
        "rust" => &["rustc", "cargo", "rust-analyzer", "rustfmt"],
        "winlibs" => &["gcc", "g++", "clangd"],
        "powershell" => &["pwsh"],
        "lua-ls" => &["lua-language-server"],
        "csharp-ls" => return csharp_dll(dir).map(drop).ok_or_else(|| "The download doesn't hold the C# language server.".into()),
        _ => return Ok(()),
    };
    for program in programs {
        let path = bin.join(if WINDOWS { format!("{program}.exe") } else { program.to_string() });
        if !path.is_file() {
            return Err(format!("The download doesn't hold {program} where it should."));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).map_err(|e| e.to_string())?.permissions().mode();
            if mode & 0o111 == 0 {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode | 0o755)).map_err(|e| e.to_string())?;
            }
        }
    }
    if name == "winlibs" {
        // Makefiles and people call them by their usual names.
        for (theirs, usual) in [("mingw32-make.exe", "make.exe"), ("gcc.exe", "cc.exe")] {
            if !bin.join(usual).exists() {
                std::fs::copy(bin.join(theirs), bin.join(usual)).map_err(|e| format!("couldn't add {usual}: {e}"))?;
            }
        }
    }
    Ok(())
}

fn extract(archive: &Path, url: &str, into: &Path) -> Result<(), String> {
    if url.ends_with(".nupkg") {
        // A zip, which Linux's tar can't read. `extract` keeps to `into`.
        let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
        return zip::ZipArchive::new(file).and_then(|mut z| z.extract(into)).map_err(|e| format!("couldn't unpack: {e}"));
    }
    let tar = if WINDOWS { "tar" } else { "/usr/bin/tar" };
    let tar = if !WINDOWS && !Path::new(tar).is_file() { "tar" } else { tar };
    let out = crate::util::cmd(tar).arg("-xf").arg(archive).arg("-C").arg(into).stdin(Stdio::null()).output().map_err(|e| format!("couldn't unpack: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("couldn't unpack: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("tar failed"))) }
}

/// Archives usually hold one folder with everything in it.
fn only_folder(dir: &Path) -> PathBuf {
    let mut entries = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    match (entries.next(), entries.next()) {
        (Some(one), None) if one.is_dir() => one,
        _ => dir.to_path_buf(),
    }
}

/// Move what's in `from` into `to`, joining folders both have.
fn overlay(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let there = to.join(e.file_name());
        if there.is_dir() && e.file_type()?.is_dir() { overlay(&e.path(), &there)? } else { rename(&e.path(), &there)? }
    }
    Ok(())
}

/// Run a step of the set-up; its last lines are the error if it fails.
fn run(command: &mut std::process::Command, job: &Job) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().to_string();
    let output = Temp(root_of(command).join(format!(".get-output-{}", std::process::id())));
    let file = std::fs::File::create(&output.0).map_err(|e| e.to_string())?;
    let both = file.try_clone().map_err(|e| e.to_string())?;
    let mut child = command.stdin(Stdio::null()).stdout(file).stderr(both).spawn().map_err(|e| format!("couldn't start {name}: {e}"))?;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if job.check().is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let text = std::fs::read(&output.0).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    log::warn!("{name} failed ({status}):\n{text}");
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no message").trim().chars().take(300).collect::<String>();
    Err(format!("Adding the tools failed: {last}"))
}

fn root_of(command: &std::process::Command) -> PathBuf {
    command.get_current_dir().map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir)
}

/// A command that sees none of the user's npm, pip or Go settings.
fn clean(program: &Path, dir: &Path) -> std::process::Command {
    let mut c = crate::util::cmd(program);
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if ["NPM_", "NODE_", "PIP_", "PYTHON", "VIRTUAL_ENV", "GO", "CGO_"].iter().any(|p| n.starts_with(p)) && !n.ends_with("_PROXY") {
            c.env_remove(&name);
        }
    }
    let mut path = vec![program.parent().unwrap_or(dir).to_path_buf()];
    path.extend(std::env::split_paths(&crate::util::login_path()));
    c.current_dir(dir).env("PATH", std::env::join_paths(path).unwrap_or_default());
    c
}

/// The kit's own runtime in `root`, installed just before its tools.
fn runtime(root: &Path, name: &str, program: &str) -> Result<PathBuf, String> {
    let dir = root.join(folder(name).ok_or("no runtime")?);
    let p = bin(name, &dir).join(if WINDOWS { format!("{program}.exe") } else { program.to_string() });
    if p.is_file() { Ok(p) } else { Err(format!("{program} isn't where it should be.")) }
}

fn npm(root: &Path, target: &Path, job: &Job) -> Result<(), String> {
    job.stage(ADDING);
    let node = runtime(root, "node", "node")?;
    let home = node.parent().and_then(|p| if WINDOWS { Some(p) } else { p.parent() }).ok_or("no Node.js")?;
    let cli = home.join(if WINDOWS { "node_modules/npm/bin/npm-cli.js" } else { "lib/node_modules/npm/bin/npm-cli.js" });
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    std::fs::write(target.join("package.json"), NPM_PACKAGE).map_err(|e| e.to_string())?;
    std::fs::write(target.join("package-lock.json"), NPM_LOCK).map_err(|e| e.to_string())?;
    let cache = Temp(root.join(".new-npm-cache"));
    let mut c = clean(&node, target);
    // `ci` installs exactly the lock file, checking each package's checksum.
    // No package may run code while installing.
    c.arg(cli).args(["ci", "--ignore-scripts", "--no-audit", "--no-fund", "--loglevel=error", "--registry=https://registry.npmjs.org/", "--cache"]).arg(&cache.0);
    // Neither exists. npm stops if they are the same file.
    c.arg("--userconfig").arg(cache.0.join("no-user-config")).arg("--globalconfig").arg(cache.0.join("no-global-config"));
    run(&mut c, job)
}

fn pip(root: &Path, target: &Path, job: &Job) -> Result<(), String> {
    job.stage(ADDING);
    let python = runtime(root, "python", if WINDOWS { "python" } else { "python3" })?;
    // At its final place: an environment can't be moved afterwards.
    run(clean(&python, root).args(["-I", "-m", "venv"]).arg(target), job)?;
    let list = target.join("requirements.txt");
    std::fs::write(&list, PIP).map_err(|e| e.to_string())?;
    let mut c = clean(&crate::project::venv_python(target), target);
    c.args(["-I", "-m", "pip", "--isolated", "install", "--disable-pip-version-check", "--no-cache-dir", "--quiet", "--no-deps", "--require-hashes", "--only-binary", ":all:", "--index-url", "https://pypi.org/simple", "-r"]).arg(&list);
    run(&mut c, job)
}

fn go(root: &Path, target: &Path, job: &Job) -> Result<(), String> {
    job.stage(ADDING);
    let go = runtime(root, "go", "go")?;
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    let work = Temp(root.join(".new-go-work"));
    std::fs::create_dir_all(&work.0).map_err(|e| e.to_string())?;
    for tool in go_tools() {
        // Go checks each module against its public checksum database.
        let mut c = clean(&go, target);
        c.args(["install", &tool])
            .env("GOENV", "off")
            .env("GOBIN", target)
            .env("GOPATH", work.0.join("path"))
            .env("GOCACHE", work.0.join("cache"))
            .env("GOTOOLCHAIN", "local")
            .env("CGO_ENABLED", "0")
            .env("GOFLAGS", "-modcacherw");
        run(&mut c, job)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn everything_pinned_is_safe_to_fetch() {
        let m = manifest();
        for (name, part) in &m.parts {
            for f in part.files.values().flatten() {
                assert!(f.url.starts_with("https://") && f.size > 1000, "{name}: {}", f.url);
                assert!((f.sha256.len() == 64) != (f.sha512.len() == 128), "{name}: {}", f.url);
                assert!([".tar.gz", ".zip", ".nupkg"].iter().any(|e| f.url.ends_with(e)), "{name}: {}", f.url);
            }
        }
        let lock: serde_json::Value = serde_json::from_str(NPM_LOCK).unwrap();
        for (path, p) in lock["packages"].as_object().unwrap().iter().filter(|(path, _)| !path.is_empty()) {
            assert!(p["integrity"].as_str().is_some_and(|i| i.starts_with("sha512-")), "{path}");
            assert!(p["resolved"].as_str().is_some_and(|u| u.starts_with("https://registry.npmjs.org/")), "{path}");
        }
        let package: serde_json::Value = serde_json::from_str(NPM_PACKAGE).unwrap();
        assert_eq!(package["dependencies"], lock["packages"][""]["dependencies"], "npm ci refuses when they differ");
        for line in PIP.lines().filter(|l| l.contains("==")) {
            assert!(line.ends_with('\\'), "no checksum: {line}");
        }
        for tool in go_tools() {
            assert!(tool.split_once('@').is_some_and(|(_, v)| v.starts_with('v')), "{tool}");
        }
    }

    #[test]
    fn languages_and_tools_find_their_kit() {
        assert_eq!(for_language("typescript").unwrap().id, "node");
        assert_eq!(for_language("python").unwrap().id, "python");
        assert_eq!(for_language("markdown"), None);
        assert_eq!(for_tool("cargo").unwrap().id, "rust");
        assert_eq!(for_tool("npx").unwrap().id, "node");
        for kit in all() {
            let folders: Vec<_> = kit.pieces().into_iter().map(|p| p.folder).collect();
            assert!(folders.iter().all(|f| !f.contains([' ', '/', '+']) && f.rsplit_once('-').is_some_and(|(n, v)| !n.is_empty() && !v.contains('-'))), "{folders:?}");
        }
    }

    /// Answers one path with one body, or cuts it off after `stop` bytes.
    fn serve(files: Vec<(&'static str, Vec<u8>, Option<usize>)>) -> (String, Arc<AtomicU64>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicU64::new(0));
        let count = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (files, count) = (files.clone(), count.clone());
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let mut head = Vec::new();
                    let mut byte = [0u8];
                    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                        head.push(byte[0]);
                    }
                    let path = String::from_utf8_lossy(&head).split(' ').nth(1).unwrap_or("").to_string();
                    let Some((_, body, stop)) = files.iter().find(|(p, _, _)| *p == path) else { return };
                    count.fetch_add(1, Ordering::SeqCst);
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    for chunk in body[..stop.unwrap_or(body.len())].chunks(64 * 1024) {
                        if stream.write_all(chunk).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (address, hits)
    }

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("qstar kits {name} {}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A tar.gz of `files`.
        fn archive(&self, files: &[(&str, &str)]) -> Vec<u8> {
            let dir = self.0.join("make");
            let _ = std::fs::remove_dir_all(&dir);
            for (path, text) in files {
                let p = dir.join(path);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            let out = self.0.join("made.tar.gz");
            assert!(crate::util::cmd("tar").arg("-czf").arg(&out).arg("-C").arg(&dir).arg(".").status().unwrap().success());
            std::fs::read(out).unwrap()
        }

        fn tools(&self) -> PathBuf {
            self.0.join("tools")
        }

        fn names(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(self.tools()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n != ".lock").collect();
            v.sort();
            v
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn file(url: String, body: &[u8]) -> File {
        File { url, sha256: hex(ring::digest::digest(&ring::digest::SHA256, body).as_ref()), sha512: String::new(), size: body.len() as u64 }
    }

    fn piece(folder: &str, files: Vec<File>) -> Piece {
        Piece { folder: folder.into(), make: Make::Unpack(files) }
    }

    fn job() -> Job {
        Job::new(&KITS[0])
    }

    #[test]
    fn installs_checks_and_updates() {
        let place = Place::new("good");
        let one = place.archive(&[("tool-1/bin/tool", "one"), ("tool-1/lib/x", "x")]);
        let two = place.archive(&[("tool-2/bin/tool", "two")]);
        let (url, hits) = serve(vec![("/1.tar.gz", one.clone(), None), ("/2.tar.gz", two.clone(), None)]);
        let first = piece("tool-1", vec![file(format!("{url}/1.tar.gz"), &one)]);
        install(&place.tools(), std::slice::from_ref(&first), &job()).unwrap();
        assert_eq!(std::fs::read_to_string(place.tools().join("tool-1/bin/tool")).unwrap(), "one");
        // Already there: nothing is fetched.
        install(&place.tools(), &[first], &job()).unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        // A folder of another tool stays when a new version replaces this one.
        std::fs::create_dir_all(place.tools().join("tool_extra-1")).unwrap();
        install(&place.tools(), &[piece("tool-2", vec![file(format!("{url}/2.tar.gz"), &two)])], &job()).unwrap();
        assert_eq!(place.names(), ["tool-2", "tool_extra-1"]);
        // One left half made is made again.
        std::fs::remove_file(place.tools().join("tool-2").join(READY)).unwrap();
        std::fs::remove_file(place.tools().join("tool-2/bin/tool")).unwrap();
        install(&place.tools(), &[piece("tool-2", vec![file(format!("{url}/2.tar.gz"), &two)])], &job()).unwrap();
        assert!(place.tools().join("tool-2/bin/tool").is_file());
    }

    #[test]
    fn a_wrong_or_cut_off_download_installs_nothing() {
        let place = Place::new("bad");
        let body = place.archive(&[("t/bin/tool", "x")]);
        let (url, _) = serve(vec![("/good.tar.gz", body.clone(), None), ("/cut.tar.gz", body.clone(), Some(body.len() / 2))]);
        let mut wrong = file(format!("{url}/good.tar.gz"), &body);
        wrong.sha256 = "0".repeat(64);
        let mut small = file(format!("{url}/good.tar.gz"), &body);
        small.size -= 1;
        let good = file(format!("{url}/good.tar.gz"), &body);
        for (files, says) in [
            (vec![wrong.clone()], "checksum"),
            (vec![small], "larger"),
            (vec![file(format!("{url}/cut.tar.gz"), &body)], "stopped"),
            (vec![file(format!("{url}/missing.tar.gz"), &body)], "Couldn't download"),
            // The first is fine, the second isn't: still nothing.
            (vec![good, wrong], "checksum"),
        ] {
            let e = install(&place.tools(), &[piece("t-1", files)], &job()).unwrap_err();
            assert!(e.contains(says), "{e}");
            assert!(place.names().is_empty(), "{:?}", place.names());
        }
    }

    #[test]
    fn rust_archives_are_laid_over_each_other() {
        let place = Place::new("rust");
        let a = place.archive(&[("rustc-1/rust-installer-version", "3"), ("rustc-1/rustc/manifest.in", ""), ("rustc-1/rustc/bin/rustc", "r"), ("rustc-1/rustc/lib/a", "a"), ("rustc-1/README", "no")]);
        let b = place.archive(&[("std-1/rust-installer-version", "3"), ("std-1/rust-std/manifest.in", ""), ("std-1/rust-std/lib/b", "b")]);
        let (url, _) = serve(vec![("/a.tar.gz", a.clone(), None), ("/b.tar.gz", b.clone(), None)]);
        install(&place.tools(), &[piece("layers-1", vec![file(format!("{url}/a.tar.gz"), &a), file(format!("{url}/b.tar.gz"), &b)])], &job()).unwrap();
        for f in ["bin/rustc", "lib/a", "lib/b"] {
            assert!(place.tools().join("layers-1").join(f).is_file(), "{f}");
        }
        assert!(!place.tools().join("layers-1/README").exists());
    }

    #[test]
    fn an_archive_without_its_programs_is_refused() {
        let place = Place::new("layout");
        let name = |p: &str| if WINDOWS { format!("{p}.exe") } else { p.to_string() };
        let (go, fmt) = (format!("go/bin/{}", name("go")), format!("go/bin/{}", name("gofmt")));
        let (half, whole) = (place.archive(&[(&go, "x")]), place.archive(&[(&go, "x"), (&fmt, "x")]));
        let (url, _) = serve(vec![("/half.tar.gz", half.clone(), None), ("/whole.tar.gz", whole.clone(), None)]);
        let e = install(&place.tools(), &[piece("go-1", vec![file(format!("{url}/half.tar.gz"), &half)])], &job()).unwrap_err();
        assert!(e.contains("gofmt") && place.names().is_empty(), "{e}");
        install(&place.tools(), &[piece("go-1", vec![file(format!("{url}/whole.tar.gz"), &whole)])], &job()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(place.tools().join("go-1/bin/go")).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "made runnable");
        }
    }

    #[test]
    fn an_older_version_works_until_the_new_one_is_there() {
        let place = Place::new("older");
        let whole = |folder: &str| {
            std::fs::create_dir_all(place.tools().join(folder)).unwrap();
            std::fs::write(place.tools().join(folder).join(READY), "").unwrap();
        };
        assert_eq!(newest(&place.tools(), "go-3"), None);
        std::fs::create_dir_all(place.tools().join("go-2")).unwrap();
        whole("go_tools-2");
        assert_eq!(newest(&place.tools(), "go-3"), None, "not finished, and another tool's");
        whole("go-1");
        assert_eq!(newest(&place.tools(), "go-3"), Some(place.tools().join("go-1")));
        whole("go-3");
        assert_eq!(newest(&place.tools(), "go-3"), Some(place.tools().join("go-3")));
    }

    #[test]
    fn editor_tools_that_fail_dont_stop_the_language() {
        let place = Place::new("extras");
        let body = place.archive(&[("t/bin/tool", "x")]);
        let (url, _) = serve(vec![("/t.tar.gz", body.clone(), None)]);
        // There's no Python here, so its tools can't be added.
        let extra = Piece { folder: "python_tools-1".into(), make: Make::Pip };
        let job = job();
        install(&place.tools(), &[extra, piece("t-1", vec![file(format!("{url}/t.tar.gz"), &body)])], &job).unwrap();
        assert!(job.note().is_some());
        assert_eq!(place.names(), ["t-1"]);
    }

    #[test]
    fn two_windows_install_once_and_cancel_leaves_nothing() {
        let place = Place::new("two");
        let body = place.archive(&[("t/bin/tool", "x")]);
        let (url, hits) = serve(vec![("/t.tar.gz", body.clone(), None)]);
        let want = piece("t-1", vec![file(format!("{url}/t.tar.gz"), &body)]);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| install(&place.tools(), std::slice::from_ref(&want), &job()).unwrap());
            }
        });
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let cancelled = job();
        cancelled.cancel();
        let e = install(&place.tools(), &[piece("u-1", vec![file(format!("{url}/t.tar.gz"), &body)])], &cancelled).unwrap_err();
        assert_eq!(e, CANCELLED);
        // Waiting for the other window can be cancelled too.
        let _held = lock(&place.tools(), &AtomicBool::new(false)).unwrap();
        assert_eq!(lock(&place.tools(), &AtomicBool::new(true)).unwrap_err(), CANCELLED);
        assert_eq!(place.names(), ["t-1"]);
    }

    #[test]
    fn a_failed_step_says_why() {
        if WINDOWS {
            return;
        }
        let place = Place::new("step");
        let mut c = crate::util::cmd("/bin/sh");
        c.args(["-c", "echo first; echo 'the reason' >&2; exit 3"]).current_dir(&place.0);
        let e = run(&mut c, &job()).unwrap_err();
        assert!(e.ends_with("the reason"), "{e}");
        let stop = job();
        stop.cancel();
        let mut c = crate::util::cmd("/bin/sh");
        c.args(["-c", "sleep 30"]).current_dir(&place.0);
        let started = std::time::Instant::now();
        assert_eq!(run(&mut c, &stop).unwrap_err(), CANCELLED);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
