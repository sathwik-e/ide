//! Optional local tool setup. Only this compiled catalogue contributes
//! command arguments. Project settings, PATH entries and file names never do.
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Mac,
    Linux,
}
pub const LOCAL: Platform = if cfg!(windows) {
    Platform::Windows
} else if cfg!(target_os = "macos") {
    Platform::Mac
} else {
    Platform::Linux
};

#[derive(Clone, Debug)]
pub struct Entry {
    pub command: &'static str,
    pub package: &'static str,
    pub present: bool,
}

pub fn catalog(platform: Platform, mut present: impl FnMut(&str) -> bool) -> Vec<Entry> {
    let column = match platform {
        Platform::Windows => 1,
        Platform::Mac => 2,
        Platform::Linux => 3,
    };
    include_str!("tool_catalog.tsv")
        .lines()
        .filter(|s| !s.starts_with('#'))
        .filter_map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            let package = fields[column];
            if package == "." {
                return None;
            }
            Some(Entry {
                command: fields[0],
                package,
                present: present(fields[0]),
            })
        })
        .collect()
}

pub fn scan() -> Vec<Entry> {
    // Only check filesystem entries. Do not run programs discovered in PATH.
    #[cfg(target_os = "macos")]
    let apple = crate::util::cmd("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .is_ok_and(|v| v.status.success());
    catalog(LOCAL, |name| {
        crate::util::path_candidates(name).into_iter().any(|p| {
            if !p.is_absolute() || !p.is_file() {
                return false;
            }
            #[cfg(target_os = "macos")]
            if !apple
                && p.starts_with("/usr/bin")
                && matches!(
                    name,
                    "python3"
                        | "cc"
                        | "c++"
                        | "make"
                        | "git"
                        | "swift"
                        | "sourcekit-lsp"
                        | "lldb-dap"
                )
            {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if !p
                    .metadata()
                    .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
                {
                    return false;
                }
            }
            !(cfg!(windows) && name == "python" && crate::runner::is_store_python_stub(&p))
        })
    })
}

impl Entry {
    pub fn source(&self, platform: Platform) -> String {
        match self.package {
            "-" => "Separate setup".into(),
            "system" => "Operating system".into(),
            "apple" => "Apple Command Line Tools".into(),
            x if x.contains(':') => x.replace(':', " / "),
            x => format!(
                "{} / {x}",
                match platform {
                    Platform::Windows => "WinGet",
                    Platform::Mac => "Homebrew",
                    Platform::Linux => "APT",
                }
            ),
        }
    }
}

// Static package names only, even if a future catalogue edit is malformed.
fn valid(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@/._+-".contains(&b))
}

pub fn script(platform: Platform, entries: &[Entry]) -> String {
    let mut packages = Vec::new();
    let mut seen = BTreeSet::new();
    for item in entries {
        if matches!(item.package, "system" | "-") {
            continue;
        }
        for value in item.package.split_ascii_whitespace() {
            if seen.insert(value) {
                packages.push(value);
            }
        }
    }
    // The language package managers need the runtimes installed first.
    let mut native = Vec::new();
    let mut addons = Vec::new();
    for value in packages {
        let (kind, name) = value.split_once(':').unwrap_or(("", value));
        if !valid(name) {
            continue;
        }
        let command = match kind {
            "npm" if platform == Platform::Windows => {
                format!("npm.cmd install --global '{name}@latest'")
            }
            "npm" => format!("npm install --global {name}@latest"),
            "pip" if platform == Platform::Windows => {
                format!("python -m pip install --user --upgrade {name}")
            }
            "rustup" => format!("rustup component add {name}"),
            "cargo" => format!("cargo install --locked {name}"),
            "gem" => format!("gem install --user-install --no-document {name}"),
            "dotnet" => format!("dotnet tool update --global {name}"),
            "go" => format!("go install {name}@latest"),
            "cask" if platform == Platform::Mac => {
                native.push(format!("--cask {name}"));
                continue;
            }
            "" => {
                native.push(name.to_owned());
                continue;
            }
            _ => continue,
        };
        addons.push(command);
    }
    if platform == Platform::Windows {
        // PowerShell 5.1. Keep each failure visible and continue unrelated packages.
        // WinGet install upgrades an existing package unless --no-upgrade is set.
        let steps = addons.iter().enumerate().map(|(i,cmd)| {
            let step=i+1;
            format!("Write-Host 'Add-on {step}'\ntry {{ {cmd}; if ($LASTEXITCODE -ne 0) {{ throw 'Nonzero exit' }} }} catch {{ $failed += 'Add-on {step}'; Write-Warning $_ }}")
        }).collect::<Vec<_>>().join("\n");
        return WINDOWS
            .replace("PACKAGES", &native.join(" "))
            .replace("ADDONS", &steps);
    }
    let mut out = String::from("failed=()\nrun() { \"$@\" || failed+=(\"$*\"); }\n");
    match platform {
        Platform::Mac => {
            if native.iter().any(|v| v == "apple") {
                out.push_str(APPLE);
            }
            out.push_str("if command -v brew >/dev/null; then\nrun brew update\nexport HOMEBREW_NO_AUTO_UPDATE=1\nunset HOMEBREW_NO_INSTALL_UPGRADE\n");
            for name in native.iter().filter(|v| v.as_str() != "apple") {
                if let Some(cask) = name.strip_prefix("--cask ") {
                    out.push_str(&format!("if brew list --cask {cask} >/dev/null 2>&1; then run brew upgrade --cask {cask}; else run brew install --cask {cask}; fi\n"));
                } else {
                    out.push_str(&format!("run brew install {name}\n"));
                }
            }
            out.push_str("else failed+=('Install Homebrew from https://brew.sh and retry'); fi\n");
        }
        Platform::Linux => {
            out.push_str("if command -v apt-get >/dev/null && sudo apt-get update; then\n");
            for name in native {
                out.push_str(&format!("run sudo apt-get -y install --no-remove {name}\n"));
            }
            out.push_str("else failed+=('APT unavailable or package index refresh failed'); fi\n");
        }
        _ => unreachable!(),
    }
    for cmd in addons {
        out.push_str(&format!("run {cmd}\n"));
    }
    out.push_str("if (( ${#failed[@]} )); then printf 'Needs attention: %s\\n' \"${failed[@]}\"; fi\necho 'Restart QStar and review development tools again to verify installed commands.'\nread -r -p 'Press Return to close.' _\n");
    out
}
const APPLE: &str = r#"if ! /usr/bin/xcode-select -p >/dev/null 2>&1; then
  run /usr/bin/xcode-select --install
  read -r -p 'Finish the Apple installer, then press Return to continue.' _
else
  echo 'Checking for Apple Command Line Tools updates'
  while IFS= read -r label; do
    case "$label" in "Command Line Tools for Xcode"*) run sudo /usr/sbin/softwareupdate --install "$label";; esac
  done < <(/usr/sbin/softwareupdate --list | sed -n 's/^.*Label: \(Command Line Tools for Xcode.*\)$/\1/p')
fi
"#;
const WINDOWS: &str = r#"$failed = @()
$winget = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\winget.exe'
if (Test-Path -LiteralPath $winget) {
  foreach ($id in 'PACKAGES'.Split(' ')) {
    & $winget install --source winget --exact --id $id
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) { $failed += "$id ($LASTEXITCODE)" }
  }
} else { $failed += 'Install Microsoft App Installer for WinGet and retry' }
$env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User')
ADDONS
$failed | ForEach-Object { Write-Warning "Needs attention: $_" }
Write-Host 'Restart QStar and review development tools again to verify installed commands.'
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_pc_and_upgrade_use_the_same_scoped_packages() {
        for os in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let empty = catalog(os, |_| false);
            let full = catalog(os, |_| true);
            assert!(empty.iter().all(|x| !x.present));
            assert!(full.iter().all(|x| x.present));
            let script = script(os, &empty);
            assert_eq!(script, super::script(os, &full));
            assert!(!script.contains("upgrade --all"));
            let (python, cpp) = match os {
                Platform::Windows => ("Python.Python.", "BrechtSanders.WinLibs."),
                Platform::Mac => ("brew install python\n", "xcode-select --install"),
                Platform::Linux => ("install --no-remove python3\n", "build-essential"),
            };
            assert!(script.contains(python));
            assert_eq!(script.matches(cpp).count(), 1);
            assert_eq!(
                script
                    .matches("vscode-langservers-extracted@latest")
                    .count(),
                1
            );
            let commands: BTreeSet<_> = empty.iter().map(|x| x.command).collect();
            assert_eq!(commands.len(), empty.len());
            for name in [
                "node",
                "java",
                "go",
                "clangd",
                "git",
                "prettier",
                "rustc",
                "pyright-langserver",
            ] {
                assert!(commands.contains(name));
            }
            for row in empty {
                for package in row.package.split_ascii_whitespace() {
                    assert!(
                        package == "-" || valid(package.split_once(':').map_or(package, |x| x.1))
                    );
                }
            }
        }
    }
    #[test]
    fn untrusted_package_names_cannot_add_commands() {
        for arg in ["--all", "a;exit", "a|sh", "$(bad)", "a'b", "\\path", ""] {
            assert!(!valid(arg));
        }
    }
    #[cfg(unix)]
    #[test]
    fn simulate_an_unavailable_package_and_continue() {
        for platform in [Platform::Mac, Platform::Linux] {
            let entries = catalog(platform, |_| false)
                .into_iter()
                .filter(|e| e.package != "apple")
                .collect::<Vec<_>>();
            let body = script(platform, &entries);
            let mock = r#"
                export PATH=/nonexistent
                brew() { echo "brew $*"; [[ "$*" != 'install python' ]]; }
                sudo() { echo "sudo $*"; [[ "$*" != *' python3' ]]; }
                apt-get() { return 0; }
                npm() { echo "npm $*"; }
                gem() { :; }
                go() { :; }
                cargo() { :; }
                dotnet() { :; }
            "#;
            let output = std::process::Command::new("/bin/bash")
                .env_clear()
                .args(["-c", &format!("{mock}\n{body}")])
                .output()
                .unwrap();
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.contains("Needs attention:") && text.contains("python"));
            assert!(text.contains("npm install --global prettier@latest"));
            assert!(output.stderr.is_empty(), "{:?}", output.stderr);
        }
    }
    #[cfg(windows)]
    #[test]
    fn powershell_parses_the_install_plan_without_executing_it() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let text = script(Platform::Windows, &catalog(Platform::Windows, |_| false));
        let mut ps = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$null=[scriptblock]::Create([Console]::In.ReadToEnd()); if (!$?) { exit 1 }",
            ])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        ps.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        assert!(ps.wait().unwrap().success());
    }

    #[cfg(unix)]
    #[test]
    fn unix_plans_parse_without_running() {
        for os in [Platform::Mac, Platform::Linux] {
            let text = script(os, &catalog(os, |_| false));
            assert!(
                std::process::Command::new("/bin/bash")
                    .args(["-n", "-c", &text])
                    .status()
                    .unwrap()
                    .success()
            );
        }
    }
}
