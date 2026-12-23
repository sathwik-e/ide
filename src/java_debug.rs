//! Java debugging: Eclipse JDT Language Server (jdtls) with Microsoft's
//! java-debug plugin. QStar starts its own jdtls for the session, asks it
//! for the file's main class and classpath, builds the project, then
//! connects to the debug adapter the plugin opens on a port.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::debug::adapters_dir;
use crate::lsp::{self, LspClient, ServerSpec};

/// Pinned downloads, checked against these SHA-256 sums.
const JDTLS_URL: &str = "https://download.eclipse.org/jdtls/milestones/1.64.0/jdt-language-server-1.64.0-202612071418.tar.gz";
const JDTLS_SHA256: &str = "3621cbc4649c676873676bfde8bcf07bf3ed08da19e04bd98ab8aff5debdf6fd";
const DEBUG_URL: &str = "https://repo1.maven.org/maven2/com/microsoft/java/com.microsoft.java.debug.plugin/0.53.1/com.microsoft.java.debug.plugin-0.53.1.jar";
const DEBUG_SHA256: &str = "4f4778d452a6a0665536f43ce4e32403a24be6593336b80dc85a322912859e24";

/// The Java version jdtls 1.64 runs on.
pub const MIN_JAVA: u32 = 25;

pub fn jdk_hint() -> &'static str {
    if cfg!(windows) {
        "Debugging Java needs JDK 25 or newer to run the Java language server. Install it: winget install -e --id EclipseAdoptium.Temurin.25.JDK"
    } else if cfg!(target_os = "linux") {
        "Debugging Java needs JDK 25 or newer to run the Java language server. Install it (sudo apt install openjdk-25-jdk) or from adoptium.net."
    } else {
        "Debugging Java needs JDK 25 or newer to run the Java language server. Install it: brew install --cask temurin"
    }
}

fn jdtls_dir() -> PathBuf {
    adapters_dir().join("jdtls")
}

fn plugin_jar() -> PathBuf {
    adapters_dir().join("java-debug").join("com.microsoft.java.debug.plugin.jar")
}

/// jdtls's launcher jar, if QStar has installed jdtls and the plugin.
pub fn launcher() -> Option<PathBuf> {
    if !plugin_jar().is_file() {
        return None;
    }
    let plugins = jdtls_dir().join("plugins");
    let mut jars: Vec<PathBuf> = std::fs::read_dir(plugins)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("org.eclipse.equinox.launcher_") && n.ends_with(".jar")))
        .collect();
    jars.sort();
    jars.pop()
}

/// jdtls's configuration folder for this computer.
fn config_dir() -> PathBuf {
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "config_mac_arm",
        ("macos", _) => "config_mac",
        ("linux", "aarch64") => "config_linux_arm",
        ("linux", _) => "config_linux",
        _ => "config_win",
    };
    jdtls_dir().join(name)
}

/// The major version in a JDK's `release` file (`JAVA_VERSION="21.0.2"`;
/// `"1.8.0_392"` is 8).
pub fn release_major(release: &str) -> Option<u32> {
    let line = release.lines().find_map(|l| l.strip_prefix("JAVA_VERSION="))?;
    let v = line.trim().trim_matches('"');
    let mut parts = v.split(|c: char| !c.is_ascii_digit());
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 { parts.next()?.parse().ok() } else { Some(first) }
}

/// Folders that may hold JDKs (each a JDK home, or a folder of them).
fn jdk_candidates() -> Vec<PathBuf> {
    let mut homes: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("JAVA_HOME") {
        homes.push(PathBuf::from(h));
    }
    homes.extend(crate::kits::java_home());
    let mut parents: Vec<PathBuf> = Vec::new();
    let home = dirs_home();
    if cfg!(target_os = "macos") {
        parents.push("/Library/Java/JavaVirtualMachines".into());
        if let Some(h) = &home {
            parents.push(h.join("Library/Java/JavaVirtualMachines"));
        }
        for brew in ["/opt/homebrew/opt", "/usr/local/opt"] {
            if let Ok(entries) = std::fs::read_dir(brew) {
                for e in entries.flatten() {
                    if e.file_name().to_string_lossy().starts_with("openjdk") {
                        homes.push(e.path().join("libexec/openjdk.jdk/Contents/Home"));
                    }
                }
            }
        }
    } else if cfg!(windows) {
        for base in ["C:\\Program Files\\Eclipse Adoptium", "C:\\Program Files\\Java", "C:\\Program Files\\Microsoft", "C:\\Program Files\\Zulu"] {
            parents.push(base.into());
        }
    } else {
        parents.push("/usr/lib/jvm".into());
    }
    if let Some(h) = &home {
        parents.push(h.join(".sdkman/candidates/java"));
        parents.push(h.join(".jdks"));
    }
    for p in parents {
        if let Ok(entries) = std::fs::read_dir(&p) {
            for e in entries.flatten() {
                let path = e.path();
                homes.push(path.join("Contents/Home"));
                homes.push(path);
            }
        }
    }
    homes
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn java_exe(home: &Path) -> PathBuf {
    home.join("bin").join(if cfg!(windows) { "java.exe" } else { "java" })
}

/// The newest installed JDK of at least `min`, as its `java` program.
pub fn find_java(min: u32) -> Option<PathBuf> {
    jdk_candidates()
        .into_iter()
        .filter(|h| java_exe(h).is_file())
        .filter_map(|h| {
            let major = release_major(&std::fs::read_to_string(h.join("release")).ok()?)?;
            (major >= min).then_some((major, h))
        })
        .max_by_key(|(major, _)| *major)
        .map(|(_, h)| java_exe(&h))
}

/// The folder jdtls should import: the nearest one with a Maven or Gradle
/// build at or above `file`, else the open folder holding it, else the
/// file's own folder.
pub fn project_root(file: &Path, root: Option<&Path>) -> PathBuf {
    let builds = ["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"];
    let mut dir = file.parent();
    while let Some(d) = dir {
        if builds.iter().any(|b| d.join(b).is_file()) {
            return d.to_path_buf();
        }
        if Some(d) == root {
            break;
        }
        dir = d.parent();
    }
    match root {
        Some(r) if file.starts_with(r) => r.to_path_buf(),
        _ => file.parent().map(Path::to_path_buf).unwrap_or_default(),
    }
}

/// Where jdtls keeps its index for `project` (one folder per project).
fn data_dir(project: &Path) -> PathBuf {
    let digest = ring::digest::digest(&ring::digest::SHA256, project.to_string_lossy().as_bytes());
    let hex: String = digest.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect();
    adapters_dir().join("jdtls-data").join(hex)
}

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn download(agent: &ureq::Agent, url: &str, sha256: &str, limit: u64, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, String> {
    let mut body = agent.get(url).header("User-Agent", "QStar").call().map_err(|e| format!("download failed: {e}"))?.into_body().into_reader();
    let mut body = std::io::Read::take(&mut body, limit);
    let mut bytes = Vec::new();
    // A piece at a time, so it can be cancelled in between.
    while std::io::Read::read_to_end(&mut std::io::Read::take(&mut body, 256 * 1024), &mut bytes).map_err(|e| format!("the download stopped: {e}"))? > 0 {
        if cancelled() {
            return Err("Cancelled.".into());
        }
    }
    if sha256_hex(&bytes) != sha256 {
        return Err(format!("The download from {url} didn't match its checksum; nothing was installed."));
    }
    Ok(bytes)
}

/// Download jdtls and the java-debug plugin into QStar's own folder.
pub fn install(log: &smol::channel::Sender<String>, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(6 * 3600)))
        .build()
        .into();
    let dir = adapters_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    let _ = log.try_send("Downloading the Java debugger plugin…".into());
    let jar = download(&agent, DEBUG_URL, DEBUG_SHA256, 20 * 1024 * 1024, cancelled)?;
    let jar_dir = dir.join("java-debug");
    std::fs::create_dir_all(&jar_dir).map_err(|e| e.to_string())?;
    let tmp = jar_dir.join("plugin.jar.new");
    std::fs::write(&tmp, &jar).map_err(|e| e.to_string())?;

    let _ = log.try_send("Downloading the Java language server (about 50 MB)…".into());
    let tgz = download(&agent, JDTLS_URL, JDTLS_SHA256, 200 * 1024 * 1024, cancelled)?;
    let archive = dir.join("jdtls-download.tar.gz");
    std::fs::write(&archive, &tgz).map_err(|e| e.to_string())?;
    let staging = dir.join("jdtls.new");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let _ = log.try_send("Unpacking…".into());
    let tar = if cfg!(windows) { "tar" } else { "/usr/bin/tar" };
    let status = crate::util::cmd(tar).arg("-xzf").arg(&archive).arg("-C").arg(&staging).status().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&archive);
    if !status.success() || !staging.join("plugins").is_dir() {
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_file(&tmp);
        return Err("The download didn't contain the Java language server.".into());
    }
    let target = jdtls_dir();
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, plugin_jar()).map_err(|e| e.to_string())?;
    // An index from another jdtls version may not load.
    let _ = std::fs::remove_dir_all(dir.join("jdtls-data"));
    let _ = log.try_send("Installed the Java language server 1.64 and java-debug 0.53.1.".into());
    Ok(())
}

static SPEC: ServerSpec = ServerSpec { name: "jdtls-debug", command: "java", args: &[] };

/// A running jdtls with the debugger loaded. Dropping it stops jdtls.
pub struct JavaSession {
    pub client: Arc<LspClient>,
    /// The debug adapter's port.
    pub port: u16,
    /// What `launch` needs: mainClass, projectName, classPaths…
    pub launch: Value,
}

/// The `resolveMainClass` entry for `file`: the one in that file, else the
/// only one.
pub fn pick_main(entries: &[Value], file: &Path) -> Option<Value> {
    let file = crate::lsp::real_path(file.to_path_buf());
    entries
        .iter()
        .find(|e| e["filePath"].as_str().is_some_and(|p| crate::lsp::real_path(PathBuf::from(p)) == file))
        .or(if entries.len() == 1 { entries.first() } else { None })
        .cloned()
}

/// jdtls's command line for `project`, after `java`. Two at once on one
/// project need an index each: `kind` tells them apart.
pub fn server_args(launcher: &Path, project: &Path, kind: &str) -> Vec<String> {
    let data = PathBuf::from(format!("{}{kind}", data_dir(project).display()));
    let _ = std::fs::create_dir_all(&data);
    [
        "-Declipse.application=org.eclipse.jdt.ls.core.id1",
        "-Dosgi.bundles.defaultStartLevel=4",
        "-Declipse.product=org.eclipse.jdt.ls.core.product",
        "-Xmx1G",
        "--add-modules=ALL-SYSTEM",
        "--add-opens",
        "java.base/java.util=ALL-UNNAMED",
        "--add-opens",
        "java.base/java.lang=ALL-UNNAMED",
        "-jar",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([
        launcher.to_string_lossy().to_string(),
        "-configuration".into(),
        config_dir().to_string_lossy().to_string(),
        "-data".into(),
        data.to_string_lossy().to_string(),
    ])
    .collect()
}

/// Start jdtls on `project`, build it, and open a debug session for
/// `file`'s main class. Blocking.
pub fn start(java: &Path, project: &Path, file: &Path, log: &smol::channel::Sender<String>) -> Result<JavaSession, String> {
    let launcher = launcher().ok_or("The Java language server isn't installed.")?;
    let args = server_args(&launcher, project, "");
    let (tx, rx) = smol::channel::unbounded();
    let options = json!({ "bundles": [plugin_jar()], "settings": { "java": {} } });
    let _ = log.try_send("Starting the Java language server…".into());
    let client = LspClient::start_with(&SPEC, java, project, &args, options, tx).map_err(|e| format!("The Java language server didn't start: {e}"))?;
    // A file outside any Maven or Gradle project joins jdtls's own project
    // once it's open.
    if let Ok(text) = std::fs::read_to_string(file) {
        let _ = client.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": lsp::path_to_uri(file), "languageId": "java", "version": 1, "text": text } }),
        );
    }
    let _ = log.try_send("Building…".into());
    let built = client.request_blocking("java/buildWorkspace", json!(false), Duration::from_secs(600)).map_err(|e| format!("The build didn't finish: {e}"))?;
    // 1: built; 2: built with errors; 0: failed; 3: cancelled.
    if built.as_i64() != Some(1) {
        let mut errors = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let lsp::ServerEvent::Diagnostics { uri, diagnostics } = event {
                let path = lsp::uri_to_path(&uri).unwrap_or_default();
                for d in diagnostics.iter().filter(|d| d.severity == Some(lsp_types::DiagnosticSeverity::ERROR)) {
                    errors.push(format!("{}:{}: {}", path.display(), d.range.start.line + 1, d.message));
                }
            }
        }
        for e in errors.iter().take(20) {
            let _ = log.try_send(e.clone());
        }
        return Err("The build failed. Fix the errors above and start again.".into());
    }
    let exec = |command: &str, arguments: Value| {
        client.request_blocking("workspace/executeCommand", json!({ "command": command, "arguments": arguments }), Duration::from_secs(120))
    };
    let mains = exec("vscode.java.resolveMainClass", json!([])).map_err(|e| format!("couldn't find the main class: {e}"))?;
    let main = pick_main(mains.as_array().map(Vec::as_slice).unwrap_or_default(), file)
        .ok_or("This file has no main method. Open the file with public static void main and start again.")?;
    let main_class = main["mainClass"].clone();
    let project_name = main["projectName"].clone();
    let paths = exec("vscode.java.resolveClasspath", json!([main_class, project_name])).map_err(|e| format!("couldn't resolve the classpath: {e}"))?;
    let java_exec = exec("vscode.java.resolveJavaExecutable", json!([main_class, project_name])).ok().filter(|v| v.is_string()).unwrap_or(json!(java));
    let port = exec("vscode.java.startDebugSession", json!([])).map_err(|e| format!("the debugger didn't start: {e}"))?;
    let port = port.as_u64().and_then(|p| u16::try_from(p).ok()).ok_or("the debugger didn't report its port")?;
    Ok(JavaSession {
        client,
        port,
        launch: json!({
            "mainClass": main_class,
            "projectName": project_name,
            "modulePaths": paths.get(0).cloned().unwrap_or(json!([])),
            "classPaths": paths.get(1).cloned().unwrap_or(json!([])),
            "javaExec": java_exec,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reads_jdk_versions() {
        assert_eq!(release_major("IMPLEMENTOR=\"X\"\nJAVA_VERSION=\"21.0.13\"\n"), Some(21));
        assert_eq!(release_major("JAVA_VERSION=\"1.8.0_392\""), Some(8));
        assert_eq!(release_major("JAVA_VERSION=\"27\""), Some(27));
        assert_eq!(release_major("nothing"), None);
    }

    #[core::prelude::v1::test]
    fn picks_the_project_and_main_class() {
        let dir = std::env::temp_dir().join(format!("qstar-javaplan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/src/main/java")).unwrap();
        std::fs::write(dir.join("app/pom.xml"), "<project/>").unwrap();
        let file = dir.join("app/src/main/java/Main.java");
        assert_eq!(project_root(&file, Some(&dir)), dir.join("app"));
        let loose = dir.join("Tool.java");
        assert_eq!(project_root(&loose, Some(&dir)), dir);
        let entries = vec![
            json!({"mainClass": "A", "filePath": dir.join("A.java")}),
            json!({"mainClass": "Main", "filePath": file}),
        ];
        assert_eq!(pick_main(&entries, &file).unwrap()["mainClass"], "Main");
        assert!(pick_main(&entries, &loose).is_none());
        assert_eq!(pick_main(&entries[..1], &loose).unwrap()["mainClass"], "A");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
