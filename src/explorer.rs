//! File explorer: a virtualized tree of the open folder that follows the
//! disk through a file watcher. Right-click for file operations.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    menu::{ContextMenuExt as _, PopupMenuItem},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use notify::{RecursiveMode, Watcher};

use crate::icons;

/// A file or folder being dragged in the Explorer, to move it.
#[derive(Clone)]
pub struct DraggedPath {
    pub path: PathBuf,
    name: SharedString,
}

impl Render for DraggedPath {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2p5()
            .py_1()
            .rounded(px(8.))
            .text_sm()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .text_color(theme.foreground)
            .child(self.name.clone())
    }
}

/// Why `from` can't be moved into folder `dir`, if it can't.
pub fn move_refusal(from: &Path, dir: &Path) -> Option<String> {
    let name = from.file_name()?.to_string_lossy().to_string();
    if from.parent() == Some(dir) {
        return Some(String::new());
    }
    if dir.starts_with(from) {
        return Some(crate::i18n::tr("A folder can't go inside itself.").to_string());
    }
    if dir.join(&name).exists() {
        return Some(crate::i18n::tr("\u{201c}{}\u{201d} already exists there.").replacen("{}", &name, 1));
    }
    None
}

#[derive(Clone)]
struct Row {
    path: PathBuf,
    name: SharedString,
    depth: usize,
    is_dir: bool,
    /// A workspace folder's own row (only when there are several).
    header: bool,
}

#[derive(Clone, Debug)]
pub enum ExplorerEvent {
    /// "Remove Folder from Workspace" on an added folder.
    RemoveFolder(PathBuf),
    Open(PathBuf),
    /// A single click on a file: open it in the preview tab.
    Preview(PathBuf),
    OpenTerminalAt(PathBuf),
    OpenLive(PathBuf),
    /// "Compare with Selected": the file selected for compare, then this one.
    Compare(PathBuf, PathBuf),
    FilesChanged(Vec<PathBuf>),
    Deleted(PathBuf),
    Renamed(PathBuf, PathBuf),
    /// Rename asked for: the workspace lets language servers update imports
    /// first, then calls [`Explorer::finish_rename`].
    RenameRequested(PathBuf, PathBuf),
    /// A new file (false) or folder (true) was made.
    Created(PathBuf, bool),
}

impl EventEmitter<ExplorerEvent> for Explorer {}

pub struct Explorer {
    root: Option<PathBuf>,
    /// Folders added to the workspace beside the root.
    extra: Vec<PathBuf>,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    selected: Option<PathBuf>,
    /// "Select for Compare" remembers a file here.
    compare_base: Option<PathBuf>,
    active_file: Option<PathBuf>,
    context_target: Option<PathBuf>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _watcher: Option<notify::RecommendedWatcher>,
    _watch_task: Option<Task<()>>,
    /// The server, when the folder is a Remote SSH mirror: deletes go to
    /// its Trash too.
    remote: Option<String>,
}

const HIDDEN: &[&str] = &[".git", ".DS_Store", ".hg", ".svn", ".localized", "Icon\r", ".Spotlight-V100", ".Trashes", ".fseventsd"];

fn read_dir_sorted(dir: &Path) -> Vec<(PathBuf, String, bool)> {
    let mut out: Vec<(PathBuf, String, bool)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    if HIDDEN.contains(&name.as_str()) {
                        return None;
                    }
                    let path = e.path();
                    let is_dir = path.is_dir();
                    Some((path, name, is_dir))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    out
}

impl Explorer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            root: None,
            extra: Vec::new(),
            expanded: HashSet::new(),
            rows: Vec::new(),
            selected: None,
            compare_base: None,
            active_file: None,
            context_target: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _watcher: None,
            _watch_task: None,
            remote: None,
        }
    }

    pub fn root(&self) -> Option<&PathBuf> {
        self.root.as_ref()
    }

    /// The root, then the added folders.
    pub fn folders(&self) -> Vec<PathBuf> {
        self.root.iter().chain(self.extra.iter()).cloned().collect()
    }

    /// Set the folders added beside the root (watched and listed too).
    pub fn set_extra(&mut self, extra: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(w) = self._watcher.as_mut() {
            for old in self.extra.iter().filter(|f| !extra.contains(f)) {
                let _ = w.unwatch(old);
            }
            for new in extra.iter().filter(|f| !self.extra.contains(f)) {
                let _ = w.watch(new, RecursiveMode::Recursive);
            }
        }
        for new in extra.iter().filter(|f| !self.extra.contains(f)) {
            self.expanded.insert(new.clone());
        }
        self.extra = extra;
        self.rebuild();
        cx.notify();
    }

    /// Each row's name, and whether it's a folder section (for self-tests).
    pub fn row_names(&self) -> Vec<(String, bool)> {
        self.rows.iter().map(|r| (r.name.to_string(), r.header)).collect()
    }

    /// Whether `path` is one of the workspace's folders.
    fn is_folder(&self, path: &Path) -> bool {
        self.root.as_deref() == Some(path) || self.extra.iter().any(|f| f == path)
    }

    pub fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root.clone();
        self.extra.clear();
        self.expanded.clear();
        if let Some(r) = &root {
            self.expanded.insert(r.clone());
        }
        self.selected = None;
        self._watcher = None;
        self._watch_task = None;
        if let Some(root) = root {
            let (tx, rx) = smol::channel::unbounded::<Vec<PathBuf>>();
            let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res {
                    let noisy = ev.paths.iter().all(|p| {
                        p.components()
                            .any(|c| matches!(c.as_os_str().to_str(), Some(".git" | "target" | "node_modules")))
                    });
                    if !noisy && !ev.kind.is_access() {
                        let _ = tx.try_send(ev.paths.clone());
                    }
                }
            });
            if let Ok(mut w) = watcher {
                let _ = w.watch(&root, RecursiveMode::Recursive);
                self._watcher = Some(w);
            }
            self._watch_task = Some(cx.spawn(async move |this, cx| {
                while let Ok(first) = rx.recv().await {
                    // Coalesce bursts (git checkout, builds) into one refresh.
                    smol::Timer::after(Duration::from_millis(150)).await;
                    let mut paths = first;
                    while let Ok(more) = rx.try_recv() {
                        paths.extend(more);
                    }
                    paths.sort();
                    paths.dedup();
                    if this
                        .update(cx, |this, cx| {
                            this.rebuild();
                            cx.emit(ExplorerEvent::FilesChanged(paths));
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        self.rebuild();
        cx.notify();
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.extra.is_empty() {
            self.push_children(&root, 0);
            return;
        }
        for folder in self.folders() {
            let name = folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| folder.to_string_lossy().to_string());
            let expanded = self.expanded.contains(&folder);
            self.rows.push(Row { path: folder.clone(), name: name.into(), depth: 0, is_dir: true, header: true });
            if expanded {
                self.push_children(&folder, 1);
            }
        }
    }

    fn push_children(&mut self, dir: &Path, depth: usize) {
        for (path, name, is_dir) in read_dir_sorted(dir) {
            let expanded = is_dir && self.expanded.contains(&path);
            self.rows.push(Row {
                path: path.clone(),
                name: name.into(),
                depth,
                is_dir,
                header: false,
            });
            if expanded {
                self.push_children(&path, depth + 1);
            }
        }
    }

    pub fn set_active_file(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.active_file == path {
            return;
        }
        self.active_file = path.clone();
        // Reveal the active file: expand its ancestors and scroll to it.
        let folder = path.as_ref().and_then(|p| self.folders().into_iter().filter(|f| p.starts_with(f)).max_by_key(|f| f.as_os_str().len()));
        if let (Some(path), Some(root)) = (path, folder) {
            if path.starts_with(&root) {
                let mut changed = !self.extra.is_empty() && self.expanded.insert(root.clone());
                let mut p = path.parent();
                while let Some(dir) = p {
                    if dir == root {
                        break;
                    }
                    changed |= self.expanded.insert(dir.to_path_buf());
                    p = dir.parent();
                }
                if changed {
                    self.rebuild();
                }
                if let Some(ix) = self.rows.iter().position(|r| r.path == path) {
                    self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
                }
                self.selected = Some(path);
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, ix: usize, keep: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        self.selected = Some(row.path.clone());
        if row.is_dir {
            if !self.expanded.remove(&row.path) {
                self.expanded.insert(row.path.clone());
            }
            self.rebuild();
        } else if keep {
            cx.emit(ExplorerEvent::Open(row.path));
        } else {
            cx.emit(ExplorerEvent::Preview(row.path));
        }
        cx.notify();
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        self.rebuild();
        cx.notify();
    }

    /// Folder new items go into: the right-clicked/selected folder, or the
    /// parent of the selected file, or the root.
    fn target_dir(&self, explicit: Option<&PathBuf>) -> Option<PathBuf> {
        let pick = explicit.or(self.selected.as_ref());
        match pick {
            Some(p) if p.is_dir() => Some(p.clone()),
            Some(p) => p.parent().map(Path::to_path_buf),
            None => self.root.clone(),
        }
    }

    pub fn prompt_new(&mut self, folder: bool, explicit: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = self.target_dir(explicit.as_ref()) else {
            return;
        };
        if let Some(d) = explicit.as_ref().filter(|p| p.is_dir()) {
            self.expanded.insert(d.clone());
        } else if dir != self.root.clone().unwrap_or_default() {
            self.expanded.insert(dir.clone());
        }
        let explorer = cx.entity();
        let title = if folder { "New Folder" } else { "New File" };
        prompt_text(title, "", window, cx, move |name, _window, cx| {
            let name = name.trim();
            if name.is_empty() {
                return;
            }
            let path = dir.join(name);
            let result = if folder {
                std::fs::create_dir_all(&path)
            } else {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map(|_| ())
            };
            explorer.update(cx, |this, cx| {
                if result.is_ok() {
                    this.rebuild();
                    this.selected = Some(path.clone());
                    cx.emit(ExplorerEvent::Created(path.clone(), folder));
                    if !folder {
                        cx.emit(ExplorerEvent::Open(path));
                    }
                }
                cx.notify();
            });
        });
    }

    fn prompt_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = cx.entity();
        let current = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        prompt_text("Rename", &current, window, cx, move |name, window, cx| {
            let name = name.trim();
            if name.is_empty() {
                return;
            }
            let Some(parent) = path.parent() else { return };
            let to = parent.join(name);
            // Renaming over another file would replace it (only a change of
            // case is the same file on macOS).
            let same = to.file_name().zip(path.file_name()).is_some_and(|(a, b)| a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()));
            if to != path && to.exists() && !same {
                window.push_notification(format!("\u{201c}{name}\u{201d} already exists here."), cx);
                return;
            }
            if to != path {
                explorer.update(cx, |_, cx| cx.emit(ExplorerEvent::RenameRequested(path.clone(), to)));
            }
        });
    }

    /// Move `from` into folder `dir` (a drop): the workspace lets language
    /// servers update imports first, as for a rename.
    pub fn move_into(&mut self, from: &Path, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match move_refusal(from, dir) {
            Some(why) if why.is_empty() => {}
            Some(why) => window.push_notification(why, cx),
            None => {
                let Some(name) = from.file_name() else { return };
                cx.emit(ExplorerEvent::RenameRequested(from.to_path_buf(), dir.join(name)));
            }
        }
    }

    /// Rename `from` to `to` on disk, and say so. Returns the error, if any.
    pub fn finish_rename(&mut self, from: &std::path::Path, to: &std::path::Path, cx: &mut Context<Self>) -> Result<(), String> {
        std::fs::rename(from, to).map_err(|e| e.to_string())?;
        // Show it where it went.
        let folders = self.folders();
        let mut dir = to.parent();
        while let Some(d) = dir.filter(|d| folders.iter().any(|f| d.starts_with(f))) {
            self.expanded.insert(d.to_path_buf());
            dir = d.parent();
        }
        self.rebuild();
        self.selected = Some(to.to_path_buf());
        cx.emit(ExplorerEvent::Renamed(from.to_path_buf(), to.to_path_buf()));
        cx.notify();
        Ok(())
    }

    fn confirm_delete(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = cx.entity();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let description = match &self.remote {
            Some(host) => format!("It also goes to the Trash on {host} (~/.local/share/Trash). You can restore it from either."),
            None => "You can restore it from the Trash.".to_string(),
        };
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let path = path.clone();
            let explorer = explorer.clone();
            dialog
                .title(format!("Move “{name}” to Trash?"))
                .description(description.clone())
                .confirm()
                .ok_text("Move to Trash")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    if trash::delete(&path).is_ok() {
                        explorer.update(cx, |this, cx| {
                            this.rebuild();
                            cx.emit(ExplorerEvent::Deleted(path.clone()));
                            cx.notify();
                        });
                    }
                    true
                })
        });
    }

    /// Name the server whose folder this is (None for a local folder).
    pub fn set_remote(&mut self, host: Option<String>) {
        self.remote = host;
    }

    fn relative(&self, path: &Path) -> String {
        self.folders()
            .into_iter()
            .filter(|f| path.starts_with(f))
            .max_by_key(|f| f.as_os_str().len())
            .and_then(|r| path.strip_prefix(&r).ok().map(Path::to_path_buf))
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string())
    }
}

/// A small dialog with one text field; `on_submit` runs on OK or Enter.
pub fn prompt_text(
    title: &'static str,
    initial: &str,
    window: &mut Window,
    cx: &mut App,
    on_submit: impl Fn(&str, &mut Window, &mut App) + 'static,
) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial.to_string()));
    let on_submit = std::rc::Rc::new(on_submit);
    let focus_once = std::rc::Rc::new(std::cell::Cell::new(true));
    window.open_alert_dialog(cx, move |dialog, window, cx| {
        if focus_once.replace(false) {
            input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
        }
        let input2 = input.clone();
        let on_submit = on_submit.clone();
        dialog
            .title(title)
            .child(Input::new(&input))
            .confirm()
            .ok_text(if title == "Rename" { "Rename" } else { "Create" })
            .on_ok(move |_, window, cx| {
                let value = input2.read(cx).value().to_string();
                on_submit(&value, window, cx);
                true
            })
    });
}

impl Focusable for Explorer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Explorer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(root) = self.root.clone() else {
            return v_flex()
                .size_full()
                .p_4()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("No folder open"),
                )
                .child(
                    Button::new("open-folder-side")
                        .small()
                        .primary()
                        .label("Open Folder")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::workspace::OpenFolder), cx)
                        }),
                )
                .into_any_element();
        };
        let _ = root;
        let view = cx.entity();
        let count = self.rows.len();

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(
                div()
                    .id("explorer-tree")
                    .role(gpui_kit::Role::Tree)
                    .aria_label("Files")
                    .flex_1()
                    .min_h_0()
                    .capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, _, _| {
                        if e.button == MouseButton::Right {
                            this.context_target = None;
                        }
                    }))
                    .context_menu({
                        let view = view.clone();
                        move |menu, _, cx| {
                            let target = view.read(cx).context_target.clone();
                            let view = view.clone();
                            let mut menu = menu;
                            let t = target.clone();
                            let v = view.clone();
                            menu = menu.item(PopupMenuItem::new("New File…").on_click(
                                move |_, window, cx| {
                                    v.update(cx, |this, cx| this.prompt_new(false, t.clone(), window, cx))
                                },
                            ));
                            let t = target.clone();
                            let v = view.clone();
                            menu = menu.item(PopupMenuItem::new("New Folder…").on_click(
                                move |_, window, cx| {
                                    v.update(cx, |this, cx| this.prompt_new(true, t.clone(), window, cx))
                                },
                            ));
                            let header = target.as_ref().is_some_and(|p| view.read(cx).is_folder(p));
                            let added = target.as_ref().is_some_and(|p| view.read(cx).extra.contains(p));
                            if added && let Some(p) = target.clone() {
                                let v = view.clone();
                                menu = menu.separator().item(PopupMenuItem::new("Remove Folder from Workspace").on_click(
                                    move |_, _, cx| v.update(cx, |_, cx| cx.emit(ExplorerEvent::RemoveFolder(p.clone()))),
                                ));
                            }
                            if let Some(path) = target {
                                let is_html = path
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "html" | "htm"));
                                if is_html || path.is_dir() {
                                    menu = menu.separator();
                                    let p = path.clone();
                                    let v = view.clone();
                                    menu = menu.item(PopupMenuItem::new("Open with Live Server").on_click(
                                        move |_, _, cx| v.update(cx, |_, cx| cx.emit(ExplorerEvent::OpenLive(p.clone()))),
                                    ));
                                }
                                if !header {
                                    menu = menu.separator();
                                    let p = path.clone();
                                    let v = view.clone();
                                    menu = menu.item(PopupMenuItem::new("Rename…").on_click(
                                        move |_, window, cx| {
                                            v.update(cx, |this, cx| this.prompt_rename(p.clone(), window, cx))
                                        },
                                    ));
                                    let p = path.clone();
                                    let v = view.clone();
                                    menu = menu.item(PopupMenuItem::new("Move to Trash").on_click(
                                        move |_, window, cx| {
                                            v.update(cx, |this, cx| this.confirm_delete(p.clone(), window, cx))
                                        },
                                    ));
                                }
                                if path.is_file() {
                                    menu = menu.separator();
                                    let base = view.read(cx).compare_base.clone().filter(|b| *b != path && b.is_file());
                                    if let Some(base) = base {
                                        let name = base.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                        let (p, v) = (path.clone(), view.clone());
                                        menu = menu.item(
                                            PopupMenuItem::new(crate::i18n::tr("Compare with \u{201c}{}\u{201d}").replacen("{}", &name, 1))
                                                .on_click(move |_, _, cx| v.update(cx, |_, cx| cx.emit(ExplorerEvent::Compare(base.clone(), p.clone())))),
                                        );
                                    }
                                    let (p, v) = (path.clone(), view.clone());
                                    menu = menu.item(PopupMenuItem::new(crate::i18n::tr("Select for Compare")).on_click(
                                        move |_, _, cx| v.update(cx, |this, _| this.compare_base = Some(p.clone())),
                                    ));
                                }
                                menu = menu.separator();
                                let p = path.clone();
                                menu = menu.item(PopupMenuItem::new("Copy Path").on_click(
                                    move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            p.to_string_lossy().to_string(),
                                        ))
                                    },
                                ));
                                let p = path.clone();
                                let v = view.clone();
                                menu = menu.item(PopupMenuItem::new("Copy Relative Path").on_click(
                                    move |_, _, cx| {
                                        let rel = v.read(cx).relative(&p);
                                        cx.write_to_clipboard(ClipboardItem::new_string(rel))
                                    },
                                ));
                                let p = path.clone();
                                menu = menu.item(PopupMenuItem::new(crate::util::FILE_MANAGER).on_click(
                                    move |_, _, _| crate::util::reveal(&p),
                                ));
                                let p = path.clone();
                                let v = view.clone();
                                menu = menu.item(PopupMenuItem::new("Open in Terminal").on_click(
                                    move |_, _, cx| {
                                        let dir = if p.is_dir() {
                                            p.clone()
                                        } else {
                                            p.parent().map(Path::to_path_buf).unwrap_or_default()
                                        };
                                        v.update(cx, |_, cx| cx.emit(ExplorerEvent::OpenTerminalAt(dir)))
                                    },
                                ));
                            }
                            menu
                        }
                    })
                    .child(
                        uniform_list("explorer-rows", count, move |range, _, cx| {
                            let theme = cx.theme().clone();
                            let this = view.read(cx);
                            range
                                .filter_map(|ix| {
                                    let row = this.rows.get(ix)?.clone();
                                    let expanded = row.is_dir && this.expanded.contains(&row.path);
                                    let use_icons = crate::settings::Settings::get(cx).file_icons == "icons";
                                    let selected = this.selected.as_ref() == Some(&row.path);
                                    let active = this.active_file.as_ref() == Some(&row.path);
                                    let icon = if row.is_dir {
                                        icons::folder_icon(&row.name, expanded)
                                    } else {
                                        icons::file_icon(&row.path)
                                    };
                                    let view = view.clone();
                                    let view2 = view.clone();
                                    let view3 = view.clone();
                                    let path = row.path.clone();
                                    // Where a drop on this row goes: the folder, or the file's.
                                    let drop_dir = if row.is_dir { row.path.clone() } else { row.path.parent().map(Path::to_path_buf).unwrap_or_default() };
                                    let over_dir = drop_dir.clone();
                                    let dragged = DraggedPath { path: row.path.clone(), name: row.name.clone() };
                                    Some(
                                        div()
                                            .id(SharedString::from(row.path.to_string_lossy().to_string()))
                                            .role(gpui_kit::Role::TreeItem)
                                            .aria_label(if row.header { format!("{}, workspace folder", row.name) } else { row.name.to_string() })
                                            .when(row.is_dir, |d| d.aria_expanded(expanded))
                                            .aria_selected(selected || active)
                                            .w_full()
                                            .h(px(28.))
                                            .px_1p5()
                                            .cursor_pointer()
                                            .child(
                                                h_flex()
                                                    .relative()
                                                    .w_full()
                                                    .h_full()
                                                    .pl(px(6. + row.depth as f32 * 14.))
                                                    .pr_2()
                                                    .gap_1p5()
                                                    .rounded(px(7.))
                                                    .text_sm()
                                                    .when(active, |d| {
                                                        d.bg(theme.list_active).text_color(theme.foreground)
                                                    })
                                                    .when(!active && selected, |d| d.bg(theme.list_hover))
                                                    .when(!active, |d| {
                                                        d.text_color(theme.sidebar_foreground)
                                                            .hover(|d| d.bg(theme.list_hover))
                                                    })
                                                    .child(
                                                        div()
                                                            .w(px(12.))
                                                            .flex_shrink_0()
                                                            .when(row.is_dir, |d| {
                                                                d.child(
                                                                    gpui_kit::component::Icon::new(if expanded {
                                                                        IconName::ChevronDown
                                                                    } else {
                                                                        IconName::ChevronRight
                                                                    })
                                                                    .size(px(12.))
                                                                    .text_color(theme.muted_foreground),
                                                                )
                                                            }),
                                                    )
                                                    .map(|d| {
                                                        if !row.is_dir {
                                                            d.child(crate::ui::file_badge(&row.path, 16., cx))
                                                        } else if use_icons {
                                                            d.child(img(icon.clone()).size(px(16.)).flex_shrink_0())
                                                        } else {
                                                            d
                                                        }
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .when(row.is_dir && !use_icons, |d| d.font_weight(FontWeight::MEDIUM))
                                                            .when(row.header, |d| d.font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground))
                                                            .child(row.name.clone()),
                                                    ),
                                            )
                                            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                                                let path = path.clone();
                                                view2.update(cx, |this, _| {
                                                    this.context_target = Some(path)
                                                });
                                            })
                                            .on_click(move |event, _, cx| {
                                                let keep = event.click_count() >= 2;
                                                view.update(cx, |this, cx| this.toggle(ix, keep, cx))
                                            })
                                            .when(!row.header, |d| d.on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone())))
                                            .drag_over::<DraggedPath>(move |d, dragged, _, cx| {
                                                if move_refusal(&dragged.path, &over_dir).is_none() {
                                                    d.bg(cx.theme().primary.opacity(0.12))
                                                } else {
                                                    d
                                                }
                                            })
                                            .on_drop(move |dragged: &DraggedPath, window, cx| {
                                                let from = dragged.path.clone();
                                                let dir = drop_dir.clone();
                                                view3.update(cx, |this, cx| this.move_into(&from, &dir, window, cx));
                                            }),
                                    )
                                })
                                .collect()
                        })
                        .track_scroll(&self.scroll)
                        .size_full()
                        .pb_4(),
                    )
            )
            .into_any_element()
    }
}
