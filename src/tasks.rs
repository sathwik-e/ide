//! Project tasks: detects runnable scripts so they're one palette entry away.

use std::path::Path;

use crate::runner::Shell;

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectTask {
    pub label: String,
    pub command: String,
}

/// Windows names the Python command `python` (`python3` there is usually
/// only the Microsoft Store stand-in).
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

fn task(label: impl Into<String>, command: impl Into<String>) -> ProjectTask {
    ProjectTask { label: label.into(), command: command.into() }
}

/// A task named in a project file (an npm script, a deno or just recipe):
/// the label shows the name as written; the command quotes it, so a name
/// like `test;curl …|sh` is only ever a name.
fn named(shell: Shell, runner: &str, name: &str) -> ProjectTask {
    task(format!("{runner} {name}"), format!("{runner} {}", shell.quote(name)))
}

/// `here`: the tasks run on this computer, not on a server or in a
/// container, whose shell and paths are its own.
pub fn detect(root: &Path, here: bool) -> Vec<ProjectTask> {
    let shell = if here { Shell::LOCAL } else { Shell::Posix };
    let mut out = Vec::new();

    // npm / yarn / pnpm / bun scripts
    if let Ok(text) = std::fs::read_to_string(root.join("package.json")) {
        let runner = if root.join("bun.lockb").exists() || root.join("bun.lock").exists() {
            "bun run"
        } else if root.join("pnpm-lock.yaml").exists() {
            "pnpm run"
        } else if root.join("yarn.lock").exists() {
            "yarn"
        } else {
            "npm run"
        };
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(scripts) = json.get("scripts").and_then(|s| s.as_object()) {
                for name in scripts.keys() {
                    out.push(named(shell, runner, name));
                }
            }
        }
        if !root.join("node_modules").exists() {
            let install = runner.split(' ').next().unwrap_or("npm");
            out.push(task(format!("{install} install"), format!("{install} install")));
        }
    }

    // Deno tasks
    for file in ["deno.json", "deno.jsonc"] {
        if let Ok(text) = std::fs::read_to_string(root.join(file)) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(tasks) = json.get("tasks").and_then(|s| s.as_object()) {
                    for name in tasks.keys() {
                        out.push(named(shell, "deno task", name));
                    }
                }
            }
        }
    }

    if root.join("Cargo.toml").exists() {
        for (label, cmd) in [
            ("cargo run", "cargo run"),
            ("cargo build", "cargo build"),
            ("cargo test", "cargo test"),
            ("cargo check", "cargo check"),
            ("cargo clippy", "cargo clippy"),
            ("cargo build --release", "cargo build --release"),
        ] {
            out.push(task(label, cmd));
        }
    }

    if root.join("go.mod").exists() {
        out.push(task("go run .", "go run ."));
        out.push(task("go build ./...", "go build ./..."));
        out.push(task("go test ./...", "go test ./..."));
    }

    if root.join("Package.swift").exists() {
        out.push(task("swift build", "swift build"));
        out.push(task("swift run", "swift run"));
        out.push(task("swift test", "swift test"));
    }

    let python = crate::project::project_venv(&root.join("x.py"), Some(root))
        .filter(|_| here)
        .map_or(if here { PYTHON } else { "python3" }.to_string(), |p| shell.words(&[p.to_string_lossy().to_string()]));
    if root.join("pyproject.toml").exists() || root.join("requirements.txt").exists() {
        if root.join("requirements.txt").exists() {
            out.push(task("pip install -r requirements.txt", format!("{python} -m pip install -r requirements.txt")));
        }
        if root.join("tests").is_dir() || root.join("pytest.ini").exists() {
            out.push(task("pytest", format!("{python} -m pytest")));
        }
    }

    if crate::project::csproj(&root.join("x.cs"), Some(root)).is_some_and(|p| p.parent() == Some(root)) {
        out.extend(["dotnet run", "dotnet build", "dotnet test"].map(|c| task(c, c)));
    }
    if root.join("CMakeLists.txt").exists() {
        let then = |more: &str| shell.steps(&[format!("cmake -S . -B build{}", if here { crate::project::cmake_generator(root) } else { "" }), more.into()]);
        out.push(task("cmake: build", then("cmake --build build")));
        out.push(task("cmake: test", shell.steps(&["cmake --build build".into(), "ctest --test-dir build --output-on-failure".into()])));
    }
    let wrapper = |name: &str, plain: &str| if !root.join(name).exists() { plain.to_string() } else if shell == Shell::PowerShell { format!(".\\{name}{}", if plain == "mvn" { ".cmd" } else { ".bat" }) } else { format!("sh ./{name}") };
    if root.join("pom.xml").exists() {
        out.extend(["compile", "test", "package"].map(|c| task(format!("maven: {c}"), format!("{} {c}", wrapper("mvnw", "mvn")))));
    }
    if ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"].iter().any(|f| root.join(f).exists()) {
        out.extend(["run", "build", "test"].map(|c| task(format!("gradle: {c}"), format!("{} {c}", wrapper("gradlew", "gradle")))));
    }

    for file in ["Makefile", "makefile", "GNUmakefile"] {
        if let Ok(text) = std::fs::read_to_string(root.join(file)) {
            for line in text.lines() {
                if let Some((name, _)) = line.split_once(':') {
                    let name = name.trim();
                    let valid = !name.is_empty()
                        && !line.starts_with(['\t', ' ', '.', '#'])
                        && !line.contains(":=")
                        && name.chars().all(|c| c.is_alphanumeric() || "-_/".contains(c));
                    if valid {
                        out.push(named(shell, "make", name));
                    }
                }
            }
            break;
        }
    }

    if let Ok(text) = std::fs::read_to_string(root.join("justfile")).or_else(|_| std::fs::read_to_string(root.join("Justfile"))) {
        for line in text.lines() {
            if line.starts_with(|c: char| c.is_alphanumeric()) {
                if let Some((name, _)) = line.split_once(':') {
                    let name = name.split_whitespace().next().unwrap_or("");
                    if !name.is_empty() && !line.contains(":=") {
                        out.push(named(shell, "just", name));
                    }
                }
            }
        }
    }

    // Unreal Engine: UnrealBuildTool for each target, project files, the editor.
    if let Some(project) = crate::unreal::load(root) {
        if let Ok(engine) = crate::unreal::find_engine(&project.association, &project.dir, &crate::unreal::Places::system()) {
            out.extend(crate::unreal::tasks(&engine, &project, crate::unreal::Host::THIS, shell).into_iter().map(|(l, c)| task(l, c)));
        }
    }

    if root.join("docker-compose.yml").exists() || root.join("compose.yaml").exists() {
        out.push(task("docker compose up", "docker compose up"));
    }

    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_npm_cargo_and_make() {
        let dir = std::env::temp_dir().join(format!("qstar-tasks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"dev":"vite","test":"vitest"}}"#).unwrap();
        std::fs::write(dir.join("yarn.lock"), "").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]").unwrap();
        std::fs::write(dir.join("Makefile"), "build:\n\tcc x.c\n.PHONY: build\nX := 1\n").unwrap();
        let tasks = detect(&dir, true);
        let labels: Vec<_> = tasks.iter().map(|t| t.label.as_str()).collect();
        assert!(labels.contains(&"yarn dev"));
        assert!(labels.contains(&"cargo test"));
        assert!(labels.contains(&"make build"));
        assert!(!labels.iter().any(|l| l.contains("PHONY") || l.contains("X")));
        assert!(tasks.iter().any(|t| t.command == "yarn dev"), "plain names stay unquoted");
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"t;touch pwned":"x"}}"#).unwrap();
        let tasks = detect(&dir, true);
        let t = tasks.iter().find(|t| t.label == "yarn t;touch pwned").expect("label shows the name");
        assert_eq!(t.command, "yarn 't;touch pwned'");
        let _ = std::fs::remove_dir_all(dir);
    }
}
