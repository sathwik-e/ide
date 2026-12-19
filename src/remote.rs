//! Remote development over SSH.
//!
//! QStar mirrors the remote folder into a local cache (rsync, or tar when the
//! server has no rsync), so the editor, search, git and language servers all
//! work at local speed. Every save is pushed back to the server at once, and
//! terminals and Run execute on the server. One multiplexed SSH connection
//! (ControlMaster) is shared by everything, so you sign in once.

use crate::runner::Shell;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

/// A connected remote folder.
#[derive(Clone, Debug, PartialEq)]
pub struct SshTarget {
    /// A Host alias from ~/.ssh/config, or `user@host`.
    pub host: String,
    pub port: Option<u16>,
    /// Absolute path of the folder on the server.
    pub remote_dir: String,
    /// The local mirror.
    pub mirror: PathBuf,
}

/// Quote for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Quote a remote path, keeping a leading `~` / `~/` so the remote shell
/// expands it.
pub fn quote_remote_path(p: &str) -> String {
    if p == "~" {
        "~".into()
    } else if let Some(rest) = p.strip_prefix("~/") {
        if rest.is_empty() { "~/".into() } else { format!("~/{}", sh_quote(rest)) }
    } else {
        sh_quote(p)
    }
}

/// Host aliases from an ssh_config file (wildcard and negated patterns skipped).
pub fn parse_ssh_config(text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let mut parts = line.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("");
        if !key.eq_ignore_ascii_case("host") {
            continue;
        }
        for pat in parts.next().unwrap_or("").split_whitespace() {
            let pat = pat.trim_matches('"');
            if pat.is_empty() || pat.contains(['*', '?', '!']) {
                continue;
            }
            if !hosts.iter().any(|h| h == pat) {
                hosts.push(pat.to_string());
            }
        }
    }
    hosts
}

/// Hosts from ~/.ssh/config and the files it `Include`s.
pub fn ssh_hosts() -> Vec<String> {
    let Some(home) = dirs::home_dir() else { return Vec::new() };
    let ssh = home.join(".ssh");
    let mut hosts = Vec::new();
    let mut files = vec![ssh.join("config")];
    let mut seen = 0;
    while let Some(file) = files.pop() {
        seen += 1;
        if seen > 32 {
            break;
        }
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("Include ").or_else(|| line.strip_prefix("include ")) {
                for inc in rest.split_whitespace() {
                    let inc = inc.replace("~/", &format!("{}/", home.display()));
                    let path = if Path::new(&inc).is_absolute() { PathBuf::from(&inc) } else { ssh.join(&inc) };
                    files.extend(expand_glob(&path));
                }
            }
        }
        for h in parse_ssh_config(&text) {
            if !hosts.contains(&h) {
                hosts.push(h);
            }
        }
    }
    hosts
}

/// `dir/*` style globs in Include lines (only the last component).
fn expand_glob(path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !name.contains('*') {
        return vec![path.to_path_buf()];
    }
    let (pre, post) = name.split_once('*').unwrap_or((&name, ""));
    let Some(dir) = path.parent() else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            p.is_file() && n.starts_with(pre) && n.ends_with(post)
        })
        .collect();
    out.sort();
    out
}

/// "user@host", "host:2222", "user@host:2222" → (host part, port).
pub fn parse_destination(input: &str) -> Option<(String, Option<u16>)> {
    let s = input.trim().trim_start_matches("ssh://");
    let s = s.split_whitespace().next()?;
    // A leading '-' would reach ssh as an option (-oProxyCommand=…).
    if s.is_empty() || s.starts_with('-') {
        return None;
    }
    if let Some((h, p)) = s.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (!h.is_empty()).then(|| (h.to_string(), Some(port)));
        }
    }
    Some((s.trim_end_matches(':').to_string(), None))
}

/// Where the shared connection's socket lives: a folder only you can open
/// (in QStar's cache), unless that path has spaces (ssh splits options on
/// them) or is too long for a socket (~104 bytes on macOS; `%C` adds 40).
pub fn control_path() -> String {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        if let Some(dir) = dirs::cache_dir().map(|d| d.join("qstar").join("ssh")) {
            let s = dir.to_string_lossy().to_string();
            if !s.contains(char::is_whitespace) && s.len() + 41 <= 100 && std::fs::create_dir_all(&dir).is_ok() {
                #[cfg(unix)]
                let private = {
                    use std::os::unix::fs::PermissionsExt as _;
                    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).is_ok()
                };
                // Windows: the cache is in the user's own profile folder.
                #[cfg(not(unix))]
                let private = true;
                if private {
                    return format!("{s}/%C");
                }
            }
        }
        "/tmp/qstar-ssh-%C".into()
    })
    .clone()
}

/// Shared-connection options. Windows' OpenSSH can't share a connection
/// (ControlMaster needs Unix sockets), so there each command connects on
/// its own, signed in with a key.
pub fn control_opts() -> Vec<String> {
    if cfg!(windows) {
        return vec!["-o".into(), "ServerAliveInterval=30".into()];
    }
    vec![
        "-o".into(),
        "ControlMaster=auto".into(),
        "-o".into(),
        format!("ControlPath={}", control_path()),
        "-o".into(),
        "ControlPersist=30m".into(),
        "-o".into(),
        "ServerAliveInterval=30".into(),
    ]
}

/// `ssh` arguments up to (and including) the host.
pub fn ssh_args(host: &str, port: Option<u16>, batch: bool) -> Vec<String> {
    let mut args = control_opts();
    if batch {
        args.extend(["-o".into(), "BatchMode=yes".into(), "-o".into(), "ConnectTimeout=12".into()]);
    }
    if let Some(p) = port {
        args.extend(["-p".into(), p.to_string()]);
    }
    args.push(host.to_string());
    args
}

/// The `-e` value for rsync, sharing the same connection.
fn rsync_shell(port: Option<u16>) -> String {
    let mut parts = vec!["ssh".to_string()];
    parts.extend(control_opts().iter().map(|a| sh_quote(a)));
    parts.extend(["-o".into(), "BatchMode=yes".into()]);
    if let Some(p) = port {
        parts.extend(["-p".into(), p.to_string()]);
    }
    parts.join(" ")
}

fn hash_of(s: &str) -> String {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    format!("{:08x}", h.finish() as u32)
}

fn slug(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    out.trim_matches('_').chars().take(40).collect()
}

/// Where a remote folder is mirrored locally.
pub fn mirror_dir(host: &str, port: Option<u16>, remote_dir: &str) -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("qstar").join("remote");
    let leaf = Path::new(remote_dir).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "root".into());
    let key = format!("{host}:{}:{remote_dir}", port.unwrap_or(22));
    base.join(slug(host)).join(format!("{}-{}", slug(&leaf), hash_of(&key)))
}

fn run(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { format!("exited with {}", out.status) } else { err })
    }
}

fn ssh_bin() -> PathBuf {
    let fallback = if cfg!(windows) { "ssh" } else { "/usr/bin/ssh" };
    crate::formatter::find_tool("ssh").unwrap_or_else(|| PathBuf::from(fallback))
}

/// A terminal line that runs ssh with `args` (the last one is the script
/// for the server).
fn ssh_line(args: Vec<String>) -> String {
    match Shell::LOCAL {
        Shell::Posix => std::iter::once("ssh".to_string()).chain(args.iter().map(|a| sh_quote(a))).collect::<Vec<_>>().join(" "),
        Shell::PowerShell => Shell::PowerShell.program(&ssh_bin().to_string_lossy(), &args),
    }
}

/// Check the connection without prompting and turn `dir` into an absolute
/// path. An error usually means a password or passphrase is needed.
pub fn resolve(host: &str, port: Option<u16>, dir: &str) -> Result<String, String> {
    let dir = if dir.trim().is_empty() { "~" } else { dir.trim() };
    let script = format!("cd {} && pwd", quote_remote_path(dir));
    let out = run(crate::util::cmd(ssh_bin()).args(ssh_args(host, port, true)).arg(script))?;
    out.lines()
        .map(str::trim)
        .rfind(|l| l.starts_with('/'))
        .map(str::to_string)
        .ok_or_else(|| "the server didn't report the folder's path".into())
}

/// The line to type in a terminal so the person can sign in once (password,
/// passphrase, 2FA); later connections reuse it.
pub fn sign_in_line(host: &str, port: Option<u16>) -> String {
    let mut args = control_opts();
    if let Some(p) = port {
        args.extend(["-p".into(), p.to_string()]);
    }
    args.push(host.to_string());
    if Shell::LOCAL == Shell::PowerShell {
        return windows_key_line(args);
    }
    args.push("echo; echo \"Signed in to $(hostname). Go back to QStar and connect again.\"".into());
    ssh_line(args)
}

/// Windows can't keep a signed-in connection open for QStar to share, so
/// signing in there means adding an SSH key to the server: an existing one
/// (`~/.ssh/id_*.pub`) or a new one. The password is asked for this once.
fn windows_key_line(mut args: Vec<String>) -> String {
    args.push(
        "umask 077; mkdir -p ~/.ssh && tr -d '\\r' >> ~/.ssh/authorized_keys && echo && echo \"QStar's key was added on $(hostname). Go back to QStar and connect again.\""
            .into(),
    );
    let send = Shell::PowerShell.program(&ssh_bin().to_string_lossy(), &args);
    // Everything after `--%` goes to ssh as written, so that pipeline ends
    // the line; a missing key stops the line before it.
    format!(
        "$qsDir = Join-Path $HOME '.ssh'; New-Item -ItemType Directory -Force -Path $qsDir | Out-Null; \
         $qsKey = Get-ChildItem -LiteralPath $qsDir -Filter 'id_*.pub' | Select-Object -First 1; \
         if (-not $qsKey) {{ Write-Host 'Making an SSH key. Press Enter at the passphrase questions to leave it empty.'; \
         ssh-keygen -t ed25519 -f (Join-Path $qsDir 'id_ed25519'); $qsKey = Get-Item -LiteralPath (Join-Path $qsDir 'id_ed25519.pub') }}; \
         if (-not $qsKey) {{ throw 'No SSH key to add.' }}; \
         Get-Content -LiteralPath $qsKey.FullName | {send}"
    )
}

impl SshTarget {
    /// The remote path for a file in the mirror.
    pub fn remote_path(&self, local: &Path) -> Option<String> {
        let rel = local.strip_prefix(&self.mirror).ok()?;
        let rel = rel.to_string_lossy().replace('\\', "/");
        Some(if rel.is_empty() { self.remote_dir.clone() } else { format!("{}/{}", self.remote_dir.trim_end_matches('/'), rel) })
    }

    pub fn label(&self) -> String {
        match self.port {
            Some(p) => format!("{}:{p}", self.host),
            None => self.host.clone(),
        }
    }

    fn rel(&self, local: &Path) -> Option<String> {
        let rel = local.strip_prefix(&self.mirror).ok()?.to_string_lossy().replace('\\', "/");
        (!rel.is_empty()).then_some(rel)
    }

    /// Upload a saved file, remembering it when the upload fails so the next
    /// pull can't overwrite it. Blocking.
    pub fn upload_saved(&self, local: &Path) -> Result<(), String> {
        let rel = self.rel(local);
        let result = self.push_file(local);
        if let Some(rel) = rel {
            edit_pending(&self.mirror, |list| match &result {
                Ok(()) => list.retain(|r| *r != rel),
                Err(_) => list.push(rel.clone()),
            });
        }
        result
    }

    /// Upload every save that failed before, using `upload`. Files deleted
    /// locally since are dropped from the list. Fails (listing what's left)
    /// unless everything got through.
    pub fn flush_pending_with(&self, upload: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
        let list = pending(&self.mirror);
        let mut left: Vec<(String, String)> = Vec::new();
        for rel in &list {
            let local = self.mirror.join(rel);
            if !local.is_file() {
                edit_pending(&self.mirror, |l| l.retain(|r| r != rel));
                continue;
            }
            match upload(&local) {
                Ok(()) => edit_pending(&self.mirror, |l| l.retain(|r| r != rel)),
                Err(e) => left.push((rel.clone(), e)),
            }
        }
        match left.first() {
            None => Ok(()),
            Some((rel, e)) => Err(format!(
                "{} saved file{} still couldn't be uploaded ({rel}: {e}), so nothing was pulled over them",
                left.len(),
                if left.len() == 1 { "" } else { "s" }
            )),
        }
    }

    /// Copy the server folder into the mirror, after uploading any saves
    /// that didn't make it. Blocking.
    pub fn pull(&self, exclude: &[String]) -> Result<(), String> {
        std::fs::create_dir_all(&self.mirror).map_err(|e| e.to_string())?;
        self.flush_pending_with(|p| self.push_file(p))?;
        // rsync 3.2.4+ escapes remote paths itself while older versions (and
        // openrsync) hand them to the remote shell, so only use it for paths
        // that need no quoting either way.
        let rsync = crate::formatter::find_tool("rsync").filter(|_| self.simple_path());
        if let Some(rsync) = rsync {
            let mut cmd = crate::util::cmd(rsync);
            cmd.args(["-az", "--delete", "-e", &rsync_shell(self.port)]);
            for x in exclude {
                cmd.arg(format!("--exclude={x}"));
            }
            cmd.arg(format!("{}:{}/", self.host, self.remote_dir));
            cmd.arg(format!("{}/", self.mirror.display()));
            match run(&mut cmd) {
                Ok(_) => return Ok(()),
                Err(e) if !looks_like_missing_rsync(&e) => return Err(e),
                Err(_) => {}
            }
        }
        // No rsync on one side: stream a tarball instead.
        let excludes: String = exclude.iter().map(|x| format!(" --exclude={}", sh_quote(x))).collect();
        let script = format!("tar -C {} -czf -{excludes} .", sh_quote(&self.remote_dir));
        let mut ssh = crate::util::cmd(ssh_bin())
            .args(ssh_args(&self.host, self.port, true))
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdout = ssh.stdout.take().ok_or("no output from ssh")?;
        let tar = crate::util::cmd("tar")
            .args(["-xzf", "-", "-C"])
            .arg(&self.mirror)
            .stdin(stdout)
            .output()
            .map_err(|e| e.to_string())?;
        let ssh_out = ssh.wait_with_output().map_err(|e| e.to_string())?;
        if !ssh_out.status.success() {
            return Err(String::from_utf8_lossy(&ssh_out.stderr).trim().to_string());
        }
        if !tar.status.success() {
            return Err(String::from_utf8_lossy(&tar.stderr).trim().to_string());
        }
        Ok(())
    }

    /// Upload one saved file. Blocking.
    pub fn push_file(&self, local: &Path) -> Result<(), String> {
        let remote = self.remote_path(local).ok_or("the file isn't in the remote folder")?;
        let data = std::fs::read(local).map_err(|e| e.to_string())?;
        // Through sh, whatever the login shell is (fish can't run it).
        let script = format!("sh -c {}", sh_quote(&upload_script(&remote, data.len())));
        let mut child = crate::util::cmd(ssh_bin())
            .args(ssh_args(&self.host, self.port, true))
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&data).map_err(|e| e.to_string())?;
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    /// Run a POSIX `sh` script on the server. Blocking.
    fn run_sh(&self, script: &str) -> Result<String, String> {
        run(crate::util::cmd(ssh_bin()).args(ssh_args(&self.host, self.port, true)).arg(format!("sh -c {}", sh_quote(script))).stdin(Stdio::null()))
    }

    /// A file or folder was renamed (or moved) in the mirror: do the same
    /// on the server. Blocking.
    pub fn rename_on_server(&self, from: &Path, to: &Path) -> Result<(), String> {
        let from = self.remote_path(from).ok_or("it isn't in the remote folder")?;
        let to = self.remote_path(to).ok_or("it isn't in the remote folder")?;
        self.run_sh(&rename_script(&from, &to)).map(|_| ())
    }

    /// A file or folder was moved to the Trash in the mirror: move it to
    /// the server's Trash too, where it can be restored. Blocking.
    pub fn trash_on_server(&self, local: &Path) -> Result<(), String> {
        let remote = self.remote_path(local).ok_or("it isn't in the remote folder")?;
        if remote.trim_end_matches('/') == self.remote_dir.trim_end_matches('/') {
            return Err("that's the whole remote folder".into());
        }
        self.run_sh(&trash_script(&remote)).map(|_| ())
    }

    /// A new file or folder was made in the mirror: make it on the server.
    /// Blocking.
    pub fn create_on_server(&self, local: &Path, folder: bool) -> Result<(), String> {
        if folder {
            let remote = self.remote_path(local).ok_or("it isn't in the remote folder")?;
            self.run_sh(&format!("mkdir -p -- {}", sh_quote(&remote))).map(|_| ())
        } else {
            self.push_file(local)
        }
    }

    /// Upload everything changed locally (never deletes on the server),
    /// including saves that failed earlier. Blocking.
    pub fn push_all(&self, exclude: &[String]) -> Result<(), String> {
        self.push_tree(exclude)?;
        // Saves inside excluded folders aren't in the bulk copy.
        self.flush_pending_with(|p| self.push_file(p))
    }

    fn push_tree(&self, exclude: &[String]) -> Result<(), String> {
        if let Some(rsync) = crate::formatter::find_tool("rsync").filter(|_| self.simple_path()) {
            let mut cmd = crate::util::cmd(rsync);
            cmd.args(["-az", "-e", &rsync_shell(self.port)]);
            for x in exclude {
                cmd.arg(format!("--exclude={x}"));
            }
            cmd.arg(format!("{}/", self.mirror.display()));
            cmd.arg(format!("{}:{}/", self.host, self.remote_dir));
            match run(&mut cmd) {
                Ok(_) => return Ok(()),
                Err(e) if !looks_like_missing_rsync(&e) => return Err(e),
                Err(_) => {}
            }
        }
        let mut tar = crate::util::cmd("tar");
        tar.arg("-C").arg(&self.mirror).arg("-czf").arg("-");
        for x in exclude {
            tar.arg(format!("--exclude={x}"));
        }
        let mut tar = tar.arg(".").stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        let stdout = tar.stdout.take().ok_or("tar produced no output")?;
        let script = format!("mkdir -p {0} && tar -C {0} -xzf -", sh_quote(&self.remote_dir));
        let out = crate::util::cmd(ssh_bin())
            .args(ssh_args(&self.host, self.port, true))
            .arg(script)
            .stdin(stdout)
            .output()
            .map_err(|e| e.to_string())?;
        let _ = tar.wait();
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    }

    fn simple_path(&self) -> bool {
        sh_quote(&self.remote_dir) == self.remote_dir
    }

    /// A terminal line that runs `script` on the server, with a terminal.
    fn ssh_terminal_line(&self, script: String) -> String {
        let mut args = vec!["-t".to_string()];
        args.extend(ssh_args(&self.host, self.port, false));
        args.push(script);
        ssh_line(args)
    }

    /// A terminal line that opens a login shell in the remote folder.
    pub fn shell_line(&self) -> String {
        let script = format!("cd {} && exec \"${{SHELL:-/bin/sh}}\" -l", sh_quote(&self.remote_dir));
        self.ssh_terminal_line(script)
    }

    /// A terminal line that runs `command` (written for the mirror) on the
    /// server, in the remote twin of `local_cwd`.
    pub fn run_line(&self, local_cwd: Option<&Path>, command: &str) -> String {
        let mirror = self.mirror.to_string_lossy().to_string();
        let command = command.replace(&mirror, &self.remote_dir);
        let cwd = local_cwd.and_then(|d| self.remote_path(d)).unwrap_or_else(|| self.remote_dir.clone());
        // A login shell, so the server's PATH (cargo, nvm, conda…) applies.
        let inner = format!("cd {} && {command}", sh_quote(&cwd));
        let script = format!("exec \"${{SHELL:-/bin/sh}}\" -lc {}", sh_quote(&inner));
        self.ssh_terminal_line(script)
    }
}

/// The server-side script for one upload: the data goes to a temporary file
/// next to the target, is checked to be complete (`len` bytes), and only
/// then copied over the target, so a dropped connection can't leave a
/// truncated file. Copying (not renaming) keeps the target's permissions.
pub fn upload_script(remote: &str, len: usize) -> String {
    let parent = remote.rsplit_once('/').map(|(p, _)| p).filter(|p| !p.is_empty()).unwrap_or("/");
    let tmp = format!("{}/.qstar-upload-$$", parent.trim_end_matches('/'));
    format!(
        "set -e; mkdir -p {p}; t={t}; trap 'rm -f \"$t\"' EXIT; cat > \"$t\"; \
         n=$(wc -c < \"$t\" | tr -d ' '); [ \"$n\" = {len} ] || {{ echo \"upload incomplete ($n of {len} bytes)\" >&2; exit 1; }}; \
         cat \"$t\" > {f}",
        p = sh_quote(parent),
        t = sh_quote_keep_dollar(&tmp),
        f = sh_quote(remote),
    )
}

/// Rename on the server, refusing to replace something already there.
pub fn rename_script(from: &str, to: &str) -> String {
    let parent = to.rsplit_once('/').map(|(p, _)| p).filter(|p| !p.is_empty()).unwrap_or("/");
    format!(
        "set -e; [ -e {t} ] && [ ! {f} -ef {t} ] && {{ echo \"{name} already exists on the server\" >&2; exit 1; }}; mkdir -p -- {p}; mv -- {f} {t}",
        f = sh_quote(from),
        t = sh_quote(to),
        p = sh_quote(parent),
        name = to.rsplit('/').next().unwrap_or(to).replace(['"', '\\', '$', '`'], ""),
    )
}

/// Move a path into the server's Trash (the freedesktop.org one that Linux
/// file managers restore from), with a `.trashinfo` saying where it was.
pub fn trash_script(remote: &str) -> String {
    let name = remote.trim_end_matches('/').rsplit('/').next().unwrap_or("item");
    format!(
        "set -e; src={src}; [ -e \"$src\" ] || [ -L \"$src\" ] || exit 0; \
         d=\"${{XDG_DATA_HOME:-$HOME/.local/share}}/Trash\"; mkdir -p \"$d/files\" \"$d/info\"; \
         base={name}; n=\"$base\"; i=2; \
         while [ -e \"$d/files/$n\" ] || [ -e \"$d/info/$n.trashinfo\" ]; do n=\"$base $i\"; i=$((i+1)); done; \
         printf '[Trash Info]\\nPath=%s\\nDeletionDate=%s\\n' \"$src\" \"$(date +%Y-%m-%dT%H:%M:%S)\" > \"$d/info/$n.trashinfo\"; \
         mv -- \"$src\" \"$d/files/$n\"",
        src = sh_quote(remote),
        name = sh_quote(name),
    )
}

/// Like `sh_quote`, but leaves a trailing `$$` for the shell to expand.
fn sh_quote_keep_dollar(s: &str) -> String {
    match s.strip_suffix("$$") {
        Some(base) => format!("{}$$", sh_quote(base)),
        None => sh_quote(s),
    }
}

// ----------------------------------------------------------- pending uploads
//
// Saves that couldn't be uploaded are listed next to the mirror, so they
// survive a restart and are uploaded before anything is pulled over them.

static PENDING_LOCK: Mutex<()> = Mutex::new(());

fn pending_file(mirror: &Path) -> PathBuf {
    PathBuf::from(format!("{}.pending.json", mirror.display()))
}

pub fn pending(mirror: &Path) -> Vec<String> {
    std::fs::read_to_string(pending_file(mirror))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
}

fn edit_pending(mirror: &Path, f: impl FnOnce(&mut Vec<String>)) {
    let _guard = PENDING_LOCK.lock();
    let mut list = pending(mirror);
    f(&mut list);
    list.sort();
    list.dedup();
    let file = pending_file(mirror);
    if list.is_empty() {
        let _ = std::fs::remove_file(file);
    } else if let Ok(text) = serde_json::to_string_pretty(&list) {
        let _ = std::fs::write(file, text);
    }
}

fn looks_like_missing_rsync(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    e.contains("rsync: command not found")
        || e.contains("rsync: not found")
        || e.contains("protocol version mismatch")
        || e.contains("connection unexpectedly closed")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the upload exactly as the server's login shell would.
    #[cfg(unix)]
    fn run_upload(shell: &str, remote: &Path, data: &[u8], claimed: usize) -> std::process::Output {
        let script = format!("sh -c {}", sh_quote(&upload_script(&remote.to_string_lossy(), claimed)));
        let mut child = crate::util::cmd(shell)
            .arg("-c")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(data).unwrap();
        child.wait_with_output().unwrap()
    }

    #[test]
    #[cfg(unix)]
    fn uploads_replace_files_only_when_complete() {
        let dir = std::env::temp_dir().join(format!("qstar remote upload {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("it's a script.sh");
        std::fs::write(&target, "old\n").unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        // sh and bash are everywhere; zsh and fish where they're installed.
        let mut shells = vec!["/bin/sh", "/bin/bash"];
        for other in ["/bin/zsh", "/usr/bin/zsh", "/opt/homebrew/bin/fish", "/usr/local/bin/fish", "/usr/bin/fish"] {
            if Path::new(other).exists() && !(other == "/usr/bin/zsh" && shells.contains(&"/bin/zsh")) {
                shells.push(other);
            }
        }
        for shell in shells {
            // A cut-off upload (fewer bytes than announced) leaves the file alone.
            let out = run_upload(shell, &target, b"new contents but trunc", 30);
            assert!(!out.status.success(), "{shell}: incomplete upload was accepted");
            assert!(String::from_utf8_lossy(&out.stderr).contains("upload incomplete"), "{shell}: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "old\n", "{shell}");
            // A complete one replaces it and keeps its permissions.
            let data = format!("new from {shell}\n");
            let out = run_upload(shell, &target, data.as_bytes(), data.len());
            assert!(out.status.success(), "{shell}: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(std::fs::read_to_string(&target).unwrap(), data, "{shell}");
            assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755, "{shell}");
            std::fs::write(&target, "old\n").unwrap();
            // New folders are created.
            let fresh = dir.join(format!("new dir {}", shell.replace('/', "_"))).join("f.txt");
            assert!(run_upload(shell, &fresh, b"hi", 2).status.success(), "{shell}");
            assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "hi");
        }
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".qstar-upload")).collect();
        assert!(leftovers.is_empty(), "temporary files left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_saves_are_uploaded_before_a_pull() {
        let mirror = std::env::temp_dir().join(format!("qstar-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mirror);
        let _ = std::fs::remove_file(pending_file(&mirror));
        std::fs::create_dir_all(mirror.join("src")).unwrap();
        std::fs::write(mirror.join("src/a.py"), "edited offline\n").unwrap();
        std::fs::write(mirror.join("b.txt"), "also\n").unwrap();
        let t = SshTarget { host: "h".into(), port: None, remote_dir: "/srv/app".into(), mirror: mirror.clone() };
        edit_pending(&mirror, |l| l.extend(["src/a.py".to_string(), "b.txt".to_string(), "gone.txt".to_string()]));
        assert_eq!(pending(&mirror), vec!["b.txt", "gone.txt", "src/a.py"]);

        // Still offline: the pull must stop, and the list stays (minus the deleted file).
        let err = t.flush_pending_with(|_| Err("no route to host".into())).unwrap_err();
        assert!(err.contains("2 saved files") && err.contains("nothing was pulled"), "{err}");
        assert_eq!(pending(&mirror), vec!["b.txt", "src/a.py"]);

        // Back online: everything goes up, in the server's paths, and the list empties.
        let sent = std::cell::RefCell::new(Vec::new());
        t.flush_pending_with(|p| {
            sent.borrow_mut().push(t.remote_path(p).unwrap());
            Ok(())
        })
        .unwrap();
        assert_eq!(*sent.borrow(), vec!["/srv/app/b.txt", "/srv/app/src/a.py"]);
        assert!(pending(&mirror).is_empty());
        assert!(!pending_file(&mirror).exists());
        let _ = std::fs::remove_dir_all(&mirror);
    }

    #[test]
    #[cfg(unix)]
    fn connection_socket_is_private() {
        let path = control_path();
        assert!(path.ends_with("/%C") || path == "/tmp/qstar-ssh-%C", "{path}");
        assert!(!path.contains(char::is_whitespace));
        assert!(path.len() - 2 + 40 <= 104, "{path} is too long for a socket");
        if let Some(dir) = path.strip_suffix("/%C") {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // ssh accepts the options as QStar passes them (-G only prints the
        // resulting config; nothing connects).
        let out = crate::util::cmd(ssh_bin()).arg("-G").args(ssh_args("qstar-test-host", Some(2222), true)).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let cfg = String::from_utf8_lossy(&out.stdout).to_lowercase();
        let dir = path.trim_end_matches("%C").to_lowercase();
        assert!(cfg.lines().any(|l| l.starts_with("controlpath ") && l.contains(dir.trim_end_matches('/'))), "{cfg}");
        assert!(cfg.contains("controlmaster auto") && cfg.contains("port 2222"), "{cfg}");
    }

    // The scripts run on the server (POSIX paths and sh).
    #[cfg(unix)]
    #[test]
    fn rename_and_trash_scripts_in_a_real_shell() {
        let base = std::env::temp_dir().join(format!("qstar-rtrash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let proj = base.join("my proj");
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::write(proj.join("src/a b.txt"), "a").unwrap();
        std::fs::write(proj.join("taken.txt"), "t").unwrap();
        let sh = |script: String| {
            let out = crate::util::cmd("sh").arg("-c").arg(script).env("HOME", &base).env_remove("XDG_DATA_HOME").output().unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stderr).to_string())
        };
        let p = |rel: &str| proj.join(rel).to_string_lossy().to_string();
        // Rename into a new folder.
        assert!(sh(rename_script(&p("src/a b.txt"), &p("lib/it's.txt"))).0);
        assert_eq!(std::fs::read_to_string(proj.join("lib/it's.txt")).unwrap(), "a");
        // Never over something already there.
        let (ok, err) = sh(rename_script(&p("lib/it's.txt"), &p("taken.txt")));
        assert!(!ok && err.contains("taken.txt already exists"), "{err}");
        assert_eq!(std::fs::read_to_string(proj.join("taken.txt")).unwrap(), "t");
        // Trash twice under the same name: both kept, with their origin.
        assert!(sh(trash_script(&p("taken.txt"))).0);
        std::fs::write(proj.join("taken.txt"), "t2").unwrap();
        assert!(sh(trash_script(&p("taken.txt"))).0);
        let trash = base.join(".local/share/Trash");
        assert_eq!(std::fs::read_to_string(trash.join("files/taken.txt")).unwrap(), "t");
        assert_eq!(std::fs::read_to_string(trash.join("files/taken.txt 2")).unwrap(), "t2");
        let info = std::fs::read_to_string(trash.join("info/taken.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=") && info.contains(&p("taken.txt")) && info.contains("DeletionDate="), "{info}");
        // A folder, and something already gone.
        assert!(sh(trash_script(&p("lib"))).0);
        assert!(trash.join("files/lib/it's.txt").is_file() && !proj.join("lib").exists());
        assert!(sh(trash_script(&p("nothing-here"))).0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("abc/d-e.txt"), "abc/d-e.txt");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(sh_quote(""), "''");
        assert_eq!(quote_remote_path("~"), "~");
        assert_eq!(quote_remote_path("~/my dir"), "~/'my dir'");
        assert_eq!(quote_remote_path("/srv/app"), "/srv/app");
    }

    #[test]
    fn config_hosts() {
        let cfg = "Host *\n  User x\nHost web db-1 !bad\n  HostName 1.2.3.4\nHost=pi\nhost \"lab\"\nMatch all\nHost web\n";
        assert_eq!(parse_ssh_config(cfg), vec!["web", "db-1", "pi", "lab"]);
    }

    #[test]
    fn destinations() {
        assert_eq!(parse_destination("me@box"), Some(("me@box".into(), None)));
        assert_eq!(parse_destination("me@box:2222"), Some(("me@box".into(), Some(2222))));
        assert_eq!(parse_destination("ssh://box:22"), Some(("box".into(), Some(22))));
        assert_eq!(parse_destination("  "), None);
        assert_eq!(parse_destination("-oProxyCommand=touch /tmp/x"), None);
    }

    #[test]
    fn paths_and_lines() {
        let t = SshTarget {
            host: "me@box".into(),
            port: Some(2222),
            remote_dir: "/home/me/app".into(),
            mirror: PathBuf::from("/cache/m"),
        };
        assert_eq!(t.remote_path(Path::new("/cache/m/src/a.py")).as_deref(), Some("/home/me/app/src/a.py"));
        assert_eq!(t.remote_path(Path::new("/cache/m")).as_deref(), Some("/home/me/app"));
        assert_eq!(t.remote_path(Path::new("/elsewhere/a.py")), None);
        let line = t.run_line(Some(Path::new("/cache/m/src")), "python3 -u '/cache/m/src/a.py'");
        assert!(line.starts_with(if cfg!(windows) { "& '" } else { "ssh -t " }), "{line}");
        assert!(line.contains("-p 2222 me@box"), "{line}");
        assert!(line.contains("/home/me/app/src/a.py"), "{line}");
        assert!(!line.contains("/cache/m"), "{line}");
        assert!(t.shell_line().contains("cd /home/me/app"));
        let m1 = mirror_dir("me@box", None, "/a/app");
        assert_ne!(m1, mirror_dir("me@box", None, "/b/app"));
        assert!(m1.to_string_lossy().contains("app-"));
    }

    #[test]
    #[cfg(unix)]
    fn quoted_line_survives_a_real_shell() {
        // What the local shell hands to ssh must be exactly the script.
        let t = SshTarget { host: "h".into(), port: None, remote_dir: "/srv/it's here".into(), mirror: PathBuf::from("/m") };
        let line = t.run_line(None, "echo \"$HOME\" 'x y'");
        let script = line.rsplit_once(" h ").unwrap().1;
        let out = crate::util::cmd("sh").arg("-c").arg(format!("printf %s {script}")).output().unwrap();
        let got = String::from_utf8(out.stdout).unwrap();
        assert!(got.starts_with("exec \"${SHELL:-/bin/sh}\" -lc "), "{got}");
        // And the inner -lc argument decodes to the intended command.
        let inner = crate::util::cmd("sh").arg("-c").arg(format!("set -- {}; printf %s \"$3\"", got.trim_start_matches("exec "))).output().unwrap();
        assert_eq!(String::from_utf8(inner.stdout).unwrap(), "cd '/srv/it'\\''s here' && echo \"$HOME\" 'x y'");
    }

    /// End-to-end against a real server: `QSTAR_TEST_SSH=user@host:port cargo test -- --ignored real_ssh`.
    #[test]
    #[ignore]
    fn real_ssh_round_trip() {
        let Ok(dest) = std::env::var("QSTAR_TEST_SSH") else { return };
        let (host, port) = parse_destination(&dest).unwrap();
        let remote_root = if std::env::var("QSTAR_TEST_SIMPLE").is_ok() { format!("/tmp/qstar-ssh-test-{}", std::process::id()) } else { format!("/tmp/qstar ssh test {}", std::process::id()) };
        let setup = format!(
            "rm -rf {0} && mkdir -p {0}/src {0}/node_modules/x && printf 'print(\"hi from server\")\\n' > {0}/src/app.py && echo junk > {0}/node_modules/x/a",
            sh_quote(&remote_root)
        );
        run(crate::util::cmd(ssh_bin()).args(ssh_args(&host, port, true)).arg(setup)).unwrap();

        let abs = resolve(&host, port, &remote_root).unwrap();
        assert_eq!(abs, remote_root);
        assert!(resolve(&host, port, "/surely/not/here").is_err());
        let home = resolve(&host, port, "~").unwrap();
        assert!(home.starts_with('/'));

        let mirror = std::env::temp_dir().join(format!("qstar-mirror-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mirror);
        let t = SshTarget { host: host.clone(), port, remote_dir: abs.clone(), mirror: mirror.clone() };
        t.pull(&["node_modules".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(mirror.join("src/app.py")).unwrap(), "print(\"hi from server\")\n");
        assert!(!mirror.join("node_modules").exists(), "excluded folder was copied");

        // A save in a brand-new folder uploads, creating the folder.
        std::fs::create_dir_all(mirror.join("new dir")).unwrap();
        std::fs::write(mirror.join("new dir/it's.txt"), "saved locally\n").unwrap();
        t.push_file(&mirror.join("new dir/it's.txt")).unwrap();
        let cat = format!("cat {}", sh_quote(&format!("{abs}/new dir/it's.txt")));
        let got = run(crate::util::cmd(ssh_bin()).args(ssh_args(&host, port, true)).arg(cat)).unwrap();
        assert_eq!(got, "saved locally\n");

        std::fs::write(mirror.join("bulk.txt"), "bulk\n").unwrap();
        t.push_all(&["node_modules".into()]).unwrap();
        let got = run(crate::util::cmd(ssh_bin()).args(ssh_args(&host, port, true)).arg(format!("cat {}", sh_quote(&format!("{abs}/bulk.txt"))))).unwrap();
        assert_eq!(got, "bulk\n");

        // Run executes on the server, with the mirror path swapped for the remote one.
        let line = t.run_line(Some(&mirror.join("src")), &format!("cat '{}' && pwd", mirror.join("src/app.py").display()));
        let out = crate::util::cmd("sh").arg("-c").arg(&line).output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("hi from server"), "{stdout} / {}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains(&format!("{abs}/src")), "{stdout}");

        let _ = run(crate::util::cmd(ssh_bin()).args(ssh_args(&host, port, true)).arg(format!("rm -rf {}", sh_quote(&abs))));
        let _ = std::fs::remove_dir_all(&mirror);
    }

    /// The lines QStar types into the Windows terminal for SSH are valid
    /// PowerShell, and the sign-in line finds or makes a key.
    #[test]
    #[cfg(windows)]
    fn windows_lines_parse_in_powershell() {
        use crate::runner::windows_runs::parses;
        let t = SshTarget { host: "me@box".into(), port: Some(2222), remote_dir: "/home/me/it's app".into(), mirror: std::env::temp_dir().join("m") };
        for line in [t.shell_line(), t.run_line(None, "python3 -u '/home/me/it'\\''s app/a.py'"), sign_in_line("me@box", Some(2222))] {
            assert!(line.contains("--% "), "{line}");
            assert!(!line.contains("ControlMaster"), "Windows' ssh can't share connections: {line}");
            assert!(parses(&line), "{line}");
        }
        assert!(sign_in_line("me@box", None).contains("authorized_keys"));
    }
}
