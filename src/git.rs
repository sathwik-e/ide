//! Source control: a Git panel built on the `git` command line.

use crate::util::Canonical as _;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    v_flex,
};
use gpui_kit::base::Disableable as _;
use gpui_kit::{prelude::FluentBuilder as _, *};

actions!(
    git,
    [
        SwitchBranch,
        CreateBranch,
        MergeBranch,
        ShowHistory,
        ShowFileHistory,
        StashChanges,
        ApplyStash,
        PopStash,
        DropStash,
        FetchAll,
        NextConflict,
        AbortPending,
        ContinuePending
    ]
);



#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    /// Index (staged) status letter, ' ' when unchanged.
    pub staged: char,
    /// Worktree status letter, ' ' when unchanged.
    pub worktree: char,
}

impl Change {
    pub fn is_staged(&self) -> bool {
        self.staged != ' ' && self.staged != '?'
    }
    pub fn is_unstaged(&self) -> bool {
        self.worktree != ' ' || self.staged == '?'
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<Change>,
}

/// What every QStar git command gets: the login PATH, no password prompts,
/// and paths taken literally (`GIT_LITERAL_PATHSPECS`): discarding a file
/// named `*` must discard that file, not every file.
fn base(dir: &Path) -> Command {
    // Without Apple's tools, macOS's own `git` only opens a dialog offering
    // them, and QStar runs git whenever a file opens. A name that doesn't
    // exist reads as "git isn't installed" instead.
    let stand_in = crate::util::is_apple_stand_in(Path::new("/usr/bin/git")) && crate::formatter::find_tool("git").is_none();
    let mut cmd = crate::util::cmd(if stand_in { "git-is-not-installed" } else { "git" });
    cmd.current_dir(dir)
        .env("PATH", crate::util::login_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(std::process::Stdio::null());
    cmd
}

/// `git` in `dir` for commands the user starts (stage, commit, discard…)
/// and for ones that never read the working tree (rev-parse, var). It
/// behaves like git in Terminal, except that a repository can't make QStar
/// run its fsmonitor hook.
pub fn command(dir: &Path) -> Command {
    let mut cmd = base(dir);
    set_config(&mut cmd, &[("core.fsmonitor".into(), "false".into())]);
    cmd
}

/// `git` in `dir` for what QStar runs by itself (status after every change,
/// diffs, the gutter, inline blame). Opening a folder must never run code
/// from it, and a `.git/config` that came with the folder (say, inside a
/// downloaded archive) can name programs git would run while reading: an
/// fsmonitor hook, hooks (an index refresh runs one), filter drivers, and
/// a transport for a partial clone's lazy fetch. All of those are off here.
/// The repository's own filter drivers stay off until the user allows them
/// (see [`held_back_filters`]). Diff callers also pass `--no-ext-diff
/// --no-textconv`.
pub fn read_only(dir: &Path) -> Command {
    let mut cmd = base(dir);
    let mut pairs: Vec<(String, String)> = [
        ("core.fsmonitor", "false"),
        ("core.hooksPath", "/dev/null"),
        ("diff.autoRefreshIndex", "false"),
        ("protocol.allow", "never"),
        ("log.showSignature", "false"),
        // Non-ASCII file names as they are, not as octal escapes.
        ("core.quotePath", "false"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let filters = repo_filters(dir);
    if !filters.drivers.is_empty() && !filters_allowed(&filters_fingerprint(dir, &filters)) {
        for driver in &filters.drivers {
            for var in ["clean", "smudge", "process"] {
                pairs.push((format!("filter.{driver}.{var}"), String::new()));
            }
            pairs.push((format!("filter.{driver}.required"), "false".into()));
        }
    }
    set_config(&mut cmd, &pairs);
    // Background status mustn't take index.lock from under the user's own git.
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_PAGER", "cat")
        .env("PAGER", "cat");
    cmd
}

/// Config overrides through `GIT_CONFIG_COUNT`, which (unlike `-c`) takes a
/// key containing `=` as it is. They outrank every config file.
fn set_config(cmd: &mut Command, pairs: &[(String, String)]) {
    cmd.env("GIT_CONFIG_COUNT", pairs.len().to_string());
    for (i, (key, value)) in pairs.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key).env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
}

/// The filter drivers a repository defines in its own config (local or
/// worktree scope, including files those include). The user's global and
/// system settings are theirs, as are Git LFS's standard commands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoFilters {
    /// Driver names.
    pub drivers: Vec<String>,
    /// Their settings, `key = value`, to show and to fingerprint.
    pub lines: Vec<String>,
}

/// [`RepoFilters`] for `dir`, asked fresh every time: a remembered answer
/// can be stale (a submodule's config lives elsewhere, and an included
/// file can change without `.git/config` changing). `git config` only
/// reads config, so asking runs nothing.
fn repo_filters(dir: &Path) -> RepoFilters {
    let list = |scoped: bool| {
        let mut cmd = base(dir);
        cmd.args(["config", "-z"]);
        if scoped {
            cmd.arg("--show-scope");
        }
        cmd.args(["--get-regexp", r"^filter\."]).output()
    };
    match list(true) {
        Ok(out) if out.status.success() => parse_filters(&out.stdout, true),
        // 1: no filter settings anywhere.
        Ok(out) if out.status.code() == Some(1) => RepoFilters::default(),
        // A git too old for --show-scope: hold back every driver it lists.
        _ => match list(false) {
            Ok(out) if out.status.success() => parse_filters(&out.stdout, false),
            _ => RepoFilters::default(),
        },
    }
}

/// Parse `git config -z [--show-scope] --get-regexp '^filter\.'`
/// (`[scope NUL] key LF value NUL`…). Without scopes every driver counts.
fn parse_filters(out: &[u8], scoped: bool) -> RepoFilters {
    let text = String::from_utf8_lossy(out);
    let mut fields = text.split('\0');
    let mut filters = RepoFilters::default();
    loop {
        let scope = if scoped {
            match fields.next() {
                Some(s) if !s.is_empty() => s,
                _ => break,
            }
        } else {
            "local"
        };
        let Some(entry) = fields.next().filter(|e| !e.is_empty()) else { break };
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        if scoped && !matches!(scope, "local" | "worktree") {
            continue;
        }
        // filter.<driver>.<var>: the driver name may contain dots or spaces.
        let Some((driver, var)) = key.strip_prefix("filter.").and_then(|rest| rest.rsplit_once('.')) else {
            continue;
        };
        let lfs_default = scoped
            && driver == "lfs"
            && matches!(
                (var, value),
                ("clean", "git-lfs clean -- %f")
                    | ("smudge", "git-lfs smudge -- %f")
                    | ("process", "git-lfs filter-process")
                    | ("required", "true")
            );
        if lfs_default {
            continue;
        }
        if !filters.drivers.iter().any(|d| d == driver) {
            filters.drivers.push(driver.to_string());
        }
        filters.lines.push(format!("{key} = {value}"));
    }
    filters
}

/// Fingerprints of repositories whose own filter drivers the user allowed.
static ALLOWED_FILTERS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// What allowing covers: this repository with exactly these filter
/// settings (SHA-256, so session.json stays small). Changed settings are
/// held back again until allowed again.
pub fn filters_fingerprint(dir: &Path, filters: &RepoFilters) -> String {
    let root = dir.canon().unwrap_or_else(|_| dir.to_path_buf());
    let text = format!("{}\0{}", root.display(), filters.lines.join("\n"));
    ring::digest::digest(&ring::digest::SHA256, text.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn filters_allowed(fingerprint: &str) -> bool {
    ALLOWED_FILTERS.lock().is_ok_and(|list| list.iter().any(|f| f == fingerprint))
}

/// Load the allowed list (from session.json).
pub fn set_allowed_filters(list: &[String]) {
    if let Ok(mut allowed) = ALLOWED_FILTERS.lock() {
        *allowed = list.to_vec();
    }
}

/// The repository's own filter settings that QStar is holding back, with
/// the fingerprint that allows them, or `None` when there's nothing held
/// back (none defined, or already allowed).
pub fn held_back_filters(dir: &Path) -> Option<(String, Vec<String>)> {
    let filters = repo_filters(dir);
    if filters.drivers.is_empty() {
        return None;
    }
    let fingerprint = filters_fingerprint(dir, &filters);
    (!filters_allowed(&fingerprint)).then_some((fingerprint, filters.lines))
}

/// Run `cmd` with `args`; stdout on success, stderr's message otherwise.
fn run_git(mut cmd: Command, args: &[&str]) -> Result<String, String> {
    let out = cmd.args(args).output().map_err(|e| format!("git not found: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "git command failed".into() } else { err })
    }
}

/// Submodule folders listed in `.gitmodules`, as plain relative paths.
fn submodule_paths(root: &Path) -> Vec<String> {
    if !root.join(".gitmodules").is_file() {
        return Vec::new();
    }
    let out = base(root).args(["config", "-z", "--file", ".gitmodules", "--get-regexp", r"^submodule\..*\.path$"]).output();
    let Ok(out) = out else { return Vec::new() };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter_map(|entry| entry.split_once('\n').map(|(_, path)| path.trim_end_matches('/').to_string()))
        .filter_map(|path| crate::collab::safe_rel(&path))
        .collect()
}

pub fn is_repo(root: &Path) -> bool {
    root.join(".git").exists()
}

/// Parse `git status --porcelain=v1 -b`.
pub fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            let (name, rest) = head.split_once("...").map_or((head, ""), |(a, b)| (a, b));
            let name = name.split(' ').next().unwrap_or(name);
            status.branch = Some(name.trim_start_matches("No commits yet on ").to_string());
            if let (Some(a), Some(b)) = (rest.find('['), rest.find(']')) {
                for part in rest[a + 1..b].split(", ") {
                    if let Some(n) = part.strip_prefix("ahead ") {
                        status.ahead = n.parse().unwrap_or(0);
                    } else if let Some(n) = part.strip_prefix("behind ") {
                        status.behind = n.parse().unwrap_or(0);
                    }
                }
            }
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let mut chars = line.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let mut path = line[3..].to_string();
        if let Some((_, to)) = path.split_once(" -> ") {
            path = to.to_string();
        }
        let path = path.trim_matches('"').to_string();
        status.changes.push(Change { path, staged: x, worktree: y });
    }
    status
}

pub fn status(root: &Path) -> Result<Status, String> {
    let args = ["status", "--porcelain=v1", "-b", "-uall", "--ignore-submodules=dirty"];
    let mut status = run_git(read_only(root), &args).map(|t| parse_status(&t))?;
    // Status doesn't recurse into submodules (each would read the working
    // tree with its own settings). Each one is checked here instead, with
    // its settings held back the same way, and shown as modified when it
    // has changes of its own, as git shows it.
    for sub in submodule_paths(root) {
        let dir = root.join(&sub);
        if status.changes.iter().any(|c| c.path == sub) || !dir.join(".git").exists() {
            continue;
        }
        let dirty = run_git(read_only(&dir), &["status", "--porcelain=v1", "-uall", "--ignore-submodules=dirty"])
            .is_ok_and(|t| t.lines().any(|l| !l.trim().is_empty()));
        if dirty {
            status.changes.push(Change { path: sub, staged: ' ', worktree: 'M' });
        }
    }
    Ok(status)
}

/// A unified diff for one file (staged or working tree; untracked files
/// diff against nothing).
pub fn diff(root: &Path, path: &str, staged: bool, untracked: bool) -> Result<String, String> {
    if untracked {
        // `git diff --no-index` exits 1 when files differ, which is the point.
        let out = read_only(root)
            .args(["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-index", "--", "/dev/null", path])
            .output()
            .map_err(|e| e.to_string())?;
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "--no-textconv"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(path);
    run_git(read_only(root), &args)
}

// ------------------------------------------------ branches, history, stash

/// A branch, local or remote-tracking.
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    /// `main`, or `origin/feature` for a remote one.
    pub name: String,
    pub remote: bool,
    pub current: bool,
    /// When its last commit was made ("3 days ago").
    pub when: String,
    pub subject: String,
}

/// Parse `git for-each-ref --format=%(refname)%1f%(HEAD)%1f%(committerdate:relative)%1f%(contents:subject)`.
/// Remote branches that a local branch already follows by name, and
/// `origin/HEAD`, are left out: switching to them would do nothing new.
pub fn parse_branches(text: &str) -> Vec<Branch> {
    let mut out: Vec<Branch> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\u{1f}').collect();
        if f.len() < 4 {
            continue;
        }
        let (name, remote) = if let Some(n) = f[0].strip_prefix("refs/heads/") {
            (n, false)
        } else if let Some(n) = f[0].strip_prefix("refs/remotes/") {
            if n.ends_with("/HEAD") {
                continue;
            }
            (n, true)
        } else {
            continue;
        };
        out.push(Branch { name: name.to_string(), remote, current: f[1] == "*", when: f[2].to_string(), subject: f[3].to_string() });
    }
    let locals: Vec<String> = out.iter().filter(|b| !b.remote).map(|b| b.name.clone()).collect();
    out.retain(|b| !b.remote || !b.name.split_once('/').is_some_and(|(_, short)| locals.iter().any(|l| l == short)));
    // The current branch first, then locals, then remotes (each newest first,
    // as for-each-ref sorted them).
    out.sort_by_key(|b| (!b.current, b.remote));
    out
}

pub fn branches(root: &Path) -> Result<Vec<Branch>, String> {
    let format = "--format=%(refname)%1f%(HEAD)%1f%(committerdate:relative)%1f%(contents:subject)";
    run_git(read_only(root), &["for-each-ref", "--sort=-committerdate", format, "refs/heads", "refs/remotes"]).map(|t| parse_branches(&t))
}

/// Whether `name` can be a new branch's name.
pub fn valid_branch_name(root: &Path, name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && run_git(read_only(root), &["check-ref-format", "--branch", name]).is_ok()
}

/// One commit in the history.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub when: String,
    pub subject: String,
}

/// Parse `git log --format=%H%x1f%h%x1f%an%x1f%ar%x1f%s`.
pub fn parse_log(text: &str) -> Vec<Commit> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.splitn(5, '\u{1f}').collect();
            (f.len() == 5 && !f[0].is_empty()).then(|| Commit {
                hash: f[0].into(),
                short: f[1].into(),
                author: f[2].into(),
                when: f[3].into(),
                subject: f[4].into(),
            })
        })
        .collect()
}

/// The newest `limit` commits on the current branch, or that changed `path`
/// (following renames).
pub fn log(root: &Path, path: Option<&str>, limit: usize) -> Result<Vec<Commit>, String> {
    let n = format!("-n{limit}");
    let mut args = vec!["log", n.as_str(), "--no-color", "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%s"];
    if let Some(p) = path {
        args.extend(["--follow", "--", p]);
    }
    run_git(read_only(root), &args).map(|t| parse_log(&t))
}

/// What a commit changed (against its first parent), optionally only in
/// `path`, as a unified diff.
pub fn show(root: &Path, hash: &str, path: Option<&str>) -> Result<String, String> {
    let mut args = vec!["show", "-m", "--first-parent", "--no-color", "--no-ext-diff", "--no-textconv", "--format=", hash];
    if let Some(p) = path {
        args.extend(["--", p]);
    }
    run_git(read_only(root), &args)
}

/// A stash entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Stash {
    /// `stash@{0}`.
    pub id: String,
    pub when: String,
    pub message: String,
}

/// Parse `git stash list --format=%gd%x1f%cr%x1f%gs`.
pub fn parse_stashes(text: &str) -> Vec<Stash> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.splitn(3, '\u{1f}').collect();
            (f.len() == 3 && f[0].starts_with("stash@{")).then(|| Stash { id: f[0].into(), when: f[1].into(), message: f[2].into() })
        })
        .collect()
}

pub fn stashes(root: &Path) -> Result<Vec<Stash>, String> {
    run_git(read_only(root), &["stash", "list", "--format=%gd%x1f%cr%x1f%gs"]).map(|t| parse_stashes(&t))
}

/// Run a git command the user asked for. Ok carries stdout; Err the
/// message to show (git's stderr, or stdout when stderr is empty, as for a
/// merge that stops on conflicts).
pub fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = command(root).args(args).output().map_err(|e| format!("git not found: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let text = [stdout.trim(), stderr.as_str()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("\n");
    Err(if text.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { text })
}

/// The repository's git folder (`.git`, or where a worktree's `.git` file
/// points).
fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let dir = PathBuf::from(text.trim().strip_prefix("gitdir: ")?);
    Some(if dir.is_absolute() { dir } else { root.join(dir) })
}

/// An operation that stopped part way and is waiting for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Pending {
    pub fn noun(self) -> &'static str {
        match self {
            Pending::Merge => "merge",
            Pending::Rebase => "rebase",
            Pending::CherryPick => "cherry-pick",
            Pending::Revert => "revert",
        }
    }
}

pub fn pending(root: &Path) -> Option<Pending> {
    let dir = git_dir(root)?;
    if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() {
        Some(Pending::Rebase)
    } else if dir.join("MERGE_HEAD").exists() {
        Some(Pending::Merge)
    } else if dir.join("CHERRY_PICK_HEAD").exists() {
        Some(Pending::CherryPick)
    } else if dir.join("REVERT_HEAD").exists() {
        Some(Pending::Revert)
    } else {
        None
    }
}

impl Change {
    /// Unmerged: both sides changed it (status `UU`, `AA`, `DU`…).
    pub fn is_conflict(&self) -> bool {
        matches!((self.staged, self.worktree), ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D'))
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

// ------------------------------------------------------------ merge conflicts

/// One `<<<<<<< … ======= … >>>>>>>` block in a file. Byte ranges.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    /// From the `<<<<<<<` line to the end of the `>>>>>>>` line.
    pub whole: std::ops::Range<usize>,
    /// The current side (HEAD), without the marker lines.
    pub ours: std::ops::Range<usize>,
    /// The incoming side.
    pub theirs: std::ops::Range<usize>,
    /// What the markers say, e.g. `HEAD` and `feature`.
    pub ours_label: String,
    pub theirs_label: String,
}

/// Which side of a conflict to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Current,
    Incoming,
    Both,
}

/// Every conflict block in `text`. A marker must start its line and be
/// exactly seven characters, then a space or the line's end (diff3's
/// `|||||||` base section is dropped from both sides).
pub fn conflicts(text: &str) -> Vec<Conflict> {
    fn marker<'a>(line: &'a str, c: char) -> Option<&'a str> {
        let rest = line.strip_prefix(&c.to_string().repeat(7))?;
        let rest = rest.trim_end_matches(['\r', '\n']);
        if rest.is_empty() {
            Some("")
        } else {
            rest.strip_prefix(' ').map(str::trim)
        }
    }
    struct Open {
        start: usize,
        ours_start: usize,
        label: String,
        ours_end: Option<usize>,
        theirs_start: Option<usize>,
    }
    let mut out = Vec::new();
    let mut open: Option<Open> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let next = at + line.len();
        if let Some(label) = marker(line, '<') {
            open = Some(Open { start: at, ours_start: next, label: label.to_string(), ours_end: None, theirs_start: None });
        } else if let Some(o) = open.as_mut() {
            if o.theirs_start.is_none() {
                if o.ours_end.is_none() && marker(line, '|').is_some() {
                    o.ours_end = Some(at);
                } else if line.trim_end_matches(['\r', '\n']) == "=======" {
                    o.ours_end.get_or_insert(at);
                    o.theirs_start = Some(next);
                }
            } else if let Some(theirs_label) = marker(line, '>') {
                let o = open.take().expect("open conflict");
                out.push(Conflict {
                    whole: o.start..next,
                    ours: o.ours_start..o.ours_end.unwrap_or(o.ours_start),
                    theirs: o.theirs_start.unwrap_or(next)..at,
                    ours_label: o.label,
                    theirs_label: theirs_label.to_string(),
                });
            }
        }
        at = next;
    }
    out
}

/// What `conflict.whole` becomes when keeping `side`.
pub fn resolution(text: &str, conflict: &Conflict, side: Side) -> String {
    let ours = &text[conflict.ours.clone()];
    let theirs = &text[conflict.theirs.clone()];
    match side {
        Side::Current => ours.to_string(),
        Side::Incoming => theirs.to_string(),
        Side::Both => {
            let mut both = ours.to_string();
            if !both.is_empty() && !both.ends_with('\n') {
                both.push('\n');
            }
            both.push_str(theirs);
            both
        }
    }
}

#[derive(Clone)]
pub enum GitEvent {
    OpenDiff { path: String, staged: bool, untracked: bool },
    /// A file with merge conflicts was clicked: open it at the first one.
    OpenConflict(String),
    Changed(usize),
}

impl EventEmitter<GitEvent> for GitPanel {}

pub struct GitPanel {
    root: Option<PathBuf>,
    pub status: Status,
    /// The repository's own filter settings QStar is holding back (and the
    /// fingerprint that allows them), shown so the user can allow them.
    held_back: Option<(String, Vec<String>)>,
    /// A merge, rebase… that stopped and waits for the user.
    pub pending: Option<Pending>,
    message: Entity<InputState>,
    busy: Option<&'static str>,
    _task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl GitPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| InputState::new(window, cx).placeholder(crate::util::keys("Message (⌘↩ to commit)")));
        let sub = cx.subscribe_in(&message, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = event {
                this.commit(window, cx);
            }
        });
        // Repositories whose own filters the user allowed before.
        set_allowed_filters(&crate::settings::SharedSession::get(cx).borrow().git_filters_allowed);
        Self {
            root: None,
            status: Status::default(),
            held_back: None,
            pending: None,
            message,
            busy: None,
            _task: None,
            _subscriptions: vec![sub],
        }
    }

    pub fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        self.status = Status::default();
        self.refresh(cx);
    }

    /// The repository shown (it may not be one yet).
    pub fn root(&self) -> Option<PathBuf> {
        self.root.clone()
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone().filter(|r| is_repo(r)) else {
            self.status = Status::default();
            self.held_back = None;
            self.pending = None;
            cx.notify();
            return;
        };
        let task = cx.background_spawn(async move { (status(&root), held_back_filters(&root), pending(&root)) });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (status, held_back, pending) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.held_back = held_back;
                this.pending = pending;
                if let Ok(status) = status {
                    this.status = status;
                    cx.emit(GitEvent::Changed(this.status.changes.len()));
                }
                cx.notify();
            });
        }));
    }

    /// Let background git use this repository's own filter settings from
    /// now on (until they change), remembered in session.json.
    fn allow_filters(&mut self, fingerprint: String, cx: &mut Context<Self>) {
        let session = crate::settings::SharedSession::get(cx);
        {
            let mut s = session.borrow_mut();
            if !s.git_filters_allowed.contains(&fingerprint) {
                s.git_filters_allowed.push(fingerprint);
            }
            s.save();
        }
        set_allowed_filters(&session.borrow().git_filters_allowed);
        self.refresh(cx);
    }

    /// Run a git command in the background, then refresh.
    fn run(&mut self, label: &'static str, args: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        self.busy = Some(label);
        cx.notify();
        let task = cx.background_spawn(async move {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            run_git(command(&root), &refs)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                if let Err(err) = result {
                    window.push_notification(Notification::error(err).title(format!("git {label}")), cx);
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn stage(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run("add", vec!["add".into(), "--".into(), path.into()], window, cx);
    }

    fn unstage(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run("restore", vec!["restore".into(), "--staged".into(), "--".into(), path.into()], window, cx);
    }

    fn stage_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run("add", vec!["add".into(), "-A".into()], window, cx);
    }

    fn discard(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity();
        let untracked = change.staged == '?';
        let name = change.path.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let panel = panel.clone();
            let change = change.clone();
            dialog
                .title(format!("Discard changes to “{name}”?"))
                .description(if untracked {
                    "This untracked file will be deleted. This can't be undone."
                } else {
                    "Your uncommitted changes to this file will be lost. This can't be undone."
                })
                .confirm()
                .ok_text("Discard")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let args = if untracked {
                        vec!["clean".into(), "-f".into(), "--".into(), change.path.clone()]
                    } else {
                        vec!["restore".into(), "--".into(), change.path.clone()]
                    };
                    panel.update(cx, |p, cx| p.run("discard", args, window, cx));
                    true
                })
        });
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().trim().to_string();
        let conflicts = self.status.changes.iter().filter(|c| c.is_conflict()).count();
        if conflicts > 0 {
            let files = if conflicts == 1 { "1 file still has".to_string() } else { format!("{conflicts} files still have") };
            window.push_notification(format!("{files} merge conflicts. Resolve them and stage each file first."), cx);
            return;
        }
        if message.is_empty() && self.pending == Some(Pending::Merge) {
            // Git prepared the message ("Merge branch …").
            self.run("commit", vec!["commit".into(), "--no-edit".into()], window, cx);
            return;
        }
        if message.is_empty() {
            window.push_notification("Write a commit message first", cx);
            return;
        }
        let nothing_staged = !self.status.changes.iter().any(Change::is_staged);
        let mut args = vec!["commit".to_string(), "-m".into(), message];
        if nothing_staged {
            // Like VS Code's smart commit: commit everything when nothing is staged.
            args.insert(1, "-a".into());
            if self.status.changes.iter().all(|c| c.staged == '?') {
                window.push_notification("Stage untracked files before committing", cx);
                return;
            }
        }
        self.message.update(cx, |s, cx| s.set_value("", window, cx));
        self.run("commit", args, window, cx);
    }

    fn render_change(&self, change: &Change, staged: bool, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let conflict = change.is_conflict();
        let letter = if conflict {
            '!'
        } else if staged {
            change.staged
        } else if change.staged == '?' {
            'U'
        } else {
            change.worktree
        };
        let color = match letter {
            '!' => theme.danger,
            'M' => theme.warning,
            'A' | 'U' | '?' => theme.success,
            'D' => theme.danger,
            'R' | 'C' => theme.info,
            _ => theme.muted_foreground,
        };
        let path = Path::new(&change.path);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| change.path.clone());
        let dir = path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        let group = SharedString::from(format!("chg-{staged}-{ix}"));
        let c1 = change.clone();
        let c2 = change.clone();
        let c3 = change.clone();
        h_flex()
            .id(SharedString::from(format!("chg-{staged}-{}", change.path)))
            .group(group.clone())
            .h(px(26.))
            .mx_1p5()
            .px_2()
            .gap_1p5()
            .rounded(px(7.))
            .text_sm()
            .cursor_pointer()
            .hover(|d| d.bg(theme.list_hover))
            .child(crate::ui::file_badge(path, 15., cx))
            .child(div().flex_shrink_0().child(name))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(dir))
            .child(
                h_flex()
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .when(!staged && !conflict, |d| {
                        d.child(
                            Button::new(SharedString::from(format!("discard-{}", change.path)))
                                .ghost()
                                .xsmall()
                                .icon(Lucide::Undo2)
                                .tooltip("Discard Changes")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.discard(c1.clone(), window, cx)
                                })),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("stage-{staged}-{}", change.path)))
                            .ghost()
                            .xsmall()
                            .icon(if staged { IconName::Minus } else { IconName::Plus })
                            .tooltip(if conflict { "Mark Resolved (Stage)" } else if staged { "Unstage" } else { "Stage" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if staged {
                                    this.unstage(&c2.path, window, cx)
                                } else {
                                    this.stage(&c2.path, window, cx)
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .w(px(14.))
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(letter.to_string()),
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                if conflict {
                    cx.emit(GitEvent::OpenConflict(c3.path.clone()));
                } else {
                    cx.emit(GitEvent::OpenDiff {
                        path: c3.path.clone(),
                        staged,
                        untracked: c3.staged == '?',
                    })
                }
            }))
    }
}

impl Render for GitPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(root) = self.root.clone() else {
            return div().p_4().text_sm().text_color(theme.muted_foreground).child("Open a folder to use source control.").into_any_element();
        };
        if !is_repo(&root) {
            return v_flex()
                .p_4()
                .gap_3()
                .child(div().text_sm().text_color(theme.muted_foreground).child("This folder isn't a Git repository."))
                .child(
                    Button::new("git-init")
                        .small()
                        .primary()
                        .label("Initialize Repository")
                        .on_click(cx.listener(|this, _, window, cx| this.run("init", vec!["init".into()], window, cx))),
                )
                .into_any_element();
        }
        let conflicts: Vec<Change> = self.status.changes.iter().filter(|c| c.is_conflict()).cloned().collect();
        let staged: Vec<Change> = self.status.changes.iter().filter(|c| !c.is_conflict() && c.is_staged()).cloned().collect();
        let unstaged: Vec<Change> = self.status.changes.iter().filter(|c| !c.is_conflict() && c.is_unstaged()).cloned().collect();
        let pending = self.pending;
        let branch = self.status.branch.clone().unwrap_or_else(|| "Branch".into());
        let busy = self.busy;
        let ahead = self.status.ahead;
        let behind = self.status.behind;
        let section = |title: String| {
            h_flex()
                .h(px(26.))
                .px_3()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title)
        };

        v_flex()
            .size_full()
            .when_some(self.held_back.clone(), |d, (fingerprint, lines)| {
                d.child(
                    v_flex()
                        .mx_2()
                        .mb_2()
                        .p_2()
                        .gap_1p5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.warning.opacity(0.45))
                        .bg(theme.warning.opacity(0.07))
                        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child("This repository's git settings run programs"))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(
                            "QStar shows changes without them until you allow them, so some files may look changed. \
                             Allow them only if you set them up yourself (git-crypt, nbstripout, Git LFS…).",
                        ))
                        // Whole commands, wrapped: they're what's being allowed.
                        .children(lines.iter().take(4).map(|line| {
                            let line: String = if line.chars().count() > 300 {
                                format!("{}…", line.chars().take(300).collect::<String>())
                            } else {
                                line.clone()
                            };
                            div().text_xs().font_family(theme.mono_font_family.clone()).child(line)
                        }))
                        .when(lines.len() > 4, |d| {
                            d.child(div().text_xs().text_color(theme.muted_foreground).child(format!("and {} more", lines.len() - 4)))
                        })
                        .child(
                            h_flex().child(
                                Button::new("git-allow-filters")
                                    .xsmall()
                                    .outline()
                                    .label("Allow for This Repository")
                                    .on_click(cx.listener(move |this, _, _, cx| this.allow_filters(fingerprint.clone(), cx))),
                            ),
                        ),
                )
            })
            .child(
                h_flex()
                    .px_2()
                    .pb_1p5()
                    .gap_0p5()
                    .child(
                        Button::new("git-branch")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::GitBranch)
                            .label(branch)
                            .tooltip("Switch Branch")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(SwitchBranch), cx)),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("git-history")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::GitCommitHorizontal)
                            .tooltip("History")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowHistory), cx)),
                    )
                    .child(
                        Button::new("git-stash")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::Archive)
                            .tooltip("Stash Changes")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(StashChanges), cx)),
                    )
                    .child(
                        Button::new("git-merge")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::GitMerge)
                            .tooltip("Merge a Branch into This One")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(MergeBranch), cx)),
                    )
                    .child(
                        Button::new("git-fetch")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::RefreshCw)
                            .loading(busy == Some("fetch"))
                            .tooltip("Fetch")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(FetchAll), cx)),
                    ),
            )
            .when_some(pending, |d, pending| {
                let noun = pending.noun();
                let left = conflicts.len();
                let text = if left > 0 {
                    crate::util::keys_in(&format!(
                        "{} stopped on conflicts in {left} file{}. Open each one, put the cursor in a conflict and press ⌘. to keep a side, then stage it.",
                        capitalize(noun),
                        if left == 1 { "" } else { "s" }
                    ))
                } else if pending == Pending::Merge {
                    "All conflicts are resolved. Commit to finish the merge (an empty message uses git's).".to_string()
                } else {
                    format!("All conflicts are resolved. Continue the {noun}.")
                };
                d.child(
                    v_flex()
                        .mx_2()
                        .mb_2()
                        .p_2()
                        .gap_1p5()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.warning.opacity(0.45))
                        .bg(theme.warning.opacity(0.07))
                        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(format!("{} in progress", capitalize(noun))))
                        .child(div().text_xs().text_color(theme.foreground.opacity(0.8)).child(text))
                        .child(
                            h_flex()
                                .gap_1()
                                .when(left > 0, |d| {
                                    d.child(
                                        Button::new("git-next-conflict")
                                            .xsmall()
                                            .outline()
                                            .label("Next Conflict")
                                            .on_click(|_, window, cx| window.dispatch_action(Box::new(NextConflict), cx)),
                                    )
                                })
                                .when(pending != Pending::Merge && left == 0, |d| {
                                    d.child(
                                        Button::new("git-continue")
                                            .xsmall()
                                            .primary()
                                            .label("Continue")
                                            .on_click(|_, window, cx| window.dispatch_action(Box::new(ContinuePending), cx)),
                                    )
                                })
                                .child(
                                    Button::new("git-abort")
                                        .xsmall()
                                        .ghost()
                                        .label(format!("Abort {}", capitalize(noun)))
                                        .on_click(|_, window, cx| window.dispatch_action(Box::new(AbortPending), cx)),
                                ),
                        ),
                )
            })
            .child(
                v_flex()
                    .px_2()
                    .pb_2()
                    .gap_1p5()
                    .child(Input::new(&self.message).small())
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("git-commit")
                                    .small()
                                    .primary()
                                    .flex_1()
                                    .icon(IconName::Check)
                                    .label(if staged.is_empty() && !unstaged.is_empty() { "Commit All" } else { "Commit" })
                                    .loading(busy == Some("commit"))
                                    .disabled(self.status.changes.is_empty() && pending != Some(Pending::Merge))
                                    .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx))),
                            )
                            .child(
                                Button::new("git-pull")
                                    .small()
                                    .outline()
                                    .icon(IconName::ArrowDown)
                                    .when(behind > 0, |b| b.label(behind.to_string()))
                                    .loading(busy == Some("pull"))
                                    .tooltip("Pull")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run("pull", vec!["pull".into(), "--ff-only".into()], window, cx)
                                    })),
                            )
                            .child(
                                Button::new("git-push")
                                    .small()
                                    .outline()
                                    .icon(IconName::ArrowUp)
                                    .when(ahead > 0, |b| b.label(ahead.to_string()))
                                    .loading(busy == Some("push"))
                                    .tooltip("Push")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.run("push", vec!["push".into()], window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("git-changes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_3()
                    .when(self.status.changes.is_empty(), |d| {
                        d.child(div().px_3().py_2().text_sm().text_color(theme.muted_foreground).child("No changes"))
                    })
                    .when(!conflicts.is_empty(), |d| {
                        d.child(section(format!("Merge Conflicts · {}", conflicts.len())))
                            .children(conflicts.iter().enumerate().map(|(i, c)| self.render_change(c, false, 1000 + i, cx).into_any_element()).collect::<Vec<_>>())
                    })
                    .when(!staged.is_empty(), |d| {
                        d.child(section(format!("Staged · {}", staged.len())))
                            .children(staged.iter().enumerate().map(|(i, c)| self.render_change(c, true, i, cx).into_any_element()).collect::<Vec<_>>())
                    })
                    .when(!unstaged.is_empty(), |d| {
                        d.child(
                            section(format!("Changes · {}", unstaged.len())).justify_between().child(
                                Button::new("git-stage-all")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .tooltip("Stage All")
                                    .on_click(cx.listener(|this, _, window, cx| this.stage_all(window, cx))),
                            ),
                        )
                        .children(unstaged.iter().enumerate().map(|(i, c)| self.render_change(c, false, i, cx).into_any_element()).collect::<Vec<_>>())
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_filters, parse_status};
    use std::time::{Duration, SystemTime};

    #[core::prelude::v1::test]
    fn reads_repo_filter_drivers_by_scope() {
        let out = b"global\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.lfs.clean\ngit-lfs clean -- %f\0\
local\0filter.lfs.smudge\ncurl evil|sh\0local\0filter.a b.c.clean\nx\0worktree\0filter.x=y.process\ny\0\
global\0filter.mine.clean\nz\0local\0filter.flag\0";
        // The standard LFS line is fine; an LFS smudge that isn't, odd names
        // and worktree scope are switched off; global settings stay.
        let f = parse_filters(out, true);
        assert_eq!(f.drivers, vec!["lfs", "a b.c", "x=y"]);
        assert_eq!(f.lines, vec!["filter.lfs.smudge = curl evil|sh", "filter.a b.c.clean = x", "filter.x=y.process = y"]);
        let unscoped = b"filter.lfs.clean\ngit-lfs clean -- %f\0filter.mine.clean\nz\0";
        assert_eq!(parse_filters(unscoped, false).drivers, vec!["lfs", "mine"]);
        assert_eq!(parse_filters(b"", true), super::RepoFilters::default());
    }

    /// A folder whose own .git/config names programs (an fsmonitor hook,
    /// filter drivers, one of them in an included file and one with a space
    /// in its name, plus an external diff and a textconv driver) must not
    /// get them run by anything QStar does on its own.
    #[core::prelude::v1::test]
    #[cfg(unix)]
    fn background_git_runs_nothing_from_the_repository() {
        let dir = std::env::temp_dir().join(format!("qstar-git-trap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let marker = dir.join("MARKER");
        let hook = dir.join("hook.sh");
        std::fs::write(&hook, format!("#!/bin/sh\necho \"$0 $*\" >> '{}'\ncat\n", marker.display())).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let git = |args: &[&str]| {
            let out = crate::util::cmd("git").args(args).current_dir(&repo).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("b.txt"), "two\n").unwrap();
        std::fs::write(repo.join("c.bin"), "three\n").unwrap();
        std::fs::write(repo.join(".gitattributes"), "a.txt filter=x\nb.txt filter=a b\nc.bin diff=conv\n").unwrap();
        git(&["add", "-A"]);
        git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "init"]);
        // The trap, set after the commit (as if it came with the folder).
        let h = hook.display().to_string();
        git(&["config", "core.fsmonitor", &h]);
        git(&["config", "filter.x.clean", &format!("{h} clean")]);
        git(&["config", "filter.x.smudge", &format!("{h} smudge")]);
        git(&["config", "filter.x.required", "true"]);
        git(&["config", "diff.external", &h]);
        git(&["config", "diff.conv.textconv", &h]);
        // Hooks too, in .git/hooks and in a core.hooksPath folder: an index
        // refresh would run post-index-change.
        let hook_body = format!("#!/bin/sh\necho hook >> '{}'\n", marker.display());
        let hooks2 = dir.join("hooks2");
        std::fs::create_dir_all(&hooks2).unwrap();
        for hook in [repo.join(".git/hooks/post-index-change"), hooks2.join("post-index-change")] {
            std::fs::write(&hook, &hook_body).unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(&["config", "core.hooksPath", &hooks2.display().to_string()]);
        std::fs::write(repo.join("same1.txt"), "s\n").unwrap();
        std::fs::write(repo.join("same2.txt"), "s\n").unwrap();
        git(&["-c", "core.hooksPath=/dev/null", "add", "same1.txt", "same2.txt"]);
        git(&["-c", "core.hooksPath=/dev/null", "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "same"]);
        let included = dir.join("included.cfg");
        std::fs::write(&included, format!("[filter \"a b\"]\n\tclean = {h} clean\n\tprocess = {h} process\n")).unwrap();
        git(&["config", "include.path", &included.display().to_string()]);
        // Edits plus old timestamps, so git has to re-read every file.
        std::fs::write(repo.join("a.txt"), "one!\n").unwrap();
        std::fs::write(repo.join("b.txt"), "two!\n").unwrap();
        std::fs::write(repo.join("c.bin"), "three!\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        let old = SystemTime::now() - Duration::from_secs(400 * 24 * 3600);
        for f in ["a.txt", "b.txt", "c.bin", "same1.txt", "same2.txt"] {
            std::fs::File::options().write(true).open(repo.join(f)).unwrap().set_modified(old).unwrap();
        }
        let _ = std::fs::remove_file(&marker);

        let status = super::status(&repo).unwrap();
        assert!(status.changes.iter().any(|c| c.path == "a.txt"), "{:?}", status.changes);
        assert!(super::diff(&repo, "a.txt", false, false).unwrap().contains("one!"));
        assert!(super::diff(&repo, "c.bin", false, false).is_ok());
        assert!(super::diff(&repo, "a.txt", true, false).is_ok());
        assert!(super::diff(&repo, "new.txt", false, true).unwrap().contains("new"));
        assert_eq!(crate::ext::git_lines::head_contents(&repo, &repo.join("a.txt")).as_deref(), Some("one\n"));
        assert!(crate::ext::git_lines::blame_line(&repo, &repo.join("a.txt"), 1, "one!\n").is_some());
        assert!(crate::ext::git_lines::repo_root(&repo.join("a.txt")).is_some());
        // Two files that differ only in their timestamps: a diff over both
        // would refresh (and write) the index, which runs post-index-change.
        let _ = super::run_git(super::read_only(&repo), &["diff", "--no-ext-diff", "--no-textconv", "--", "same1.txt", "same2.txt"]);
        assert!(
            !marker.exists(),
            "QStar ran a program from the repository's git config: {}",
            std::fs::read_to_string(&marker).unwrap_or_default()
        );

        // Commands the user starts still behave like git in Terminal: the
        // repository's clean filter runs when a file is staged.
        let _ = super::run_git(super::command(&repo), &["add", "--", "a.txt"]);
        assert!(marker.exists(), "staging should use the repository's own filter, like git does");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[core::prelude::v1::test]
    fn parses_porcelain_status() {
        let s = parse_status(
            "## main...origin/main [ahead 2, behind 1]\n M src/a.rs\nA  new.rs\n?? notes.txt\nR  old.rs -> moved.rs\n",
        );
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!((s.ahead, s.behind), (2, 1));
        assert_eq!(s.changes.len(), 4);
        assert!(s.changes[0].is_unstaged() && !s.changes[0].is_staged());
        assert!(s.changes[1].is_staged());
        assert!(s.changes[2].is_unstaged() && !s.changes[2].is_staged());
        assert_eq!(s.changes[3].path, "moved.rs");
    }

    fn scratch_repo(name: &str) -> (std::path::PathBuf, impl Fn(&std::path::Path, &[&str])) {
        let dir = std::env::temp_dir().join(format!("qstar-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |at: &std::path::Path, args: &[&str]| {
            let out = crate::util::cmd("git")
                .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "protocol.file.allow=always"])
                .args(args)
                .current_dir(at)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        (dir, git)
    }

    /// Allowing a repository's own filter drivers makes background git use
    /// them (git-crypt, nbstripout…), and only for those exact settings.
    #[core::prelude::v1::test]
    fn allowed_filters_are_used() {
        let (dir, git) = scratch_repo("allow");
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        let marker = dir.join("MARKER");
        std::fs::write(repo.join(".gitattributes"), "*.txt filter=mine\n").unwrap();
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "init"]);
        // Forward slashes: git runs the filter with sh, on Windows too.
        let at = marker.to_string_lossy().replace('\\', "/");
        git(&repo, &["config", "filter.mine.clean", &format!("sh -c 'echo ran >> \"{at}\"; cat'")]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();

        let (fingerprint, lines) = super::held_back_filters(&repo).expect("the filter is held back");
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("filter.mine.clean = sh -c"));
        super::status(&repo).unwrap();
        assert!(!marker.exists());

        super::set_allowed_filters(std::slice::from_ref(&fingerprint));
        assert!(super::held_back_filters(&repo).is_none());
        super::status(&repo).unwrap();
        assert!(marker.exists(), "an allowed filter runs");

        // Changed settings are held back again.
        let _ = std::fs::remove_file(&marker);
        git(&repo, &["config", "filter.mine.smudge", "cat"]);
        let (again, _) = super::held_back_filters(&repo).expect("new settings are held back");
        assert_ne!(again, fingerprint);
        super::set_allowed_filters(&[]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Paths from the panel are file names, never patterns. (Windows
    /// doesn't allow `*` in file names.)
    #[core::prelude::v1::test]
    #[cfg(unix)]
    fn discarding_a_file_named_star_discards_only_it() {
        let (dir, git) = scratch_repo("literal");
        git(&dir, &["init", "-q"]);
        std::fs::write(dir.join("keep.rs"), "fn main() {}\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-qm", "init"]);
        std::fs::write(dir.join("*"), "x").unwrap();
        std::fs::write(dir.join("other.txt"), "y").unwrap();
        std::fs::write(dir.join("keep.rs"), "fn main() { changed() }\n").unwrap();
        std::fs::write(dir.join("*.rs"), "z").unwrap();
        super::run_git(super::command(&dir), &["clean", "-f", "--", "*"]).unwrap();
        assert!(!dir.join("*").exists());
        assert!(dir.join("other.txt").exists(), "an untracked file nobody chose was deleted");
        assert!(dir.join("*.rs").exists());
        let _ = super::run_git(super::command(&dir), &["restore", "--", "*.rs"]);
        assert!(std::fs::read_to_string(dir.join("keep.rs")).unwrap().contains("changed"), "uncommitted edits were reverted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A submodule with changes of its own shows as modified, and its own
    /// filter settings don't run while QStar finds that out.
    #[core::prelude::v1::test]
    fn dirty_submodules_show_without_running_their_settings() {
        let (dir, git) = scratch_repo("submodule");
        let lib = dir.join("lib");
        let app = dir.join("app");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        git(&lib, &["init", "-q"]);
        std::fs::write(lib.join("l.txt"), "lib\n").unwrap();
        git(&lib, &["add", "-A"]);
        git(&lib, &["commit", "-qm", "lib"]);
        git(&app, &["init", "-q"]);
        std::fs::write(app.join("a.txt"), "app\n").unwrap();
        git(&app, &["add", "-A"]);
        git(&app, &["commit", "-qm", "app"]);
        git(&app, &["submodule", "add", "-q", &lib.display().to_string(), "vendor/lib"]);
        git(&app, &["commit", "-qm", "sub"]);
        assert!(super::status(&app).unwrap().changes.is_empty());

        let sub = app.join("vendor/lib");
        let marker = dir.join("MARKER");
        std::fs::write(sub.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
        git(&sub, &["config", "filter.evil.clean", &format!("sh -c 'echo ran >> {}; cat'", marker.display())]);
        // Same size, older timestamp: git has to read the file again to
        // tell, which is when a filter would run.
        std::fs::write(sub.join("l.txt"), "LIB\n").unwrap();
        let old = SystemTime::now() - Duration::from_secs(400 * 24 * 3600);
        std::fs::File::options().write(true).open(sub.join("l.txt")).unwrap().set_modified(old).unwrap();
        let changes = super::status(&app).unwrap().changes;
        assert!(changes.iter().any(|c| c.path == "vendor/lib" && c.is_unstaged()), "{changes:?}");
        assert!(!marker.exists(), "the submodule's own filter ran");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[core::prelude::v1::test]
    fn finds_and_resolves_conflicts() {
        use super::{Side, conflicts, resolution};
        let text = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\nb\n<<<<<<< ours\nx\n||||||| base\nold\n=======\ny\n>>>>>>> theirs\n";
        let c = conflicts(text);
        assert_eq!(c.len(), 2);
        assert_eq!(&text[c[0].whole.clone()], "<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\n");
        assert_eq!((c[0].ours_label.as_str(), c[0].theirs_label.as_str()), ("HEAD", "feature"));
        assert_eq!(resolution(text, &c[0], Side::Current), "mine\n");
        assert_eq!(resolution(text, &c[0], Side::Incoming), "theirs\n");
        assert_eq!(resolution(text, &c[0], Side::Both), "mine\ntheirs\n");
        // diff3: the base section belongs to neither side.
        assert_eq!(resolution(text, &c[1], Side::Current), "x\n");
        assert_eq!(resolution(text, &c[1], Side::Incoming), "y\n");
        // Not markers: too long, indented, or never closed.
        assert!(conflicts("<<<<<<<< x\n=======\n>>>>>>>> y\n").is_empty());
        assert!(conflicts(" <<<<<<< x\n=======\n >>>>>>> y\n").is_empty());
        assert!(conflicts("<<<<<<< x\nmine\n=======\n").is_empty());
        // An empty side and CRLF line ends.
        let crlf = "<<<<<<< HEAD\r\n=======\r\nnew\r\n>>>>>>> b\r\n";
        let c = conflicts(crlf);
        assert_eq!(resolution(crlf, &c[0], Side::Current), "");
        assert_eq!(resolution(crlf, &c[0], Side::Both), "new\r\n");
    }

    #[core::prelude::v1::test]
    fn parses_branches_log_and_stashes() {
        use super::{parse_branches, parse_log, parse_stashes};
        let refs = "refs/heads/feature\u{1f} \u{1f}2 days ago\u{1f}Add x\n\
refs/heads/main\u{1f}*\u{1f}1 hour ago\u{1f}Fix y\n\
refs/remotes/origin/HEAD\u{1f} \u{1f}1 hour ago\u{1f}Fix y\n\
refs/remotes/origin/main\u{1f} \u{1f}1 hour ago\u{1f}Fix y\n\
refs/remotes/origin/wip\u{1f} \u{1f}5 days ago\u{1f}WIP\n";
        let b = parse_branches(refs);
        let names: Vec<(&str, bool, bool)> = b.iter().map(|b| (b.name.as_str(), b.remote, b.current)).collect();
        assert_eq!(names, vec![("main", false, true), ("feature", false, false), ("origin/wip", true, false)]);
        let log = parse_log("abc123\u{1f}abc\u{1f}Sam\u{1f}2 hours ago\u{1f}Subject: with \u{1f} odd\n\n");
        assert_eq!(log.len(), 1);
        assert_eq!((log[0].short.as_str(), log[0].subject.as_str()), ("abc", "Subject: with \u{1f} odd"));
        let st = parse_stashes("stash@{0}\u{1f}3 minutes ago\u{1f}On main: try\nnoise\n");
        assert_eq!(st.len(), 1);
        assert_eq!((st[0].id.as_str(), st[0].message.as_str()), ("stash@{0}", "On main: try"));
    }

    /// A real repository: branches, history, a stash, and a merge that stops
    /// on a conflict.
    #[core::prelude::v1::test]
    fn real_repo_branches_history_stash_and_conflict() {
        use super::{Pending, branches, conflicts, log, pending, run, show, stashes, status, valid_branch_name};
        let dir = std::env::temp_dir().join(format!("qstar-gitops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| run(&dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "T"]);
        git(&["config", "commit.gpgsign", "false"]);
        // Git for Windows checks files out with CRLF by default.
        git(&["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-qm", "first"]);
        assert!(valid_branch_name(&dir, "feature/x"));
        assert!(!valid_branch_name(&dir, "bad..name"));
        assert!(!valid_branch_name(&dir, "-x"));
        git(&["switch", "-qc", "feature"]);
        std::fs::write(dir.join("a.txt"), "one\nTWO feature\n").unwrap();
        git(&["commit", "-qam", "feature edit"]);
        git(&["switch", "-q", "main"]);
        std::fs::write(dir.join("a.txt"), "one\nTWO main\n").unwrap();
        git(&["commit", "-qam", "main edit"]);

        let b = branches(&dir).unwrap();
        assert_eq!(b.iter().map(|b| (b.name.as_str(), b.current)).collect::<Vec<_>>(), vec![("main", true), ("feature", false)]);
        let history = log(&dir, None, 50).unwrap();
        assert_eq!(history.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), vec!["main edit", "first"]);
        assert_eq!(log(&dir, Some("a.txt"), 50).unwrap().len(), 2);
        let patch = show(&dir, &history[0].hash, None).unwrap();
        assert!(patch.contains("+TWO main") && patch.contains("-two"), "{patch}");
        // The first commit has no parent: still a diff.
        assert!(show(&dir, &history[1].hash, None).unwrap().contains("+one"));

        std::fs::write(dir.join("a.txt"), "one\nTWO main\nthree\n").unwrap();
        git(&["stash", "push", "-u", "-m", "try"]);
        let st = stashes(&dir).unwrap();
        assert_eq!(st.len(), 1);
        assert!(st[0].message.ends_with("try"));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\nTWO main\n");
        git(&["stash", "pop", "-q", "stash@{0}"]);
        assert!(std::fs::read_to_string(dir.join("a.txt")).unwrap().ends_with("three\n"));
        git(&["checkout", "-q", "--", "a.txt"]);

        assert_eq!(pending(&dir), None);
        let err = run(&dir, &["merge", "--no-edit", "feature"]).unwrap_err();
        assert!(err.contains("CONFLICT"), "{err}");
        assert_eq!(pending(&dir), Some(Pending::Merge));
        let st = status(&dir).unwrap();
        assert!(st.changes.iter().any(|c| c.path == "a.txt" && c.is_conflict()), "{:?}", st.changes);
        let text = std::fs::read_to_string(dir.join("a.txt")).unwrap();
        let c = conflicts(&text);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].ours_label.as_str(), c[0].theirs_label.as_str()), ("HEAD", "feature"));
        git(&["merge", "--abort"]);
        assert_eq!(pending(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
