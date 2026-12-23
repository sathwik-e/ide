//! Comparing files (with the saved copy, the clipboard, another file, or two
//! files picked in the explorer) and local history: every save keeps a
//! version you can compare with or restore.

use std::path::{Path, PathBuf};

use gpui_kit::{
    assets::IconName,
    component::{WindowExt as _, notification::Notification},
    *,
};

use super::{BufferKind, Workspace, prompt_glue::Answer};
use crate::{compare, history, i18n::tr, palette::Prompt, settings::Settings};

actions!(
    compare,
    [CompareWithSaved, CompareWithClipboard, CompareWithFile, LocalHistoryActive, LocalHistoryFind]
);

pub fn key_bindings() -> Vec<KeyBinding> {
    let s = crate::util::shortcut;
    vec![
        KeyBinding::new(s("cmd-k d"), CompareWithSaved, None),
        KeyBinding::new(s("cmd-k c"), CompareWithClipboard, None),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("File: Compare Active File with Saved", Some("cmd-k d"), Box::new(CompareWithSaved)),
        ("File: Compare Active File with Clipboard", Some("cmd-k c"), Box::new(CompareWithClipboard)),
        ("File: Compare Active File With…", None, Box::new(CompareWithFile)),
        ("Local History: Show Versions of This File", None, Box::new(LocalHistoryActive)),
        ("Local History: Find Entry to Restore…", None, Box::new(LocalHistoryFind)),
    ]
}

impl Workspace {
    pub(super) fn compare_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &CompareWithSaved, window, cx| this.compare_with_saved(window, cx)))
            .on_action(cx.listener(|this, _: &CompareWithClipboard, window, cx| this.compare_with_clipboard(window, cx)))
            .on_action(cx.listener(|this, _: &CompareWithFile, window, cx| this.compare_with_file(window, cx)))
            .on_action(cx.listener(|this, _: &LocalHistoryActive, window, cx| {
                let Some(ix) = this.text_tab(window, cx) else { return };
                match this.buffers[ix].path.clone() {
                    Some(path) => this.history_versions(path, window, cx),
                    None => this.compare_note(tr("Save the file first; there's nothing on disk to reopen."), window, cx),
                }
            }))
            .on_action(cx.listener(|this, _: &LocalHistoryFind, window, cx| this.history_find(window, cx)))
    }

    fn compare_note(&self, message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        window.push_notification(Notification::info(message.into()), cx);
    }

    /// The active text tab: its path, name for headers, and text.
    fn compare_side(&self, ix: usize, cx: &App) -> Option<(Option<PathBuf>, String, String)> {
        let b = self.buffers.get(ix)?;
        let text = b.editor()?.read(cx).value().to_string();
        let name = match &b.path {
            Some(p) => compare::header_name(p, self.root(cx).as_deref()),
            None => tr("Untitled").to_string(),
        };
        Some((b.path.clone(), name, text))
    }

    /// A file's text as QStar would show it: the open tab's if it's open
    /// (unsaved changes included), else read from disk.
    fn compare_text_of(&self, path: &Path, cx: &App) -> Result<String, String> {
        if let Some(b) = self.buffers.iter().find(|b| b.path.as_deref() == Some(path))
            && let Some(editor) = b.editor()
        {
            return Ok(editor.read(cx).value().to_string());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        crate::textfile::decode(&bytes)
            .map(|(text, _)| text)
            .ok_or_else(|| tr("{} isn't a text file.").replacen("{}", &path.file_name().unwrap_or_default().to_string_lossy(), 1))
    }

    /// Open the difference from `old` to `new` in a diff tab, or say they're
    /// the same.
    #[allow(clippy::too_many_arguments)]
    fn compare_show(&mut self, title: String, old_name: &str, new_name: &str, old: &str, new: &str, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        match compare::patch(old_name, new_name, old, new) {
            Some(patch) => {
                if !self.open_patch(title, &patch, path, window, cx) {
                    self.compare_note(tr("Couldn't show the difference."), window, cx);
                }
            }
            None => self.compare_note(tr("No differences: the two are the same."), window, cx),
        }
    }

    fn compare_with_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let Some((Some(path), name, text)) = self.compare_side(ix, cx) else {
            return self.compare_note(tr("Save the file first; there's nothing on disk to reopen."), window, cx);
        };
        let encoding = self.buffers[ix].format.encoding;
        let saved = match std::fs::read(&path) {
            Ok(bytes) => encoding.decode(&bytes),
            Err(err) => return self.compare_note(err.to_string(), window, cx),
        };
        let title = tr("{} (saved ↔ yours)").replacen("{}", &file_name(&path), 1);
        self.compare_show(title, &name, &name, &saved, &text, Some(path), window, cx);
    }

    fn compare_with_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let Some((path, name, text)) = self.compare_side(ix, cx) else { return };
        let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return self.compare_note(tr("The clipboard has no text."), window, cx);
        };
        let title = tr("Clipboard ↔ {}").replacen("{}", &name.rsplit('/').next().unwrap_or(&name), 1);
        self.compare_show(title, "clipboard", &name, &clip, &text, path, window, cx);
    }

    fn compare_with_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let Some(root) = self.root(cx) else {
            return self.compare_note(tr("Open a folder first."), window, cx);
        };
        let current = self.buffers[ix].path.as_deref().map(|p| compare::header_name(p, Some(&root)).replace('\u{a0}', " "));
        let items: Vec<(String, String)> = self
            .files_index
            .iter()
            .filter(|f| Some(f.as_str()) != current.as_deref())
            .take(20_000)
            .map(|f| (f.clone(), f.clone()))
            .collect();
        let id = self.buffers[ix].id;
        let prompt = Prompt { placeholder: tr("Compare with which file?").to_string(), icon: Some(IconName::File), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(rel) = answer else { return };
                let Some(root) = this.root(cx) else { return };
                let other = crate::palette::resolve_file(&root, &this.folder_aliases(cx), &rel);
                let Some(ix) = this.buffers.iter().position(|b| b.id == id) else { return };
                this.compare_two(other, ix, window, cx);
            },
            window,
            cx,
        );
    }

    /// Compare file `other` (old side) with tab `ix` (new side).
    fn compare_two(&mut self, other: PathBuf, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, name, text)) = self.compare_side(ix, cx) else { return };
        let root = self.root(cx);
        let other_text = match self.compare_text_of(&other, cx) {
            Ok(t) => t,
            Err(err) => return self.compare_note(err, window, cx),
        };
        let other_name = compare::header_name(&other, root.as_deref());
        let title = format!("{} ↔ {}", file_name(&other), name.rsplit('/').next().unwrap_or(&name).replace('\u{a0}', " "));
        self.compare_show(title, &other_name, &name, &other_text, &text, path, window, cx);
    }

    /// The explorer's Compare with Selected: `first` was selected for
    /// compare, `second` is the file right-clicked.
    pub(super) fn compare_files(&mut self, first: PathBuf, second: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let texts = self.compare_text_of(&first, cx).and_then(|a| Ok((a, self.compare_text_of(&second, cx)?)));
        let (a, b) = match texts {
            Ok(t) => t,
            Err(err) => return self.compare_note(err, window, cx),
        };
        let title = format!("{} ↔ {}", file_name(&first), file_name(&second));
        let (an, bn) = (compare::header_name(&first, root.as_deref()), compare::header_name(&second, root.as_deref()));
        self.compare_show(title, &an, &bn, &a, &b, Some(second), window, cx);
    }

    // ------------------------------------------------------------ history

    /// Before a save: the file as it is on disk, for local history (None
    /// when history is off or the file is too big to keep).
    pub(super) fn history_before(&self, path: &Path, encoding: crate::textfile::Encoding, cx: &App) -> Option<String> {
        if !Settings::get(cx).local_history {
            return None;
        }
        let size = std::fs::metadata(path).ok()?.len() as usize;
        if size > history::MAX_FILE_SIZE {
            return None;
        }
        Some(encoding.decode(&std::fs::read(path).ok()?))
    }

    /// After a save: keep this version (and what was on disk before, if no
    /// version has it). Done in the background; a failed copy never gets in
    /// the way of saving.
    pub(super) fn history_saved(&self, path: &Path, before: Option<String>, text: &str, cx: &App) {
        if !Settings::get(cx).local_history {
            return;
        }
        // The history writer rejects oversized versions. Preserve a smaller
        // pre-save version when this edit crosses the retention limit.
        if before.is_none() && text.len() > history::MAX_FILE_SIZE { return; }
        history::record_later(history::root(), path.to_path_buf(), before, text.to_string(), "Saved");
    }

    fn history_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let files = history::files(&history::root());
        if files.is_empty() {
            return self.compare_note(tr("No local history yet: QStar keeps a copy of a file each time you save it."), window, cx);
        }
        let items: Vec<(String, String)> = files
            .into_iter()
            .filter(|(p, _)| p.exists())
            .map(|(p, when)| {
                let shown = compare::header_name(&p, root.as_deref()).replace('\u{a0}', " ");
                (format!("{shown}  ·  {}", history::ago(when)), p.to_string_lossy().to_string())
            })
            .collect();
        let prompt = Prompt { placeholder: tr("Select the file to restore from local history").to_string(), icon: Some(IconName::File), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            |this, answer, window, cx| {
                if let Answer::Picked(path) = answer {
                    this.history_versions(PathBuf::from(path), window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// The saved versions of `path`; picking one offers compare or restore.
    fn history_versions(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let entries = history::entries(&history::root(), &path);
        if entries.is_empty() {
            return self.compare_note(tr("No local history yet: QStar keeps a copy of a file each time you save it."), window, cx);
        }
        let items: Vec<(String, String)> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (format!("{}  ·  {}", history::ago(e.timestamp), tr(&e.source)), i.to_string()))
            .collect();
        let prompt = Prompt { placeholder: tr("Versions of {}").replacen("{}", &file_name(&path), 1), icon: Some(IconName::File), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(i) = answer else { return };
                let Some(entry) = i.parse::<usize>().ok().and_then(|i| entries.get(i).cloned()) else { return };
                let actions = vec![
                    (tr("Compare with the File").to_string(), "compare".to_string()),
                    (tr("Restore This Version").to_string(), "restore".to_string()),
                ];
                let prompt = Prompt { placeholder: history::ago(entry.timestamp), icon: Some(IconName::File), ..Default::default() };
                let path = path.clone();
                this.ask_with(
                    prompt,
                    actions,
                    move |this, answer, window, cx| match answer {
                        Answer::Picked(a) if a == "compare" => this.history_compare(&path, &entry, window, cx),
                        Answer::Picked(a) if a == "restore" => this.history_restore(&path, &entry, window, cx),
                        _ => {}
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn history_compare(&mut self, path: &Path, entry: &history::Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = history::read(&history::root(), path, entry) else {
            return self.compare_note(tr("That version is gone."), window, cx);
        };
        let now = match self.compare_text_of(path, cx) {
            Ok(t) => t,
            Err(err) => return self.compare_note(err, window, cx),
        };
        let name = compare::header_name(path, self.root(cx).as_deref());
        let title = tr("{} (from {} ↔ now)").replacen("{}", &file_name(path), 1).replacen("{}", &history::ago(entry.timestamp), 1);
        self.compare_show(title, &name, &name, &old, &now, Some(path.to_path_buf()), window, cx);
    }

    /// Put an old version back: as one edit you can undo, then saved. What
    /// was there is kept in history first.
    pub(super) fn history_restore(&mut self, path: &Path, entry: &history::Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = history::read(&history::root(), path, entry) else {
            return self.compare_note(tr("That version is gone."), window, cx);
        };
        // Through the same queue as saves, so it lands before the restored
        // version (and is skipped if it's already the newest).
        if let Ok(current) = self.compare_text_of(path, cx) {
            history::record_later(history::root(), path.to_path_buf(), None, current, "Before restoring");
        }
        self.open_path(path.to_path_buf(), window, cx);
        let Some(ix) = self.buffers.iter().position(|b| b.path.as_deref() == Some(path)) else { return };
        let Some(editor) = self.buffers[ix].editor().cloned() else { return };
        editor.update(cx, |e, cx| {
            let len = e.value().len();
            let caret = e.cursor().min(old.len());
            e.replace_text_in_ranges(&[(0..len, old.clone())], window, cx);
            e.set_selected_range(caret..caret, cx);
        });
        // Saved once the editor has reported the change (which marks the
        // tab unsaved), so the tab ends up saved.
        let id = self.buffers[ix].id;
        cx.defer_in(window, move |this, window, cx| {
            if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                this.save_buffer(ix, false, window, cx);
            }
        });
        window.push_notification(
            Notification::success(crate::util::keys(tr("Restored the version from {}. Undo (⌘Z) brings back what was there.")).replacen("{}", &history::ago(entry.timestamp), 1)),
            cx,
        );
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().to_string(), |n| n.to_string_lossy().to_string())
}

impl Workspace {
    /// `--selftest-compare`: compare and local history on real files. Writes
    /// `$TMPDIR/qstar-compare-report.txt`.
    pub(super) fn compare_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-compare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("a.txt"), "alpha\nbeta\ngamma\n").unwrap();
        std::fs::write(dir.join("b.txt"), "alpha\nBETA\ngamma\ndelta\n").unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            }
            // The diff tab called `title`: (additions, deletions).
            fn diff_tab(w: &Workspace, cx: &App, title: &str) -> Option<(usize, usize)> {
                w.buffers.iter().find_map(|b| match &b.kind {
                    BufferKind::Diff(state, t) if t == title => {
                        let files = state.read(cx).files();
                        Some((files.iter().map(|f| f.additions()).sum(), files.iter().map(|f| f.deletions()).sum()))
                    }
                    _ => None,
                })
            }
            let diff_tabs = |w: &Workspace| w.buffers.iter().filter(|b| matches!(b.kind, BufferKind::Diff(..))).count();
            let a = dir.join("a.txt");
            let b = dir.join("b.txt");
            let p = a.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(p, window, cx));
            let opened = until(&this, cx, 10, |w, _| w.active_path().as_deref() == Some(a.as_path())).await;
            report.push((opened, "a.txt opens".into()));
            let a_ix = this.update(cx, |w, _| w.active).ok().flatten().unwrap_or(usize::MAX);
            let set_text = |cx: &mut AsyncWindowContext, text: &'static str| {
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(e) = w.buffers.get(a_ix).and_then(|b| b.editor()).cloned() {
                        e.update(cx, |e, cx| {
                            let len = e.value().len();
                            e.replace_text_in_ranges(&[(0..len, text.to_string())], window, cx);
                        });
                    }
                });
            };
            let act = |cx: &mut AsyncWindowContext, action: Box<dyn Action>| {
                let _ = this.update_in(cx, |w, window, cx| {
                    w.activate(a_ix, window, cx);
                    window.dispatch_action(action, cx);
                });
            };

            // Nothing changed yet: no diff tab, just a note.
            act(cx, Box::new(CompareWithSaved));
            smol::Timer::after(Duration::from_millis(300)).await;
            let none = this.update(cx, |w, _| diff_tabs(w)).unwrap_or(9);
            report.push((none == 0, format!("comparing an unchanged file with its saved copy opens no diff ({none} tabs)")));

            // An unsaved edit shows as one line changed and one added.
            set_text(cx, "alpha\nbeta two\ngamma\nnew\n");
            act(cx, Box::new(CompareWithSaved));
            let saved = until(&this, cx, 3, |w, cx| diff_tab(w, cx, "a.txt (saved ↔ yours)") == Some((2, 1))).await;
            let got = this.update(cx, |w, cx| diff_tab(w, cx, "a.txt (saved ↔ yours)")).ok().flatten();
            report.push((saved, format!("⌘K D shows the unsaved changes: 2 lines added, 1 removed ({got:?})")));

            // Clipboard.
            let _ = this.update(cx, |_, cx| cx.write_to_clipboard(ClipboardItem::new_string("alpha\nbeta two\n".into())));
            act(cx, Box::new(CompareWithClipboard));
            let clip = until(&this, cx, 3, |w, cx| diff_tab(w, cx, "Clipboard ↔ a.txt") == Some((2, 0))).await;
            report.push((clip, "⌘K C compares with the clipboard (2 lines more in the file)".into()));

            // Two files from the explorer, through its event.
            let (x, y) = (a.clone(), b.clone());
            let _ = this.update(cx, |w, cx| w.explorer.update(cx, |_, cx| cx.emit(crate::explorer::ExplorerEvent::Compare(y, x))));
            // b.txt ↔ a.txt, with a.txt's unsaved text.
            let two = until(&this, cx, 3, |w, cx| diff_tab(w, cx, "b.txt ↔ a.txt").is_some()).await;
            let got = this.update(cx, |w, cx| diff_tab(w, cx, "b.txt ↔ a.txt")).ok().flatten();
            report.push((two && got == Some((2, 2)), format!("Compare with Selected in the explorer compares the two files, unsaved text included ({got:?})")));

            // Local history: each save keeps a version.
            let _ = this.update_in(cx, |w, window, cx| w.save_buffer(a_ix, false, window, cx));
            set_text(cx, "third version\n");
            let _ = this.update_in(cx, |w, window, cx| w.save_buffer(a_ix, false, window, cx));
            let root = history::root();
            let kept = until(&this, cx, 5, |_, _| history::entries(&root, &a).len() == 3).await;
            let list = history::entries(&root, &a);
            let texts: Vec<String> = list.iter().filter_map(|e| history::read(&root, &a, e)).collect();
            report.push((
                kept && texts == ["third version\n", "alpha\nbeta two\ngamma\nnew\n", "alpha\nbeta\ngamma\n"],
                format!("two quick saves keep both versions and the file as it was before, newest first ({texts:?})"),
            ));
            let found = history::files(&root).iter().any(|(p, _)| *p == a);
            report.push((found, "Find Entry to Restore lists the file".into()));

            // Compare with an old version, then restore it.
            if let Some(older) = list.get(1).cloned() {
                let (p, e) = (a.clone(), older.clone());
                let _ = this.update_in(cx, |w, window, cx| w.history_compare(&p, &e, window, cx));
                let shown = until(&this, cx, 3, |w, _| w.buffers.iter().any(|b| matches!(&b.kind, BufferKind::Diff(_, t) if t.starts_with("a.txt (from ")))).await;
                report.push((shown, "comparing with a saved version opens a diff".into()));
                let (p, e) = (a.clone(), older);
                let _ = this.update_in(cx, |w, window, cx| w.history_restore(&p, &e, window, cx));
                smol::Timer::after(Duration::from_millis(400)).await;
                let disk = std::fs::read_to_string(&a).unwrap_or_default();
                let (shown, dirty) = this
                    .update(cx, |w, cx| w.buffers.get(a_ix).map(|b| (b.editor().map(|e| e.read(cx).value().to_string()).unwrap_or_default(), b.dirty)))
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let want = "alpha\nbeta two\ngamma\nnew\n";
                report.push((disk == want && shown == want && !dirty, format!("Restore puts the version back in the editor and on disk ({disk:?})")));
                let undo = this
                    .update_in(cx, |w, window, cx| {
                        w.activate(a_ix, window, cx);
                        w.buffers.get(a_ix).and_then(|b| b.editor()).cloned().map(|e| {
                            e.update(cx, |e, cx| {
                                e.focus(window, cx);
                            });
                            e
                        })
                    })
                    .ok()
                    .flatten();
                smol::Timer::after(Duration::from_millis(150)).await;
                if let Ok(k) = Keystroke::parse(crate::util::intern(&crate::util::shortcut_in("cmd-z"))) {
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
                smol::Timer::after(Duration::from_millis(150)).await;
                let back = undo.and_then(|e| this.update(cx, |_, cx| e.read(cx).value().to_string()).ok()).unwrap_or_default();
                report.push((back == "third version\n", format!("undo brings back what was there before the restore ({back:?})")));
                let kept: Vec<String> = history::entries(&root, &a).iter().filter_map(|e| history::read(&root, &a, e)).collect();
                report.push((kept.first().map(String::as_str) == Some(want) && kept.iter().any(|t| t == "third version\n"), format!("the restored version is the newest, and what was there before is still kept ({kept:?})")));
            }

            // Turned off, saving keeps nothing.
            let before = history::entries(&root, &a).len();
            let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.local_history = false));
            set_text(cx, "not kept\n");
            let _ = this.update_in(cx, |w, window, cx| w.save_buffer(a_ix, false, window, cx));
            smol::Timer::after(Duration::from_millis(400)).await;
            let after = history::entries(&root, &a).len();
            let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.local_history = true));
            report.push((before == after, format!("with local history off, a save keeps nothing ({before} → {after})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-compare-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            // Only this test's files: never anyone's real history.
            history::forget(&history::root(), &a);
            history::forget(&history::root(), &b);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
