//! Tabs: preview tabs (a single click in the Explorer opens a tab that the
//! next single click reuses, until it's edited or kept), pinned tabs, and
//! the tab menu (Close Others, Close to the Right, Close Saved, Close All,
//! Copy Path, Reveal).

use std::path::PathBuf;

use gpui_kit::component::{WindowExt as _, menu::PopupMenu, menu::PopupMenuItem};
use gpui_kit::*;

use super::{BufferKind, Workspace};
use crate::i18n::tr;
use crate::settings::Settings;

actions!(tabs, [CloseOtherTabs, CloseTabsToTheRight, CloseSavedTabs, CloseAllTabs, TogglePinTab, KeepTabOpen, RevealActiveInExplorer]);

pub fn key_bindings() -> Vec<KeyBinding> {
    let s = crate::util::shortcut;
    vec![
        KeyBinding::new(s("cmd-k cmd-w"), CloseAllTabs, None),
        KeyBinding::new(s("cmd-k u"), CloseSavedTabs, None),
        KeyBinding::new(s("cmd-k shift-enter"), TogglePinTab, None),
        KeyBinding::new(s("cmd-k enter"), KeepTabOpen, None),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("View: Close Other Tabs", None, Box::new(CloseOtherTabs)),
        ("View: Close Tabs to the Right", None, Box::new(CloseTabsToTheRight)),
        ("View: Close Saved Tabs", Some("cmd-k u"), Box::new(CloseSavedTabs)),
        ("View: Close All Tabs", Some("cmd-k cmd-w"), Box::new(CloseAllTabs)),
        ("View: Pin or Unpin Tab", Some("cmd-k shift-enter"), Box::new(TogglePinTab)),
        ("View: Keep Tab Open", Some("cmd-k enter"), Box::new(KeepTabOpen)),
        ("File: Reveal Active File in Explorer", None, Box::new(RevealActiveInExplorer)),
    ]
}

/// Which tabs a "Close …" command closes, around tab `id`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CloseWhich {
    Others,
    ToTheRight,
    Saved,
    All,
}

#[derive(Default)]
pub struct TabState {
    /// The preview tab of each side of the editor.
    pub preview: [Option<u64>; 2],
    pub pinned: std::collections::HashSet<u64>,
}

impl Workspace {
    pub(super) fn tab_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = |this: &Workspace| this.active.and_then(|ix| this.buffers.get(ix)).map(|b| b.id);
        root.on_action(cx.listener(move |this, _: &CloseOtherTabs, window, cx| {
            if let Some(id) = active(this) {
                this.close_tabs(id, CloseWhich::Others, window, cx);
            }
        }))
        .on_action(cx.listener(move |this, _: &CloseTabsToTheRight, window, cx| {
            if let Some(id) = active(this) {
                this.close_tabs(id, CloseWhich::ToTheRight, window, cx);
            }
        }))
        .on_action(cx.listener(move |this, _: &CloseSavedTabs, window, cx| {
            if let Some(id) = active(this) {
                this.close_tabs(id, CloseWhich::Saved, window, cx);
            }
        }))
        .on_action(cx.listener(move |this, _: &CloseAllTabs, window, cx| {
            if let Some(id) = active(this) {
                this.close_tabs(id, CloseWhich::All, window, cx);
            }
        }))
        .on_action(cx.listener(move |this, _: &TogglePinTab, _, cx| {
            if let Some(id) = active(this) {
                this.toggle_pin(id, cx);
            }
        }))
        .on_action(cx.listener(move |this, _: &KeepTabOpen, _, cx| {
            if let Some(id) = active(this) {
                this.keep_tab(id, cx);
            }
        }))
        .on_action(cx.listener(move |this, _: &RevealActiveInExplorer, window, cx| {
            if let Some(id) = active(this) {
                this.reveal_tab(id, window, cx);
            }
        }))
    }

    // ------------------------------------------------------------ preview

    pub(super) fn is_preview(&self, id: u64) -> bool {
        self.tabs.preview.contains(&Some(id))
    }

    /// The tab stays when the next file is previewed.
    pub(super) fn keep_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let mut changed = false;
        for p in self.tabs.preview.iter_mut() {
            if *p == Some(id) {
                *p = None;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// A single click in the Explorer: show the file in the side's preview
    /// tab, replacing the file previewed there before (unless it was
    /// edited). With preview tabs off, it's an ordinary open.
    pub(super) fn open_preview(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        if !Settings::get(cx).preview_tabs {
            self.open_path(path, window, cx);
            return;
        }
        let path = path.canon().unwrap_or(path);
        if path.is_dir() || self.buffers.iter().any(|b| b.path.as_ref() == Some(&path)) {
            self.open_path(path, window, cx);
            return;
        }
        let pane = if self.split { self.focused_pane } else { 0 };
        let old = self.tabs.preview[pane]
            .and_then(|id| self.buffers.iter().position(|b| b.id == id))
            .filter(|&ix| !self.buffers[ix].dirty && self.buffers[ix].pane == pane && !self.tabs.pinned.contains(&self.buffers[ix].id));
        // The new tab opens next to the active one: make that the old
        // preview, so the new one takes its place.
        let old_id = old.map(|ix| {
            self.activate(ix, window, cx);
            self.buffers[ix].id
        });
        let before = self.buffers.len();
        self.open_path(path.clone(), window, cx);
        let Some(new_ix) = self.active.filter(|&ix| self.buffers.len() > before && self.buffers.get(ix).is_some_and(|b| b.path.as_ref() == Some(&path))) else {
            return;
        };
        let new_id = self.buffers[new_ix].id;
        if let Some(old_id) = old_id
            && let Some(ix) = self.buffers.iter().position(|b| b.id == old_id)
        {
            let old_path = self.buffers[ix].path.clone();
            self.remove_buffer(ix, window, cx);
            // A file only glanced at isn't one to reopen.
            if let Some(p) = old_path {
                self.closed.retain(|c| *c != p);
            }
            if let Some(ix) = self.buffers.iter().position(|b| b.id == new_id) {
                self.activate(ix, window, cx);
            }
        }
        self.tabs.preview[pane] = Some(new_id);
        cx.notify();
    }

    // ------------------------------------------------------------- pinned

    pub(super) fn is_pinned(&self, id: u64) -> bool {
        self.tabs.pinned.contains(&id)
    }

    /// Pin the tab (it moves to the front of its side, behind any other
    /// pinned ones, and the Close commands pass it by), or unpin it.
    pub(super) fn toggle_pin(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(from) = self.buffers.iter().position(|b| b.id == id) else { return };
        let active_id = self.active.and_then(|ix| self.buffers.get(ix)).map(|b| b.id);
        let pane = self.buffers[from].pane;
        let pinning = !self.tabs.pinned.contains(&id);
        if pinning {
            self.keep_tab(id, cx);
            self.tabs.pinned.insert(id);
        } else {
            self.tabs.pinned.remove(&id);
        }
        // Pinned tabs first in their side, in the order they were in.
        let tab = self.buffers.remove(from);
        let at = self
            .buffers
            .iter()
            .position(|b| b.pane == pane && !self.tabs.pinned.contains(&b.id))
            .or_else(|| self.buffers.iter().rposition(|b| b.pane == pane).map(|i| i + 1))
            .unwrap_or(self.buffers.len());
        self.buffers.insert(at, tab);
        self.active = active_id.and_then(|a| self.buffers.iter().position(|b| b.id == a));
        self.save_pinned(cx);
        cx.notify();
    }

    pub(super) fn save_pinned(&self, cx: &App) {
        let Some(root) = self.root(cx) else { return };
        let pinned: Vec<PathBuf> = self.buffers.iter().filter(|b| self.tabs.pinned.contains(&b.id)).filter_map(|b| b.path.clone()).collect();
        let mut session = self.session.borrow_mut();
        let key = root.to_string_lossy().to_string();
        if pinned.is_empty() {
            session.pinned.remove(&key);
        } else {
            session.pinned.insert(key, pinned);
        }
        session.save();
    }

    /// After the folder's tabs are restored: pin the ones that were.
    pub(super) fn restore_pinned(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let paths = self.session.borrow().pinned.get(&root.to_string_lossy().to_string()).cloned().unwrap_or_default();
        for p in paths {
            if let Some(id) = self.buffers.iter().find(|b| b.path.as_ref() == Some(&p)).map(|b| b.id)
                && !self.tabs.pinned.contains(&id)
            {
                self.toggle_pin(id, cx);
            }
        }
    }

    /// A tab is gone: forget it was a preview or pinned.
    pub(super) fn tabs_forget(&mut self, id: u64) {
        for p in self.tabs.preview.iter_mut() {
            if *p == Some(id) {
                *p = None;
            }
        }
        self.tabs.pinned.remove(&id);
    }

    // -------------------------------------------------------------- close

    /// Close the tabs `which` picks around tab `id`, on its side. Pinned
    /// tabs stay, and so do tabs with unsaved changes (closing those one at
    /// a time asks about saving each).
    pub(super) fn close_tabs(&mut self, id: u64, which: CloseWhich, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.buffers.iter().position(|b| b.id == id) else { return };
        let pane = self.buffers[at].pane;
        let side: Vec<(usize, u64)> = self.buffers.iter().enumerate().filter(|(_, b)| b.pane == pane).map(|(i, b)| (i, b.id)).collect();
        let pos = side.iter().position(|(_, b)| *b == id).unwrap_or(0);
        let picked: Vec<u64> = side
            .iter()
            .enumerate()
            .filter(|(n, (_, b))| match which {
                CloseWhich::Others => *b != id,
                CloseWhich::ToTheRight => *n > pos,
                CloseWhich::Saved | CloseWhich::All => true,
            })
            .map(|(_, (_, b))| *b)
            .filter(|b| !self.tabs.pinned.contains(b))
            .collect();
        let mut kept_dirty = 0;
        for tab in picked {
            let Some(ix) = self.buffers.iter().position(|b| b.id == tab) else { continue };
            if self.buffers[ix].dirty {
                kept_dirty += 1;
                continue;
            }
            self.remove_buffer(ix, window, cx);
        }
        if kept_dirty > 0 && which != CloseWhich::Saved {
            let text = if kept_dirty == 1 {
                tr("1 tab with unsaved changes was left open.").to_string()
            } else {
                tr("{} tabs with unsaved changes were left open.").replacen("{}", &kept_dirty.to_string(), 1)
            };
            window.push_notification(text, cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------------- reveal

    pub(super) fn reveal_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.path.clone()) else { return };
        self.sidebar_visible = true;
        self.sidebar_mode = super::SidebarMode::Files;
        self.explorer.update(cx, |e, cx| e.set_active_file(Some(path), cx));
        let _ = window;
        cx.notify();
    }

    // --------------------------------------------------------------- menu

    /// The menu for a right-click on tab `id`.
    pub(super) fn tab_menu(&self, menu: PopupMenu, id: u64, ws: WeakEntity<Workspace>, cx: &App) -> PopupMenu {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return menu };
        let path = b.path.clone();
        let pinned = self.tabs.pinned.contains(&id);
        let preview = self.is_preview(id);
        let side: Vec<u64> = self.buffers.iter().filter(|x| x.pane == b.pane).map(|x| x.id).collect();
        let pos = side.iter().position(|x| *x == id).unwrap_or(0);
        let others = side.len() > 1;
        let right = pos + 1 < side.len();
        let root = self.root(cx);
        let item = |label: &str, f: Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>| {
            let ws = ws.clone();
            PopupMenuItem::new(tr(label).to_string()).on_click(move |_, window, cx| {
                let _ = ws.update(cx, |this, cx| f(this, window, cx));
            })
        };
        let close = move |which: CloseWhich| -> Box<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)> {
            Box::new(move |this, window, cx| this.close_tabs(id, which, window, cx))
        };
        let mut menu = menu
            .item(item("Close", Box::new(move |this, window, cx| {
                if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                    this.close_tab(ix, window, cx);
                }
            })))
            .item(item("Close Others", close(CloseWhich::Others)).disabled(!others))
            .item(item("Close to the Right", close(CloseWhich::ToTheRight)).disabled(!right))
            .item(item("Close Saved", close(CloseWhich::Saved)))
            .item(item("Close All", close(CloseWhich::All)))
            .separator()
            .item(item(if pinned { "Unpin" } else { "Pin" }, Box::new(move |this, _, cx| this.toggle_pin(id, cx))));
        if preview {
            menu = menu.item(item("Keep Open", Box::new(move |this, _, cx| this.keep_tab(id, cx))));
        }
        if let Some(path) = path {
            let p = path.clone();
            menu = menu.separator().item(item("Copy Path", Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(p.to_string_lossy().to_string())))));
            if let Some(rel) = root.as_ref().and_then(|r| path.strip_prefix(r).ok()).map(|r| r.to_string_lossy().replace('\\', "/")) {
                menu = menu.item(item("Copy Relative Path", Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(rel.clone())))));
            }
            menu = menu.item(item("Reveal in Explorer", Box::new(move |this, window, cx| this.reveal_tab(id, window, cx))));
            let p = path.clone();
            menu = menu.item(item(crate::util::FILE_MANAGER, Box::new(move |_, _, _| crate::util::reveal(&p))));
        }
        if !matches!(b.kind, BufferKind::Settings(_)) {
            let other = if self.split { 1 - b.pane } else { 1 };
            menu = menu.separator().item(item(if self.split { "Move to Other Side" } else { "Split Right" }, Box::new(move |this, window, cx| this.move_tab(id, other, None, window, cx))));
        }
        menu
    }
}
