//! Editable workspace results. A tab owns its snapshots and its undo stack.
//! The editor content is never reset on save. Stable headings identify
//! excerpts even after an insertion moves a later excerpt on disk.
use super::{Buffer, BufferKind, Settings, TextFormat, Workspace, detect_indent};
use crate::{
    multibuffer::{CONTEXT, FileResults, MultiBuffer},
    textfile::Encoding,
    util::Canonical as _,
};
use gpui_kit::{
    component::{WindowExt as _, notification::Notification},
    *,
};
use std::{
    collections::BTreeMap,
    io::Write as _,
    path::{Path, PathBuf},
};

pub(super) struct ResultTab {
    pub model: MultiBuffer,
    originals: BTreeMap<PathBuf, (Vec<u8>, Encoding)>,
}

struct Write {
    path: PathBuf,
    edits: Vec<(usize, Vec<String>)>,
    staged: tempfile::NamedTempFile,
    bytes: Vec<u8>,
    before: String,
    after: String,
}

impl ResultTab {
    fn load(label: &str, hits: Vec<(PathBuf, usize)>, roots: &[PathBuf]) -> Result<Self, String> {
        let mut grouped = BTreeMap::<PathBuf, Vec<usize>>::new();
        for (path, line) in hits {
            grouped.entry(path).or_default().push(line);
        }
        let mut files = Vec::new();
        let mut originals = BTreeMap::new();
        let mut budget = 24 * 1024 * 1024u64;
        let mut merged = BTreeMap::<PathBuf, Vec<usize>>::new();
        for (path, lines) in grouped {
            let path = path.canon().map_err(|e| format!("{}: {e}", path.display()))?;
            if !roots.iter().any(|root| path.starts_with(root)) {
                return Err("Some results are outside the workspace. Open their folder first.".into());
            }
            merged.entry(path).or_default().extend(lines);
        }
        for (path, lines) in merged {
            let size = path.metadata().map_err(|e| e.to_string())?.len();
            budget = budget
                .checked_sub(size)
                .ok_or("Over 24 MiB of source files. Narrow the results first.")?;
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let (text, encoding) = crate::textfile::decode(&bytes).ok_or("Cannot edit binary results.")?;
            if encoding.encode(&text).as_ref() != Ok(&bytes) {
                return Err(format!("{} cannot be decoded losslessly.", path.display()));
            }
            let rel = path.strip_prefix(&roots[0]).unwrap_or(&path).to_string_lossy().into_owned();
            if rel.contains(['\n', '\r']) || text.lines().any(|l| l.starts_with("━━ ")) {
                return Err(format!("{} contains a reserved heading.", path.display()));
            }
            originals.insert(path.clone(), (bytes, encoding));
            files.push(FileResults { path, rel, text, lines });
        }
        let title = format!(
            "{label} · {} {}",
            files.len(),
            if files.len() == 1 { "file" } else { "files" }
        );
        let model = MultiBuffer::build(title, files, CONTEXT);
        if model.excerpts.is_empty() {
            return Err("No editable results. Run the search again.".into());
        }
        Ok(Self { model, originals })
    }

    fn verify(&self, path: &Path) -> Result<(), String> {
        if path.canon().as_deref().ok() != Some(path) || std::fs::read(path).ok().as_ref() != Some(&self.originals[path].0) {
            return Err(format!("{} changed on disk. Reopen the results.", path.file_name().unwrap_or_default().to_string_lossy()));
        }
        Ok(())
    }

    // All targets are validated and staged before replacing the first one.
    fn plan(&self, text: &str, allowed: impl Fn(&Path) -> bool) -> Result<Vec<Write>, String> {
        let mut writes = vec![];
        for (path, edits) in self.model.changes(text)? {
            if !allowed(&path) {
                return Err(format!(
                    "Check the workspace and save any pending edits in {} first.",
                    path.display()
                ));
            }
            self.verify(&path)?;
            let (original, enc) = &self.originals[&path];
            let before = enc.decode(original);
            let after = self.model.apply(&before, &edits)?;
            let bytes = enc
                .encode(&after)
                .map_err(|c| format!("Cannot store {c} in {}.", path.display()))?;
            let stage = || -> std::io::Result<tempfile::NamedTempFile> {
                let permissions = path.metadata()?.permissions();
                if permissions.readonly() {
                    return Err(std::io::ErrorKind::PermissionDenied.into());
                }
                let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                f.write_all(&bytes)?;
                f.as_file().set_permissions(permissions)?;
                Ok(f)
            };
            let staged = stage().map_err(|e| format!("{}: {e}", path.display()))?;
            writes.push(Write {
                path,
                edits,
                staged,
                bytes,
                before,
                after,
            });
        }
        Ok(writes)
    }

    fn commit(&mut self, write: Write) -> Result<(PathBuf, String, String), String> {
        let Write {
            path,
            edits,
            staged,
            bytes,
            before,
            after,
        } = write;
        self.verify(&path)?;
        staged.persist(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.originals.get_mut(&path).unwrap().0 = bytes;
        self.model.saved(&path, &edits);
        Ok((path, before, after))
    }
}

impl Workspace {
    pub(super) fn stage_proposal(&mut self, id: u64, original: &str, answer: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| -> Result<(), String> {
            let b = self.active.and_then(|ix| self.buffers.get(ix)).filter(|b| b.id == id)
                .ok_or("The original results tab must be active.")?;
            let tab = b.results.as_ref().ok_or("This is not a results tab.")?;
            let editor = b.editor().ok_or("The editor has closed.")?;
            if editor.read(cx).text().to_string() != original {
                return Err("The results changed while you waited. Ask again.".into());
            }
            let text = tab.model.proposed_text(original, answer)?;
            if text == original { return Err("No changes proposed.".into()); }
            let (old, new) = crate::lsp::changed_span(original, &text);
            editor.update(cx, |e, cx| e.replace_text_in_ranges(&[(old, text[new].to_owned())], window, cx));
            Ok(())
        })();
        let note = match result {
            Ok(()) => Notification::info("Review the edited results. Undo to reject or save to write them."),
            Err(err) => Notification::warning(err),
        };
        window.push_notification(note, cx);
    }

    pub(super) fn edit_search_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_results("Search", self.search.read(cx).result_lines(), window, cx);
    }
    pub(super) fn edit_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut hits = vec![];
        for (path, ds) in self.all_problems() {
            hits.extend(ds.iter().map(|d| (path.clone(), d.range.start.line as usize)));
        }
        self.open_results("Problems", hits, window, cx);
    }
    pub(super) fn open_results(
        &mut self,
        label: &'static str,
        hits: Vec<(PathBuf, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let roots = self.explorer.read(cx).folders();
        let task = cx.background_spawn(async move { ResultTab::load(label, hits, &roots) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let tab = match result {
                    Ok(tab) => tab,
                    Err(e) => return window.push_notification(Notification::warning(e), cx),
                };
                if tab
                    .originals
                    .keys()
                    .any(|p| !this.in_workspace(p, cx) || this.buffers.iter().any(|b| b.path.as_ref() == Some(p) && b.dirty))
                {
                    return window.push_notification(Notification::warning("Save the source tabs and reopen the results."), cx);
                }
                let first = &tab.model.excerpts[0];
                let row = 1 + first.hits[0] - first.start;
                let mut language = this.language_of(&first.path);
                if tab.originals.keys().any(|p| this.language_of(p) != language) {
                    language = "text".into();
                }
                let text = tab.model.text();
                let indent = detect_indent(&text, Settings::get(cx).tab_size);
                let editor = this.make_editor(text, &language, window, cx);
                let id = this.next_id;
                this.next_id += 1;
                let sub = this.subscribe_editor(id, &editor, window, cx);
                this.push_buffer(
                    Buffer {
                        id,
                        results: Some(Box::new(tab)),
                        pane: 0,
                        path: None,
                        kind: BufferKind::Text(editor),
                        language,
                        dirty: false,
                        tab: indent,
                        doc: None,
                        mtime: None,
                        last_shown: std::time::Instant::now(),
                        format: TextFormat::default(),
                        _subscription: Some(sub),
                    },
                    window,
                    cx,
                );
                this.go_to(row as u32 + 1, 1, window, cx);
                window.push_notification(
                    Notification::info(crate::util::keys(
                        "Keep headings intact. ⌘S saves all edits. ⌥Enter opens the source.",
                    )),
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn jump_to_result(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(b) = self.active.and_then(|i| self.buffers.get(i)) else {
            return false;
        };
        let (Some(tab), Some(editor)) = (&b.results, b.editor()) else {
            return false;
        };
        let state = editor.read(cx);
        let line = state.cursor_position().line as usize;
        let dest = if b.dirty {
            tab.model.edited_source(&state.value(), line)
        } else {
            Ok(tab.model.source_at(line).map(|(e, l)| (e.path.clone(), l)))
        };
        match dest {
            Ok(Some((path, line))) => {
                self.open_path(path, window, cx);
                self.go_to(line as u32 + 1, 1, window, cx);
            }
            Err(e) => window.push_notification(Notification::warning(e), cx),
            _ => {}
        }
        true
    }

    pub(super) fn save_results(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let b = &self.buffers[ix];
        let tab = b.results.as_ref().unwrap();
        let text = b.editor().unwrap().read(cx).value();
        let plan = tab.plan(&text, |p| {
            self.in_workspace(p, cx) && !self.buffers.iter().any(|b| b.path.as_deref() == Some(p) && b.dirty)
        });
        let writes = match plan {
            Ok(w) => w,
            Err(e) => {
                window.push_notification(Notification::warning(e).title("No files saved"), cx);
                return false;
            }
        };
        let count = writes.len();
        for (done, write) in writes.into_iter().enumerate() {
            let result = self.buffers[ix].results.as_mut().unwrap().commit(write);
            let (path, before, after) = match result {
                Ok(r) => r,
                Err(e) => {
                    window.push_notification(Notification::error(e).title(format!("Saved {done} of {count} files")), cx);
                    return false;
                }
            };
            self.history_saved(&path, Some(before), &after, cx);
            if let Some(source) = self
                .buffers
                .iter()
                .find(|b| b.path.as_ref() == Some(&path) && b.editor().is_some())
            {
                let id = source.id;
                if let Some(doc) = &source.doc {
                    doc.sync(&after);
                    doc.saved();
                }
                self.ext_replace_text(id, after, window, cx);
                if let Some(b) = self.buffers.iter_mut().find(|b| b.id == id) {
                    b.mtime = path.metadata().and_then(|m| m.modified()).ok();
                    b.dirty = false;
                }
                self.dbg_saved(id, cx);
            }
            self.remote_on_saved(&path, cx);
            self.collab_on_saved(&path);
            self.snippets_saved(&path, cx);
        }
        self.buffers[ix].dirty = false;
        if count > 0 {
            self.git.update(cx, |g, cx| g.refresh(cx));
            window.push_notification(
                Notification::success(format!("Saved {count} {}", if count == 1 { "file" } else { "files" })),
                cx,
            );
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[::core::prelude::v1::test]
    fn save_two_files_then_undo_including_bom_and_no_final_newline() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canon().unwrap();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        let aa = "\u{feff}start\r\nold\r\nend\r\n";
        let bb = "abc\nold\nlast";
        fs::write(&a, aa).unwrap();
        fs::write(&b, bb).unwrap();
        let mut tab = ResultTab::load("Search", vec![(a.clone(), 1), (b.clone(), 1)], &[root]).unwrap();
        let original = tab.model.text();
        let edited = original.replace("start\n", "").replace("old", "新😀\nextra");
        for w in tab.plan(&edited, |_| true).unwrap() {
            tab.commit(w).unwrap();
        }
        assert_eq!(fs::read_to_string(&a).unwrap(), "\u{feff}新😀\r\nextra\r\nend\r\n");
        assert_eq!(fs::read_to_string(&b).unwrap(), "abc\n新😀\nextra\nlast");
        assert!(tab.plan(&edited, |_| true).unwrap().is_empty());
        for w in tab.plan(&original, |_| true).unwrap() {
            tab.commit(w).unwrap();
        }
        assert_eq!(fs::read_to_string(a).unwrap(), aa);
        assert_eq!(fs::read_to_string(b).unwrap(), bb);
    }
    #[::core::prelude::v1::test]
    fn late_conflict_or_dirty_source_leaves_both_files_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canon().unwrap();
        let (a, b) = (root.join("a.txt"), root.join("b.txt"));
        for p in [&a, &b] {
            fs::write(p, "old\n2\n3\n4\n5").unwrap();
        }
        let tab = ResultTab::load("Search", vec![(a.clone(), 0), (b.clone(), 0)], &[root.clone()]).unwrap();
        let edited = tab.model.text().replace("old", "new");
        assert!(tab.plan(&edited, |p| p != b).is_err());
        assert!(tab.plan(&edited.replace("a.txt", "b.txt"), |_| true).is_err());
        fs::write(&b, "old\n2\n3\n4\nchanged").unwrap();
        assert!(tab.plan(&edited, |_| true).is_err());
        assert_eq!(fs::read_to_string(a).unwrap(), "old\n2\n3\n4\n5");
        assert_eq!(fs::read_to_string(b).unwrap(), "old\n2\n3\n4\nchanged");
        assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    }
    #[::core::prelude::v1::test]
    fn rejects_results_outside_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canon().unwrap();
        let file = root.join("a.txt");
        fs::write(&file, "old").unwrap();
        assert!(ResultTab::load("Search", vec![(file, 0)], &[root.join("other")]).is_err());
    }
}
