//! Branches, history, stashes and merge conflicts: the git features that
//! work through a picker or in the editor. The Source Control panel
//! (`git.rs`) stages and commits, and has buttons for these.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    WindowExt as _,
    button::ButtonVariant,
    input::{CodeActionProvider, EditorState},
    notification::Notification,
};
use gpui_kit::*;
use lsp_types::{CodeAction, CodeActionKind};
use serde_json::json;

use super::{Workspace, prompt_glue::Answer};
use crate::git::{
    self, AbortPending, ApplyStash, ContinuePending, CreateBranch, DropStash, FetchAll, MergeBranch, NextConflict, Pending, PopStash,
    ShowFileHistory, ShowHistory, Side, StashChanges, SwitchBranch,
};
use crate::palette::Prompt;

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Git: Switch Branch…", None, Box::new(SwitchBranch)),
        ("Git: Create Branch…", None, Box::new(CreateBranch)),
        ("Git: Merge Branch into Current…", None, Box::new(MergeBranch)),
        ("Git: View History", None, Box::new(ShowHistory)),
        ("Git: View File History", None, Box::new(ShowFileHistory)),
        ("Git: Stash Changes…", None, Box::new(StashChanges)),
        ("Git: Apply Stash…", None, Box::new(ApplyStash)),
        ("Git: Pop Stash…", None, Box::new(PopStash)),
        ("Git: Drop Stash…", None, Box::new(DropStash)),
        ("Git: Fetch", None, Box::new(FetchAll)),
        ("Git: Next Merge Conflict", None, Box::new(NextConflict)),
        ("Git: Abort Merge / Rebase", None, Box::new(AbortPending)),
        ("Git: Continue Rebase / Cherry-Pick", None, Box::new(ContinuePending)),
    ]
}

/// Identity for git notifications, so a new one replaces the last.
struct GitNotice;

#[derive(Clone, Copy, PartialEq)]
enum StashUse {
    Apply,
    Pop,
    Drop,
}

/// `subject   · author, when`, cut to a readable length.
fn commit_label(c: &git::Commit) -> String {
    let subject: String = if c.subject.chars().count() > 72 { c.subject.chars().take(72).chain(['…']).collect() } else { c.subject.clone() };
    format!("{}  {subject}    · {}, {}", c.short, c.author, c.when)
}

fn branch_label(b: &git::Branch) -> String {
    let subject: String = if b.subject.chars().count() > 60 { b.subject.chars().take(60).chain(['…']).collect() } else { b.subject.clone() };
    format!("{}    · {}  {subject}", b.name, b.when)
}

/// The local name `git switch` gives a remote branch (`origin/x` → `x`).
fn local_name(remote: &str) -> &str {
    remote.split_once('/').map_or(remote, |(_, n)| n)
}

impl Workspace {
    pub(super) fn git_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &SwitchBranch, window, cx| this.pick_branch(false, window, cx)))
            .on_action(cx.listener(|this, _: &CreateBranch, window, cx| this.pick_branch(true, window, cx)))
            .on_action(cx.listener(|this, _: &MergeBranch, window, cx| this.pick_merge(window, cx)))
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| this.show_history(false, window, cx)))
            .on_action(cx.listener(|this, _: &ShowFileHistory, window, cx| this.show_history(true, window, cx)))
            .on_action(cx.listener(|this, _: &StashChanges, window, cx| this.stash_changes(window, cx)))
            .on_action(cx.listener(|this, _: &ApplyStash, window, cx| this.pick_stash(StashUse::Apply, window, cx)))
            .on_action(cx.listener(|this, _: &PopStash, window, cx| this.pick_stash(StashUse::Pop, window, cx)))
            .on_action(cx.listener(|this, _: &DropStash, window, cx| this.pick_stash(StashUse::Drop, window, cx)))
            .on_action(cx.listener(|this, _: &FetchAll, window, cx| this.git_fetch(window, cx)))
            .on_action(cx.listener(|this, _: &NextConflict, window, cx| this.next_conflict(true, window, cx)))
            .on_action(cx.listener(|this, _: &AbortPending, window, cx| this.abort_pending(window, cx)))
            .on_action(cx.listener(|this, _: &ContinuePending, window, cx| this.continue_pending(window, cx)))
    }

    fn git_note(&self, title: &'static str, note: Notification, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(note.title(title).id::<GitNotice>(), cx);
    }

    /// The repository the Source Control panel shows, or a note saying
    /// there isn't one.
    fn repo(&self, title: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Option<PathBuf> {
        let root = self.git.read(cx).root().filter(|r| git::is_repo(r));
        if root.is_none() {
            self.git_note(title, Notification::info("Open a folder that's a Git repository first."), window, cx);
        }
        root
    }

    /// Commands that rewrite files on disk must not run under unsaved
    /// edits: the tab and the file would disagree.
    fn saved_first(&self, title: &'static str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = self.unsaved_count();
        if unsaved > 0 {
            let files = if unsaved == 1 { "1 file has".to_string() } else { format!("{unsaved} files have") };
            self.git_note(title, Notification::warning(format!("{files} unsaved changes. Save them first.")), window, cx);
        }
        unsaved == 0
    }

    /// Run git in the background, then refresh what shows git state and
    /// hand the result to `done`.
    fn git_then(
        &mut self,
        root: PathBuf,
        args: Vec<String>,
        done: impl FnOnce(&mut Workspace, Result<String, String>, &mut Window, &mut Context<Workspace>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx.background_spawn(async move {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            git::run(&root, &refs)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(err) = &result {
                log::info!("git: {err}");
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.branch = this.root(cx).as_deref().and_then(super::read_branch);
                this.git.update(cx, |g, cx| g.refresh(cx));
                done(this, result, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// After a command that can stop on conflicts (merge, stash apply…).
    fn after_conflicts(&mut self, title: &'static str, what: String, result: Result<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(_) => self.git_note(title, Notification::success(what), window, cx),
            Err(err) if err.contains("CONFLICT") => {
                let files = err.lines().filter(|l| l.starts_with("CONFLICT")).count().max(1);
                let text = crate::util::keys_in(&format!(
                    "Stopped on conflicts in {files} file{}. They're listed in Source Control: open each one, put the cursor in a conflict and press ⌘. to keep a side, then stage it.",
                    if files == 1 { "" } else { "s" }
                ));
                self.git_note(title, Notification::warning(text), window, cx);
                window.dispatch_action(Box::new(super::ShowSourceControl), cx);
            }
            Err(err) => self.git_note(title, Notification::error(err), window, cx),
        }
    }

    // -------------------------------------------------------------- branches

    fn pick_branch(&mut self, create_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = if create_only { "Create Branch" } else { "Switch Branch" };
        let Some(root) = self.repo(title, window, cx) else { return };
        let branches = if create_only {
            Vec::new()
        } else {
            match git::branches(&root) {
                Ok(b) => b,
                Err(err) => return self.git_note(title, Notification::error(err), window, cx),
            }
        };
        let current = branches.iter().find(|b| b.current).map(|b| b.name.clone()).or_else(|| self.branch.clone()).unwrap_or_default();
        let items: Vec<(String, String)> = branches
            .iter()
            .filter(|b| !b.current)
            .map(|b| (branch_label(b), format!("{}\n{}", if b.remote { "remote" } else { "local" }, b.name)))
            .collect();
        let prompt = Prompt {
            placeholder: if create_only {
                format!("Name of the new branch (from {current})")
            } else {
                format!("Switch from {current} to…  ·  or type a name to create a branch")
            },
            empty_hint: if items.is_empty() && !create_only { "No other branches yet. Type a name to create one." } else { "Type a name, then press Enter" }.into(),
            free_text: true,
            icon: Some(Lucide::GitBranch),
            typed_verb: Some("Create branch".into()),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let (args, name): (Vec<String>, String) = match answer {
                    Answer::Picked(value) => {
                        let Some((kind, name)) = value.split_once('\n') else { return };
                        if kind == "remote" {
                            (vec!["switch".into(), "--track".into(), name.into()], local_name(name).to_string())
                        } else {
                            (vec!["switch".into(), name.into()], name.to_string())
                        }
                    }
                    Answer::Typed(name) => {
                        let name = name.trim().to_string();
                        if !git::valid_branch_name(&root, &name) {
                            let note = Notification::warning(format!("\u{201c}{name}\u{201d} can't be a branch name."));
                            return this.git_note(title, note, window, cx);
                        }
                        (vec!["switch".into(), "-c".into(), name.clone()], name)
                    }
                };
                if !this.saved_first(title, window, cx) {
                    return;
                }
                this.git_then(
                    root,
                    args,
                    move |this, result, window, cx| match result {
                        Ok(_) => this.git_note(title, Notification::success(format!("On branch {name}.")), window, cx),
                        Err(err) => this.git_note(title, Notification::error(err), window, cx),
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn pick_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Merge Branch";
        let Some(root) = self.repo(TITLE, window, cx) else { return };
        if let Some(p) = git::pending(&root) {
            let note = Notification::warning(format!("A {} is already in progress. Finish or abort it first.", p.noun()));
            return self.git_note(TITLE, note, window, cx);
        }
        let branches = match git::branches(&root) {
            Ok(b) => b,
            Err(err) => return self.git_note(TITLE, Notification::error(err), window, cx),
        };
        let current = branches.iter().find(|b| b.current).map(|b| b.name.clone()).unwrap_or_default();
        let items: Vec<(String, String)> = branches.iter().filter(|b| !b.current).map(|b| (branch_label(b), b.name.clone())).collect();
        if items.is_empty() {
            return self.git_note(TITLE, Notification::info("There's no other branch to merge."), window, cx);
        }
        let prompt = Prompt {
            placeholder: format!("Merge which branch into {current}?"),
            empty_hint: "No branch matches".into(),
            icon: Some(Lucide::GitMerge),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(name) = answer else { return };
                if !this.saved_first(TITLE, window, cx) {
                    return;
                }
                let what = format!("Merged {name} into {current}.");
                this.git_then(
                    root,
                    vec!["merge".into(), "--no-edit".into(), name],
                    move |this, result, window, cx| this.after_conflicts(TITLE, what, result, window, cx),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn git_fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo("Fetch", window, cx) else { return };
        self.git_then(
            root,
            vec!["fetch".into(), "--all".into(), "--prune".into()],
            |this, result, window, cx| match result {
                Ok(_) => this.git_note("Fetch", Notification::success("Fetched from every remote."), window, cx),
                Err(err) => this.git_note("Fetch", Notification::error(err), window, cx),
            },
            window,
            cx,
        );
    }

    // --------------------------------------------------------------- history

    fn show_history(&mut self, file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = if file { "File History" } else { "History" };
        let Some(root) = self.repo(title, window, cx) else { return };
        let path = if file {
            let rel = self
                .active_path()
                .and_then(|p| p.strip_prefix(&root).ok().map(|r| r.to_string_lossy().replace('\\', "/")));
            match rel {
                Some(rel) => Some(rel),
                None => return self.git_note(title, Notification::info("Open a file from this repository first."), window, cx),
            }
        } else {
            None
        };
        let commits = match git::log(&root, path.as_deref(), 500) {
            Ok(c) => c,
            Err(err) if err.contains("does not have any commits") => Vec::new(),
            Err(err) => return self.git_note(title, Notification::error(err), window, cx),
        };
        if commits.is_empty() {
            return self.git_note(title, Notification::info("No commits yet."), window, cx);
        }
        let whose = match &path {
            Some(p) => p.rsplit('/').next().unwrap_or(p).to_string(),
            None => self.branch.clone().unwrap_or_else(|| "this branch".into()),
        };
        let n = commits.len();
        let prompt = Prompt {
            placeholder: format!("History of {whose}  ·  {n}{} commit{}  ·  type to filter", if n == 500 { "+" } else { "" }, if n == 1 { "" } else { "s" }),
            empty_hint: "No commit matches".into(),
            icon: Some(Lucide::GitCommitHorizontal),
            ..Default::default()
        };
        let items: Vec<(String, String)> = commits.iter().map(|c| (commit_label(c), format!("{}\n{}\n{}", c.hash, c.short, c.subject))).collect();
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(value) = answer else { return };
                let mut parts = value.splitn(3, '\n');
                let (Some(hash), Some(short), Some(subject)) = (parts.next(), parts.next(), parts.next()) else { return };
                this.open_commit(&root, hash, short, subject, path.as_deref(), window, cx);
            },
            window,
            cx,
        );
    }

    /// What a commit changed (in `path` only, for a file's history), in a tab.
    fn open_commit(&mut self, root: &std::path::Path, hash: &str, short: &str, subject: &str, path: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let patch = match git::show(root, hash, path) {
            Ok(p) => p,
            Err(err) => return self.git_note("History", Notification::error(err), window, cx),
        };
        let subject: String = if subject.chars().count() > 40 { subject.chars().take(40).chain(['…']).collect() } else { subject.to_string() };
        let title = format!("{short} {subject}");
        if !self.open_patch(title, &patch, path.map(|p| root.join(p)), window, cx) {
            self.git_note("History", Notification::info(format!("{short} changed no file contents (only modes or a merge).")), window, cx);
        }
    }

    // ----------------------------------------------------------------- stash

    fn stash_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Stash Changes";
        let Some(root) = self.repo(TITLE, window, cx) else { return };
        if self.git.read(cx).status.changes.is_empty() {
            return self.git_note(TITLE, Notification::info("There are no changes to stash."), window, cx);
        }
        if !self.saved_first(TITLE, window, cx) {
            return;
        }
        let prompt = Prompt {
            placeholder: "Stash message (optional), then press Enter".into(),
            empty_hint: "Saves your changes, new files included, and resets the folder to the last commit".into(),
            free_text: true,
            icon: Some(Lucide::Archive),
            typed_verb: Some("Stash as".into()),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            Vec::new(),
            move |this, answer, window, cx| {
                let message = match answer {
                    Answer::Typed(t) | Answer::Picked(t) => t.trim().to_string(),
                };
                let mut args: Vec<String> = vec!["stash".into(), "push".into(), "--include-untracked".into()];
                if !message.is_empty() {
                    args.extend(["-m".into(), message]);
                }
                this.git_then(
                    root,
                    args,
                    |this, result, window, cx| match result {
                        Ok(_) => this.git_note(TITLE, Notification::success("Stashed. Git: Pop Stash… brings the changes back."), window, cx),
                        Err(err) => this.git_note(TITLE, Notification::error(err), window, cx),
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn pick_stash(&mut self, how: StashUse, window: &mut Window, cx: &mut Context<Self>) {
        let title = match how {
            StashUse::Apply => "Apply Stash",
            StashUse::Pop => "Pop Stash",
            StashUse::Drop => "Drop Stash",
        };
        let Some(root) = self.repo(title, window, cx) else { return };
        let stashes = match git::stashes(&root) {
            Ok(s) => s,
            Err(err) => return self.git_note(title, Notification::error(err), window, cx),
        };
        if stashes.is_empty() {
            return self.git_note(title, Notification::info("There are no stashes."), window, cx);
        }
        let prompt = Prompt {
            placeholder: match how {
                StashUse::Apply => "Apply which stash? (it stays in the list)",
                StashUse::Pop => "Pop which stash? (applied, then removed)",
                StashUse::Drop => "Delete which stash?",
            }
            .into(),
            empty_hint: "No stash matches".into(),
            icon: Some(Lucide::Archive),
            ..Default::default()
        };
        let items = stashes.iter().map(|s| (format!("{}  {}    · {}", s.id, s.message, s.when), s.id.clone())).collect();
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(id) = answer else { return };
                if how == StashUse::Drop {
                    let ws = cx.entity();
                    let name = id.clone();
                    window.open_alert_dialog(cx, move |dialog, _, _| {
                        let ws = ws.clone();
                        let root = root.clone();
                        let id = id.clone();
                        dialog
                            .title(format!("Delete {name}?"))
                            .description("Its changes will be gone. This can't be undone.")
                            .confirm()
                            .ok_text("Delete")
                            .ok_variant(ButtonVariant::Danger)
                            .on_ok(move |_, window, cx| {
                                let (root, id) = (root.clone(), id.clone());
                                ws.update(cx, |this, cx| {
                                    this.git_then(
                                        root,
                                        vec!["stash".into(), "drop".into(), id],
                                        |this, result, window, cx| {
                                            if let Err(err) = result {
                                                this.git_note(title, Notification::error(err), window, cx);
                                            }
                                        },
                                        window,
                                        cx,
                                    )
                                });
                                true
                            })
                    });
                    return;
                }
                if !this.saved_first(title, window, cx) {
                    return;
                }
                let verb = if how == StashUse::Pop { "pop" } else { "apply" };
                let what = format!("Applied {id}.");
                this.git_then(
                    root,
                    vec!["stash".into(), verb.into(), id],
                    move |this, result, window, cx| this.after_conflicts(title, what, result, window, cx),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    // ------------------------------------------------------- merge conflicts

    /// A conflicted file from the Source Control panel: open it at its first
    /// conflict and say how to resolve it.
    pub(super) fn open_conflict(&mut self, rel: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.git.read(cx).root() else { return };
        self.open_path(root.join(&rel), window, cx);
        let found = self.jump_to_conflict(false, window, cx);
        if found {
            let text = crate::util::keys_in("Press ⌘. in a conflict to keep the current change, the incoming one or both.");
            self.git_note("Merge Conflict", Notification::info(text), window, cx);
        }
    }

    /// Move the cursor to the next conflict in the active file (after the
    /// cursor, wrapping). False when the file has none.
    fn jump_to_conflict(&mut self, after_cursor: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(editor) = self.active_editor() else { return false };
        let (text, cursor) = {
            let e = editor.read(cx);
            (e.value().to_string(), e.selected_range().end)
        };
        let all = git::conflicts(&text);
        let next = if after_cursor { all.iter().find(|c| c.whole.start > cursor).or(all.first()) } else { all.first() };
        let Some(c) = next else { return false };
        let line = text[..c.whole.start].matches('\n').count() as u32 + 1;
        self.go_to(line, 1, window, cx);
        true
    }

    /// The next conflict: in this file, else in the next conflicted file.
    fn next_conflict(&mut self, _: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.jump_to_conflict(true, window, cx) {
            return;
        }
        let Some(root) = self.repo("Next Conflict", window, cx) else { return };
        let files: Vec<String> = self.git.read(cx).status.changes.iter().filter(|c| c.is_conflict()).map(|c| c.path.clone()).collect();
        let active = self.active_path();
        let here = active.as_ref().and_then(|a| files.iter().position(|f| root.join(f) == *a));
        // The next conflicted file that still has markers.
        for k in 1..=files.len() {
            let ix = here.map_or(k - 1, |h| (h + k) % files.len());
            let path = root.join(&files[ix]);
            if Some(&path) == active.as_ref() {
                continue;
            }
            let has = std::fs::read_to_string(&path).is_ok_and(|t| !git::conflicts(&t).is_empty());
            if has {
                self.open_path(path, window, cx);
                self.jump_to_conflict(false, window, cx);
                return;
            }
        }
        let text = match git::pending(&root) {
            Some(Pending::Merge) => "No conflicts left. Stage the files, then commit to finish the merge.".to_string(),
            Some(p) => format!("No conflicts left. Stage the files, then continue the {}.", p.noun()),
            None => "No merge conflicts.".to_string(),
        };
        self.git_note("Next Conflict", Notification::info(text), window, cx);
    }

    fn abort_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo("Abort", window, cx) else { return };
        let Some(pending) = git::pending(&root) else {
            return self.git_note("Abort", Notification::info("No merge or rebase is in progress."), window, cx);
        };
        let noun = pending.noun();
        let ws = cx.entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let ws = ws.clone();
            let root = root.clone();
            dialog
                .title(format!("Abort the {noun}?"))
                .description("Files go back to how they were before it started; conflicts you resolved so far are lost.")
                .confirm()
                .ok_text(format!("Abort {noun}"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let root = root.clone();
                    ws.update(cx, |this, cx| {
                        this.git_then(
                            root,
                            vec![noun.into(), "--abort".into()],
                            move |this, result, window, cx| match result {
                                Ok(_) => this.git_note("Abort", Notification::success(format!("The {noun} was aborted.")), window, cx),
                                Err(err) => this.git_note("Abort", Notification::error(err), window, cx),
                            },
                            window,
                            cx,
                        )
                    });
                    true
                })
        });
    }

    fn continue_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.repo("Continue", window, cx) else { return };
        let pending = git::pending(&root);
        let Some(noun) = pending.filter(|p| *p != Pending::Merge).map(Pending::noun) else {
            let text = if pending.is_some() { "Commit to finish the merge." } else { "No rebase or cherry-pick is in progress." };
            return self.git_note("Continue", Notification::info(text), window, cx);
        };
        if !self.saved_first("Continue", window, cx) {
            return;
        }
        // No editor: git keeps each commit's own message.
        self.git_then(
            root,
            vec!["-c".into(), "core.editor=true".into(), noun.into(), "--continue".into()],
            move |this, result, window, cx| this.after_conflicts("Continue", format!("The {noun} continued."), result, window, cx),
            window,
            cx,
        );
    }
}

/// ⌘. inside a conflict block: keep the current side, the incoming one, or
/// both. Works in every editor, with or without a language server.
pub struct ConflictFixes;

impl ConflictFixes {
    pub fn new() -> Rc<Self> {
        Rc::new(ConflictFixes)
    }
}

/// The choices for the conflict around byte `offset`.
pub(super) fn conflict_actions(text: &str, offset: usize) -> Vec<CodeAction> {
    let found = git::conflicts(text)
        .into_iter()
        .find(|c| c.whole.start <= offset && (offset < c.whole.end || (offset == c.whole.end && c.whole.end == text.len())));
    let Some(c) = found else { return Vec::new() };
    let name = |label: &str, fallback: &str| if label.is_empty() { fallback.to_string() } else { format!(" ({label})") };
    [
        (format!("Keep Current Change{}", name(&c.ours_label, "")), "current"),
        (format!("Keep Incoming Change{}", name(&c.theirs_label, "")), "incoming"),
        ("Keep Both Changes".to_string(), "both"),
    ]
    .into_iter()
    .map(|(title, side)| CodeAction {
        title,
        kind: Some(CodeActionKind::QUICKFIX),
        data: Some(json!({"start": c.whole.start, "side": side})),
        ..Default::default()
    })
    .collect()
}

impl CodeActionProvider for ConflictFixes {
    fn id(&self) -> SharedString {
        "conflicts".into()
    }

    fn code_actions(&self, state: Entity<EditorState>, range: std::ops::Range<usize>, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<Vec<CodeAction>>> {
        let text = state.read(cx).value().to_string();
        Task::ready(Ok(conflict_actions(&text, range.start)))
    }

    fn perform_code_action(&self, state: Entity<EditorState>, action: CodeAction, _: bool, window: &mut Window, cx: &mut App) -> Task<anyhow::Result<()>> {
        let data = action.data.unwrap_or_default();
        let start = data["start"].as_u64().unwrap_or(u64::MAX) as usize;
        let side = match data["side"].as_str() {
            Some("current") => Side::Current,
            Some("incoming") => Side::Incoming,
            _ => Side::Both,
        };
        // The editor is still updating (its menu called this): edit after.
        window.spawn(cx, async move |cx| {
            cx.update(|window, cx| {
                state.update(cx, |e, cx| {
                    let text = e.value().to_string();
                    // The block may have moved since the menu opened: find it again.
                    if let Some(c) = git::conflicts(&text).into_iter().find(|c| c.whole.start == start) {
                        let keep = git::resolution(&text, &c, side);
                        e.replace_text_in_ranges(&[(c.whole.clone(), keep)], window, cx);
                    }
                })
            })?;
            Ok(())
        })
    }
}

impl Workspace {
    /// `qstar --selftest-git`: drives branches, history, stash and a merge
    /// conflict through the real pickers and ⌘. menu, in a scratch repo.
    /// Writes $TMPDIR/qstar-git-report.txt and quits.
    pub(super) fn git_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let g = |args: &[&str]| git::run(&dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.email", "test@example.com"]);
        g(&["config", "user.name", "Test"]);
        g(&["config", "commit.gpgsign", "false"]);
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "first"]);
        g(&["switch", "-qc", "feature"]);
        std::fs::write(dir.join("a.txt"), "one\nTWO feature\n").unwrap();
        g(&["commit", "-qam", "feature edit"]);
        g(&["switch", "-q", "main"]);
        std::fs::write(dir.join("a.txt"), "one\nTWO main\n").unwrap();
        g(&["commit", "-qam", "main edit"]);
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(100)).await;
                }
                false
            }
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let Ok(k) = Keystroke::parse(k) else { return };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            };
            let act = |cx: &mut AsyncWindowContext, a: Box<dyn Action>| {
                let _ = cx.update(|window, cx| window.dispatch_action(a, cx));
            };
            let placeholder = |w: &Workspace, cx: &App| w.palette.as_ref().map(|p| p.read(cx).placeholder(cx)).unwrap_or_default();
            let type_in = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, text: &str| {
                let text = text.to_string();
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(p) = &w.palette {
                        p.update(cx, |p, cx| p.set_query(&text, window, cx));
                    }
                });
            };
            let branch = |w: &Workspace, _: &App| w.branch.clone().unwrap_or_default();
            let a = dir.join("a.txt");
            let text_of = |w: &Workspace, p: &std::path::Path, cx: &App| {
                w.buffers.iter().find(|b| b.path.as_deref() == Some(p)).and_then(|b| b.editor()).map(|e| e.read(cx).value().to_string())
            };

            let ready = until(&this, cx, 10, |w, cx| branch(w, cx) == "main" && w.git.read(cx).root().is_some()).await;
            report.push((ready, "the repository opens on main".into()));

            // ------------------------------------------------ create & switch
            act(cx, Box::new(SwitchBranch));
            let asked = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("Switch from main")).await;
            let ph = this.update(cx, |w, cx| placeholder(w, cx)).unwrap_or_default();
            report.push((asked, format!("the branch picker opens ({ph:?})")));
            type_in(&this, cx, "topic/new");
            wait(150).await;
            key(cx, "enter");
            let created = until(&this, cx, 10, |w, cx| branch(w, cx) == "topic/new").await;
            report.push((created, "typing a new name and Enter creates and switches to it".into()));

            let _ = this.update_in(cx, |w, window, cx| w.open_path(a.clone(), window, cx));
            let _ = until(&this, cx, 5, |w, cx| text_of(w, &a, cx).is_some()).await;
            // Let the new tab take focus before opening the picker over it.
            wait(600).await;
            act(cx, Box::new(SwitchBranch));
            let _ = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("Switch from topic/new")).await;
            type_in(&this, cx, "feature");
            wait(150).await;
            key(cx, "enter");
            let switched = until(&this, cx, 10, |w, cx| branch(w, cx) == "feature").await;
            let reloaded = until(&this, cx, 10, |w, cx| text_of(w, &a, cx).as_deref() == Some("one\nTWO feature\n")).await;
            report.push((switched && reloaded, format!("picking feature switches, and the open tab shows its version (switched {switched}, reloaded {reloaded})")));
            act(cx, Box::new(SwitchBranch));
            let _ = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("Switch from feature")).await;
            type_in(&this, cx, "main");
            wait(150).await;
            key(cx, "enter");
            let back = until(&this, cx, 10, |w, cx| branch(w, cx) == "main" && text_of(w, &a, cx).as_deref() == Some("one\nTWO main\n")).await;
            report.push((back, "and back to main".into()));

            // -------------------------------------------------------- history
            act(cx, Box::new(ShowHistory));
            let listed = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("History of main  ·  2 commits")).await;
            let ph = this.update(cx, |w, cx| placeholder(w, cx)).unwrap_or_default();
            report.push((listed, format!("history lists the branch's commits ({ph:?})")));
            key(cx, "enter");
            let diff_tab = until(&this, cx, 5, |w, _| {
                w.active.and_then(|ix| w.buffers.get(ix)).is_some_and(|b| matches!(&b.kind, super::BufferKind::Diff(_, t) if t.ends_with("main edit")))
            })
            .await;
            report.push((diff_tab, "picking a commit opens what it changed".into()));
            let _ = this.update_in(cx, |w, window, cx| w.open_path(a.clone(), window, cx));
            wait(600).await;
            act(cx, Box::new(ShowFileHistory));
            let file = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("History of a.txt  ·  2 commits")).await;
            report.push((file, "file history lists the commits that changed a.txt".into()));
            key(cx, "escape");

            // ---------------------------------------------------------- stash
            std::fs::write(dir.join("b.txt"), "b changed\n").unwrap();
            let seen = until(&this, cx, 10, |w, cx| w.git.read(cx).status.changes.iter().any(|c| c.path == "b.txt")).await;
            act(cx, Box::new(StashChanges));
            let _ = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("Stash message")).await;
            type_in(&this, cx, "try b");
            wait(150).await;
            key(cx, "enter");
            let stashed = until(&this, cx, 10, |_, _| {
                git::stashes(&dir).is_ok_and(|s| s.len() == 1 && s[0].message.ends_with("try b"))
                    && std::fs::read_to_string(dir.join("b.txt")).is_ok_and(|t| t == "b\n")
            })
            .await;
            report.push((seen && stashed, "Stash Changes saves the edit with its message and resets the file".into()));
            act(cx, Box::new(PopStash));
            let _ = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("Pop which stash")).await;
            key(cx, "enter");
            let popped = until(&this, cx, 10, |_, _| {
                git::stashes(&dir).is_ok_and(|s| s.is_empty()) && std::fs::read_to_string(dir.join("b.txt")).is_ok_and(|t| t == "b changed\n")
            })
            .await;
            report.push((popped, "Pop Stash brings it back and removes the stash".into()));
            let _ = git::run(&dir, &["checkout", "--", "b.txt"]);

            // ---------------------------------------------- merge & conflicts
            act(cx, Box::new(MergeBranch));
            let _ = until(&this, cx, 5, |w, cx| placeholder(w, cx).starts_with("Merge which branch into main")).await;
            type_in(&this, cx, "feature");
            wait(150).await;
            key(cx, "enter");
            let conflicted = until(&this, cx, 10, |w, cx| {
                let g = w.git.read(cx);
                g.pending == Some(Pending::Merge) && g.status.changes.iter().any(|c| c.path == "a.txt" && c.is_conflict())
            })
            .await;
            report.push((conflicted, "merging feature stops on the conflict in a.txt, shown in Source Control".into()));
            let shown = until(&this, cx, 10, |w, cx| text_of(w, &a, cx).is_some_and(|t| t.contains("<<<<<<< HEAD"))).await;
            let _ = this.update_in(cx, |w, window, cx| w.open_conflict("a.txt".into(), window, cx));
            wait(200).await;
            let at = this
                .update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).cursor_position().line))
                .ok()
                .flatten();
            report.push((shown && at == Some(1), format!("opening it puts the cursor on the conflict (line {at:?})")));
            let mut titles: Vec<String> = Vec::new();
            for _ in 0..5 {
                key(cx, if cfg!(target_os = "macos") { "cmd-." } else { "ctrl-." });
                if until(&this, cx, 3, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).code_action_menu_state().open)).await {
                    titles = this
                        .update(cx, |w, cx| {
                            w.active_editor()
                                .map(|e| e.read(cx).code_action_menu_state().items.iter().map(|i| i.action.title.clone()).collect())
                                .unwrap_or_default()
                        })
                        .unwrap_or_default();
                    break;
                }
                wait(300).await;
            }
            let want = ["Keep Current Change (HEAD)", "Keep Incoming Change (feature)", "Keep Both Changes"];
            report.push((titles.iter().map(String::as_str).eq(want), format!("⌘. offers current, incoming or both ({titles:?})")));
            // Arrow keys reach the menu once it has drawn.
            wait(400).await;
            key(cx, "down");
            wait(150).await;
            key(cx, "enter");
            let kept = until(&this, cx, 5, |w, cx| text_of(w, &a, cx).as_deref() == Some("one\nTWO feature\n")).await;
            let t = this.update(cx, |w, cx| text_of(w, &a, cx)).ok().flatten();
            report.push((kept, format!("choosing incoming keeps feature's line and removes the markers ({t:?})")));
            key(cx, if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
            let undone = until(&this, cx, 5, |w, cx| text_of(w, &a, cx).is_some_and(|t| t.contains("<<<<<<< HEAD"))).await;
            report.push((undone, "one undo brings the conflict back".into()));
            key(cx, if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    let text = e.read(cx).value().to_string();
                    if let Some(c) = git::conflicts(&text).first() {
                        let keep = git::resolution(&text, c, Side::Both);
                        e.update(cx, |e, cx| e.replace_text_in_ranges(&[(c.whole.clone(), keep)], window, cx));
                    }
                }
            });
            let both = this.update(cx, |w, cx| text_of(w, &a, cx)).ok().flatten();
            report.push((both.as_deref() == Some("one\nTWO main\nTWO feature\n"), format!("keeping both keeps the two lines in order ({both:?})")));
            // Save, stage, commit: the merge finishes.
            let _ = this.update_in(cx, |w, window, cx| {
                window.dispatch_action(Box::new(super::Save), cx);
                let _ = w;
            });
            let saved = until(&this, cx, 5, |_, _| std::fs::read_to_string(&a).is_ok_and(|t| t == "one\nTWO main\nTWO feature\n")).await;
            let _ = git::run(&dir, &["add", "a.txt"]);
            let _ = this.update(cx, |w, cx| w.git.update(cx, |g, cx| g.refresh(cx)));
            let resolved = until(&this, cx, 10, |w, cx| !w.git.read(cx).status.changes.iter().any(|c| c.is_conflict())).await;
            report.push((saved && resolved, "saved and staged, it's no longer a conflict".into()));
            act(cx, Box::new(NextConflict));
            wait(300).await;
            let _ = git::run(&dir, &["commit", "--no-edit"]);
            let done = git::pending(&dir).is_none() && git::log(&dir, None, 10).is_ok_and(|l| l.first().is_some_and(|c| c.subject.starts_with("Merge branch 'feature'")));
            report.push((done, "the merge commits with git's message".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-git-report.txt"), out);
            let _ = this.update_in(cx, |w, _, cx| {
                for b in w.buffers.iter_mut() {
                    b.dirty = false;
                }
                cx.notify();
            });
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{conflict_actions, local_name};

    #[core::prelude::v1::test]
    fn conflict_actions_only_inside_a_conflict() {
        let text = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\nb\n";
        let start = text.find("<<<").unwrap();
        let titles = |at: usize| conflict_actions(text, at).into_iter().map(|a| a.title).collect::<Vec<_>>();
        assert!(titles(0).is_empty());
        assert_eq!(titles(start + 3), vec!["Keep Current Change (HEAD)", "Keep Incoming Change (feature)", "Keep Both Changes"]);
        assert_eq!(titles(text.find("theirs").unwrap()).len(), 3);
        // The line after the block is outside it.
        assert!(titles(text.rfind('b').unwrap()).is_empty());
        assert_eq!(local_name("origin/feature/x"), "feature/x");
    }
}
