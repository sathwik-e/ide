//! Live collaboration in the window: share this folder, join someone else's,
//! and keep every open editor in step with the shared CRDT documents. The
//! network and CRDT parts live in `crate::collab`.

use crate::util::Canonical as _;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{input::RopeExt as _, WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::{Workspace, prompt_glue::Answer};
use crate::{
    collab::{self, Event, Guest, Host, Msg, SharedDoc},
    editing,
    settings::Settings,
};

actions!(collab, [StartSharing, JoinSession, StopSession, CopyInvite, ShowCollabMenu]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Live Share: Share This Folder", None, Box::new(StartSharing)),
        ("Live Share: Join Session…", None, Box::new(JoinSession)),
        ("Live Share: Copy Invite Link", None, Box::new(CopyInvite)),
        ("Live Share: End / Leave Session", None, Box::new(StopSession)),
    ]
}

struct CollabNotice;

pub enum Role {
    Host(Host),
    Guest(Guest),
}

#[derive(Default)]
pub struct CollabState {
    pub role: Option<Role>,
    /// The shared folder (host's project, or the guest's local mirror).
    root: Option<PathBuf>,
    /// Shared documents by relative path.
    docs: HashMap<String, SharedDoc>,
    /// The text each tracked editor had after the last sync, by buffer id.
    last: HashMap<u64, String>,
    /// (guest) Files asked for and not received yet; the host's file
    /// contents are only accepted for these.
    requested: HashSet<String>,
    peers: Vec<String>,
    // None until the local participant opts in for this session.
    cursor_sender: Option<Task<()>>,
    cursors: std::collections::BTreeMap<u32, (String, String, u32)>,
    following: Option<u32>,
    invite: Option<String>,
    _events: Option<Task<()>>,
}

fn display_name(cx: &App) -> String {
    let n = Settings::get(cx).collab_name.trim().to_string();
    if !n.is_empty() {
        return n;
    }
    std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "Someone".into())
}

/// Where a guest keeps its copies of a host's shared files.
fn live_mirror_base() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("qstar").join("live")
}

impl Workspace {
    /// Whether `path` is (in) a copy of someone else's shared files, during
    /// their session or after leaving it (a guest's own files elsewhere are
    /// not). The host chose those files, so QStar runs nothing from them on
    /// its own: no language servers (a Rust language server would build the
    /// host's `build.rs`), no git, no gutter or blame. Running a file stays
    /// the guest's explicit choice.
    pub(super) fn is_collab_copy(&self, path: &Path) -> bool {
        let base = live_mirror_base();
        path.starts_with(&base) || base.canon().is_ok_and(|b| path.starts_with(b))
    }

    fn collab_note(&self, n: Notification, window: &mut Window, cx: &mut App) {
        window.push_notification(n.title("Live Share").id::<CollabNotice>(), cx);
    }

    fn collab_rel(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(self.collab.root.as_ref()?).ok()?;
        collab::safe_rel(&rel.to_string_lossy())
    }

    fn buffer_for_rel(&self, rel: &str) -> Option<usize> {
        let root = self.collab.root.as_ref()?;
        let path = root.join(rel);
        self.buffers.iter().position(|b| b.path.as_ref() == Some(&path))
    }

    pub(super) fn start_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.collab.role.is_some() {
            self.copy_invite(window, cx);
            return;
        }
        let Some(root) = self.root(cx) else {
            self.collab_note(Notification::info("Open a folder to share it"), window, cx);
            return;
        };
        let files: Vec<String> = self.files_index.iter().take(collab::MAX_FILES).cloned().collect();
        match Host::start(collab::DEFAULT_PORT, display_name(cx), files) {
            Ok((host, events)) => {
                let link = collab::invite(&collab::lan_ip(), host.port, &host.token);
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                self.collab.root = Some(root);
                self.collab.role = Some(Role::Host(host));
                self.collab.invite = Some(link.clone());
                self.collab.peers.clear();
                // Every open file in the folder is shared from its current text.
                let ids: Vec<u64> = self.buffers.iter().map(|b| b.id).collect();
                for id in ids {
                    self.collab_track_host(id, cx);
                }
                self.listen(events, window, cx);
                self.collab_note(
                    Notification::success(format!(
                        "Sharing. The invite link is copied: {link}  Send it to people on your network; they open the palette and run \u{201c}Live Share: Join Session\u{201d}. The session is encrypted, but anyone with the link can join, so send it only to them."
                    )),
                    window,
                    cx,
                );
            }
            Err(e) => self.collab_note(Notification::error(e), window, cx),
        }
        cx.notify();
    }

    fn join_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.collab.role.is_some() {
            self.collab_note(Notification::info("Leave the current session first"), window, cx);
            return;
        }
        self.ask_text("Paste the invite link (qstar://…)", |this, link, window, cx| this.join_link(link, window, cx), window, cx);
    }

    /// Join the session an invite link points to.
    pub(super) fn join_link(&mut self, link: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = display_name(cx);
        let task = cx.background_spawn(async move { Guest::connect(&link, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((guest, events)) => {
                    let mirror = live_mirror_base().join(guest.addr.replace([':', '.'], "_"));
                    this.collab.role = Some(Role::Guest(guest));
                    this.collab.root = Some(mirror);
                    this.listen(events, window, cx);
                }
                Err(e) => this.collab_note(Notification::error(format!("Couldn't join: {e}")), window, cx),
            });
        })
        .detach();
    }

    /// (self-tests) The invite link, the people in the session, and the
    /// shared folder (the guest's copy, on a guest).
    pub(super) fn collab_probe(&self) -> (Option<String>, Vec<String>, Option<PathBuf>) {
        (self.collab.invite.clone(), self.collab.peers.clone(), self.collab.root.clone())
    }

    fn listen(&mut self, events: collab::Events, window: &mut Window, cx: &mut Context<Self>) {
        self.collab._events = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_collab_event(event, window, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn toggle_share_line(&mut self, cx: &mut Context<Self>) {
        if self.collab.cursor_sender.take().is_some() || self.collab.role.is_none() { return; }
        self.collab.cursor_sender = Some(cx.spawn(async move |this, cx| {
            let mut sent = None;
            let mut last = std::time::Instant::now();
            loop {
                smol::Timer::after(std::time::Duration::from_millis(125)).await;
                if this.update(cx, |this, cx| {
                    let Some(b) = this.active.and_then(|ix| this.buffers.get(ix)) else { return };
                    let Some(e) = b.editor() else { return };
                    if !this.collab.last.contains_key(&b.id) { return; }
                    let row = e.read(cx).cursor_position().line;
                    if sent == Some((b.id, row)) && last.elapsed().as_secs() < 3 { return; }
                    let Some(path) = b.path.as_deref().and_then(|p| this.collab_rel(p)) else { return };
                    let Some(role) = this.collab.role.as_ref() else { return };
                    if let Role::Host(h) = role && !h.shares(&path) { return; }
                    let msg = Msg::Cursor { path, row, from: 0, name: "Host".into() };
                    match role {
                        Role::Host(h) => h.broadcast(&msg, None),
                        Role::Guest(g) => g.send(&msg),
                    }
                    sent = Some((b.id, row));
                    last = std::time::Instant::now();
                }).is_err() { break; }
            }
        }));
    }

    // Only scroll the currently active, already shared editor. Never open a
    // peer-supplied path, change focus or move the local edit selection.
    fn follow_line(&self, cx: &mut Context<Self>) {
        let Some((_, path, row)) = self.collab.following.and_then(|id| self.collab.cursors.get(&id)) else { return };
        let Some(b) = self.active.and_then(|ix| self.buffers.get(ix)) else { return };
        if !self.collab.last.contains_key(&b.id) || b.path.as_deref().and_then(|p| self.collab_rel(p)).as_ref() != Some(path) { return; }
        let Some(editor) = b.editor() else { return };
        editor.update(cx, |e, cx| {
            let Some(visible) = e.visible_row_range() else { return };
            let Some(height) = e.line_height() else { return };
            if let Some(top) = follow_top(*row, visible, e.text().lines_len()) {
                e.set_scroll_y_f64(-(top as f64 * f32::from(height) as f64), cx);
            }
        });
    }

    fn on_collab_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Welcome { host, peers, files } => {
                let Some(mirror) = self.collab.root.clone() else { return };
                // A fresh mirror with an empty placeholder per shared file, so
                // the explorer and quick open show the whole project.
                let _ = std::fs::remove_dir_all(&mirror);
                let _ = std::fs::create_dir_all(&mirror);
                // Never a .git folder from the host: git would read its config.
                let listed = files
                    .iter()
                    .filter_map(|f| collab::safe_rel(f))
                    .filter(|f| !f.split('/').any(|part| part.eq_ignore_ascii_case(".git")));
                for f in listed.take(collab::MAX_FILES) {
                    let p = mirror.join(&f);
                    if let Some(parent) = p.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&p, "");
                }
                let mirror = mirror.canon().unwrap_or(mirror);
                self.collab.root = Some(mirror.clone());
                self.collab.peers = peers;
                self.set_root(Some(mirror), window, cx);
                self.collab_note(
                    Notification::success(format!("Joined {host}'s session. Open any file to edit it together.")),
                    window,
                    cx,
                );
            }
            Event::OpenRequest { peer, path } => {
                let Some(Role::Host(_)) = &self.collab.role else { return };
                let reply = match self.host_doc(&path, cx) {
                    Ok(doc) => Msg::Sync { path: path.clone(), state: collab::b64(&doc.state()) },
                    Err(message) => Msg::Error { path: path.clone(), message },
                };
                if let Some(Role::Host(h)) = &self.collab.role {
                    h.send_to(peer, &reply);
                }
            }
            Event::Synced { path, state } => {
                // Only files this guest asked for, written only inside its mirror.
                if !matches!(self.collab.role, Some(Role::Guest(_))) || !self.collab.requested.remove(&path) {
                    return;
                }
                let Ok(doc) = SharedDoc::from_state(&state) else { return };
                let text = doc.text();
                self.collab.docs.insert(path.clone(), doc);
                if let Some(file) = self.collab.root.as_deref().and_then(|r| collab::resolve_in(r, &path)) {
                    let _ = std::fs::write(file, &text);
                }
                if let Some(ix) = self.buffer_for_rel(&path) {
                    let id = self.buffers[ix].id;
                    self.set_editor_text(id, &text, window, cx);
                    self.collab.last.insert(id, text);
                    self.buffers[ix].dirty = false;
                    self.buffers[ix].mtime = self.buffers[ix].path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                }
            }
            Event::Remote { path, update } => {
                let Some(doc) = self.collab.docs.get(&path) else { return };
                if doc.apply(&update).is_err() {
                    return;
                }
                let text = doc.text();
                match self.buffer_for_rel(&path) {
                    Some(ix) if self.collab.last.contains_key(&self.buffers[ix].id) => {
                        let id = self.buffers[ix].id;
                        self.collab.last.insert(id, text.clone());
                        self.set_editor_text(id, &text, window, cx);
                        if matches!(self.collab.role, Some(Role::Guest(_))) {
                            // The host owns the file; a guest's tab only shows it.
                            self.buffers[ix].dirty = false;
                        }
                    }
                    _ => {
                        // Nobody has it open here: keep the file on disk current.
                        if let Some(file) = self.collab.root.as_deref().and_then(|r| collab::resolve_in(r, &path)) {
                            let _ = std::fs::write(file, &text);
                        }
                    }
                }
            }
            Event::SaveRequest { path } => {
                if let Some(ix) = self.buffer_for_rel(&path) {
                    self.save_buffer(ix, false, window, cx);
                } else if let (Some(doc), Some(file)) =
                    (self.collab.docs.get(&path), self.collab.root.as_deref().and_then(|r| collab::resolve_in(r, &path)))
                {
                    let _ = std::fs::write(file, doc.text());
                }
            }
            Event::ShareError { path, message } => {
                self.collab_note(Notification::warning(format!("{path}: {message}")), window, cx);
            }
            Event::Cursor { path, row, from, name } => {
                if !self.collab.docs.contains_key(&path) { return; }
                if self.collab.cursors.len() >= 64 && !self.collab.cursors.contains_key(&from) { return; }
                self.collab.cursors.insert(from, (name, path, row));
                if self.collab.following == Some(from) { self.follow_line(cx); }
                return;
            }
            Event::Peers(names) => {
                self.collab.peers = names;
                self.collab.cursors.clear();
                self.collab.following = None;
            },
            Event::Joined(name) => self.collab_note(Notification::info(format!("{name} joined")), window, cx),
            Event::Left(name) => self.collab_note(Notification::info(format!("{name} left")), window, cx),
            Event::Closed(reason) => {
                self.end_session(false, window, cx);
                self.collab_note(Notification::warning(reason), window, cx);
            }
        }
        cx.notify();
    }

    /// The host's document for `rel`, made from the open editor or the file.
    fn host_doc(&mut self, rel: &str, cx: &mut Context<Self>) -> Result<&SharedDoc, String> {
        if !self.collab.docs.contains_key(rel) {
            if let Some(ix) = self.buffer_for_rel(rel) {
                let id = self.buffers[ix].id;
                self.collab_track_host(id, cx);
            }
        }
        if !self.collab.docs.contains_key(rel) {
            let root = self.collab.root.clone().ok_or("not sharing")?;
            let file = collab::resolve_in(&root, rel).ok_or("it isn't inside the shared folder")?;
            let bytes = std::fs::read(file).map_err(|e| format!("couldn't read it: {e}"))?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err("it's too large to share (over 8 MB)".into());
            }
            let text = String::from_utf8(bytes).map_err(|_| "only text files can be edited together".to_string())?;
            self.collab.docs.insert(rel.to_string(), SharedDoc::from_text(&text));
        }
        self.collab.docs.get(rel).ok_or_else(|| "unavailable".into())
    }

    /// Host: start tracking an open editor in the shared folder.
    fn collab_track_host(&mut self, id: u64, cx: &App) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(path), Some(editor)) = (b.path.clone(), b.editor().cloned()) else { return };
        let Some(rel) = self.collab_rel(&path) else { return };
        let text = editor.read(cx).value().to_string();
        let doc = self.collab.docs.entry(rel).or_insert_with(|| SharedDoc::from_text(&text));
        // If guests already changed it, the doc wins over the stale editor.
        let shared = doc.text();
        self.collab.last.insert(id, if shared == text { text } else { shared });
    }

    /// A tab was opened while in a session.
    pub(super) fn collab_on_open(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.path.clone()) else { return };
        let Some(rel) = self.collab_rel(&path) else { return };
        match &self.collab.role {
            Some(Role::Host(_)) => {
                self.collab_track_host(id, cx);
                // Pull in edits guests made while it was closed here.
                if let Some(text) = self.collab.last.get(&id).cloned() {
                    self.set_editor_text(id, &text, window, cx);
                }
            }
            Some(Role::Guest(g)) => {
                if let Some(doc) = self.collab.docs.get(&rel) {
                    let text = doc.text();
                    self.collab.last.insert(id, text.clone());
                    self.set_editor_text(id, &text, window, cx);
                } else {
                    g.send(&Msg::Open { path: rel.clone() });
                    self.collab.requested.insert(rel);
                }
            }
            None => {}
        }
    }

    /// An editor changed: share the edit (unless it came from the session).
    pub(super) fn collab_on_change(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(old) = self.collab.last.get(&id) else { return };
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(path), Some(editor)) = (b.path.clone(), b.editor().cloned()) else { return };
        let new = editor.read(cx).value().to_string();
        if *old == new {
            return;
        }
        let Some(rel) = self.collab_rel(&path) else { return };
        let Some(doc) = self.collab.docs.get(&rel) else { return };
        let Some(update) = doc.local_edit(old, &new) else { return };
        self.collab.last.insert(id, new);
        let msg = Msg::Update { path: rel, update: collab::b64(&update), from: 0 };
        match &self.collab.role {
            Some(Role::Host(h)) => h.broadcast(&msg, None),
            Some(Role::Guest(g)) => g.send(&msg),
            None => {}
        }
    }

    /// The host's file list was rebuilt: new guests see the new files.
    pub(super) fn collab_files_changed(&self) {
        if let Some(Role::Host(h)) = &self.collab.role {
            h.set_files(self.files_index.iter().take(collab::MAX_FILES).cloned().collect());
        }
    }

    /// A guest saved a shared file: ask the host to write it.
    pub(super) fn collab_on_saved(&mut self, path: &Path) {
        let Some(Role::Guest(g)) = &self.collab.role else { return };
        if let Some(rel) = self.collab_rel(path) {
            g.send(&Msg::Save { path: rel });
        }
    }

    /// Replace an editor's text with the smallest edit, keeping the cursor.
    fn set_editor_text(&mut self, id: u64, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor().cloned()) else { return };
        let current = editor.read(cx).value().to_string();
        let Some((start, removed, inserted)) = collab::diff(&current, text) else { return };
        let edits = vec![(start..start + removed, inserted)];
        editor.update(cx, |e, cx| {
            let sel = e.selected_range();
            e.replace_text_in_ranges(&edits, window, cx);
            let a = editing::shift_offset(sel.start, &edits).min(text.len());
            let b = editing::shift_offset(sel.end, &edits).min(text.len());
            e.set_selected_range(a..b, cx);
        });
    }

    fn copy_invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.collab.invite {
            Some(link) => {
                cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                self.collab_note(Notification::success(format!("Invite link copied: {link}")), window, cx);
            }
            None => self.collab_note(Notification::info("You aren't sharing a folder"), window, cx),
        }
    }

    pub(super) fn end_session(&mut self, announce: bool, window: &mut Window, cx: &mut Context<Self>) {
        let was = match self.collab.role.take() {
            Some(Role::Host(h)) => {
                h.stop();
                Some("Stopped sharing")
            }
            Some(Role::Guest(g)) => {
                g.leave();
                Some("Left the session. The files stay open here as a local copy.")
            }
            None => None,
        };
        self.collab.cursor_sender = None;
        self.collab.cursors.clear();
        self.collab.following = None;
        self.collab.docs.clear();
        self.collab.last.clear();
        self.collab.requested.clear();
        self.collab.peers.clear();
        self.collab.invite = None;
        self.collab.root = None;
        self.collab._events = None;
        if let (true, Some(msg)) = (announce, was) {
            self.collab_note(Notification::info(msg), window, cx);
        }
        cx.notify();
    }

    pub(super) fn collab_status(&self) -> Vec<(&'static str, String, Lucide, Box<dyn Action>)> {
        let Some(role) = &self.collab.role else { return Vec::new() };
        let others = self.collab.peers.len();
        let label = match role {
            Role::Host(_) => format!("Sharing · {others} guest{}", if others == 1 { "" } else { "s" }),
            Role::Guest(_) => format!("Live · {} here", others + 1),
        };
        let label = if self.collab.following.is_some() { format!("{label} · Following") } else { label };
        let label = if self.collab.cursor_sender.is_some() { format!("{label} · Line shared") } else { label };
        vec![("sb-collab", label, Lucide::RadioTower, Box::new(ShowCollabMenu))]
    }

    fn collab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items: Vec<(String, String)> = Vec::new();
        match &self.collab.role {
            Some(Role::Host(_)) => {
                items.push(("Copy Invite Link".into(), "copy".into()));
                items.push(("Stop Sharing".into(), "stop".into()));
            }
            Some(Role::Guest(_)) => items.push(("Leave Session".into(), "stop".into())),
            None => {
                items.push(("Share This Folder".into(), "share".into()));
                items.push(("Join Session…".into(), "join".into()));
            }
        }
        if self.collab.role.is_some() {
            let share = if self.collab.cursor_sender.is_some() { "Stop Sharing My Cursor Line" } else { "Share My File and Cursor Line" };
            items.push((share.into(), "cursor".into()));
            if self.collab.following.is_some() {
                items.push(("Stop Following".into(), "unfollow".into()));
            }
            for (id, (name, path, row)) in &self.collab.cursors {
                if self.active == self.buffer_for_rel(path) && self.active.is_some() {
                    items.push((format!("Follow {name} (#{id}) in this file · line {}", row.saturating_add(1)), format!("follow-{id}")));
                }
            }
        }
        for p in &self.collab.peers {
            items.push((format!("● {p}"), String::new()));
        }
        self.ask(
            "Live Share",
            "",
            items,
            false,
            |this, answer, window, cx| {
                let Answer::Picked(v) = answer else { return };
                match v.as_str() {
                    "cursor" => this.toggle_share_line(cx),
                    "unfollow" => this.collab.following = None,
                    key if key.starts_with("follow-") => {
                        this.collab.following = key[7..].parse().ok().filter(|id| this.collab.cursors.contains_key(id));
                        this.follow_line(cx);
                    }
                    "copy" => this.copy_invite(window, cx),
                    "stop" => this.end_session(true, window, cx),
                    "share" => this.start_sharing(window, cx),
                    "join" => this.join_session(window, cx),
                    _ => {}
                }
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(super) fn collab_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &StartSharing, window, cx| this.start_sharing(window, cx)))
            .on_action(cx.listener(|this, _: &JoinSession, window, cx| this.join_session(window, cx)))
            .on_action(cx.listener(|this, _: &StopSession, window, cx| this.end_session(true, window, cx)))
            .on_action(cx.listener(|this, _: &CopyInvite, window, cx| this.copy_invite(window, cx)))
            .on_action(cx.listener(|this, _: &ShowCollabMenu, window, cx| this.collab_menu(window, cx)))
    }
}

fn follow_top(row: u32, visible: std::ops::Range<usize>, lines: usize) -> Option<usize> {
    let row = row as usize;
    if row >= lines || visible.is_empty() || visible.contains(&row) { return None; }
    Some(row.saturating_sub(visible.len() / 2))
}

#[cfg(test)]
mod follow_tests {
use super::follow_top;
#[test]
fn follow_only_scrolls_for_valid_offscreen_rows() {
    assert_eq!(follow_top(15, 10..20, 40), None);
    assert_eq!(follow_top(u32::MAX, 10..20, 40), None);
    assert_eq!(follow_top(2, 10..20, 40), Some(0));
    assert_eq!(follow_top(30, 10..20, 40), Some(25));
}
}
