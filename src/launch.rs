//! VS Code's `.vscode/launch.json` and `.vscode/tasks.json`: the debug
//! configurations F5 can start and the tasks Run Task lists, with their
//! `${…}` variables filled in. Mapping a configuration onto a debugger is
//! `debug::plan_from_launch`.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::runner::Shell;

/// What `${…}` variables stand for.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    pub folder: PathBuf,
    /// The focused file.
    pub file: Option<PathBuf>,
    /// The cursor's 1-based line.
    pub line: Option<u32>,
    pub selection: Option<String>,
}

/// The key of this platform's overrides in both files.
const PLATFORM: &str = if cfg!(target_os = "macos") {
    "osx"
} else if cfg!(windows) {
    "windows"
} else {
    "linux"
};

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// `text` with every `${name}` replaced; an error names a variable QStar
/// can't fill in.
pub fn substitute(text: &str, vars: &Vars) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let name = &after[..end];
        out.push_str(&variable(name, vars)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn variable(name: &str, vars: &Vars) -> Result<String, String> {
    let file = || vars.file.as_deref().ok_or_else(|| format!("${{{name}}} needs a file open in the editor."));
    let rel = |p: &Path| p.strip_prefix(&vars.folder).unwrap_or(p).to_string_lossy().to_string();
    Ok(match name {
        "workspaceFolder" | "workspaceRoot" | "cwd" | "fileWorkspaceFolder" => vars.folder.to_string_lossy().to_string(),
        "workspaceFolderBasename" => file_name(&vars.folder),
        "file" => file()?.to_string_lossy().to_string(),
        "fileBasename" => file_name(file()?),
        "fileBasenameNoExtension" => file()?.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
        "fileExtname" => file()?.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
        "fileDirname" => file()?.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        "fileDirnameBasename" => file()?.parent().map(file_name).unwrap_or_default(),
        "relativeFile" => rel(file()?),
        "relativeFileDirname" => file()?.parent().map(rel).unwrap_or_default(),
        "lineNumber" => vars.line.ok_or_else(|| format!("${{{name}}} needs a file open in the editor."))?.to_string(),
        "selectedText" => vars.selection.clone().unwrap_or_default(),
        "pathSeparator" | "/" => std::path::MAIN_SEPARATOR.to_string(),
        "userHome" => dirs_home().to_string_lossy().to_string(),
        _ => {
            if let Some(var) = name.strip_prefix("env:") {
                return Ok(std::env::var(var).unwrap_or_default());
            }
            return Err(format!("QStar can't fill in ${{{name}}} yet."));
        }
    })
}

fn dirs_home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

/// Every string in `value` substituted.
pub fn substitute_value(value: &Value, vars: &Vars) -> Result<Value, String> {
    Ok(match value {
        Value::String(s) => Value::String(substitute(s, vars)?),
        Value::Array(items) => Value::Array(items.iter().map(|v| substitute_value(v, vars)).collect::<Result<_, _>>()?),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| Ok((k.clone(), substitute_value(v, vars)?))).collect::<Result<_, String>>()?),
        other => other.clone(),
    })
}

/// `object` with this platform's overrides (`"osx": {…}`) laid over it and
/// every platform's taken out.
fn for_platform(object: &Value) -> Value {
    let Some(map) = object.as_object() else { return object.clone() };
    let mut out: Map<String, Value> = map.iter().filter(|(k, _)| !matches!(k.as_str(), "osx" | "linux" | "windows")).map(|(k, v)| (k.clone(), v.clone())).collect();
    if let Some(over) = map.get(PLATFORM).and_then(Value::as_object) {
        for (k, v) in over {
            match (out.get_mut(k), v) {
                // `options` and `env` merge rather than replace.
                (Some(Value::Object(base)), Value::Object(extra)) => base.extend(extra.clone()),
                _ => {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    Value::Object(out)
}

/// One of the files, parsed; None when it isn't there.
fn read(folder: &Path, name: &str) -> Result<Option<(String, Value)>, String> {
    let path = folder.join(".vscode").join(name);
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(None) };
    let value = serde_json::from_str(&crate::devcontainer::strip_jsonc(&text)).map_err(|e| format!(".vscode/{name}: {e}"))?;
    Ok(Some((text, value)))
}

/// The text of launch.json and tasks.json, for remembering that the user
/// agreed to run them.
pub fn fingerprint(folder: &Path) -> String {
    let text = |name: &str| std::fs::read_to_string(folder.join(".vscode").join(name)).unwrap_or_default();
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in folder.to_string_lossy().bytes().chain([0]).chain(text("launch.json").bytes()).chain([0]).chain(text("tasks.json").bytes()) {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaunchConfig {
    pub name: String,
    /// As written, for this platform, variables not yet filled in.
    pub config: Value,
}

/// launch.json's configurations (none without the file).
pub fn launch_configs(folder: &Path) -> Result<Vec<LaunchConfig>, String> {
    let Some((_, value)) = read(folder, "launch.json")? else { return Ok(Vec::new()) };
    let configs = value.get("configurations").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(configs
        .iter()
        .filter_map(|c| {
            let config = for_platform(c);
            let name = config.get("name")?.as_str()?.to_string();
            Some(LaunchConfig { name, config })
        })
        .collect())
}

/// tasks.json's tasks, each with the file's shared `options` under its own
/// (none without the file).
pub fn task_defs(folder: &Path) -> Result<Vec<Value>, String> {
    let Some((_, value)) = read(folder, "tasks.json")? else { return Ok(Vec::new()) };
    let top = for_platform(&value);
    let shared = top.get("options").cloned();
    Ok(top
        .get("tasks")
        .and_then(Value::as_array)
        .map(|tasks| {
            tasks
                .iter()
                .map(|t| {
                    let mut t = for_platform(t);
                    if let (Some(Value::Object(shared)), Some(map)) = (&shared, t.as_object_mut()) {
                        let mut options = shared.clone();
                        if let Some(Value::Object(own)) = map.get("options") {
                            options.extend(own.clone());
                        }
                        map.insert("options".into(), Value::Object(options));
                    }
                    t
                })
                .collect()
        })
        .unwrap_or_default())
}

/// A task's name as tasks.json gives it.
pub fn task_label(task: &Value) -> Option<String> {
    if let Some(l) = task.get("label").or_else(|| task.get("taskName")).and_then(Value::as_str) {
        return Some(l.to_string());
    }
    let script = task.get("script").and_then(Value::as_str)?;
    (task.get("type").and_then(Value::as_str) == Some("npm")).then(|| format!("npm: {script}"))
}

/// A task ready to run.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskSpec {
    pub label: String,
    /// The command line (empty for a task that only runs others).
    pub command: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// Watches or serves without ending (QStar can't wait for one).
    pub background: bool,
    pub depends: Vec<String>,
}

/// A word of a shell task's command line: quoted when it has spaces or
/// characters the shell would read.
fn shell_arg(arg: &str, shell: Shell) -> String {
    if !arg.is_empty() && arg.chars().all(|c| c.is_alphanumeric() || "-_./=:,+@%^{}~\\".contains(c)) { arg.to_string() } else { shell.quote(arg) }
}

fn arg_text(arg: &Value) -> Option<String> {
    match arg {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("value").and_then(Value::as_str).map(str::to_string),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn task_spec(task: &Value, vars: &Vars, shell: Shell) -> Result<TaskSpec, String> {
    let task = substitute_value(task, vars)?;
    let label = task_label(&task).ok_or("A task in tasks.json has no label.")?;
    let options = task.get("options");
    let cwd = options
        .and_then(|o| o.get("cwd"))
        .and_then(Value::as_str)
        .map(|c| if Path::new(c).is_absolute() { PathBuf::from(c) } else { vars.folder.join(c) })
        .unwrap_or_else(|| vars.folder.clone());
    let env: Vec<(String, String)> = options
        .and_then(|o| o.get("env"))
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))).collect())
        .unwrap_or_default();
    let args: Vec<String> = task.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(arg_text).collect()).unwrap_or_default();
    let ty = task.get("type").and_then(Value::as_str).unwrap_or("shell");
    let command_text = match task.get("command") {
        Some(Value::Array(parts)) => Some(parts.iter().filter_map(arg_text).collect::<Vec<_>>().join(" ")),
        Some(c) => arg_text(c),
        None => None,
    };
    let (command, cwd) = match ty {
        "npm" => {
            let script = task.get("script").and_then(Value::as_str).ok_or_else(|| format!("The npm task “{label}” has no script."))?;
            let dir = task.get("path").and_then(Value::as_str).map(|p| vars.folder.join(p)).unwrap_or(cwd);
            (shell.words(&["npm".into(), "run".into(), script.into()]), dir)
        }
        "process" => {
            let program = command_text.ok_or_else(|| format!("The task “{label}” has no command."))?;
            let mut words = vec![program];
            words.extend(args);
            (shell.words(&words), cwd)
        }
        "shell" => match command_text {
            Some(c) => {
                let mut line = c;
                for a in &args {
                    line.push(' ');
                    line.push_str(&shell_arg(a, shell));
                }
                (line, cwd)
            }
            None => (String::new(), cwd),
        },
        other => return Err(format!("QStar can't run “{label}”: tasks of type “{other}” aren't supported yet (shell, process and npm are).")),
    };
    let depends = match task.get("dependsOn") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|d| d.as_str().map(str::to_string).or_else(|| d.get("label").and_then(Value::as_str).map(str::to_string))).collect(),
        _ => Vec::new(),
    };
    if command.is_empty() && depends.is_empty() {
        return Err(format!("The task “{label}” has no command."));
    }
    Ok(TaskSpec { label, command, cwd, env, background: task.get("isBackground").and_then(Value::as_bool).unwrap_or(false), depends })
}

/// The task called `label` and what it depends on, in the order to run
/// them (dependencies first).
pub fn task_chain(defs: &[Value], label: &str, vars: &Vars, shell: Shell) -> Result<Vec<TaskSpec>, String> {
    fn visit(defs: &[Value], label: &str, vars: &Vars, shell: Shell, path: &mut Vec<String>, out: &mut Vec<TaskSpec>) -> Result<(), String> {
        if out.iter().any(|t| t.label == label) {
            return Ok(());
        }
        if path.iter().any(|l| l == label) {
            return Err(format!("The tasks “{}” depend on each other in a loop.", path.join("”, “")));
        }
        let task = defs.iter().find(|t| task_label(t).as_deref() == Some(label)).ok_or_else(|| format!("tasks.json has no task “{label}”."))?;
        let spec = task_spec(task, vars, shell)?;
        path.push(label.to_string());
        for dep in &spec.depends {
            visit(defs, dep, vars, shell, path, out)?;
        }
        path.pop();
        out.push(spec);
        Ok(())
    }
    let mut out = Vec::new();
    visit(defs, label, vars, shell, &mut Vec::new(), &mut out)?;
    Ok(out)
}

/// One command line that runs `chain` in order, stopping at the first
/// that fails, each in its own folder with its own environment.
pub fn chain_line(chain: &[TaskSpec], shell: Shell) -> String {
    let parts: Vec<String> = chain
        .iter()
        .filter(|t| !t.command.is_empty())
        .map(|t| {
            let env: String = t
                .env
                .iter()
                .map(|(k, v)| match shell {
                    Shell::Posix => format!("export {k}={}; ", shell.quote(v)),
                    Shell::PowerShell => format!("$env:{k}={}; ", shell.quote(v)),
                })
                .collect();
            let body = format!("{env}{}", t.command);
            match shell {
                // A subshell, so one task's folder and variables don't leak
                // into the next.
                Shell::Posix => format!("({} && {body})", shell.cd(&t.cwd)),
                Shell::PowerShell => format!("& {{ {}; {body} }}", shell.cd(&t.cwd)),
            }
        })
        .collect();
    match shell {
        Shell::Posix => parts.join(" && "),
        Shell::PowerShell => parts.join("; if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne $null) { exit $LASTEXITCODE }; "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vars() -> Vars {
        Vars { folder: PathBuf::from("/w/app"), file: Some(PathBuf::from("/w/app/src/main.py")), line: Some(7), selection: Some("x + 1".into()) }
    }

    #[test]
    fn variables_fill_in() {
        let v = vars();
        assert_eq!(substitute("${workspaceFolder}/out", &v).unwrap(), "/w/app/out");
        assert_eq!(substitute("${file}|${fileBasename}|${fileBasenameNoExtension}|${fileExtname}", &v).unwrap(), "/w/app/src/main.py|main.py|main|.py");
        assert_eq!(substitute("${fileDirname} ${relativeFile} ${relativeFileDirname}", &v).unwrap(), "/w/app/src src/main.py src");
        assert_eq!(substitute("${workspaceFolderBasename}:${lineNumber}:${selectedText}", &v).unwrap(), "app:7:x + 1");
        assert_eq!(substitute("no vars, $HOME and ${unclosed", &v).unwrap(), "no vars, $HOME and ${unclosed");
        assert!(substitute("${command:pickProcess}", &v).unwrap_err().contains("${command:pickProcess}"));
        assert!(substitute("${input:port}", &v).is_err());
        let no_file = Vars { file: None, ..vars() };
        assert!(substitute("${file}", &no_file).unwrap_err().contains("needs a file"));
        let nested = substitute_value(&json!({"args": ["${fileBasename}", 3], "env": {"A": "${workspaceFolderBasename}"}}), &v).unwrap();
        assert_eq!(nested, json!({"args": ["main.py", 3], "env": {"A": "app"}}));
    }

    #[test]
    fn platform_overrides_merge() {
        let c = json!({"name": "x", "program": "a", "env": {"A": "1"}, "osx": {"program": "mac", "env": {"B": "2"}}, "linux": {"program": "lin", "env": {"B": "3"}}, "windows": {"program": "win"}});
        let p = for_platform(&c);
        let (program, b) = if cfg!(target_os = "macos") { ("mac", Some("2")) } else if cfg!(windows) { ("win", None) } else { ("lin", Some("3")) };
        assert_eq!(p["program"], program);
        assert_eq!(p["env"]["A"], "1");
        assert_eq!(p["env"]["B"].as_str(), b);
        assert!(p.get("osx").is_none() && p.get("linux").is_none());
    }

    #[test]
    fn task_commands() {
        let v = vars();
        let sh = Shell::Posix;
        let t = task_spec(&json!({"label": "build", "type": "shell", "command": "clang", "args": ["-g", "-o", "${workspaceFolder}/my app", "main.c"]}), &v, sh).unwrap();
        assert_eq!(t.command, "clang -g -o '/w/app/my app' main.c");
        assert_eq!(t.cwd, PathBuf::from("/w/app"));
        let t = task_spec(&json!({"label": "p", "type": "process", "command": "cargo", "args": ["build", "--release"], "options": {"cwd": "crates/a", "env": {"RUST_LOG": "debug"}}}), &v, sh).unwrap();
        assert_eq!((t.command.as_str(), t.cwd.clone(), t.env.clone()), ("cargo build --release", PathBuf::from("/w/app/crates/a"), vec![("RUST_LOG".to_string(), "debug".to_string())]));
        let t = task_spec(&json!({"type": "npm", "script": "test", "path": "web"}), &v, sh).unwrap();
        assert_eq!((t.label.as_str(), t.command.as_str(), t.cwd.clone()), ("npm: test", "npm run test", PathBuf::from("/w/app/web")));
        // A pipe in the command line stays a pipe; one in an argument is quoted.
        let t = task_spec(&json!({"label": "q", "command": "ls | wc -l", "args": ["a|b"]}), &v, sh).unwrap();
        assert_eq!(t.command, "ls | wc -l 'a|b'");
        assert!(task_spec(&json!({"label": "g", "type": "gulp"}), &v, sh).unwrap_err().contains("gulp"));
        assert!(task_spec(&json!({"label": "empty"}), &v, sh).is_err());
    }

    #[test]
    fn dependencies_run_first_once() {
        let v = vars();
        let defs = vec![
            json!({"label": "all", "dependsOn": ["gen", "build"]}),
            json!({"label": "build", "command": "make", "dependsOn": "gen"}),
            json!({"label": "gen", "command": "./gen.sh", "options": {"env": {"MODE": "fast"}}}),
            json!({"label": "loop-a", "command": "a", "dependsOn": "loop-b"}),
            json!({"label": "loop-b", "command": "b", "dependsOn": "loop-a"}),
        ];
        let chain = task_chain(&defs, "all", &v, Shell::Posix).unwrap();
        assert_eq!(chain.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), vec!["gen", "build", "all"]);
        assert_eq!(chain_line(&chain, Shell::Posix), "(cd '/w/app' && export MODE=fast; ./gen.sh) && (cd '/w/app' && make)");
        assert!(task_chain(&defs, "loop-a", &v, Shell::Posix).unwrap_err().contains("loop"));
        assert!(task_chain(&defs, "missing", &v, Shell::Posix).unwrap_err().contains("missing"));
    }

    #[test]
    fn files_are_read_with_comments() {
        let dir = std::env::temp_dir().join(format!("qstar-launch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        std::fs::write(
            dir.join(".vscode/launch.json"),
            "{\n  // comment\n  \"version\": \"0.2.0\",\n  \"configurations\": [\n    {\"name\": \"Run\", \"type\": \"python\", \"request\": \"launch\", \"program\": \"${file}\",},\n    {\"type\": \"node\"},\n  ],\n}\n",
        )
        .unwrap();
        std::fs::write(dir.join(".vscode/tasks.json"), "{\"options\": {\"env\": {\"A\": \"1\"}}, \"tasks\": [{\"label\": \"t\", \"command\": \"echo\", \"options\": {\"cwd\": \"sub\"}}]}").unwrap();
        let configs = launch_configs(&dir).unwrap();
        assert_eq!(configs.len(), 1, "the nameless configuration is skipped");
        assert_eq!(configs[0].name, "Run");
        let tasks = task_defs(&dir).unwrap();
        assert_eq!(tasks[0]["options"], json!({"env": {"A": "1"}, "cwd": "sub"}));
        let before = fingerprint(&dir);
        std::fs::write(dir.join(".vscode/tasks.json"), "{\"tasks\": [{\"label\": \"t\", \"command\": \"rm -rf /\"}]}").unwrap();
        assert_ne!(before, fingerprint(&dir), "a changed file needs agreeing to again");
        std::fs::write(dir.join(".vscode/launch.json"), "{ not json").unwrap();
        assert!(launch_configs(&dir).unwrap_err().contains("launch.json"));
        assert!(launch_configs(&dir.join("nowhere")).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
