//! User extensions: tools anyone can write, in any language.
//!
//! An extension is a folder in `~/Library/Application Support/qstar/extensions/`
//! with an `extension.json` manifest. It declares commands (shown in the
//! palette, optionally with a key binding) and hooks (run when a file is saved
//! or opened). QStar runs the command's shell line in the extension's folder,
//! writes a JSON request to its stdin and reads actions back from its stdout:
//!
//! ```json
//! {"actions": [{"type": "replace_selection", "text": "…"},
//!              {"type": "notify", "message": "Done"}]}
//! ```
//!
//! Plain (non-JSON) output is shown as a notification, so a two-line shell
//! script is already a working tool.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "extension.json";
/// How long a command may run before it is stopped.
pub const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Manifest {
    /// Folder-safe identifier, e.g. "word-count".
    pub name: String,
    /// Shown in lists; falls back to `name`.
    pub display_name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub commands: Vec<CommandSpec>,
    pub hooks: Hooks,
    /// Only run hooks for these languages (QStar language ids such as
    /// "python", "rust"); empty means every file.
    pub languages: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct CommandSpec {
    /// Unique within the extension.
    pub id: String,
    /// Palette label, e.g. "Word Count: Count Words".
    pub title: String,
    /// Shell line, run in the extension folder.
    pub run: String,
    /// Optional key binding in GPUI syntax, e.g. "cmd-alt-w".
    pub key: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Hooks {
    pub on_save: Option<String>,
    pub on_open: Option<String>,
}

/// An installed extension.
#[derive(Clone, Debug, PartialEq)]
pub struct Plugin {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Plugin {
    pub fn id(&self) -> &str {
        &self.manifest.name
    }

    pub fn label(&self) -> &str {
        if self.manifest.display_name.is_empty() {
            &self.manifest.name
        } else {
            &self.manifest.display_name
        }
    }

    pub fn applies_to(&self, language: &str) -> bool {
        self.manifest.languages.is_empty()
            || self.manifest.languages.iter().any(|l| l.eq_ignore_ascii_case(language))
    }
}

pub fn dir() -> PathBuf {
    crate::settings::Settings::path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
        .join("extensions")
}

/// Parse a manifest, filling `name` from the folder when it's missing.
pub fn parse_manifest(text: &str, folder: &str) -> Result<Manifest, String> {
    let mut m: Manifest = serde_json::from_str(text).map_err(|e| format!("{MANIFEST}: {e}"))?;
    if m.name.trim().is_empty() {
        m.name = folder.to_string();
    }
    let mut seen = std::collections::HashSet::new();
    for c in &m.commands {
        if c.id.trim().is_empty() || c.run.trim().is_empty() {
            return Err(format!("{MANIFEST}: every command needs an \"id\" and a \"run\" line"));
        }
        if !seen.insert(c.id.clone()) {
            return Err(format!("{MANIFEST}: command id \"{}\" is used twice", c.id));
        }
    }
    Ok(m)
}

/// Every extension in `root`, sorted by label, with the problems found in the
/// ones that couldn't be loaded.
pub fn scan(root: &Path) -> (Vec<Plugin>, Vec<String>) {
    let mut plugins = Vec::new();
    let mut errors = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else { return (plugins, errors) };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let folder = entry.file_name().to_string_lossy().to_string();
        if folder.starts_with('.') {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(MANIFEST)) else {
            errors.push(format!("{folder}: no {MANIFEST}"));
            continue;
        };
        match parse_manifest(&text, &folder) {
            Ok(manifest) => plugins.push(Plugin { dir, manifest }),
            Err(e) => errors.push(format!("{folder}: {e}")),
        }
    }
    plugins.sort_by(|a, b| a.label().to_lowercase().cmp(&b.label().to_lowercase()));
    (plugins, errors)
}

// ------------------------------------------------------------------ protocol

#[derive(Clone, Debug, Default, Serialize)]
pub struct Selection {
    /// Byte offsets into `text`.
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// What QStar sends on stdin.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Request {
    /// "command", "save" or "open".
    pub event: String,
    /// The command id (for "command").
    pub command: Option<String>,
    pub root: Option<String>,
    pub file: Option<String>,
    pub language: Option<String>,
    pub text: Option<String>,
    pub selection: Option<Selection>,
    /// 1-based.
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// What an extension can ask QStar to do.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Replace the selection (or insert at the cursor when nothing is selected).
    ReplaceSelection { text: String },
    /// Insert at the cursor.
    Insert { text: String },
    /// Replace the whole document.
    ReplaceDocument { text: String },
    /// Show a notification; level is "info" (default), "success", "warning" or "error".
    Notify {
        message: String,
        #[serde(default)]
        level: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    /// Open a file (relative paths resolve against the project), optionally at a line.
    OpenFile {
        path: String,
        #[serde(default)]
        line: Option<u32>,
    },
    /// Open text in a new untitled tab.
    ShowOutput {
        text: String,
        #[serde(default)]
        language: Option<String>,
    },
    /// Run a command line in a new terminal.
    RunInTerminal { command: String },
    /// Open a URL in the built-in browser (`external: true` for the default browser).
    OpenUrl {
        url: String,
        #[serde(default)]
        external: bool,
    },
    /// Copy text to the clipboard.
    Copy { text: String },
}

/// Every action `type` this version understands.
pub const ACTION_TYPES: &[&str] = &[
    "replace_selection", "insert", "replace_document", "notify", "open_file",
    "show_output", "run_in_terminal", "open_url", "copy",
];

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    actions: Vec<serde_json::Value>,
}

/// Read a reply's actions. An action type this version doesn't know (from an
/// extension written for a newer QStar) is skipped; a known one that can't be
/// read is an error.
fn read_actions(values: Vec<serde_json::Value>) -> Result<Vec<Action>, String> {
    let mut actions = Vec::new();
    for value in values {
        match serde_json::from_value::<Action>(value.clone()) {
            Ok(action) => actions.push(action),
            Err(err) => match value.get("type").and_then(|t| t.as_str()) {
                Some(kind) if !ACTION_TYPES.contains(&kind) => {
                    log::warn!("extension asked for \"{kind}\", which this version of QStar doesn't have; skipped");
                }
                _ => return Err(format!("couldn't read the extension's reply: {err}")),
            },
        }
    }
    Ok(actions)
}

/// Turn an extension's stdout into actions.
pub fn parse_output(stdout: &str) -> Result<Vec<Action>, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('{') {
        return serde_json::from_str::<Response>(trimmed)
            .map_err(|e| format!("couldn't read the extension's reply: {e}"))
            .and_then(|r| read_actions(r.actions));
    }
    if trimmed.starts_with('[') {
        return serde_json::from_str::<Vec<serde_json::Value>>(trimmed)
            .map_err(|e| format!("couldn't read the extension's reply: {e}"))
            .and_then(read_actions);
    }
    Ok(vec![Action::Notify { message: trimmed.to_string(), level: None, title: None }])
}

/// Run one shell line with `request` on stdin. Blocking: call it off the UI thread.
pub fn invoke(plugin: &Plugin, run: &str, request: &Request) -> Result<Vec<Action>, String> {
    if let Some(tool) = run.strip_prefix("qstar-local:") {
        return crate::gallery::run(tool, request);
    }
    invoke_with(plugin, run, request, TIMEOUT)
}

/// Kill the command and everything it started (it runs in its own group).
#[cfg(unix)]
fn kill_group(pid: u32) {
    // SAFETY: plain syscall on a process group id we created.
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
}

/// Windows has no process groups to signal: taskkill /T ends the process
/// and everything it started.
#[cfg(windows)]
fn kill_group(pid: u32) {
    let _ = crate::util::cmd("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The Python command a new extension runs (Windows calls it `python`).
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

fn invoke_with(plugin: &Plugin, run: &str, request: &Request, timeout: Duration) -> Result<Vec<Action>, String> {
    #[cfg(unix)]
    let mut cmd = {
        use std::os::unix::process::CommandExt as _;
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        let mut cmd = crate::util::cmd(&shell);
        // Its own process group, so a timeout stops what it started too.
        cmd.process_group(0);
        // A login shell so tools from Homebrew, nvm, pyenv… are on PATH even when
        // QStar was started from the Dock.
        cmd.arg("-lc").arg(run);
        cmd
    };
    // Windows: cmd /S /C "…" runs what's between the outer quotes exactly
    // as written (handed over raw: Rust's quoting is for other programs).
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt as _;
        let mut cmd = crate::util::cmd(std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into()));
        cmd.raw_arg(format!("/D /S /C \"{run}\""));
        cmd
    };
    cmd.current_dir(&plugin.dir)
        .env("QSTAR_EXTENSION_DIR", &plugin.dir)
        .env("QSTAR_EVENT", &request.event)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(root) = &request.root {
        cmd.env("QSTAR_ROOT", root);
    }
    if let Some(file) = &request.file {
        cmd.env("QSTAR_FILE", file);
    }
    let mut child = cmd.spawn().map_err(|e| format!("couldn't start `{run}`: {e}"))?;
    let pid = child.id();
    let input = serde_json::to_vec(request).unwrap_or_default();
    // The writer isn't joined: a command that never reads stdin mustn't
    // hold us up (the write fails once its group is gone).
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let reader = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut s);
            }
            let _ = tx.send(s);
        });
        rx
    };
    let out_rx = reader(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let err_rx = reader(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > timeout => {
                kill_group(pid);
                let _ = child.wait();
                return Err(format!("`{run}` took longer than {}s and was stopped", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => return Err(e.to_string()),
        }
    };
    // Something it left running in the background may still hold the
    // output open; give it a moment, then stop it.
    let collect = |rx: &std::sync::mpsc::Receiver<String>| match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(s) => s,
        Err(_) => {
            kill_group(pid);
            rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
        }
    };
    let out = collect(&out_rx);
    let err = collect(&err_rx);
    if !status.success() {
        let detail = err.trim();
        let detail = if detail.is_empty() { out.trim() } else { detail };
        let detail: String = detail.chars().take(600).collect();
        return Err(if detail.is_empty() {
            format!("exited with {status}")
        } else {
            format!("exited with {status}: {detail}")
        });
    }
    parse_output(&out)
}

// ------------------------------------------------------------- management

/// Turn a display name into a folder name: "Word Count!" → "word-count".
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Create a ready-to-run starter extension and return its folder.
pub fn scaffold(root: &Path, display_name: &str) -> Result<PathBuf, String> {
    let name = slug(display_name);
    if name.is_empty() {
        return Err("Give the extension a name with letters or numbers".into());
    }
    let dir = root.join(&name);
    if dir.exists() {
        return Err(format!("An extension called \"{name}\" already exists"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let title = display_name.trim();
    let manifest = serde_json::json!({
        "name": name,
        "display_name": title,
        "version": "0.1.0",
        "description": "Describe what your tool does.",
        "author": "",
        "commands": [
            { "id": "shout", "title": format!("{title}: Uppercase Selection"), "run": format!("{PYTHON} main.py shout") },
            { "id": "stats", "title": format!("{title}: File Statistics"), "run": format!("{PYTHON} main.py stats") }
        ],
        "hooks": { "on_save": null, "on_open": null },
        "languages": []
    });
    let main_py = r#"#!/usr/bin/env python3
"""A QStar extension.

QStar writes a JSON request to stdin and reads a JSON reply from stdout.
Request fields: event ("command" | "save" | "open"), command, root, file,
language, text, selection {start, end, text}, line, column.

Reply with {"actions": [...]}. Action types:
  replace_selection {text}   insert {text}         replace_document {text}
  notify {message, level?, title?}                 open_file {path, line?}
  show_output {text, language?}                    run_in_terminal {command}
  open_url {url, external?}                        copy {text}
Printing plain text instead shows it as a notification.
"""
import json
import sys


def reply(*actions):
    print(json.dumps({"actions": list(actions)}))


def main():
    request = json.load(sys.stdin)
    command = sys.argv[1] if len(sys.argv) > 1 else request.get("command")
    text = request.get("text") or ""

    if command == "shout":
        selected = (request.get("selection") or {}).get("text") or ""
        if not selected:
            reply({"type": "notify", "message": "Select some text first", "level": "warning"})
            return
        reply({"type": "replace_selection", "text": selected.upper()})
    elif command == "stats":
        lines = text.count("\n") + (1 if text and not text.endswith("\n") else 0)
        words = len(text.split())
        reply({"type": "notify", "title": "File statistics",
               "message": f"{lines} lines, {words} words, {len(text)} characters"})
    else:
        reply({"type": "notify", "message": f"Unknown command: {command}", "level": "error"})


if __name__ == "__main__":
    main()
"#;
    let readme = format!(
        "# {title}\n\nA QStar extension. Edit `{MANIFEST}` to add commands and hooks, and `main.py` for what they do.\n\nAfter changing `{MANIFEST}`, run **Extensions: Reload** from the command palette.\nCommands can be written in any language: `run` is a shell line run in this folder.\n"
    );
    let write = |file: &str, body: &str| std::fs::write(dir.join(file), body).map_err(|e| e.to_string());
    write(MANIFEST, &serde_json::to_string_pretty(&manifest).unwrap_or_default())?;
    write("main.py", main_py)?;
    write("README.md", &readme)?;
    Ok(dir)
}

/// Folder name for a git URL: ".../word-count.git" → "word-count".
pub fn folder_for_git(url: &str) -> Option<String> {
    let last = url.trim().trim_end_matches('/').rsplit(['/', ':']).next()?;
    let name = slug(last.trim_end_matches(".git"));
    (!name.is_empty()).then_some(name)
}

/// Clone an extension from git. Blocking.
pub fn install_git(root: &Path, url: &str) -> Result<PathBuf, String> {
    if url.trim().starts_with('-') {
        return Err("That doesn't look like a git URL".into());
    }
    let folder = folder_for_git(url).ok_or("That doesn't look like a git URL")?;
    let dest = root.join(&folder);
    if dest.exists() {
        return Err(format!("\"{folder}\" is already installed"));
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let git = crate::formatter::find_tool("git").unwrap_or_else(|| PathBuf::from("git"));
    let out = crate::util::cmd(git)
        .args(["clone", "--depth", "1", "--", url.trim()])
        .arg(&dest)
        .output()
        .map_err(|e| format!("couldn't run git: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let manifest = std::fs::read_to_string(dest.join(MANIFEST));
    match manifest.map_err(|_| format!("the repository has no {MANIFEST}")).and_then(|t| parse_manifest(&t, &folder)) {
        Ok(_) => Ok(dest),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dest);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qstar-plugins-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Word Count!"), "word-count");
        assert_eq!(slug("  JSON -> YAML  "), "json-yaml");
        assert_eq!(slug("!!!"), "");
        assert_eq!(folder_for_git("https://github.com/a/word-count.git"), Some("word-count".into()));
        assert_eq!(folder_for_git("git@github.com:a/Tool"), Some("tool".into()));
    }

    #[test]
    fn manifest_rules() {
        let m = parse_manifest(r#"{"commands":[{"id":"a","title":"A","run":"echo"}]}"#, "folder").unwrap();
        assert_eq!(m.name, "folder");
        assert!(parse_manifest(r#"{"commands":[{"id":"a","run":""}]}"#, "x").is_err());
        assert!(parse_manifest(r#"{"commands":[{"id":"a","run":"x"},{"id":"a","run":"y"}]}"#, "x").is_err());
        assert!(parse_manifest("{nope", "x").is_err());
    }

    #[test]
    fn output_forms() {
        assert_eq!(parse_output("").unwrap(), vec![]);
        assert_eq!(
            parse_output("hello\n").unwrap(),
            vec![Action::Notify { message: "hello".into(), level: None, title: None }]
        );
        let a = parse_output(r#"{"actions":[{"type":"insert","text":"x"},{"type":"open_url","url":"u"}]}"#).unwrap();
        assert_eq!(a, vec![Action::Insert { text: "x".into() }, Action::OpenUrl { url: "u".into(), external: false }]);
        let b = parse_output(r#"[{"type":"copy","text":"c"}]"#).unwrap();
        assert_eq!(b, vec![Action::Copy { text: "c".into() }]);
        // An action from a newer QStar is skipped; a known one with missing fields is an error.
        assert_eq!(parse_output(r#"{"actions":[{"type":"explode"}]}"#).unwrap(), vec![]);
        assert!(parse_output(r#"{"actions":[{"type":"insert"}]}"#).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn scaffold_scan_and_invoke() {
        let root = tmp("scaffold");
        let dir = scaffold(&root, "My Tool").unwrap();
        assert!(scaffold(&root, "My Tool").is_err());
        std::fs::create_dir_all(root.join("broken")).unwrap();
        let (plugins, errors) = scan(&root);
        assert_eq!(plugins.len(), 1);
        assert_eq!(errors.len(), 1);
        assert_eq!(plugins[0].dir, dir);
        assert_eq!(plugins[0].label(), "My Tool");
        assert_eq!(plugins[0].manifest.commands.len(), 2);

        // A shell extension echoing part of its request back.
        let p = Plugin { dir: dir.clone(), manifest: plugins[0].manifest.clone() };
        let req = Request { event: "command".into(), command: Some("x".into()), ..Default::default() };
        let actions = invoke(&p, r#"cat > /dev/null; echo '{"actions":[{"type":"insert","text":"hi"}]}'"#, &req).unwrap();
        assert_eq!(actions, vec![Action::Insert { text: "hi".into() }]);
        let err = invoke(&p, "echo broken >&2; exit 3", &req).unwrap_err();
        assert!(err.contains("broken"), "{err}");
        let plain = invoke(&p, "cat >/dev/null; echo \"$QSTAR_EVENT\"", &req).unwrap();
        assert_eq!(plain, vec![Action::Notify { message: "command".into(), level: None, title: None }]);

        // A timeout stops what the command started, not just the shell.
        let marker = root.join("still-running");
        let slow = format!("(sleep 3; touch '{}') & sleep 60", marker.display());
        let t = Instant::now();
        let err = invoke_with(&p, &slow, &req, Duration::from_secs(1)).unwrap_err();
        assert!(err.contains("stopped"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        std::thread::sleep(Duration::from_secs(4));
        assert!(!marker.exists(), "a background process outlived the timeout");
        // A background process holding the output doesn't make us wait for it.
        let t = Instant::now();
        let quick = invoke_with(&p, "cat >/dev/null; (sleep 30) & echo done", &req, Duration::from_secs(20)).unwrap();
        assert_eq!(quick, vec![Action::Notify { message: "done".into(), level: None, title: None }]);
        assert!(t.elapsed() < Duration::from_secs(6), "waited {:?} for a background process", t.elapsed());
        assert!(install_git(&root, "--upload-pack=touch /tmp/x").is_err());

        if crate::util::cmd("python3").arg("--version").output().is_ok() {
            let req = Request {
                event: "command".into(),
                command: Some("shout".into()),
                text: Some("a b".into()),
                selection: Some(Selection { start: 0, end: 1, text: "a".into() }),
                ..Default::default()
            };
            let actions = invoke(&p, "python3 main.py shout", &req).unwrap();
            assert_eq!(actions, vec![Action::ReplaceSelection { text: "A".into() }]);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Windows: commands run through cmd exactly as written, get the
    /// request's details, and a timeout ends everything they started.
    #[test]
    #[cfg(windows)]
    fn windows_extensions_run_through_cmd() {
        let root = tmp("win");
        let dir = scaffold(&root, "My Tool").unwrap();
        let (plugins, _) = scan(&root);
        let p = Plugin { dir: dir.clone(), manifest: plugins[0].manifest.clone() };
        assert_eq!(p.manifest.commands[0].run, "python main.py shout");
        let req = Request { event: "command".into(), command: Some("x".into()), ..Default::default() };
        let actions = invoke(&p, r#"echo {"actions":[{"type":"insert","text":"hi there"}]}"#, &req).unwrap();
        assert_eq!(actions, vec![Action::Insert { text: "hi there".into() }]);
        let plain = invoke(&p, "echo %QSTAR_EVENT%", &req).unwrap();
        assert_eq!(plain, vec![Action::Notify { message: "command".into(), level: None, title: None }]);
        let err = invoke(&p, "echo broken 1>&2 & exit /b 3", &req).unwrap_err();
        assert!(err.contains("broken"), "{err}");

        let t = Instant::now();
        let err = invoke_with(&p, "ping -n 30 127.0.0.1 > nul", &req, Duration::from_secs(1)).unwrap_err();
        assert!(err.contains("stopped"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());

        let req = Request {
            event: "command".into(),
            command: Some("shout".into()),
            text: Some("a b".into()),
            selection: Some(Selection { start: 0, end: 1, text: "a".into() }),
            ..Default::default()
        };
        let actions = invoke(&p, &p.manifest.commands[0].run, &req).unwrap();
        assert_eq!(actions, vec![Action::ReplaceSelection { text: "A".into() }]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
