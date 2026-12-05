//! Source control: a Git panel built on the `git` command line.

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

/// `git` in `dir` for commands the user starts (stage, commit, discard…)
/// and for ones that never read the working tree (rev-parse, var). It
/// behaves like git in Terminal, except that a repository can't make QStar
/// run its fsmonitor hook.
pub fn command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("PATH", crate::util::login_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    set_config(&mut cmd, &[("core.fsmonitor".into(), "false".into())]);
    cmd
}

/// `git` in `dir` for what QStar runs by itself (status after every change,
/// diffs, the gutter, inline blame). Opening a folder must never run code
/// from it, and a `.git/config` that came with the folder (say, inside a
/// downloaded archive) can name programs that git runs while it reads the
/// working tree: the fsmonitor hook and filter drivers. Both are switched
/// off here; that only changes what QStar displays. Diff callers also pass
/// `--no-ext-diff --no-textconv`.
pub fn read_only(dir: &Path) -> Command {
    let mut cmd = command(dir);
    let mut pairs = vec![("core.fsmonitor".to_string(), "false".to_string())];
    for driver in repo_filter_drivers(dir) {
        for var in ["clean", "smudge", "process"] {
            pairs.push((format!("filter.{driver}.{var}"), String::new()));
        }
        pairs.push((format!("filter.{driver}.required"), "false".into()));
    }
    set_config(&mut cmd, &pairs);
    // Background status mustn't take index.lock from under the user's own git.
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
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

/// Filter drivers the repository defines in its own config (local or
/// worktree scope, including files those include). The user's global and
/// system settings are theirs and stay, as do Git LFS's standard commands.
/// `git config` only reads config, so asking runs nothing.
fn repo_filter_drivers(dir: &Path) -> Vec<String> {
    let list = |scoped: bool| {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir).env("PATH", crate::util::login_path()).stdin(std::process::Stdio::null());
        cmd.args(["config", "-z"]);
        if scoped {
            cmd.arg("--show-scope");
        }
        cmd.args(["--get-regexp", r"^filter\."]).output()
    };
    match list(true) {
        Ok(out) if out.status.success() => parse_filter_drivers(&out.stdout, true),
        // 1: no filter settings anywhere.
        Ok(out) if out.status.code() == Some(1) => Vec::new(),
        // A git too old for --show-scope: switch off every driver it lists.
        _ => match list(false) {
            Ok(out) if out.status.success() => parse_filter_drivers(&out.stdout, false),
            _ => Vec::new(),
        },
    }
}

/// Driver names from `git config -z [--show-scope] --get-regexp '^filter\.'`
/// (`[scope NUL] key LF value NUL`…). Without scopes every driver counts.
fn parse_filter_drivers(out: &[u8], scoped: bool) -> Vec<String> {
    let text = String::from_utf8_lossy(out);
    let mut fields = text.split('\0');
    let mut drivers: Vec<String> = Vec::new();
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
        if !lfs_default && !drivers.iter().any(|d| d == driver) {
            drivers.push(driver.to_string());
        }
    }
    drivers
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
    run_git(read_only(root), &["status", "--porcelain=v1", "-b", "-uall", "--ignore-submodules=dirty"]).map(|t| parse_status(&t))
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

#[derive(Clone)]
pub enum GitEvent {
    OpenDiff { path: String, staged: bool, untracked: bool },
    Changed(usize),
}

impl EventEmitter<GitEvent> for GitPanel {}

pub struct GitPanel {
    root: Option<PathBuf>,
    pub status: Status,
    message: Entity<InputState>,
    busy: Option<&'static str>,
    _task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl GitPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| InputState::new(window, cx).placeholder("Message (⌘↩ to commit)"));
        let sub = cx.subscribe_in(&message, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = event {
                this.commit(window, cx);
            }
        });
        Self {
            root: None,
            status: Status::default(),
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

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone().filter(|r| is_repo(r)) else {
            self.status = Status::default();
            cx.notify();
            return;
        };
        let task = cx.background_spawn(async move { status(&root) });
        self._task = Some(cx.spawn(async move |this, cx| {
            if let Ok(status) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.status = status;
                    cx.emit(GitEvent::Changed(this.status.changes.len()));
                    cx.notify();
                });
            }
        }));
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
        let letter = if staged { change.staged } else if change.staged == '?' { 'U' } else { change.worktree };
        let color = match letter {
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
                    .when(!staged, |d| {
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
                            .tooltip(if staged { "Unstage" } else { "Stage" })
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
                cx.emit(GitEvent::OpenDiff {
                    path: c3.path.clone(),
                    staged,
                    untracked: c3.staged == '?',
                })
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
        let staged: Vec<Change> = self.status.changes.iter().filter(|c| c.is_staged()).cloned().collect();
        let unstaged: Vec<Change> = self.status.changes.iter().filter(|c| c.is_unstaged()).cloned().collect();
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
                                    .disabled(self.status.changes.is_empty())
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
    use super::{parse_filter_drivers, parse_status};
    use std::time::{Duration, SystemTime};

    #[core::prelude::v1::test]
    fn reads_repo_filter_drivers_by_scope() {
        let out = b"global\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.lfs.clean\ngit-lfs clean -- %f\0\
local\0filter.lfs.smudge\ncurl evil|sh\0local\0filter.a b.c.clean\nx\0worktree\0filter.x=y.process\ny\0\
global\0filter.mine.clean\nz\0local\0filter.flag\0";
        // The standard LFS line is fine; an LFS smudge that isn't, odd names
        // and worktree scope are switched off; global settings stay.
        assert_eq!(parse_filter_drivers(out, true), vec!["lfs", "a b.c", "x=y"]);
        let unscoped = b"filter.lfs.clean\ngit-lfs clean -- %f\0filter.mine.clean\nz\0";
        assert_eq!(parse_filter_drivers(unscoped, false), vec!["lfs", "mine"]);
        assert!(parse_filter_drivers(b"", true).is_empty());
    }

    /// A folder whose own .git/config names programs (an fsmonitor hook,
    /// filter drivers, one of them in an included file and one with a space
    /// in its name, plus an external diff and a textconv driver) must not
    /// get them run by anything QStar does on its own.
    #[core::prelude::v1::test]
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
            let out = std::process::Command::new("git").args(args).current_dir(&repo).output().unwrap();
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
        let included = dir.join("included.cfg");
        std::fs::write(&included, format!("[filter \"a b\"]\n\tclean = {h} clean\n\tprocess = {h} process\n")).unwrap();
        git(&["config", "include.path", &included.display().to_string()]);
        // Edits plus old timestamps, so git has to re-read every file.
        std::fs::write(repo.join("a.txt"), "one!\n").unwrap();
        std::fs::write(repo.join("b.txt"), "two!\n").unwrap();
        std::fs::write(repo.join("c.bin"), "three!\n").unwrap();
        std::fs::write(repo.join("new.txt"), "new\n").unwrap();
        let old = SystemTime::now() - Duration::from_secs(400 * 24 * 3600);
        for f in ["a.txt", "b.txt", "c.bin"] {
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
}
