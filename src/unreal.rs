//! Unreal Engine C++ projects: finding the engine a `.uproject` belongs to,
//! the UnrealBuildTool lines QStar runs (build, clean, project files, the
//! clang compile database), the editor to launch, reading compiler problems
//! back out of the build log, and the Unreal processes a debugger can attach
//! to. The window side is `workspace_unreal.rs`.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use crate::runner::Shell;

/// Where QStar keeps its Unreal files inside a project: under
/// `Intermediate/`, which Unreal itself regenerates and projects ignore.
pub const QSTAR_DIR: [&str; 2] = ["Intermediate", "QStar"];

// ------------------------------------------------------------- project

#[derive(Clone, Debug, PartialEq)]
pub enum TargetKind {
    Editor,
    Game,
    Client,
    Server,
    Program,
}

/// A build target from `Source/<Name>.Target.cs`.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub kind: TargetKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub uproject: PathBuf,
    pub dir: PathBuf,
    /// The `.uproject`'s file name without the extension.
    pub name: String,
    /// `EngineAssociation`: a version ("5.8"), a source build's id, a path,
    /// or empty.
    pub association: String,
    /// C++ modules from the `.uproject`.
    pub modules: Vec<String>,
    pub targets: Vec<Target>,
}

impl Project {
    /// Whether the project has C++ to build (Blueprint-only projects don't).
    pub fn has_code(&self) -> bool {
        !self.targets.is_empty()
    }

    pub fn editor_target(&self) -> Option<&Target> {
        self.targets.iter().find(|t| t.kind == TargetKind::Editor)
    }

    pub fn game_target(&self) -> Option<&Target> {
        self.targets.iter().find(|t| t.kind == TargetKind::Game)
    }

    pub fn qstar_dir(&self) -> PathBuf {
        QSTAR_DIR.iter().fold(self.dir.clone(), |p, part| p.join(part))
    }

    /// Where the compile database goes (clangd is pointed at this folder).
    pub fn database_dir(&self) -> PathBuf {
        self.qstar_dir()
    }

    /// The database clangd reads: QStar's copy of UnrealBuildTool's, with
    /// every file's flags written out (see [`convert_database`]).
    pub fn database(&self) -> PathBuf {
        self.database_dir().join("compile_commands.json")
    }

    /// The database as UnrealBuildTool writes it. Its entries point at
    /// response files that the next build rewrites (for its precompiled
    /// header) and a Clean deletes, so clangd never reads this one.
    pub fn ubt_database(&self) -> PathBuf {
        self.qstar_dir().join("UBT").join("compile_commands.json")
    }

    /// UnrealBuildTool's log for the runs QStar starts; problems are read
    /// from it.
    pub fn build_log(&self) -> PathBuf {
        self.qstar_dir().join("Build.log")
    }
}

/// The `.uproject` directly in `root`, if there is one (the first by name
/// when there are several).
pub fn find_uproject(root: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("uproject")) && p.is_file())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// `EngineAssociation` and the module names from a `.uproject`'s text.
pub fn parse_uproject(text: &str) -> Option<(String, Vec<String>)> {
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let association = json.get("EngineAssociation").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let modules = json
        .get("Modules")
        .and_then(|m| m.as_array())
        .map(|m| m.iter().filter_map(|m| m.get("Name").and_then(|n| n.as_str())).map(str::to_string).collect())
        .unwrap_or_default();
    Some((association, modules))
}

/// The kind a `*.Target.cs` declares (`Type = TargetType.Editor;`).
pub fn target_kind(text: &str) -> TargetKind {
    for (word, kind) in [
        ("TargetType.Editor", TargetKind::Editor),
        ("TargetType.Client", TargetKind::Client),
        ("TargetType.Server", TargetKind::Server),
        ("TargetType.Program", TargetKind::Program),
        ("TargetType.Game", TargetKind::Game),
    ] {
        if text.contains(word) {
            return kind;
        }
    }
    TargetKind::Game
}

/// The targets in a project's `Source` folder, editor first.
pub fn scan_targets(source: &Path) -> Vec<Target> {
    let Ok(entries) = std::fs::read_dir(source) else { return Vec::new() };
    let mut targets: Vec<Target> = entries
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().to_string();
            let name = file.strip_suffix(".Target.cs")?.to_string();
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            Some(Target { name, kind: target_kind(&text) })
        })
        .collect();
    targets.sort_by_key(|t| (t.kind != TargetKind::Editor, t.kind != TargetKind::Game, t.name.clone()));
    targets
}

/// The Unreal project open at `root`, if it is one.
pub fn load(root: &Path) -> Option<Project> {
    let uproject = find_uproject(root)?;
    let text = std::fs::read_to_string(&uproject).ok()?;
    let (association, modules) = parse_uproject(&text)?;
    let name = uproject.file_stem()?.to_string_lossy().to_string();
    let dir = uproject.parent()?.to_path_buf();
    let targets = scan_targets(&dir.join("Source"));
    Some(Project { uproject, dir, name, association, modules, targets })
}

// -------------------------------------------------------------- engine

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Host {
    Mac,
    Win64,
    Linux,
}

impl Host {
    pub const THIS: Host = if cfg!(windows) {
        Host::Win64
    } else if cfg!(target_os = "macos") {
        Host::Mac
    } else {
        Host::Linux
    };

    /// The platform name UnrealBuildTool takes.
    pub fn ubt_name(self) -> &'static str {
        match self {
            Host::Mac => "Mac",
            Host::Win64 => "Win64",
            Host::Linux => "Linux",
        }
    }
}

/// An engine install: `root` holds the `Engine` folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Engine {
    pub root: PathBuf,
    /// "5.8.4", from `Engine/Build/Build.version`.
    pub version: Option<String>,
}

impl Engine {
    pub fn at(root: &Path) -> Option<Engine> {
        is_engine(root).then(|| Engine { root: root.to_path_buf(), version: read_version(root) })
    }

    /// "Unreal Engine 5.8.4" (or the folder when the version is unknown).
    pub fn label(&self) -> String {
        match &self.version {
            Some(v) => format!("Unreal Engine {v}"),
            None => format!("Unreal Engine at {}", self.root.display()),
        }
    }

    /// `Build.sh` / `Build.bat`, which runs UnrealBuildTool with the
    /// engine's own .NET.
    pub fn build_script(&self, host: Host) -> PathBuf {
        let files = self.root.join("Engine").join("Build").join("BatchFiles");
        match host {
            Host::Mac => files.join("Mac").join("Build.sh"),
            Host::Win64 => files.join("Build.bat"),
            Host::Linux => files.join("Linux").join("Build.sh"),
        }
    }

    /// The editor executable itself (on the Mac, inside the app bundle: the
    /// `Binaries/Mac/UnrealEditor` next to it is a launcher stub).
    pub fn editor(&self, host: Host) -> PathBuf {
        let bin = self.root.join("Engine").join("Binaries");
        match host {
            Host::Mac => bin.join("Mac").join("UnrealEditor.app").join("Contents").join("MacOS").join("UnrealEditor"),
            Host::Win64 => bin.join("Win64").join("UnrealEditor.exe"),
            Host::Linux => bin.join("Linux").join("UnrealEditor"),
        }
    }

    /// Unreal's LLDB data formatters (FString, TArray, …), when shipped.
    pub fn lldb_formatters(&self) -> Option<PathBuf> {
        let p = self.root.join("Engine").join("Extras").join("LLDBDataFormatters").join("UEDataFormatters_2ByteChars.py");
        p.is_file().then_some(p)
    }
}

fn is_engine(root: &Path) -> bool {
    root.join("Engine").join("Build").join("Build.version").is_file()
}

/// "5.8.4" from `Engine/Build/Build.version`.
pub fn read_version(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("Engine").join("Build").join("Build.version")).ok()?;
    let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let n = |k: &str| json.get(k).and_then(|v| v.as_u64());
    Some(format!("{}.{}.{}", n("MajorVersion")?, n("MinorVersion")?, n("PatchVersion").unwrap_or(0)))
}

/// Where engines are registered and installed on this computer. Tests make
/// their own.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Epic Games Launcher's `LauncherInstalled.dat`.
    pub launcher_dat: Option<PathBuf>,
    /// Source builds: macOS/Linux `Install.ini`.
    pub install_ini: Option<PathBuf>,
    /// Source builds from the Windows registry, as `(id, folder)`.
    pub registry_builds: Vec<(String, PathBuf)>,
    /// Folders the launcher installs `UE_<version>` into.
    pub install_dirs: Vec<PathBuf>,
}

impl Places {
    pub fn system() -> Places {
        let home = dirs::home_dir();
        let mut p = Places::default();
        if cfg!(windows) {
            let program_data = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
            p.launcher_dat = Some(program_data.join("Epic").join("UnrealEngineLauncher").join("LauncherInstalled.dat"));
            p.registry_builds = registry_builds();
            let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
            p.install_dirs.push(program_files.join("Epic Games"));
        } else if cfg!(target_os = "macos") {
            if let Some(home) = &home {
                let epic = home.join("Library").join("Application Support").join("Epic");
                p.launcher_dat = Some(epic.join("UnrealEngineLauncher").join("LauncherInstalled.dat"));
                p.install_ini = Some(epic.join("UnrealEngine").join("Install.ini"));
            }
            p.install_dirs.push(PathBuf::from("/Users/Shared/Epic Games"));
        } else if let Some(home) = &home {
            p.install_ini = Some(home.join(".config").join("Epic").join("UnrealEngine").join("Install.ini"));
        }
        p
    }
}

/// `(app name, folder)` pairs from `LauncherInstalled.dat`.
pub fn parse_launcher_dat(text: &str) -> Vec<(String, PathBuf)> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return Vec::new() };
    json.get("InstallationList")
        .and_then(|l| l.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|e| {
                    let name = e.get("AppName").and_then(|v| v.as_str())?;
                    let dir = e.get("InstallLocation").and_then(|v| v.as_str())?;
                    Some((name.to_string(), PathBuf::from(dir)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `(id, folder)` pairs from the `[Installations]` section of `Install.ini`.
pub fn parse_install_ini(text: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[Installations]");
        } else if in_section {
            if let Some((id, dir)) = line.split_once('=') {
                if !id.trim().is_empty() && !dir.trim().is_empty() {
                    out.push((id.trim().to_string(), PathBuf::from(dir.trim())));
                }
            }
        }
    }
    out
}

/// `(id, folder)` pairs from `reg query "HKCU\Software\Epic Games\Unreal Engine\Builds"`.
pub fn parse_reg_query(text: &str) -> Vec<(String, PathBuf)> {
    text.lines()
        .filter_map(|line| {
            let (id, dir) = line.trim().split_once("REG_SZ")?;
            let (id, dir) = (id.trim(), dir.trim());
            (!id.is_empty() && !dir.is_empty()).then(|| (id.to_string(), PathBuf::from(dir)))
        })
        .collect()
}

fn registry_builds() -> Vec<(String, PathBuf)> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut cmd = std::process::Command::new("reg");
    cmd.args(["query", r"HKCU\Software\Epic Games\Unreal Engine\Builds"]);
    no_window(&mut cmd);
    cmd.output().ok().map(|o| parse_reg_query(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

#[allow(unused_variables)]
fn no_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// An id from `Install.ini` or the registry, for comparing: no braces, any case.
fn normalize_id(id: &str) -> String {
    id.trim().trim_start_matches('{').trim_end_matches('}').to_ascii_lowercase()
}

/// "5.8" from "UE_5.8".
fn launcher_version(app_or_dir: &str) -> Option<&str> {
    app_or_dir.strip_prefix("UE_").filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
}

/// Every engine found, by the ids projects name it with: launcher installs
/// and engines in the install folders by version, registered builds by id.
/// One folder can be under several ids (the launcher's 5.8 is often also
/// registered by id); see [`distinct`].
pub fn installed(places: &Places) -> Vec<(String, Engine)> {
    let mut out: Vec<(String, Engine)> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |id: String, dir: &Path, out: &mut Vec<(String, Engine)>| {
        if let Some(e) = Engine::at(dir) {
            if seen.insert((normalize_id(&id), e.root.clone())) {
                out.push((id, e));
            }
        }
    };
    if let Some(text) = places.launcher_dat.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
        for (app, dir) in parse_launcher_dat(&text) {
            if let Some(v) = launcher_version(&app) {
                add(v.to_string(), &dir, &mut out);
            }
        }
    }
    for base in &places.install_dirs {
        let Ok(entries) = std::fs::read_dir(base) else { continue };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if let Some(v) = launcher_version(&name) {
                add(v.to_string(), &dir, &mut out);
            }
        }
    }
    let mut builds = places.registry_builds.clone();
    if let Some(text) = places.install_ini.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
        builds.extend(parse_install_ini(&text));
    }
    for (id, dir) in builds {
        add(id, &dir, &mut out);
    }
    out
}

/// Each engine once.
pub fn distinct(all: &[(String, Engine)]) -> Vec<Engine> {
    let mut seen = HashSet::new();
    all.iter().filter(|(_, e)| seen.insert(e.root.clone())).map(|(_, e)| e.clone()).collect()
}

/// Why no single engine was found.
#[derive(Clone, Debug, PartialEq)]
pub enum EngineError {
    /// Nothing matches the association.
    NotFound(String),
    /// The project names no engine and several are installed: ask.
    Choose(Vec<Engine>),
}

impl EngineError {
    pub fn message(&self) -> String {
        match self {
            EngineError::NotFound(m) => m.clone(),
            EngineError::Choose(_) => "This project doesn't name its engine version, and more than one engine is installed.".into(),
        }
    }
}

/// Whether `s` is an engine version ("5.8", "5.8.4").
fn is_version(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// The engine a project with `association` uses. Follows Unreal's rules: a
/// version is a launcher install, anything else a registered source build
/// (or a folder relative to the project); with no association, the engine
/// the project sits inside, else the only one installed.
pub fn find_engine(association: &str, project_dir: &Path, places: &Places) -> Result<Engine, EngineError> {
    let all = installed(places);
    if association.is_empty() {
        for dir in project_dir.ancestors().skip(1) {
            if let Some(e) = Engine::at(dir) {
                return Ok(e);
            }
        }
        let mut engines = distinct(&all);
        return match engines.len() {
            0 => Err(EngineError::NotFound("No Unreal Engine is installed (looked for the Epic Games Launcher's installs and registered source builds).".into())),
            1 => Ok(engines.remove(0)),
            _ => {
                engines.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
                Err(EngineError::Choose(engines))
            }
        };
    }
    if is_version(association) {
        let want: Vec<&str> = association.split('.').collect();
        let matches = |e: &Engine| {
            e.version.as_deref().is_some_and(|v| {
                let have: Vec<&str> = v.split('.').collect();
                have.len() >= want.len() && have[..want.len()] == want[..]
            })
        };
        // The launcher's own record first, then any install of that version.
        if let Some((_, e)) = all.iter().find(|(id, _)| id == association) {
            return Ok(e.clone());
        }
        if let Some((_, e)) = all.iter().find(|(_, e)| matches(e)) {
            return Ok(e.clone());
        }
        return Err(EngineError::NotFound(format!("Unreal Engine {association} isn't installed. Install it from the Epic Games Launcher.")));
    }
    let id = normalize_id(association);
    if let Some((_, e)) = all.iter().find(|(i, _)| normalize_id(i) == id) {
        return Ok(e.clone());
    }
    let dir = project_dir.join(association);
    if let Some(e) = Engine::at(&dir) {
        return Ok(e);
    }
    Err(EngineError::NotFound(format!("The engine build this project uses ({association}) isn't registered on this computer.")))
}

fn version_key(e: &Engine) -> Vec<u64> {
    e.version.as_deref().unwrap_or("").split('.').filter_map(|p| p.parse().ok()).collect()
}

// ------------------------------------------------------------ commands

/// A program and its arguments; [`Command::line`] makes the terminal line.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Command {
    pub fn line(&self, shell: Shell) -> String {
        shell.program(&self.program.to_string_lossy(), &self.args)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Build,
    Clean,
}

fn project_arg(project: &Project) -> String {
    format!("-project={}", project.uproject.to_string_lossy())
}

fn log_arg(project: &Project) -> String {
    format!("-Log={}", project.build_log().to_string_lossy())
}

/// Build or clean `target` (Development) with UnrealBuildTool.
pub fn ubt(engine: &Engine, project: &Project, target: &str, action: Action, host: Host) -> Command {
    let mut args = vec![target.to_string(), host.ubt_name().to_string(), "Development".to_string(), project_arg(project)];
    if action == Action::Clean {
        args.push("-Clean".into());
    }
    args.extend(["-WaitMutex".to_string(), log_arg(project)]);
    Command { program: engine.build_script(host), args }
}

/// Generate Xcode / Visual Studio project files for the project.
pub fn project_files(engine: &Engine, project: &Project, host: Host) -> Command {
    Command {
        program: engine.build_script(host),
        args: vec!["-ProjectFiles".into(), project_arg(project), "-Game".into(), "-Progress".into(), "-WaitMutex".into(), log_arg(project)],
    }
}

/// Write `compile_commands.json` for the editor target into the project's
/// QStar folder. Runs Unreal's code generators (UHT) first, so the
/// `.generated.h` headers exist even before the first build.
pub fn clang_database(engine: &Engine, project: &Project, target: &str, host: Host) -> Command {
    Command {
        program: engine.build_script(host),
        args: vec![
            "-Mode=GenerateClangDatabase".into(),
            project_arg(project),
            target.to_string(),
            host.ubt_name().to_string(),
            "Development".into(),
            format!("-OutputDir={}", project.ubt_database().parent().unwrap_or(&project.qstar_dir()).to_string_lossy()),
            "-WaitMutex".into(),
            log_arg(project),
        ],
    }
}

/// Split a response file or command line into arguments: whitespace
/// separates them, double quotes group (and may start mid-argument, as in
/// `-I"Some Dir"`). Backslashes are kept: they are Windows separators here.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// One database entry's compiler arguments with its `@response` files read
/// in, minus what only the build needs (outputs, dependency files, the
/// precompiled header, which clangd's own clang can't read). `None` when a
/// response file is gone.
pub fn expand_args(args: &[String], directory: &Path, read: &dyn Fn(&Path) -> Option<String>) -> Option<Vec<String>> {
    let mut all = Vec::new();
    for a in args {
        match a.strip_prefix('@') {
            Some(rsp) => all.extend(split_args(&read(&directory.join(rsp))?)),
            None => all.push(a.clone()),
        }
    }
    let mut out = Vec::with_capacity(all.len());
    let mut it = all.into_iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "-MF" | "-MT" | "-MQ" | "-include-pch" => {
                it.next();
            }
            "-Xclang" if it.peek().is_some_and(|n| n.contains("pch")) => {
                it.next();
            }
            "-MD" | "-MMD" | "-fpch-validate-input-files-content" => {}
            _ if a.starts_with("-MF") || a.starts_with("/Fo") || a.starts_with("/Fp") || a.starts_with("/Yu") => {}
            _ => out.push(a),
        }
    }
    Some(out)
}

/// Write the database clangd reads from UnrealBuildTool's: each entry's
/// flags inline, and the forced-include headers that live in the build's
/// own folders (`Definitions.h`, which a Clean deletes) copied next to it.
/// Returns how many files it covers.
pub fn convert_database(project: &Project) -> std::io::Result<usize> {
    use serde_json::{Value, json};
    let bad = |e: String| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
    let text = std::fs::read_to_string(project.ubt_database())?;
    let entries: Vec<Value> = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    let build = project.dir.join("Intermediate").join("Build");
    let includes = project.qstar_dir().join("Include");
    let mut copies: std::collections::HashMap<String, String> = Default::default();
    let _ = std::fs::remove_dir_all(&includes);
    let mut out = Vec::with_capacity(entries.len());
    for e in &entries {
        let (Some(file), Some(directory)) = (e.get("file").and_then(Value::as_str), e.get("directory").and_then(Value::as_str)) else {
            continue;
        };
        let args: Vec<String> = match (e.get("arguments").and_then(Value::as_array), e.get("command").and_then(Value::as_str)) {
            (Some(a), _) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
            (None, Some(c)) => split_args(c),
            _ => continue,
        };
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let Some(mut args) = expand_args(&args, Path::new(directory), &read) else {
            // The build already removed this file's flags: keep it as UBT
            // wrote it.
            out.push(e.clone());
            continue;
        };
        for i in 0..args.len() {
            // `-include <path>`, `/FI <path>`, or joined: `/FI<path>`.
            let (prefix, path) = match ["-include", "/FI"].iter().find(|p| args[i].starts_with(**p)) {
                Some(p) if args[i].len() > p.len() => (*p, args[i][p.len()..].to_string()),
                _ if i > 0 && (args[i - 1] == "-include" || args[i - 1] == "/FI") => ("", args[i].clone()),
                _ => continue,
            };
            if !Path::new(&path).starts_with(&build) {
                continue;
            }
            let to = match copies.get(&path) {
                Some(to) => to.clone(),
                None => {
                    let src = Path::new(&path);
                    let module = src.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let to = includes.join(format!("{}.{module}.{name}", copies.len()));
                    std::fs::create_dir_all(&includes)?;
                    // Already gone (a Clean ran first): leave the path.
                    let to = if std::fs::copy(src, &to).is_ok() { to.to_string_lossy().to_string() } else { path.clone() };
                    copies.insert(path, to.clone());
                    to
                }
            };
            args[i] = format!("{prefix}{to}");
        }
        out.push(json!({"directory": directory, "file": file, "arguments": args}));
    }
    let count = out.len();
    let dest = project.database();
    let tmp = dest.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Array(out)).map_err(|e| bad(e.to_string()))?)?;
    std::fs::rename(&tmp, &dest)?;
    Ok(count)
}

/// Open the project in the Unreal Editor.
pub fn launch_editor(engine: &Engine, project: &Project, host: Host) -> Command {
    Command { program: engine.editor(host), args: vec![project.uproject.to_string_lossy().to_string()] }
}

/// Run Task entries: `(label, terminal line)` for building and cleaning
/// each target, project files, and the editor.
pub fn tasks(engine: &Engine, project: &Project, host: Host, shell: Shell) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in project.targets.iter().filter(|t| t.kind != TargetKind::Program) {
        out.push((format!("Unreal: Build {}", t.name), ubt(engine, project, &t.name, Action::Build, host).line(shell)));
    }
    for t in project.targets.iter().filter(|t| t.kind != TargetKind::Program) {
        out.push((format!("Unreal: Clean {}", t.name), ubt(engine, project, &t.name, Action::Clean, host).line(shell)));
    }
    if project.has_code() {
        out.push(("Unreal: Generate Project Files".into(), project_files(engine, project, host).line(shell)));
    }
    out.push(("Unreal: Launch Editor".into(), launch_editor(engine, project, host).line(shell)));
    out
}

/// clangd's flags for an Unreal project: the compile database QStar wrote,
/// an index built in the background (the engine headers are huge, and it
/// is kept on disk under `.cache` next to the database), and no automatic
/// `#include`s (Unreal has its own include rules).
pub fn clangd_args(project: &Project) -> Vec<String> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    vec![
        format!("--compile-commands-dir={}", project.database_dir().to_string_lossy()),
        "--background-index".into(),
        format!("-j={}", (threads / 2).max(2)),
        "--header-insertion=never".into(),
        "--completion-style=detailed".into(),
        "--limit-results=200".into(),
    ]
}

// ------------------------------------------------------------ problems

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Severity {
    Error,
    Warning,
}

/// An error or warning from the build output.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub path: PathBuf,
    /// 1-based; 0 when the tool didn't say.
    pub line: u32,
    pub column: u32,
    pub severity: Severity,
    pub message: String,
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `error` / `warning` (any case, `fatal error` too) at the start of `rest`,
/// with the message after the next `:`.
fn severity_and_message(rest: &str) -> Option<(Severity, String)> {
    let lower = rest.to_ascii_lowercase();
    let (severity, word) = if lower.starts_with("fatal error") {
        (Severity::Error, "fatal error".len())
    } else if lower.starts_with("error") {
        (Severity::Error, "error".len())
    } else if lower.starts_with("warning") {
        (Severity::Warning, "warning".len())
    } else {
        return None;
    };
    // MSVC puts a code between: "error C2065: …".
    let after = &rest[word..];
    let colon = after.find(':')?;
    let code = after[..colon].trim();
    if !code.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let message = after[colon + 1..].trim().to_string();
    (!message.is_empty()).then_some((severity, message))
}

/// One problem from a line of build output:
/// - clang: `/path/File.cpp:12:5: error: …`
/// - MSVC and Unreal's header tool: `C:\path\File.h(12): error C2065: …`,
///   `/path/File.h(12): Error: …`, `File.cpp(12,5): warning: …`
pub fn parse_problem(line: &str) -> Option<Problem> {
    let line = strip_ansi(line);
    let line = line.trim();
    // MSVC / UHT style.
    if let Some(close) = line.find("): ") {
        if let Some(open) = line[..close].rfind('(') {
            let place = &line[open + 1..close];
            let mut nums = place.split(',').map(|n| n.trim().parse::<u32>());
            if let Some(Ok(l)) = nums.next() {
                let col = match nums.next() {
                    Some(Ok(c)) => c,
                    Some(Err(_)) => return None,
                    None => 0,
                };
                if let Some((severity, message)) = severity_and_message(&line[close + 3..]) {
                    let path = line[..open].trim();
                    if !path.is_empty() {
                        return Some(Problem { path: PathBuf::from(path), line: l, column: col, severity, message });
                    }
                }
            }
        }
    }
    // clang / gcc style: find ": error" etc. and read path:line[:col] before it.
    for marker in [": fatal error:", ": error:", ": warning:", ": Error:", ": Warning:"] {
        let Some(at) = line.find(marker) else { continue };
        let (severity, message) = severity_and_message(&line[at + 2..])?;
        let place = &line[..at];
        let mut parts = place.rsplitn(3, ':');
        let last = parts.next()?;
        let mid = parts.next()?;
        let (path, l, col) = match (mid.parse::<u32>(), last.parse::<u32>(), parts.next()) {
            (Ok(l), Ok(c), Some(path)) => (path, l, c),
            (Err(_), Ok(l), _) => (&place[..place.len() - last.len() - 1], l, 0),
            _ => return None,
        };
        if path.is_empty() {
            return None;
        }
        return Some(Problem { path: PathBuf::from(path), line: l, column: col, severity, message });
    }
    None
}

/// The part of a build log written by the latest UnrealBuildTool run: from
/// its last `Log started at` line (builds and project files write one), or
/// else its last `Setting temp directory` line (the first a Clean writes).
/// `None` when there's neither (a fragment an earlier run flushed after the
/// log was cleared, say), unless the log was too long to read whole.
pub fn current_run(text: &str, whole: bool) -> Option<&str> {
    match text.rfind("Log started at").or_else(|| text.rfind("Setting temp directory to")) {
        Some(at) => Some(&text[text[..at].rfind('\n').map_or(0, |n| n + 1)..]),
        None if !whole => Some(text),
        None => None,
    }
}

/// Every problem in a build log, each once, and how the build ended
/// (`Some(true)` for "Result: Succeeded"; `None` while still running).
pub fn parse_log(text: &str) -> (Vec<Problem>, Option<bool>) {
    let mut seen = HashSet::new();
    let mut problems = Vec::new();
    let mut result = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(r) = trimmed.strip_prefix("Result: ") {
            result = Some(r.starts_with("Succeeded"));
        } else if trimmed.starts_with("BUILD SUCCESSFUL") {
            result = Some(true);
        }
        if let Some(p) = parse_problem(line) {
            if seen.insert((p.path.clone(), p.line, p.column, p.message.clone())) {
                problems.push(p);
            }
        }
    }
    (problems, result)
}

// ----------------------------------------------------------- processes

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: u32,
    /// The executable's file name.
    pub name: String,
    /// Its command line (or the executable path, when that's all there is).
    pub command: String,
}

/// `ps -axww -o pid=,comm=` and `-o pid=,args=` output, joined by pid.
pub fn parse_ps(comm: &str, args: &str) -> Vec<Process> {
    let split = |line: &str| {
        let line = line.trim_start();
        let end = line.find(char::is_whitespace)?;
        Some((line[..end].parse::<u32>().ok()?, line[end..].trim().to_string()))
    };
    let args: std::collections::HashMap<u32, String> = args.lines().filter_map(split).collect();
    comm.lines()
        .filter_map(split)
        .map(|(pid, exe)| {
            let name = Path::new(&exe).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| exe.clone());
            Process { pid, name, command: args.get(&pid).cloned().unwrap_or(exe) }
        })
        .collect()
}

/// `tasklist /fo csv /nh` output.
pub fn parse_tasklist(text: &str) -> Vec<Process> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.trim().trim_matches('"').split("\",\"").collect();
            let name = fields.first()?.to_string();
            let pid = fields.get(1)?.parse().ok()?;
            Some(Process { pid, command: name.clone(), name })
        })
        .collect()
}

/// The processes running now.
pub fn processes() -> Vec<Process> {
    let run = |args: &[&str], program: &str| {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args);
        no_window(&mut cmd);
        cmd.output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default()
    };
    if cfg!(windows) {
        parse_tasklist(&run(&["/fo", "csv", "/nh"], "tasklist"))
    } else {
        parse_ps(&run(&["-axww", "-o", "pid=,comm="], "ps"), &run(&["-axww", "-o", "pid=,args="], "ps"))
    }
}

/// The Unreal editors and games among `all`, for attaching a debugger: the
/// editor, and the project's own game builds (`QGame`, `QGame-Mac-Shipping`,
/// `UnrealGame`), not Unreal's helper processes.
pub fn unreal_processes(all: &[Process], project: Option<&str>) -> Vec<Process> {
    const HELPERS: [&str; 9] = [
        "ShaderCompileWorker",
        "UnrealEditorServices",
        "CrashReportClient",
        "UnrealCEFSubProcess",
        "EpicWebHelper",
        "UnrealTraceServer",
        "UnrealBuildAccelerator",
        "zenserver",
        "LiveCodingConsole",
    ];
    let mut out: Vec<Process> = all
        .iter()
        .filter(|p| {
            let name = p.name.strip_suffix(".exe").unwrap_or(&p.name);
            if HELPERS.iter().any(|h| name.starts_with(h)) {
                return false;
            }
            let ours = project.is_some_and(|n| name == n || name.starts_with(&format!("{n}-")));
            ours || name.starts_with("UnrealEditor") || name.starts_with("UnrealGame")
        })
        .cloned()
        .collect();
    // Editors with this project open first.
    out.sort_by_key(|p| (!project.is_some_and(|n| p.command.contains(&format!("{n}.uproject"))), p.pid));
    out
}

/// A small Unreal C++ project (an actor, and a game module whose ticker
/// calls `ASpinner::Heartbeat` twice a second), for the self-test and the
/// tests that use a real engine.
pub mod sample {
    use std::path::Path;

    pub const SPINNER_H: &str = r#"#pragma once

#include "CoreMinimal.h"
#include "GameFramework/Actor.h"
#include "Spinner.generated.h"

UCLASS()
class QGAME_API ASpinner : public AActor
{
	GENERATED_BODY()

public:
	ASpinner();

	virtual void Tick(float DeltaSeconds) override;

	/** Called by the game module's ticker. */
	static bool Heartbeat(float DeltaTime);

	static int32 Beats;

	UPROPERTY(EditAnywhere, BlueprintReadWrite, Category = "Spin")
	float DegreesPerSecond = 90.f;

	UPROPERTY(VisibleAnywhere, Category = "Spin")
	int32 Ticks = 0;
};
"#;

    pub const SPINNER_CPP: &str = r#"#include "Spinner.h"

int32 ASpinner::Beats = 0;

ASpinner::ASpinner()
{
	PrimaryActorTick.bCanEverTick = true;
}

void ASpinner::Tick(float DeltaSeconds)
{
	Super::Tick(DeltaSeconds);
	Ticks++;
	AddActorLocalRotation(FRotator(0.f, DegreesPerSecond * DeltaSeconds, 0.f));
}

bool ASpinner::Heartbeat(float DeltaTime)
{
	Beats++; // heartbeat
	return true;
}
"#;

    pub const MODULE_CPP: &str = r#"#include "Modules/ModuleManager.h"
#include "Containers/Ticker.h"
#include "Spinner.h"

class FQGameModule : public FDefaultGameModuleImpl
{
	FTSTicker::FDelegateHandle Beat;

	virtual void StartupModule() override
	{
		Beat = FTSTicker::GetCoreTicker().AddTicker(FTickerDelegate::CreateStatic(&ASpinner::Heartbeat), 0.5f);
	}

	virtual void ShutdownModule() override
	{
		FTSTicker::GetCoreTicker().RemoveTicker(Beat);
	}
};

IMPLEMENT_PRIMARY_GAME_MODULE(FQGameModule, QGame, "QGame");
"#;

    /// 1-based line of `marker` in `text`.
    pub fn line_of(text: &str, marker: &str) -> u32 {
        text.lines().position(|l| l.contains(marker)).map(|i| i as u32 + 1).unwrap_or(0)
    }

    /// Write the project `QGame` into `dir`, for engine `association`.
    pub fn write(dir: &Path, association: &str) -> std::io::Result<()> {
        let module = dir.join("Source").join("QGame");
        std::fs::create_dir_all(module.join("Public"))?;
        std::fs::create_dir_all(module.join("Private"))?;
        std::fs::create_dir_all(dir.join("Config"))?;
        std::fs::create_dir_all(dir.join("Content"))?;
        std::fs::write(
            dir.join("QGame.uproject"),
            format!(
                "{{\n\t\"FileVersion\": 3,\n\t\"EngineAssociation\": \"{association}\",\n\t\"Category\": \"\",\n\t\"Description\": \"\",\n\t\"Modules\": [\n\t\t{{\n\t\t\t\"Name\": \"QGame\",\n\t\t\t\"Type\": \"Runtime\",\n\t\t\t\"LoadingPhase\": \"Default\"\n\t\t}}\n\t]\n}}\n"
            ),
        )?;
        for (name, kind) in [("QGame", "Game"), ("QGameEditor", "Editor")] {
            std::fs::write(
                dir.join("Source").join(format!("{name}.Target.cs")),
                format!(
                    "using UnrealBuildTool;\n\npublic class {name}Target : TargetRules\n{{\n\tpublic {name}Target(TargetInfo Target) : base(Target)\n\t{{\n\t\tType = TargetType.{kind};\n\t\tDefaultBuildSettings = BuildSettingsVersion.Latest;\n\t\tIncludeOrderVersion = EngineIncludeOrderVersion.Latest;\n\t\tExtraModuleNames.Add(\"QGame\");\n\t}}\n}}\n"
                ),
            )?;
        }
        std::fs::write(
            module.join("QGame.Build.cs"),
            "using UnrealBuildTool;\n\npublic class QGame : ModuleRules\n{\n\tpublic QGame(ReadOnlyTargetRules Target) : base(Target)\n\t{\n\t\tPCHUsage = PCHUsageMode.UseExplicitOrSharedPCHs;\n\t\tPublicDependencyModuleNames.AddRange(new string[] { \"Core\", \"CoreUObject\", \"Engine\" });\n\t}\n}\n",
        )?;
        std::fs::write(module.join("Public").join("Spinner.h"), SPINNER_H)?;
        std::fs::write(module.join("Private").join("Spinner.cpp"), SPINNER_CPP)?;
        std::fs::write(module.join("Private").join("QGame.cpp"), MODULE_CPP)?;
        std::fs::write(dir.join("Config").join("DefaultEngine.ini"), "[/Script/EngineSettings.GameMapsSettings]\nGameDefaultMap=/Engine/Maps/Entry\nEditorStartupMap=/Engine/Maps/Entry\n")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
        out
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qstar-ue-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_engine(root: &Path, major: u32, minor: u32) {
        let build = root.join("Engine").join("Build");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(
            build.join("Build.version"),
            format!("{{\n\t\"MajorVersion\": {major},\n\t\"MinorVersion\": {minor},\n\t\"PatchVersion\": 2,\n\t\"Changelist\": 1\n}}"),
        )
        .unwrap();
    }

    const UPROJECT: &str = "\u{feff}{\n\t\"FileVersion\": 3,\n\t\"EngineAssociation\": \"5.8\",\n\t\"Modules\": [\n\t\t{ \"Name\": \"QGame\", \"Type\": \"Runtime\" }\n\t]\n}";

    #[test]
    fn reads_uprojects_and_targets() {
        assert_eq!(parse_uproject(UPROJECT), Some(("5.8".into(), vec!["QGame".into()])));
        assert_eq!(parse_uproject("{\"EngineAssociation\": \"\", \"Plugins\": []}"), Some((String::new(), vec![])));
        assert_eq!(parse_uproject("not json"), None);

        let dir = temp("project");
        std::fs::write(dir.join("QGame.uproject"), UPROJECT).unwrap();
        assert!(load(&dir).is_some_and(|p| !p.has_code()), "no Source folder: Blueprint only");
        let source = dir.join("Source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("QGame.Target.cs"), "Type = TargetType.Game;").unwrap();
        std::fs::write(source.join("QGameEditor.Target.cs"), "public class QGameEditorTarget : TargetRules { Type = TargetType.Editor; }").unwrap();
        std::fs::write(source.join("QGameServer.Target.cs"), "Type = TargetType.Server;").unwrap();
        let p = load(&dir).unwrap();
        assert_eq!(p.name, "QGame");
        assert_eq!(p.association, "5.8");
        assert!(p.has_code());
        assert_eq!(p.targets[0], Target { name: "QGameEditor".into(), kind: TargetKind::Editor });
        assert_eq!(p.editor_target().unwrap().name, "QGameEditor");
        assert_eq!(p.game_target().unwrap().name, "QGame");
        assert_eq!(p.database(), dir.join("Intermediate").join("QStar").join("compile_commands.json"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_engine_registries() {
        let dat = r#"{"InstallationList": [
            {"InstallLocation": "C:/Program Files/Epic Games/UE_5.4", "NamespaceId": "ue", "AppName": "UE_5.4", "AppVersion": "5.4.4"},
            {"InstallLocation": "C:/Program Files/Epic Games/Fortnite", "AppName": "Fortnite"}]}"#;
        assert_eq!(parse_launcher_dat(dat)[0], ("UE_5.4".into(), PathBuf::from("C:/Program Files/Epic Games/UE_5.4")));
        let ini = "[Installations]\n52CFE56A-BF43-82AA-DF27-FF9B5B6844DF=/Users/Shared/Epic Games/UE_5.8\n{178D9055-5544-F963-9A8A-BF8A7CF9257A}=/src/UE\n\n[Other]\nx=y\n";
        let builds = parse_install_ini(ini);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[1], ("{178D9055-5544-F963-9A8A-BF8A7CF9257A}".into(), PathBuf::from("/src/UE")));
        let reg = "\r\nHKEY_CURRENT_USER\\Software\\Epic Games\\Unreal Engine\\Builds\r\n    {A1B2C3D4-0000-1111-2222-333344445555}    REG_SZ    D:/Engines/UE5 Source\r\n";
        assert_eq!(parse_reg_query(reg), vec![("{A1B2C3D4-0000-1111-2222-333344445555}".into(), PathBuf::from("D:/Engines/UE5 Source"))]);
    }

    #[test]
    fn finds_the_engine_for_an_association() {
        let base = temp("engines");
        let shared = base.join("Epic Games");
        fake_engine(&shared.join("UE_5.7"), 5, 7);
        fake_engine(&shared.join("UE_5.8"), 5, 8);
        let source = base.join("src").join("UE5");
        fake_engine(&source, 5, 9);
        let launched = base.join("elsewhere").join("UE_5.6");
        fake_engine(&launched, 5, 6);
        let dat = base.join("LauncherInstalled.dat");
        std::fs::write(&dat, format!(r#"{{"InstallationList":[{{"InstallLocation":{:?},"AppName":"UE_5.6"}}]}}"#, launched.to_string_lossy())).unwrap();
        let ini = base.join("Install.ini");
        std::fs::write(&ini, format!("[Installations]\n{{178D9055-5544-F963-9A8A-BF8A7CF9257A}}={}\n", source.to_string_lossy())).unwrap();
        let places = Places { launcher_dat: Some(dat), install_ini: Some(ini), registry_builds: vec![], install_dirs: vec![shared.clone()] };
        let project = base.join("Projects").join("QGame");
        std::fs::create_dir_all(&project).unwrap();

        assert_eq!(installed(&places).len(), 4);
        assert_eq!(distinct(&installed(&places)).len(), 4);
        assert_eq!(find_engine("5.8", &project, &places).unwrap().root, shared.join("UE_5.8"));
        assert_eq!(find_engine("5.8", &project, &places).unwrap().version.as_deref(), Some("5.8.2"));
        assert_eq!(find_engine("5.6", &project, &places).unwrap().root, launched, "from the launcher's list");
        // Source builds by id, with or without braces, in any case.
        assert_eq!(find_engine("{178d9055-5544-f963-9a8a-bf8a7cf9257a}", &project, &places).unwrap().root, source);
        assert_eq!(find_engine("178D9055-5544-F963-9A8A-BF8A7CF9257A", &project, &places).unwrap().root, source);
        assert!(matches!(find_engine("5.3", &project, &places), Err(EngineError::NotFound(_))));
        assert!(matches!(find_engine("{00000000-0000-0000-0000-000000000000}", &project, &places), Err(EngineError::NotFound(_))));
        // No association and several engines: ask, newest first.
        match find_engine("", &project, &places) {
            Err(EngineError::Choose(list)) => assert_eq!(list[0].version.as_deref(), Some("5.9.2")),
            other => panic!("{other:?}"),
        }
        // …but only one installed: that one.
        let one = Places { install_dirs: vec![shared.join("nothing")], ..Default::default() };
        assert!(find_engine("", &project, &one).is_err());
        let only = base.join("only");
        fake_engine(&only.join("UE_5.8"), 5, 8);
        let one = Places { install_dirs: vec![only.clone()], ..Default::default() };
        assert_eq!(find_engine("", &project, &one).unwrap().root, only.join("UE_5.8"));
        // The launcher's engine registered by id too (as on a Mac where the
        // editor wrote Install.ini): found by either, and still one engine.
        let ini2 = base.join("Install2.ini");
        let ue58 = shared.join("UE_5.8");
        std::fs::write(&ini2, format!("[Installations]\n52CFE56A-BF43-82AA-DF27-FF9B5B6844DF={0}\n{{178D9055-5544-F963-9A8A-BF8A7CF9257A}}={0}\n", ue58.to_string_lossy())).unwrap();
        let both = Places { install_ini: Some(ini2), install_dirs: vec![shared.join("UE_5.8").parent().unwrap().to_path_buf()], ..Default::default() };
        assert_eq!(find_engine("{178d9055-5544-f963-9a8a-bf8a7cf9257a}", &project, &both).unwrap().root, ue58);
        assert_eq!(find_engine("52CFE56A-BF43-82AA-DF27-FF9B5B6844DF", &project, &both).unwrap().root, ue58);
        assert_eq!(find_engine("5.8", &project, &both).unwrap().root, ue58);
        // A project inside a source build's folder uses that engine.
        let native = source.join("Games").join("Native");
        std::fs::create_dir_all(&native).unwrap();
        assert_eq!(find_engine("", &native, &places).unwrap().root, source);
        // A relative path.
        assert_eq!(find_engine("../../src/UE5", &project, &places).unwrap().root, project.join("../../src/UE5"));
        let _ = std::fs::remove_dir_all(base);
    }

    fn sample() -> (Engine, Project) {
        let engine = Engine { root: PathBuf::from("/Users/Shared/Epic Games/UE_5.8"), version: Some("5.8.4".into()) };
        let dir = PathBuf::from("/Users/me/Unreal Projects/QGame");
        let project = Project {
            uproject: dir.join("QGame.uproject"),
            dir,
            name: "QGame".into(),
            association: "5.8".into(),
            modules: vec!["QGame".into()],
            targets: vec![Target { name: "QGameEditor".into(), kind: TargetKind::Editor }],
        };
        (engine, project)
    }

    /// Mac paths, so only where `/` is the separator; `builds_windows_lines`
    /// covers Windows.
    #[cfg(unix)]
    #[test]
    fn builds_unreal_build_tool_lines() {
        let (engine, project) = sample();
        let build = ubt(&engine, &project, "QGameEditor", Action::Build, Host::Mac);
        assert_eq!(
            build.line(Shell::Posix),
            "'/Users/Shared/Epic Games/UE_5.8/Engine/Build/BatchFiles/Mac/Build.sh' QGameEditor Mac Development \
             '-project=/Users/me/Unreal Projects/QGame/QGame.uproject' -WaitMutex \
             '-Log=/Users/me/Unreal Projects/QGame/Intermediate/QStar/Build.log'"
        );
        let clean = ubt(&engine, &project, "QGame", Action::Clean, Host::Mac);
        assert!(clean.args.contains(&"-Clean".to_string()) && clean.args[0] == "QGame");
        let db = clang_database(&engine, &project, "QGameEditor", Host::Mac);
        assert_eq!(db.args[0], "-Mode=GenerateClangDatabase");
        assert!(db.args.contains(&"-OutputDir=/Users/me/Unreal Projects/QGame/Intermediate/QStar/UBT".to_string()));
        let files = project_files(&engine, &project, Host::Mac);
        assert_eq!(files.args[..3], ["-ProjectFiles".to_string(), "-project=/Users/me/Unreal Projects/QGame/QGame.uproject".into(), "-Game".into()]);
        assert_eq!(
            launch_editor(&engine, &project, Host::Mac).line(Shell::Posix),
            "'/Users/Shared/Epic Games/UE_5.8/Engine/Binaries/Mac/UnrealEditor.app/Contents/MacOS/UnrealEditor' '/Users/me/Unreal Projects/QGame/QGame.uproject'"
        );
        let tasks = tasks(&engine, &project, Host::Mac, Shell::Posix);
        let labels: Vec<&str> = tasks.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["Unreal: Build QGameEditor", "Unreal: Clean QGameEditor", "Unreal: Generate Project Files", "Unreal: Launch Editor"]);
        assert_eq!(tasks[0].1, build.line(Shell::Posix));
        let args = clangd_args(&project);
        assert_eq!(args[0], "--compile-commands-dir=/Users/me/Unreal Projects/QGame/Intermediate/QStar");
        assert!(args.contains(&"--background-index".to_string()));
    }

    #[test]
    fn builds_windows_lines() {
        let engine = Engine { root: PathBuf::from(r"C:\Program Files\Epic Games\UE_5.8"), version: None };
        let dir = PathBuf::from(r"C:\Users\me\Unreal Projects\QGame");
        let (_, mut project) = sample();
        project.uproject = dir.join("QGame.uproject");
        project.dir = dir;
        let build = ubt(&engine, &project, "QGameEditor", Action::Build, Host::Win64);
        assert!(build.program.to_string_lossy().ends_with("Build.bat"));
        let line = build.line(Shell::PowerShell);
        assert!(line.starts_with("& 'C:\\Program Files\\Epic Games\\UE_5.8"), "{line}");
        assert!(line.contains(" --% QGameEditor Win64 Development \"-project="), "{line}");
        assert!(line.contains("QGame.uproject\" -WaitMutex"), "the project path stays one argument: {line}");
        assert!(engine.editor(Host::Win64).to_string_lossy().ends_with("UnrealEditor.exe"));
    }

    #[test]
    fn splits_response_files() {
        assert_eq!(
            split_args("-I\".\"\n-I\"/a b/c\"  -DX=1\r\n-include \"/p q/Definitions.h\"\n\"\" @\"/r s/x.rsp\" C:\\Src\\y.cpp"),
            ["-I.", "-I/a b/c", "-DX=1", "-include", "/p q/Definitions.h", "", "@/r s/x.rsp", "C:\\Src\\y.cpp"]
        );
        let args: Vec<String> = ["clang++", "@x.rsp"].map(String::from).to_vec();
        let rsp = "-c\n-pipe\n-I\"../Inc\"\n-include-pch \"/b/SharedPCH.h.gch\"\n-Xclang -fno-pch-timestamp\n-fpch-validate-input-files-content\n\
                   -include \"/b/Definitions.h\"\n\"/s/A.cpp\"\n-MD -MF\"/b/A.cpp.d\"\n-o \"/b/A.cpp.o\"";
        let read = |p: &Path| (p == Path::new("/e/Source/x.rsp")).then(|| rsp.to_string());
        assert_eq!(
            expand_args(&args, Path::new("/e/Source"), &read).unwrap(),
            ["clang++", "-c", "-pipe", "-I../Inc", "-include", "/b/Definitions.h", "/s/A.cpp"]
        );
        assert_eq!(expand_args(&args, Path::new("/elsewhere"), &read), None);
    }

    /// UnrealBuildTool's database points at response files that the next
    /// build rewrites and a Clean deletes; QStar's copy doesn't.
    #[test]
    fn converts_the_compile_database() {
        let base = temp("db");
        let dir = base.join("Unreal Projects").join("QGame");
        sample::write(&dir, "5.8").unwrap();
        let project = load(&dir).unwrap();
        let obj = dir.join("Intermediate/Build/Mac/arm64/UnrealEditor/Development/QGame");
        std::fs::create_dir_all(&obj).unwrap();
        std::fs::write(obj.join("Definitions.h"), "#define QGAME_API\n").unwrap();
        let cpp = dir.join("Source/QGame/Private/Spinner.cpp");
        let rsp = obj.join("Spinner.cpp.o.rsp");
        std::fs::write(&rsp, format!("-I\"../Inc\"\n-include \"{}\"\n\"{}\"\n-o \"{}\"\n", obj.join("Definitions.h").display(), cpp.display(), obj.join("Spinner.cpp.o").display()))
            .unwrap();
        std::fs::create_dir_all(project.ubt_database().parent().unwrap()).unwrap();
        let entries = serde_json::json!([
            {"file": cpp, "command": format!("/usr/bin/clang++ @\"{}\"", rsp.display()), "directory": "/Engine/Source"},
            {"file": obj.join("Module.QGame.gen.cpp"), "command": format!("/usr/bin/clang++ @\"{}\"", obj.join("gone.rsp").display()), "directory": "/Engine/Source"},
            {"file": cpp, "arguments": ["clang-cl", format!("/FI{}", obj.join("Definitions.h").display()), "/c"], "directory": "/Engine/Source"},
        ]);
        std::fs::write(project.ubt_database(), entries.to_string()).unwrap();
        assert_eq!(convert_database(&project).unwrap(), 3);
        // A build rewrites the response file, a Clean deletes the folder.
        std::fs::remove_dir_all(&obj).unwrap();
        let db: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(project.database()).unwrap()).unwrap();
        let args: Vec<&str> = db[0]["arguments"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
        let copy = project.qstar_dir().join("Include").join("0.QGame.Definitions.h");
        assert_eq!(args, ["/usr/bin/clang++", "-I../Inc", "-include", copy.to_str().unwrap(), cpp.to_str().unwrap()]);
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "#define QGAME_API\n");
        assert_eq!(db[0]["directory"], "/Engine/Source");
        assert!(db[1]["command"].as_str().unwrap().contains("gone.rsp"), "kept as written when its flags are gone");
        assert_eq!(db[2]["arguments"], serde_json::json!(["clang-cl", format!("/FI{}", copy.display()), "/c"]), "MSVC's joined /FI");
        assert!(!project.qstar_dir().join("compile_commands.json.tmp").exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn reads_problems_from_build_output() {
        let clang = parse_problem("/Users/me/QGame/Source/QGame/Private/Spinner.cpp:14:2: error: use of undeclared identifier 'Foo'").unwrap();
        assert_eq!(clang.path, PathBuf::from("/Users/me/QGame/Source/QGame/Private/Spinner.cpp"));
        assert_eq!((clang.line, clang.column, clang.severity), (14, 2, Severity::Error));
        assert_eq!(clang.message, "use of undeclared identifier 'Foo'");
        let w = parse_problem("  /a b/X.h:3:1: warning: unused variable 'x' [-Wunused-variable]").unwrap();
        assert_eq!((w.path.to_string_lossy().as_ref(), w.severity), ("/a b/X.h", Severity::Warning));
        let fatal = parse_problem("/a/X.cpp:1:10: fatal error: 'Missing.h' file not found").unwrap();
        assert_eq!(fatal.severity, Severity::Error);
        let uht = parse_problem("/Users/me/QGame/Source/QGame/Public/Spinner.h(22): Error: Unrecognized type 'FNope' - type must be a UCLASS, USTRUCT, UENUM, or global delegate.").unwrap();
        assert_eq!((uht.line, uht.column, uht.severity), (22, 0, Severity::Error));
        assert!(uht.message.starts_with("Unrecognized type"));
        let msvc = parse_problem(r"C:\Users\me\QGame\Source\QGame\Private\Spinner.cpp(14,5): error C2065: 'Foo': undeclared identifier").unwrap();
        assert_eq!(msvc.path, PathBuf::from(r"C:\Users\me\QGame\Source\QGame\Private\Spinner.cpp"));
        assert_eq!((msvc.line, msvc.column), (14, 5));
        assert_eq!(msvc.message, "'Foo': undeclared identifier");
        let msvc_w = parse_problem(r"C:\x\A.cpp(3): warning C4996: 'old': was declared deprecated").unwrap();
        assert_eq!(msvc_w.severity, Severity::Warning);
        let colored = parse_problem("\u{1b}[1m/a/B.cpp:2:3: \u{1b}[0m\u{1b}[0;1;31merror: \u{1b}[0mbad\u{1b}[0m").unwrap();
        assert_eq!((colored.line, colored.message.as_str()), (2, "bad"));
        for not in [
            "[2/7] Compile [Apple] Spinner.cpp",
            "Result: Failed (OtherCompilationError)",
            "/a/B.cpp:2:3: note: previous definition is here",
            "Log file: /Users/me/Library/Application Support/Epic/UnrealBuildTool/Log.txt",
            "Total errors: 3 (error: none)",
            "LogInit: Display: Warning count: 0",
        ] {
            assert_eq!(parse_problem(not), None, "{not}");
        }
        let log = "Building QGameEditor...\n/a/S.cpp:4:1: error: bad\n/a/S.cpp:4:1: error: bad\n/a/S.h(2): Warning: meh\nResult: Failed (OtherCompilationError)\n";
        let (problems, result) = parse_log(log);
        assert_eq!(problems.len(), 2, "the same error from two files shows once");
        assert_eq!(result, Some(false));
        assert_eq!(parse_log("Result: Succeeded\n").1, Some(true));
        assert_eq!(parse_log("[1/7] Compile\n").1, None);
        // Only the latest run counts; a stray fragment counts for nothing.
        let two = "Log started at 1\n/a/S.cpp:4:1: error: old\nResult: Failed\nLog started at 2\n[1/2] Compile\n";
        assert_eq!(current_run(two, true), Some("Log started at 2\n[1/2] Compile\n"));
        assert_eq!(parse_log(current_run(two, true).unwrap()), (vec![], None));
        assert_eq!(current_run("Result: Succeeded\nTotal execution time: 1s\n", true), None);
        let clean = "Setting temp directory to '/tmp/UnrealBuildTool/e42'\nCleaning QGameEditor binaries...\n\nResult: Succeeded\n";
        assert_eq!(current_run(clean, true).map(parse_log).and_then(|p| p.1), Some(true));
        let build = format!("Log started at 1\nResolved project argument\n{clean}");
        assert_eq!(current_run(&build, true), Some(build.as_str()));
        assert_eq!(current_run("…the end of a huge log\nResult: Succeeded\n", false).map(parse_log).and_then(|p| p.1), Some(true));
    }

    #[test]
    fn finds_unreal_processes() {
        let comm = "  101 /Users/Shared/Epic Games/UE_5.8/Engine/Binaries/Mac/UnrealEditor.app/Contents/MacOS/UnrealEditor\n  102 /Users/Shared/Epic Games/UE_5.8/Engine/Binaries/Mac/ShaderCompileWorker\n  103 /bin/zsh\n  105 /Users/Shared/Epic Games/UE_5.8/Engine/Binaries/Mac/UnrealEditorServices\n  104 /Games/QGame.app/Contents/MacOS/QGame-Mac-Shipping\n  99 /Users/Shared/Epic Games/UE_5.8/Engine/Binaries/Mac/UnrealEditor.app/Contents/MacOS/UnrealEditor\n";
        let args = "  101 /Users/Shared/Epic Games/UE_5.8/Engine/Binaries/Mac/UnrealEditor.app/Contents/MacOS/UnrealEditor /p/QGame/QGame.uproject\n  103 -zsh\n";
        let all = parse_ps(comm, args);
        assert_eq!(all.len(), 6);
        assert_eq!(all[0].name, "UnrealEditor");
        assert!(all[0].command.ends_with("QGame.uproject"));
        let ue = unreal_processes(&all, Some("QGame"));
        let pids: Vec<u32> = ue.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![101, 99, 104], "this project's editor first; no helpers or shells");
        let csv = "\"UnrealEditor.exe\",\"4242\",\"Console\",\"1\",\"2,000,000 K\"\r\n\"ShaderCompileWorker.exe\",\"77\",\"Console\",\"1\",\"9 K\"\r\n";
        let win = parse_tasklist(csv);
        assert_eq!(win[0], Process { pid: 4242, name: "UnrealEditor.exe".into(), command: "UnrealEditor.exe".into() });
        assert_eq!(unreal_processes(&win, None).len(), 1);
    }

    #[test]
    fn writes_the_sample_project() {
        let dir = temp("sample").join("Unreal Projects").join("QGame");
        sample::write(&dir, "5.8").unwrap();
        let p = load(&dir).unwrap();
        assert_eq!((p.association.as_str(), p.modules.as_slice()), ("5.8", ["QGame".to_string()].as_slice()));
        assert_eq!(p.editor_target().unwrap().name, "QGameEditor");
        assert_eq!(p.game_target().unwrap().name, "QGame");
        assert_eq!(sample::line_of(sample::SPINNER_CPP, "// heartbeat"), 19);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    /// Against the real engine (slow: runs UnrealBuildTool; skipped when no
    /// engine is installed): writes the compile database for a fresh C++
    /// project, then clangd, started with QStar's flags, completes members
    /// of a UCLASS and resolves its header (GENERATED_BODY and all).
    #[test]
    #[ignore]
    fn clangd_completes_unreal_code() {
        use crate::lsp::{self, Document, LspClient, ServerEvent};
        use std::time::Duration;
        let places = Places::system();
        let Some((id, engine)) = installed(&places).into_iter().find(|(id, _)| is_version(id)) else {
            eprintln!("no Unreal Engine installed; skipping");
            return;
        };
        let Some((spec, bin)) = lsp::resolve("cpp") else {
            eprintln!("clangd not installed; skipping");
            return;
        };
        let base = temp("real");
        let dir = base.join("Unreal Projects").join("QGame");
        sample::write(&dir, &id).unwrap();
        let project = load(&dir).unwrap();
        assert_eq!(find_engine(&project.association, &dir, &places).unwrap(), engine);
        std::fs::create_dir_all(project.ubt_database().parent().unwrap()).unwrap();
        let cmd = clang_database(&engine, &project, "QGameEditor", Host::THIS);
        let status = std::process::Command::new(&cmd.program).args(&cmd.args).current_dir(&dir).stdout(std::process::Stdio::null()).status().unwrap();
        assert!(status.success(), "UnrealBuildTool failed; see {}", project.build_log().display());
        let ubt_db = std::fs::read_to_string(project.ubt_database()).expect("UnrealBuildTool wrote its database");
        assert!(ubt_db.contains("Spinner.cpp") && ubt_db.contains(".rsp"), "{ubt_db}");
        assert!(dir.join("Intermediate/Build").exists(), "UHT generated the headers");
        assert!(!dir.join("compile_commands.json").exists(), "nothing in the project's own folder");
        assert!(convert_database(&project).unwrap() >= 2);
        // A Clean deletes the response files UnrealBuildTool's database
        // points at; completion keeps working from QStar's copy.
        let referenced: Vec<PathBuf> = serde_json::from_str::<Vec<serde_json::Value>>(&ubt_db)
            .unwrap()
            .iter()
            .flat_map(|e| split_args(e["command"].as_str().unwrap_or_default()))
            .filter_map(|a| a.strip_prefix('@').map(PathBuf::from))
            .collect();
        assert!(!referenced.is_empty() && referenced.iter().all(|p| p.is_file()));
        let clean = ubt(&engine, &project, "QGameEditor", Action::Clean, Host::THIS);
        let status = std::process::Command::new(&clean.program).args(&clean.args).current_dir(&dir).stdout(std::process::Stdio::null()).status().unwrap();
        assert!(status.success(), "Clean failed; see {}", project.build_log().display());
        let left: Vec<_> = referenced.iter().filter(|p| p.exists()).collect();
        assert!(left.is_empty(), "Clean left {left:?}");
        let defs: Vec<_> = walk(&dir.join("Intermediate/Build")).into_iter().filter(|p| p.ends_with("Definitions.h")).collect();
        assert!(defs.is_empty(), "Clean left {defs:?}");
        let db = std::fs::read_to_string(project.database()).unwrap();
        assert!(db.contains("Spinner.cpp") && !db.contains(".rsp\""), "{db}");

        let (tx, rx) = smol::channel::unbounded();
        let client = LspClient::start(spec, &bin, &dir, &clangd_args(&project), tx).expect("clangd starts");
        let header = dir.join("Source/QGame/Public/Spinner.h");
        let _h = Document::open(client.clone(), &header, "cpp", sample::SPINNER_H);
        let cpp = dir.join("Source/QGame/Private/Spinner.cpp");
        let text = sample::SPINNER_CPP.replace("\tTicks++;", "\tTicks++;\n\tthis->");
        let line = sample::line_of(&text, "this->") - 1;
        let _c = Document::open(client.clone(), &cpp, "cpp", &text);
        async fn timeout<T>(secs: u64) -> Option<T> {
            smol::Timer::after(Duration::from_secs(secs)).await;
            None
        }
        // The header parses cleanly: its generated header and macros resolve.
        let header_diags = smol::block_on(smol::future::or(
            async {
                while let Ok(ServerEvent::Diagnostics { uri, diagnostics }) = rx.recv().await {
                    if uri.ends_with("Spinner.h") {
                        return Some(diagnostics);
                    }
                }
                None
            },
            timeout(300),
        ))
        .expect("diagnostics for Spinner.h");
        let errors: Vec<_> = header_diags.iter().filter(|d| d.severity == Some(lsp_types::DiagnosticSeverity::ERROR)).map(|d| &d.message).collect();
        assert!(errors.is_empty(), "Spinner.h has errors: {errors:?}");
        let complete = |text: &str, character: u32| -> Vec<String> {
            client.notify("textDocument/didChange", serde_json::json!({"textDocument": {"uri": lsp::path_to_uri(&cpp), "version": character + 2}, "contentChanges": [{"text": text}]})).unwrap();
            let result = smol::block_on(smol::future::or(
                async {
                    client
                        .clone()
                        .request("textDocument/completion", serde_json::json!({"textDocument": {"uri": lsp::path_to_uri(&cpp)}, "position": {"line": line, "character": character}}))
                        .await
                        .ok()
                },
                timeout(300),
            ))
            .expect("completion answered");
            let items = result.get("items").cloned().unwrap_or(result);
            items.as_array().into_iter().flatten().filter_map(|i| i.get("filterText").or(i.get("label")).and_then(|l| l.as_str())).map(|l| l.trim().to_string()).collect()
        };
        // `this->`: the class's own UPROPERTYs and what it inherits from AActor.
        let labels = complete(&text, 7);
        for want in ["DegreesPerSecond", "Ticks", "PrimaryActorTick", "SetActorTickEnabled"] {
            assert!(labels.iter().any(|l| l == want), "no {want} in {} items: {:?}", labels.len(), &labels[..labels.len().min(40)]);
        }
        // `this->GetActorLoc`: an engine method.
        let typed = text.replace("this->", "this->GetActorLoc");
        let labels = complete(&typed, 18);
        assert!(labels.iter().any(|l| l == "GetActorLocation"), "{labels:?}");
        let _ = std::fs::remove_dir_all(base);
    }

    /// The real engine, when installed: finds it the way the app does and
    /// runs nothing.
    #[test]
    fn finds_the_installed_engine() {
        let places = Places::system();
        let all = installed(&places);
        if all.is_empty() {
            eprintln!("no Unreal Engine installed; skipping");
            return;
        }
        for (id, e) in &all {
            assert!(e.build_script(Host::THIS).is_file(), "{id}: {}", e.build_script(Host::THIS).display());
            assert!(e.editor(Host::THIS).is_file(), "{id}: {}", e.editor(Host::THIS).display());
        }
        let (id, first) = &all[0];
        if is_version(id) {
            assert_eq!(&find_engine(id, Path::new("/nowhere"), &places).unwrap(), first);
        }
        // Every id it's registered under finds it (GUIDs from Install.ini too).
        for (id, e) in &all {
            eprintln!("engine {id} at {}", e.root.display());
            assert_eq!(&find_engine(id, Path::new("/nowhere"), &places).unwrap(), e, "{id}");
        }
    }
}
