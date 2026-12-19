//! Multi-folder workspaces: folders added beside the open folder. The open
//! folder stays the primary one (git, terminal, tasks); added folders show
//! in the explorer, Quick Open and Find in Files, and language servers are
//! told about them (LSP workspace folders). The list is remembered per
//! open folder.
//!
//! Also: Settings Sync's folder (Settings Sync: Choose Sync Folder…).

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;
use serde_json::json;

use super::{LspEntry, Workspace, prompt_glue::Answer};
use crate::palette::Prompt;
use crate::util::Canonical as _;

actions!(folders_cmd, [AddFolderToWorkspace, RemoveFolderFromWorkspace, ChooseSyncFolder]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Workspace: Add Folder to Workspace…", None, Box::new(AddFolderToWorkspace)),
        ("Workspace: Remove Folder from Workspace…", None, Box::new(RemoveFolderFromWorkspace)),
        ("Settings Sync: Choose Sync Folder…", None, Box::new(ChooseSyncFolder)),
    ]
}

struct FoldersNotice;

/// The name an added folder's files are listed under ("lib/src/a.rs").
pub fn folder_name(folder: &Path) -> String {
    folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| folder.to_string_lossy().to_string())
}

/// The folders `paths` adds to a workspace of `current` (root first):
/// existing folders only, not already in it, each once.
pub fn folders_to_add(current: &[PathBuf], paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in paths {
        let p = p.canon().unwrap_or(p.clone());
        if p.is_dir() && !current.contains(&p) && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

fn lsp_folder(folder: &Path) -> serde_json::Value {
    json!({ "uri": crate::lsp::path_to_uri(folder), "name": folder_name(folder) })
}

impl Workspace {
    pub(super) fn folders_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &AddFolderToWorkspace, window, cx| this.folders_pick(window, cx)))
            .on_action(cx.listener(|this, _: &RemoveFolderFromWorkspace, window, cx| this.folders_pick_remove(window, cx)))
            .on_action(cx.listener(|this, _: &ChooseSyncFolder, window, cx| this.sync_pick_folder(window, cx)))
    }

    /// Pick where Settings Sync keeps its folder: a synced folder found on
    /// this computer, another one, or iCloud Drive.
    fn sync_pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items: Vec<(String, String)> = crate::sync::suggestions().into_iter().map(|p| (format!("{}  ({})", folder_name(&p), p.display()), p.to_string_lossy().to_string())).collect();
        items.push(("Choose another folder…".into(), "?".into()));
        if crate::sync::chosen_folder().is_some() && cfg!(any(target_os = "macos", windows)) {
            items.push(("Use iCloud Drive".into(), String::new()));
        }
        let prompt = Prompt { placeholder: "Sync settings through which folder?".into(), icon: Some(Lucide::Cloud), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            |this, answer, window, cx| {
                let Answer::Picked(p) = answer else { return };
                match p.as_str() {
                    "?" => crate::sync::choose_folder(cx),
                    "" => crate::sync::use_folder(None, cx),
                    dir => crate::sync::use_folder(Some(Path::new(dir)), cx),
                }
                let on = crate::settings::Settings::get(cx).sync;
                if p != "?" && !on {
                    this.folders_note("Folder chosen. Turn on Settings Sync in Settings to start syncing.", window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// `--selftest-sync`: writes `$TMPDIR/qstar-sync-report.txt`.
    pub(super) fn sync_selftest(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let scratch = std::env::temp_dir().join(format!("qstar-sync-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&scratch);
        let report = crate::sync::selftest(&scratch);
        let failed = report.iter().filter(|(ok, _)| !ok).count();
        let mut out = String::new();
        for (ok, line) in &report {
            out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
        }
        out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
        let _ = std::fs::write(std::env::temp_dir().join("qstar-sync-report.txt"), out);
        let _ = std::fs::remove_dir_all(&scratch);
        cx.defer(|cx| cx.dispatch_action(&super::Quit));
    }

    /// Folders added beside the root.
    pub(super) fn extra_folders(&self, cx: &App) -> Vec<PathBuf> {
        self.explorer.read(cx).folders().into_iter().skip(1).collect()
    }

    /// Whether `path` is inside the root or an added folder.
    pub(super) fn in_workspace(&self, path: &Path, cx: &App) -> bool {
        self.explorer.read(cx).folders().iter().any(|f| path.starts_with(f))
    }

    /// Quick Open's "name/…" prefixes for added folders.
    pub(super) fn folder_aliases(&self, cx: &App) -> Vec<(String, PathBuf)> {
        self.extra_folders(cx).into_iter().map(|f| (folder_name(&f), f)).collect()
    }

    fn folders_note(&self, message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        window.push_notification(Notification::info(message.into()).title("Workspace").id::<FoldersNotice>(), cx);
    }

    fn folders_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.root(cx).is_none() {
            return self.folders_note("Open a folder first, then add more folders beside it.", window, cx);
        }
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: true, prompt: Some("Add".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update_in(cx, |this, window, cx| this.add_folders(paths, window, cx));
            }
        })
        .detach();
    }

    pub(super) fn add_folders(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.explorer.read(cx).folders();
        let added = folders_to_add(&current, &paths);
        if added.is_empty() {
            return self.folders_note("Those folders are already in the workspace.", window, cx);
        }
        let mut extra = self.extra_folders(cx);
        extra.extend(added.iter().cloned());
        self.set_extra_folders(extra, &added, &[], cx);
    }

    fn folders_pick_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let extra = self.extra_folders(cx);
        if extra.is_empty() {
            return self.folders_note("No folders were added beside the open folder.", window, cx);
        }
        let items = extra.iter().map(|f| (format!("{}  ({})", folder_name(f), f.display()), f.to_string_lossy().to_string())).collect();
        let prompt = Prompt { placeholder: "Remove which folder from the workspace?".into(), icon: Some(Lucide::FolderMinus), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            |this, answer, _, cx| {
                if let Answer::Picked(p) = answer {
                    this.remove_folder(PathBuf::from(p), cx);
                }
            },
            window,
            cx,
        );
    }

    pub(super) fn remove_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let mut extra = self.extra_folders(cx);
        let before = extra.len();
        extra.retain(|f| f != &folder);
        if extra.len() != before {
            self.set_extra_folders(extra, &[], &[folder], cx);
        }
    }

    /// Show `extra` beside the root everywhere, remember it, and tell the
    /// running language servers what was `added` and `removed`.
    fn set_extra_folders(&mut self, extra: Vec<PathBuf>, added: &[PathBuf], removed: &[PathBuf], cx: &mut Context<Self>) {
        self.explorer.update(cx, |e, cx| e.set_extra(extra.clone(), cx));
        self.search.update(cx, |s, cx| s.set_extra(extra.clone(), cx));
        if let Some(root) = self.root(cx) {
            let mut session = self.session.borrow_mut();
            let key = root.to_string_lossy().to_string();
            if extra.is_empty() {
                session.workspace_folders.remove(&key);
            } else {
                session.workspace_folders.insert(key, extra.clone());
            }
            session.save();
        }
        let event = json!({ "event": { "added": added.iter().map(|f| lsp_folder(f)).collect::<Vec<_>>(), "removed": removed.iter().map(|f| lsp_folder(f)).collect::<Vec<_>>() } });
        for entry in self.lsp.values() {
            if let LspEntry::Ready(client) = entry {
                let _ = client.notify("workspace/didChangeWorkspaceFolders", event.clone());
            }
        }
        self.reindex(cx);
        cx.notify();
    }

    /// After opening a folder: bring back the folders added beside it.
    pub(super) fn folders_restore(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let saved = self.session.borrow().workspace_folders.get(&root.to_string_lossy().to_string()).cloned().unwrap_or_default();
        let extra = folders_to_add(std::slice::from_ref(&root), &saved);
        if !extra.is_empty() {
            self.explorer.update(cx, |e, cx| e.set_extra(extra.clone(), cx));
            self.search.update(cx, |s, cx| s.set_extra(extra, cx));
        }
    }

    /// A language server that just started learns about the added folders.
    pub(super) fn folders_tell_server(&self, client: &crate::lsp::LspClient, cx: &App) {
        let extra = self.extra_folders(cx);
        if !extra.is_empty() {
            let event = json!({ "event": { "added": extra.iter().map(|f| lsp_folder(f)).collect::<Vec<_>>(), "removed": [] } });
            let _ = client.notify("workspace/didChangeWorkspaceFolders", event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn adds_each_new_folder_once() {
        let dir = std::env::temp_dir().join(format!("qstar-wsfolders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["app", "lib", "docs"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let dir = dir.canon().unwrap();
        let current = vec![dir.join("app"), dir.join("lib")];
        let added = folders_to_add(&current, &[dir.join("lib"), dir.join("docs"), dir.join("docs"), dir.join("missing")]);
        assert_eq!(added, vec![dir.join("docs")]);
        assert_eq!(folder_name(&dir.join("docs")), "docs");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

impl Workspace {
    /// `--selftest-folders`: writes `$TMPDIR/qstar-folders-report.txt`.
    pub(super) fn folders_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("app")).unwrap();
        std::fs::create_dir_all(base.join("lib/pkg")).unwrap();
        let dir = base.canon().unwrap();
        let (app, lib) = (dir.join("app"), dir.join("lib"));
        std::fs::write(app.join("main.py"), "print('app')\n").unwrap();
        std::fs::write(lib.join("pkg/util.py"), "def helper_marker_xyz():\n    return 42\n").unwrap();
        self.set_root(Some(app.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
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
            let rows = |w: &Workspace, cx: &App| w.explorer.read(cx).row_names();
            let _ = until(&this, cx, 10, |w, _| w.files_index.iter().any(|f| f == "main.py")).await;

            let lib2 = lib.clone();
            let _ = this.update_in(cx, |w, window, cx| w.add_folders(vec![lib2.clone(), lib2.clone()], window, cx));
            let r = this.update(cx, |w, cx| rows(w, cx)).unwrap_or_default();
            let headers: Vec<String> = r.iter().filter(|(_, h)| *h).map(|(n, _)| n.clone()).collect();
            report.push((headers == ["app", "lib"], format!("the explorer shows each folder as a section ({headers:?})")));
            report.push((r.iter().any(|(n, h)| n == "main.py" && !h) && r.iter().any(|(n, h)| n == "pkg" && !h), format!("both folders' files are listed ({} rows)", r.len())));

            let indexed = until(&this, cx, 10, |w, _| w.files_index.iter().any(|f| f == "lib/pkg/util.py")).await;
            report.push((indexed, "Quick Open lists the added folder's files as lib/…".into()));
            let opened = this
                .update(cx, |w, cx| crate::palette::resolve_file(&app, &w.folder_aliases(cx), "lib/pkg/util.py"))
                .unwrap_or_default();
            report.push((opened == lib.join("pkg/util.py"), format!("Quick Open opens it from the added folder ({})", opened.display())));

            let _ = this.update_in(cx, |w, window, cx| {
                let input = w.search.read(cx).input();
                input.update(cx, |i, cx| i.set_value("helper_marker_xyz", window, cx));
                w.search.update(cx, |s, cx| s.set_extra(w.extra_folders(cx), cx));
            });
            let found = until(&this, cx, 10, |w, cx| w.search.read(cx).result_files().iter().any(|f| f == "lib/pkg/util.py")).await;
            report.push((found, "Find in Files searches the added folder".into()));

            let util = lib.join("pkg/util.py");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(util.clone(), window, cx));
            let has_server = crate::lsp::resolve("python").is_some();
            let attached = until(&this, cx, 30, |w, _| w.buffers.iter().any(|b| b.path.as_deref() == Some(util.as_path()) && b.doc.is_some())).await;
            report.push((attached || !has_server, format!("a file in the added folder gets the language server (server installed: {has_server}, attached: {attached})")));

            let saved = this.update(cx, |w, _| w.session.borrow().workspace_folders.get(&app.to_string_lossy().to_string()).cloned()).unwrap_or_default();
            report.push((saved.as_deref() == Some(std::slice::from_ref(&lib)), format!("the folder list is remembered ({saved:?})")));
            let app2 = app.clone();
            let _ = this.update_in(cx, |w, window, cx| {
                w.set_root(None, window, cx);
                w.set_root(Some(app2.clone()), window, cx);
            });
            let restored = this.update(cx, |w, cx| w.extra_folders(cx)).unwrap_or_default();
            report.push((restored == [lib.clone()], format!("reopening the folder brings the added folder back ({restored:?})")));

            let lib3 = lib.clone();
            let _ = this.update(cx, |w, cx| w.remove_folder(lib3.clone(), cx));
            let r = this.update(cx, |w, cx| rows(w, cx)).unwrap_or_default();
            let gone = this.update(cx, |w, _| w.session.borrow().workspace_folders.contains_key(&app.to_string_lossy().to_string())).unwrap_or(true);
            report.push((r.iter().all(|(_, h)| !h) && r.iter().any(|(n, _)| n == "main.py") && !gone, "Remove Folder goes back to one folder and forgets it".into()));
            let reindexed = until(&this, cx, 10, |w, _| !w.files_index.iter().any(|f| f.starts_with("lib/"))).await;
            report.push((reindexed, "Quick Open drops the removed folder's files".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-folders-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
