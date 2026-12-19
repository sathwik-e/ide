//! Remote SSH folders and dev containers in the window. Both change where
//! terminals and Run execute; the files stay local (a synced mirror for SSH,
//! a bind mount for containers). Logic lives in `crate::remote` and
//! `crate::devcontainer`.

use crate::util::Canonical as _;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    notification::Notification,
};
use gpui_kit::*;

use super::{BottomTab, Workspace, prompt_glue::Answer};
use crate::{
    devcontainer::{self, DevContainer},
    remote::{self, SshTarget},
    settings::Settings,
};

actions!(
    remote,
    [
        ConnectSsh,
        PullFromHost,
        PushToHost,
        Disconnect,
        ReopenInContainer,
        RebuildContainer,
        StopContainer,
        ShowRemoteMenu,
    ]
);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Remote-SSH: Connect to Host…", None, Box::new(ConnectSsh)),
        ("Remote-SSH: Pull Latest from Host", None, Box::new(PullFromHost)),
        ("Remote-SSH: Push All Changes to Host", None, Box::new(PushToHost)),
        ("Remote: Disconnect (work locally)", None, Box::new(Disconnect)),
        ("Dev Containers: Reopen in Container", None, Box::new(ReopenInContainer)),
        ("Dev Containers: Rebuild Container", None, Box::new(RebuildContainer)),
        ("Dev Containers: Stop Container", None, Box::new(StopContainer)),
    ]
}

struct RemoteNotice;

pub enum Target {
    Ssh(SshTarget),
    Container { dc: DevContainer, root: PathBuf, docker: PathBuf, name: String },
}

impl Target {
    fn root(&self) -> &Path {
        match self {
            Target::Ssh(t) => &t.mirror,
            Target::Container { root, .. } => root,
        }
    }

    /// Where the local file `local` is on the server or in the container.
    fn path_inside(&self, local: &Path) -> Option<String> {
        match self {
            Target::Ssh(t) => t.remote_path(local),
            Target::Container { dc, root, .. } => devcontainer::container_path(dc, root, local),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Target::Ssh(t) => format!("SSH: {}", t.label()),
            Target::Container { dc, .. } => format!("Container: {}", dc.name),
        }
    }
}

#[derive(Default)]
pub struct RemoteState {
    pub target: Option<Target>,
    /// What's in progress ("Connecting…", "Syncing…"), shown in the status bar.
    pub busy: Option<String>,
    /// Saves still uploading.
    pub pushing: usize,
    /// Projects already offered "Reopen in Container".
    offered: HashSet<PathBuf>,
    /// devcontainer.json contents the user agreed to start this session.
    approved: HashSet<String>,
}

impl Workspace {
    fn note(&self, n: Notification, window: &mut Window, cx: &mut App) {
        window.push_notification(n.title("Remote").id::<RemoteNotice>(), cx);
    }

    // ------------------------------------------------------------------ SSH

    fn connect_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hosts: Vec<(String, String)> = remote::ssh_hosts().into_iter().map(|h| (h.clone(), h)).collect();
        self.ask(
            "SSH host: pick one from ~/.ssh/config or type user@host[:port]",
            "No hosts in ~/.ssh/config. Type user@host and press Enter.",
            hosts,
            true,
            |this, answer, window, cx| {
                let dest = match answer {
                    Answer::Picked(h) | Answer::Typed(h) => h,
                };
                let Some((host, port)) = remote::parse_destination(&dest) else { return };
                this.ask_text(
                    &format!("Folder on {host} to open, e.g. ~/projects/app"),
                    move |this, dir, window, cx| this.open_remote(host, port, dir, window, cx),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn open_remote(&mut self, host: String, port: Option<u16>, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        self.remote.busy = Some(format!("Connecting to {host}…"));
        cx.notify();
        let exclude = Settings::get(cx).remote_exclude.clone();
        let (h, d) = (host.clone(), dir.clone());
        let task = cx.background_spawn(async move {
            let abs = remote::resolve(&h, port, &d).map_err(|e| (true, e))?;
            let target = SshTarget { mirror: remote::mirror_dir(&h, port, &abs), host: h, port, remote_dir: abs };
            target.pull(&exclude).map_err(|e| (false, e))?;
            let mirror = target.mirror.canon().unwrap_or(target.mirror.clone());
            Ok::<_, (bool, String)>(SshTarget { mirror, ..target })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote.busy = None;
                match result {
                    Ok(target) => {
                        let mirror = target.mirror.clone();
                        let msg = format!("Connected to {}:{}", target.label(), target.remote_dir);
                        this.remote.target = Some(Target::Ssh(target));
                        this.set_root(Some(mirror), window, cx);
                        this.note(
                            Notification::success(format!(
                                "{msg}. Saves upload automatically; terminals and Run use the server."
                            )),
                            window,
                            cx,
                        );
                    }
                    Err((auth, err)) => {
                        let ws = cx.weak_entity();
                        let line = remote::sign_in_line(&host, port);
                        let mut n = Notification::error(if auth {
                            format!("Couldn't connect to {host}: {err}")
                        } else {
                            format!("Connected, but copying {dir} failed: {err}")
                        });
                        if auth {
                            n = n.action(move |_, _, _| {
                                let ws = ws.clone();
                                let line = line.clone();
                                Button::new("ssh-sign-in").small().primary().label("Sign In in Terminal").on_click(
                                    move |_, window, cx| {
                                        if let Some(ws) = ws.upgrade() {
                                            ws.update(cx, |this, cx| {
                                                let t = this.spawn_terminal(None, true, window, cx);
                                                this.bottom_tab = BottomTab::Terminal;
                                                t.update(cx, |t, _| t.run(&line, false));
                                            });
                                        }
                                    },
                                )
                            });
                        }
                        this.note(n, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pull_from_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Target::Ssh(t)) = &self.remote.target else {
            self.note(Notification::info("Not connected to an SSH host"), window, cx);
            return;
        };
        let dirty = self.buffers.iter().any(|b| b.dirty && b.path.as_ref().is_some_and(|p| p.starts_with(&t.mirror)));
        if dirty {
            self.note(Notification::warning("Save your open changes first, so pulling doesn't overwrite them"), window, cx);
            return;
        }
        if self.remote.pushing > 0 {
            self.note(Notification::info("Wait for your saves to finish uploading, then pull"), window, cx);
            return;
        }
        let t = t.clone();
        let exclude = Settings::get(cx).remote_exclude.clone();
        self.remote.busy = Some("Pulling…".into());
        cx.notify();
        let task = cx.background_spawn(async move { t.pull(&exclude) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote.busy = None;
                match result {
                    Ok(()) => {
                        this.reindex(cx);
                        this.note(Notification::success("Up to date with the server"), window, cx)
                    }
                    Err(e) => this.note(Notification::error(format!("Pull failed: {e}")), window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn push_to_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Target::Ssh(t)) = &self.remote.target else {
            self.note(Notification::info("Not connected to an SSH host"), window, cx);
            return;
        };
        let t = t.clone();
        let exclude = Settings::get(cx).remote_exclude.clone();
        self.remote.busy = Some("Pushing…".into());
        cx.notify();
        let task = cx.background_spawn(async move { t.push_all(&exclude) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote.busy = None;
                let n = match result {
                    Ok(()) => Notification::success("Everything is on the server"),
                    Err(e) => Notification::error(format!("Push failed: {e}")),
                };
                this.note(n, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Do what the file list just did (rename, trash, create) on the server
    /// too, when the folder is a Remote SSH one.
    pub(super) fn remote_mirror_change(&mut self, change: crate::explorer::ExplorerEvent, cx: &mut Context<Self>) {
        use crate::explorer::ExplorerEvent as E;
        let Some(Target::Ssh(t)) = &self.remote.target else { return };
        let t = t.clone();
        let (what, task) = match change {
            E::Renamed(from, to) if from.starts_with(&t.mirror) => {
                let name = to.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                (format!("Couldn't rename it on the server, so {name} only changed here"), cx.background_spawn(async move { t.rename_on_server(&from, &to) }))
            }
            E::Deleted(path) if path.starts_with(&t.mirror) => {
                ("Couldn't move it to the Trash on the server, so it's still there".to_string(), cx.background_spawn(async move { t.trash_on_server(&path) }))
            }
            E::Created(path, folder) if path.starts_with(&t.mirror) => (
                format!("Couldn't make the new {} on the server", if folder { "folder" } else { "file" }),
                cx.background_spawn(async move { t.create_on_server(&path, folder) }),
            ),
            _ => return,
        };
        self.remote.pushing += 1;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.remote.pushing = this.remote.pushing.saturating_sub(1);
                if let Err(err) = result {
                    log::warn!("remote: {what}: {err}");
                    if let Some(window) = cx.active_window() {
                        let _ = window.update(cx, |_, window, cx| {
                            let text = format!("{what}: {err}. The next sync from the server brings the folder back in line with it.");
                            window.push_notification(Notification::error(text).title("Remote").id::<RemoteNotice>(), cx);
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A file was saved: upload it when it belongs to the SSH folder.
    pub(super) fn remote_on_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(Target::Ssh(t)) = &self.remote.target else { return };
        if !path.starts_with(&t.mirror) {
            return;
        }
        let (t, path) = (t.clone(), path.to_path_buf());
        self.remote.pushing += 1;
        let task = cx.background_spawn(async move { t.upload_saved(&path).map_err(|e| format!("{}: {e}", path.display())) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.remote.pushing = this.remote.pushing.saturating_sub(1);
                if let Err(err) = result {
                    log::warn!("remote upload failed: {err}");
                    if let Some(window) = cx.active_window() {
                        let _ = window.update(cx, |_, window, cx| {
                            window.push_notification(
                                Notification::error(format!("Couldn't upload the save. {err}. Your file is safe locally, and QStar uploads it before pulling anything from the server (or now with Remote-SSH: Push All Changes)."))
                                    .title("Remote")
                                    .id::<RemoteNotice>(),
                                cx,
                            );
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ containers

    fn reopen_in_container(&mut self, rebuild: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            self.note(Notification::info("Open a project folder first"), window, cx);
            return;
        };
        let Some(config) = devcontainer::find_config(&root) else {
            self.note(
                Notification::info("This project has no .devcontainer/devcontainer.json. Add one with an \"image\" (e.g. \"mcr.microsoft.com/devcontainers/base:ubuntu\") and try again."),
                window,
                cx,
            );
            return;
        };
        let Some(docker) = devcontainer::docker_bin() else {
            self.note(Notification::error("Docker isn't installed. Install Docker Desktop, OrbStack or Colima."), window, cx);
            return;
        };
        let text = match std::fs::read_to_string(&config) {
            Ok(t) => t,
            Err(e) => {
                self.note(Notification::error(e.to_string()), window, cx);
                return;
            }
        };
        let dc = match devcontainer::parse(&text, &config, &root) {
            Ok(dc) => dc,
            Err(e) => {
                self.note(Notification::error(e), window, cx);
                return;
            }
        };
        // The config comes with the project: say what it will do outside a
        // plain container before doing it.
        let asks = devcontainer::disclosures(&dc);
        if !asks.is_empty() && !self.remote.approved.contains(&text) {
            let ws = cx.weak_entity();
            let n = Notification::warning(format!(
                "This project's devcontainer.json will {}. Only start it if you trust this project.",
                asks.join("; ")
            ))
            .action(move |_, _, _| {
                let (ws, text) = (ws.clone(), text.clone());
                Button::new("start-container").small().primary().label("Start Container").on_click(move |_, window, cx| {
                    if let Some(ws) = ws.upgrade() {
                        let text = text.clone();
                        ws.update(cx, |this, cx| {
                            this.remote.approved.insert(text);
                            this.reopen_in_container(rebuild, window, cx);
                        });
                    }
                })
            });
            self.note(n, window, cx);
            return;
        }
        self.remote.busy = Some(if rebuild { "Rebuilding container…".into() } else { "Starting container…".into() });
        cx.notify();
        let (d, dc2, r) = (docker.clone(), dc.clone(), root.clone());
        let task = cx.background_spawn(async move {
            let mut log = String::new();
            let created = devcontainer::up(&d, &dc2, &r, rebuild, &mut log);
            (created, log)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, log) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote.busy = None;
                match result {
                    Ok(created) => {
                        let name = devcontainer::container_name(&root);
                        let lifecycle: Vec<String> = [created.then(|| dc.post_create.clone()).flatten(), dc.post_start.clone()]
                            .into_iter()
                            .flatten()
                            .collect();
                        this.remote.target = Some(Target::Container { dc: dc.clone(), root, docker: docker.clone(), name: name.clone() });
                        // Lifecycle commands run where you can watch them.
                        let t = this.spawn_terminal(None, true, window, cx);
                        this.bottom_tab = BottomTab::Terminal;
                        let line = if lifecycle.is_empty() {
                            devcontainer::exec_line(&docker, &dc, &name, &dc.workspace_folder, None)
                        } else {
                            let script = format!("{} && exec \"${{SHELL:-/bin/sh}}\" -l", lifecycle.join(" && "));
                            devcontainer::exec_line(&docker, &dc, &name, &dc.workspace_folder, Some(&script))
                        };
                        t.update(cx, |t, _| t.run(&line, false));
                        let ports = if dc.forward_ports.is_empty() {
                            String::new()
                        } else {
                            format!(" Ports {} are forwarded to localhost.", dc.forward_ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", "))
                        };
                        this.note(
                            Notification::success(format!("Running in \u{201c}{}\u{201d}. Terminals and Run now use the container.{ports}", dc.name)),
                            window,
                            cx,
                        );
                    }
                    Err(e) => {
                        log::warn!("dev container failed:\n{log}");
                        // Stays until closed: the reason can be long, with steps to follow.
                        this.note(Notification::error(format!("Couldn't start the dev container: {e}")).autohide(false), window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_container(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Target::Container { docker, root, .. }) = &self.remote.target else {
            self.note(Notification::info("Not running in a dev container"), window, cx);
            return;
        };
        let (docker, root) = (docker.clone(), root.clone());
        self.remote.target = None;
        cx.notify();
        let task = cx.background_spawn(async move { devcontainer::stop(&docker, &root) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let n = match result {
                    Ok(()) => Notification::success("Container stopped. Terminals and Run are local again."),
                    Err(e) => Notification::warning(format!("Couldn't stop the container: {e}")),
                };
                this.note(n, window, cx);
            });
        })
        .detach();
    }

    // --------------------------------------------------------------- shared

    /// The project changed: leave a remote target that no longer applies, and
    /// offer the dev container when the new project has one.
    pub(super) fn remote_on_root_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        if let Some(t) = &self.remote.target {
            if root.as_deref() != Some(t.root()) {
                self.remote.target = None;
            }
        }
        let host = match &self.remote.target {
            Some(Target::Ssh(t)) => Some(t.label()),
            _ => None,
        };
        self.explorer.update(cx, |e, _| e.set_remote(host));
        let Some(root) = root else { return };
        if self.remote.target.is_some() || self.collab.role.is_some() || devcontainer::find_config(&root).is_none() {
            return;
        }
        if !self.remote.offered.insert(root) {
            return;
        }
        let ws = cx.weak_entity();
        let n = Notification::info("This project has a dev container. Run its terminals and code inside it?").action(move |_, _, _| {
            let ws = ws.clone();
            Button::new("reopen-container").small().primary().label("Reopen in Container").on_click(move |_, window, cx| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |this, cx| this.reopen_in_container(false, window, cx));
                }
            })
        });
        self.note(n, window, cx);
    }

    /// The shell line a new terminal should run, when not local.
    pub(super) fn remote_shell_line(&self) -> Option<String> {
        match self.remote.target.as_ref()? {
            Target::Ssh(t) => Some(t.shell_line()),
            Target::Container { dc, docker, name, .. } => {
                Some(devcontainer::exec_line(docker, dc, name, &dc.workspace_folder, None))
            }
        }
    }

    /// Where Run for `path` happens when that's on an SSH server or in a
    /// container: the file's path there.
    pub(super) fn remote_run_path(&self, path: &Path) -> Option<String> {
        self.remote.target.as_ref().filter(|t| path.starts_with(t.root())).and_then(|t| t.path_inside(path))
    }

    /// Run `command` (planned for the local file `path`) on the target.
    /// Returns false when working locally.
    pub(super) fn remote_run(&mut self, path: &Path, command: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(target) = &self.remote.target else { return false };
        if !path.starts_with(target.root()) {
            return false;
        }
        let local_cwd = Some(target.root().to_path_buf())
            .filter(|r| path.starts_with(r))
            .or_else(|| path.parent().map(Path::to_path_buf));
        let there = target.path_inside(path).unwrap_or_else(|| path.to_string_lossy().to_string());
        let command = crate::runner::for_remote(Path::new(&there), command.to_string());
        let command = command.as_str();
        let line = match target {
            Target::Ssh(t) => t.run_line(local_cwd.as_deref(), command),
            Target::Container { dc, root, docker, name } => {
                let root_s = root.to_string_lossy().to_string();
                let command = command.replace(&root_s, &dc.workspace_folder);
                let cwd = local_cwd
                    .as_deref()
                    .and_then(|d| devcontainer::container_path(dc, root, d))
                    .unwrap_or_else(|| dc.workspace_folder.clone());
                devcontainer::exec_line(docker, dc, name, &cwd, Some(&command))
            }
        };
        let existing = self
            .runner_terminal
            .and_then(|id| self.terminals.iter().position(|t| t.entity_id() == id));
        let term = match existing {
            Some(tix) => {
                self.active_terminal = tix;
                self.terminal_visible = true;
                self.terminals[tix].clone()
            }
            None => {
                let t = self.spawn_terminal(None, true, window, cx);
                self.runner_terminal = Some(t.entity_id());
                t
            }
        };
        let clear = Settings::get(cx).runner_clear_before_run;
        term.update(cx, |t, _| t.run(&line, clear));
        self.bottom_tab = BottomTab::Terminal;
        term.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    /// Status bar entries: (id, label, icon, action on click).
    pub(super) fn remote_status(&self) -> Vec<(&'static str, String, Lucide, Box<dyn Action>)> {
        let mut out: Vec<(&'static str, String, Lucide, Box<dyn Action>)> = Vec::new();
        if let Some(busy) = &self.remote.busy {
            out.push(("sb-remote-busy", busy.clone(), Lucide::RotateCw, Box::new(ShowRemoteMenu)));
        }
        if let Some(t) = &self.remote.target {
            let mut label = t.label();
            if self.remote.pushing > 0 {
                label.push_str("  ↑");
            }
            let icon = match t {
                Target::Ssh(_) => Lucide::Globe,
                Target::Container { .. } => Lucide::SquareTerminal,
            };
            out.push(("sb-remote", label, icon, Box::new(ShowRemoteMenu)));
        }
        out
    }

    fn remote_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<(String, String)> = match &self.remote.target {
            Some(Target::Ssh(_)) => vec![
                ("New Terminal on the Server".into(), "term".into()),
                ("Pull Latest from Host".into(), "pull".into()),
                ("Push All Changes to Host".into(), "push".into()),
                ("Disconnect".into(), "disconnect".into()),
            ],
            Some(Target::Container { .. }) => vec![
                ("New Terminal in the Container".into(), "term".into()),
                ("Rebuild Container".into(), "rebuild".into()),
                ("Stop Container".into(), "stop".into()),
                ("Disconnect (keep it running)".into(), "disconnect".into()),
            ],
            None => vec![
                ("Connect to SSH Host…".into(), "ssh".into()),
                ("Reopen in Container".into(), "container".into()),
            ],
        };
        self.ask(
            "Remote",
            "",
            items,
            false,
            |this, answer, window, cx| {
                let Answer::Picked(v) = answer else { return };
                match v.as_str() {
                    "term" => {
                        this.new_terminal(None, window, cx);
                    }
                    "pull" => this.pull_from_host(window, cx),
                    "push" => this.push_to_host(window, cx),
                    "rebuild" => this.reopen_in_container(true, window, cx),
                    "stop" => this.stop_container(window, cx),
                    "ssh" => this.connect_ssh(window, cx),
                    "container" => this.reopen_in_container(false, window, cx),
                    _ => this.disconnect_remote(window, cx),
                }
            },
            window,
            cx,
        );
    }

    fn disconnect_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.remote.target.take() {
            Some(Target::Ssh(t)) => {
                self.note(
                    Notification::info(format!("Disconnected from {}. The local copy stays open; reconnect to sync again.", t.label())),
                    window,
                    cx,
                );
            }
            Some(Target::Container { .. }) => {
                self.note(Notification::info("Terminals and Run are local again. The container keeps running."), window, cx)
            }
            None => {}
        }
        cx.notify();
    }

    pub(super) fn remote_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &ConnectSsh, window, cx| this.connect_ssh(window, cx)))
            .on_action(cx.listener(|this, _: &PullFromHost, window, cx| this.pull_from_host(window, cx)))
            .on_action(cx.listener(|this, _: &PushToHost, window, cx| this.push_to_host(window, cx)))
            .on_action(cx.listener(|this, _: &Disconnect, window, cx| this.disconnect_remote(window, cx)))
            .on_action(cx.listener(|this, _: &ReopenInContainer, window, cx| this.reopen_in_container(false, window, cx)))
            .on_action(cx.listener(|this, _: &RebuildContainer, window, cx| this.reopen_in_container(true, window, cx)))
            .on_action(cx.listener(|this, _: &StopContainer, window, cx| this.stop_container(window, cx)))
            .on_action(cx.listener(|this, _: &ShowRemoteMenu, window, cx| this.remote_menu(window, cx)))
    }
}
