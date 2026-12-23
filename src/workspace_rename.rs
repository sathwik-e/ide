//! Renaming a file or folder in the Explorer: language servers that can
//! (rust-analyzer, TypeScript, …) first update what refers to it — imports,
//! `mod` lines — the way a rename refactoring would.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;
use lsp_types::WorkspaceEdit;
use serde_json::json;

use super::{LspEntry, Workspace};
use crate::i18n::tr;
use crate::lsp;

/// Longest wait for a server's import updates before renaming anyway.
const ASK_FOR: Duration = Duration::from_secs(4);
/// The same for a server still loading the project, asked again and again:
/// until it's done it says there is nothing to update.
const ASK_WHILE_LOADING: Duration = Duration::from_secs(10);

impl Workspace {
    /// Running servers that want to hear about renames before they happen.
    fn rename_aware_servers(&self) -> Vec<std::sync::Arc<lsp::LspClient>> {
        self.lsp
            .values()
            .filter_map(|e| match e {
                LspEntry::Ready(c) => Some(c.clone()),
                _ => None,
            })
            .filter(|c| c.caps.get().and_then(|caps| caps.pointer("/workspace/fileOperations/willRename")).is_some())
            .fold(Vec::new(), |mut acc, c| {
                if !acc.iter().any(|a| std::sync::Arc::ptr_eq(a, &c)) {
                    acc.push(c);
                }
                acc
            })
    }

    pub(super) fn rename_path(&mut self, from: PathBuf, to: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let servers = self.rename_aware_servers();
        log::info!("rename {} -> {}: asking {} language server(s) about imports", from.display(), to.display(), servers.len());
        if servers.is_empty() {
            self.finish_path_rename(&from, &to, &[], window, cx);
            return;
        }
        let files = json!({ "files": [{ "oldUri": lsp::path_to_uri(&from), "newUri": lsp::path_to_uri(&to) }] });
        cx.spawn_in(window, async move |this, cx| {
            let mut edits: Vec<WorkspaceEdit> = Vec::new();
            let mut unsure = None;
            for server in &servers {
                let started = std::time::Instant::now();
                let answer = loop {
                    let loading = server.loading.load(std::sync::atomic::Ordering::Relaxed);
                    let limit = if loading { ASK_WHILE_LOADING } else { ASK_FOR };
                    let ask = server.clone().request("workspace/willRenameFiles", files.clone());
                    let answer = smol::future::or(async { Some(ask.await) }, async {
                        smol::Timer::after(limit.saturating_sub(started.elapsed())).await;
                        None
                    })
                    .await;
                    let nothing = !matches!(&answer, Some(Ok(v)) if !v.is_null());
                    if !loading || !nothing {
                        break answer;
                    }
                    if started.elapsed() >= limit {
                        unsure = Some(server.name);
                        break answer;
                    }
                    smol::Timer::after(Duration::from_millis(200)).await;
                };
                log::info!("willRenameFiles from {}: {}", server.name, match &answer {
                    None => "no answer in time".to_string(),
                    Some(Err(e)) => format!("error {e}"),
                    Some(Ok(v)) if v.is_null() => "nothing to change".to_string(),
                    Some(Ok(_)) => "edits".to_string(),
                });
                if let Some(Ok(value)) = answer
                    && !value.is_null()
                    && let Ok(edit) = serde_json::from_value::<WorkspaceEdit>(value)
                {
                    edits.push(edit);
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_path_rename(&from, &to, &edits, window, cx);
                if let Some(server) = unsure.filter(|_| edits.is_empty()) {
                    let text = tr("{} was still loading the project, so check the places that refer to it.").replacen("{}", server, 1);
                    window.push_notification(Notification::warning(text).title(tr("Renamed")), cx);
                }
            });
        })
        .detach();
    }

    fn finish_path_rename(&mut self, from: &Path, to: &Path, edits: &[WorkspaceEdit], window: &mut Window, cx: &mut Context<Self>) {
        // Open tabs the edits change, and whether they had unsaved changes:
        // the ones that didn't are saved again afterwards, so the project
        // still builds.
        let text_of = |b: &super::Buffer, cx: &App| b.editor().map(|e| e.read(cx).value().to_string());
        let clean: Vec<(u64, Option<String>)> = self.buffers.iter().filter(|b| !b.dirty).map(|b| (b.id, text_of(b, cx))).collect();
        let mut places = 0;
        for edit in edits {
            places += self.apply_workspace_edit(edit, "Rename", window, cx).1;
        }
        let result = self.explorer.update(cx, |e, cx| e.finish_rename(from, to, cx));
        if let Err(err) = result {
            window.push_notification(Notification::error(err).title(tr("Couldn't rename")), cx);
            return;
        }
        // Tabs with the file (or files in the folder) open: their language
        // server now knows them by the new name.
        let moved: Vec<u64> = self.buffers.iter().filter(|b| b.path.as_ref().is_some_and(|p| p.starts_with(to))).map(|b| b.id).collect();
        for id in &moved {
            if let Some(b) = self.buffers.iter_mut().find(|b| b.id == *id)
                && let Some(doc) = b.doc.take()
            {
                doc.close();
            }
            self.attach_lsp(*id, window, cx);
        }
        let renamed = json!({ "files": [{ "oldUri": lsp::path_to_uri(from), "newUri": lsp::path_to_uri(to) }] });
        for server in self.rename_aware_servers() {
            if server.caps.get().and_then(|c| c.pointer("/workspace/fileOperations/didRename")).is_some() {
                let _ = server.notify("workspace/didRenameFiles", renamed.clone());
            }
        }
        if places > 0 {
            // (A tab's unsaved mark comes a moment after an edit: compare
            // the text, and save on the next tick, after that mark.)
            let changed: Vec<u64> = self
                .buffers
                .iter()
                .filter(|b| clean.iter().any(|(id, before)| *id == b.id && before.is_some() && *before != text_of(b, cx)))
                .map(|b| b.id)
                .collect();
            cx.spawn_in(window, async move |this, cx| {
                let _ = this.update_in(cx, |this, window, cx| {
                    for id in changed {
                        if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                            this.save_buffer(ix, false, window, cx);
                        }
                    }
                });
            })
            .detach();
            let text = if places == 1 {
                tr("Updated 1 place that refers to it.").to_string()
            } else {
                tr("Updated {} places that refer to it.").replacen("{}", &places.to_string(), 1)
            };
            window.push_notification(Notification::success(text).title(tr("Renamed")), cx);
        }
        cx.notify();
    }
}
