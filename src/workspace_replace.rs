//! Replace in Files. The search panel asks; this plans (counts every match,
//! not just the listed ones), confirms, then replaces: in open tabs through
//! the editor (one undo per file, left unsaved, like VS Code), and on disk
//! for the rest, in each file's own encoding, with the old version kept in
//! local history.

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::{
    component::{WindowExt as _, button::ButtonVariant, notification::Notification},
    *,
};

use super::{BufferKind, Workspace};
use crate::{find, history, i18n::tr, search::ReplaceRequest, settings::Settings};

actions!(replace, [ReplaceInFiles]);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new(crate::util::shortcut("cmd-shift-h"), ReplaceInFiles, None)]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![("Replace in Files", Some("cmd-shift-h"), Box::new(ReplaceInFiles))]
}

/// What Replace All will touch.
struct Plan {
    /// (file, matches, open tab id).
    files: Vec<(PathBuf, usize, Option<u64>)>,
    total: usize,
}

/// What happened to the files on disk.
#[derive(Default)]
struct DiskResult {
    /// (file, text before, text after).
    written: Vec<(PathBuf, String, String)>,
    replaced: usize,
    /// Files left alone, and why.
    skipped: Vec<String>,
}

impl Workspace {
    pub(super) fn replace_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &ReplaceInFiles, window, cx| {
            this.sidebar_visible = true;
            this.sidebar_mode = super::SidebarMode::Search;
            this.search.update(cx, |s, cx| s.focus_replace(window, cx));
            cx.notify();
        }))
    }

    /// The open text tabs' text by path (unsaved edits included).
    fn replace_open_texts(&self, cx: &App) -> HashMap<PathBuf, (u64, String)> {
        self.buffers
            .iter()
            .filter_map(|b| Some((b.path.clone()?, (b.id, b.editor()?.read(cx).value().to_string()))))
            .collect()
    }

    pub(super) fn replace_in_files(&mut self, request: ReplaceRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let re = match find::matcher(&request.pattern, &request.options) {
            Ok(re) => re,
            Err(err) => return window.push_notification(Notification::warning(err), cx),
        };
        let (include, exclude) = match find::Globs::parse(&request.include).and_then(|i| Ok((i, find::Globs::parse(&request.exclude)?))) {
            Ok(f) => f,
            Err(err) => return window.push_notification(Notification::warning(err), cx),
        };
        let extra = self.extra_folders(cx);
        let open = self.replace_open_texts(cx);
        // Count everything first, in the background.
        let task = cx.background_spawn(async move {
            let mut plan = Plan { files: Vec::new(), total: 0 };
            for (path, _) in find::files(&root, &extra, &include, &exclude) {
                let (n, id) = match open.get(&path) {
                    Some((id, text)) => (find::replacements(text, &re, "", false).len(), Some(*id)),
                    None => match find::read_text(&path) {
                        Some((text, _)) => (find::replacements(&text, &re, "", false).len(), None),
                        None => continue,
                    },
                };
                if n > 0 {
                    plan.total += n;
                    plan.files.push((path, n, id));
                }
            }
            plan
        });
        cx.spawn_in(window, async move |this, cx| {
            let plan = task.await;
            let _ = this.update_in(cx, |this, window, cx| this.replace_confirm(request, plan, window, cx));
        })
        .detach();
    }

    fn replace_confirm(&mut self, request: ReplaceRequest, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        if plan.total == 0 {
            return window.push_notification(Notification::info(tr("No matches to replace.")), cx);
        }
        let title = match (plan.total, plan.files.len()) {
            (1, _) => tr("Replace 1 match with \u{201c}{}\u{201d}?").replacen("{}", &request.replacement, 1),
            (n, 1) => tr("Replace {} matches in 1 file with \u{201c}{}\u{201d}?").replacen("{}", &n.to_string(), 1).replacen("{}", &request.replacement, 1),
            (n, files) => tr("Replace {} matches in {} files with \u{201c}{}\u{201d}?")
                .replacen("{}", &n.to_string(), 1)
                .replacen("{}", &files.to_string(), 1)
                .replacen("{}", &request.replacement, 1),
        };
        let open = plan.files.iter().filter(|f| f.2.is_some()).count();
        let mut description = String::new();
        if open > 0 {
            description.push_str(&crate::util::keys(tr("Open files change in the editor and stay unsaved (⌘Z undoes it).")).to_string());
            description.push(' ');
        }
        if open < plan.files.len() {
            let history = Settings::get(cx).local_history;
            description.push_str(match (open > 0, history) {
                (true, true) => tr("The others are saved now; their old versions stay in local history."),
                (true, false) => tr("The others are saved now."),
                (false, true) => tr("The files are saved now; their old versions stay in local history."),
                (false, false) => tr("The files are saved now."),
            });
        }
        let workspace = cx.entity();
        let plan = std::rc::Rc::new(plan);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (workspace, request, plan) = (workspace.clone(), request.clone(), plan.clone());
            dialog
                .title(title.clone())
                .description(description.clone())
                .confirm()
                .ok_text(tr("Replace All"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let files: Vec<(PathBuf, Option<u64>)> = plan.files.iter().map(|(p, _, id)| (p.clone(), *id)).collect();
                    workspace.update(cx, |w, cx| w.replace_apply(request.clone(), files, window, cx));
                    true
                })
        });
    }

    /// Replace in `files`, matching again (they may have changed since the
    /// count).
    fn replace_apply(&mut self, request: ReplaceRequest, files: Vec<(PathBuf, Option<u64>)>, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(re) = find::matcher(&request.pattern, &request.options) else { return };
        let regex_mode = request.options.regex;
        let mut replaced = 0;
        let mut on_disk = Vec::new();
        for (path, id) in files {
            // A tab still open: through its editor.
            let editor = id.and_then(|id| self.buffers.iter().find(|b| b.id == id)).and_then(|b| b.editor().cloned());
            match editor {
                Some(editor) => {
                    editor.update(cx, |e, cx| {
                        let text = e.value().to_string();
                        let edits = find::replacements(&text, &re, &request.replacement, regex_mode);
                        if !edits.is_empty() {
                            replaced += edits.len();
                            let caret = crate::editing::shift_offset(e.cursor(), &edits);
                            e.replace_text_in_ranges(&edits, window, cx);
                            let caret = caret.min(e.value().len());
                            e.set_selected_range(caret..caret, cx);
                        }
                    });
                }
                None => on_disk.push(path),
            }
        }
        let replacement = request.replacement.clone();
        let task = cx.background_spawn(async move {
            let mut result = DiskResult::default();
            for path in on_disk {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let Some((text, encoding)) = find::read_text(&path) else { continue };
                let edits = find::replacements(&text, &re, &replacement, regex_mode);
                if edits.is_empty() {
                    continue;
                }
                let new = find::apply(&text, &edits);
                let bytes = match encoding.encode(&new) {
                    Ok(b) => b,
                    Err(ch) => {
                        result.skipped.push(tr("{}: \u{201c}{}\u{201d} can't be stored in {}").replacen("{}", &name, 1).replacen("{}", &ch.to_string(), 1).replacen("{}", &encoding.label(), 1));
                        continue;
                    }
                };
                match std::fs::write(&path, bytes) {
                    Ok(()) => {
                        result.replaced += edits.len();
                        result.written.push((path, text, new));
                    }
                    Err(err) => result.skipped.push(format!("{name}: {err}")),
                }
            }
            result
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let history_on = Settings::get(cx).local_history;
                let files = result.written.len();
                for (path, before, after) in result.written {
                    if history_on {
                        history::record_later(history::root(), path.clone(), Some(before), after, "Replace in Files");
                    }
                    // What a save tells everyone else.
                    this.remote_on_saved(&path, cx);
                    this.collab_on_saved(&path);
                    // A sleeping tab of this file reads it again when shown.
                    if let Some(b) = this.buffers.iter_mut().find(|b| b.path.as_ref() == Some(&path)) {
                        if matches!(b.kind, BufferKind::Sleeping(_)) {
                            b.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                        }
                    }
                }
                this.git.update(cx, |g, cx| g.refresh(cx));
                let total = replaced + result.replaced;
                let _ = files;
                let message = if total == 1 { tr("Replaced 1 match.").to_string() } else { tr("Replaced {} matches.").replacen("{}", &total.to_string(), 1) };
                if result.skipped.is_empty() {
                    window.push_notification(Notification::success(message), cx);
                } else {
                    window.push_notification(
                        Notification::warning(format!("{message}\n{}\n{}", tr("Not changed:"), result.skipped.join("\n"))).title(tr("Replace in Files")),
                        cx,
                    );
                }
                this.search.update(cx, |s, cx| s.run(cx));
                cx.notify();
            });
        })
        .detach();
    }
}

impl Workspace {
    /// `--selftest-replace`: Replace in Files on real files, through the
    /// search panel and the confirm dialog. Writes
    /// `$TMPDIR/qstar-replace-report.txt`.
    pub(super) fn replace_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();
        write("latin1.txt", b"caf\xe9 foo\n");
        write("crlf.txt", b"foo one\r\nfoo two\r\n");
        write("open.txt", b"foo base\n");
        write("big.txt", "foo ".repeat(2500).as_bytes());
        write(".gitignore", b"ignored.txt\n");
        write("ignored.txt", b"foo stays\n");
        let _ = std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &mut Window, &mut App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update_in(cx, |w, window, cx| f(w, window, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            }
            let read = |name: &str| std::fs::read(dir.join(name)).unwrap_or_default();
            let open = dir.join("open.txt");
            let p = open.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(p, window, cx));
            until(&this, cx, 10, |w, _, _| w.active_path().as_deref() == Some(open.as_path())).await;
            let open_ix = this.update(cx, |w, _| w.active).ok().flatten().unwrap_or(usize::MAX);
            let editor = this.update(cx, |w, _| w.buffers.get(open_ix).and_then(|b| b.editor().cloned())).ok().flatten();
            // An unsaved line in the open tab.
            if let Some(e) = &editor {
                let e = e.clone();
                let _ = this.update_in(cx, |_, window, cx| e.update(cx, |e, cx| {
                    let len = e.value().len();
                    e.replace_text_in_ranges(&[(len..len, "foo unsaved\n".into())], window, cx);
                }));
            }
            let text_of = |cx: &mut AsyncWindowContext| editor.as_ref().and_then(|e| this.update(cx, |_, cx| e.read(cx).value().to_string()).ok()).unwrap_or_default();

            // Search shows matches; ⇧⌘H opens the replace field.
            let _ = this.update_in(cx, |w, window, cx| {
                window.dispatch_action(Box::new(ReplaceInFiles), cx);
                let q = w.search.read(cx).input();
                q.update(cx, |s, cx| s.set_value("foo", window, cx));
                let r = w.search.read(cx).replace_input();
                r.update(cx, |s, cx| s.set_value("bar$1", window, cx));
                w.search.update(cx, |s, cx| s.run(cx));
            });
            let listed = until(&this, cx, 10, |w, _, cx| !w.search.read(cx).is_searching() && w.search.read(cx).total() > 0).await;
            let (total, files) = this.update(cx, |w, cx| (w.search.read(cx).total(), w.search.read(cx).result_files())).unwrap_or_default();
            report.push((listed && total == 2000 && !files.iter().any(|f| f == "ignored.txt"), format!("search lists up to 2000 matches and skips the ignored file ({total}, {files:?})")));

            // Replace All asks first, with the full count.
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(request) = w.search.read(cx).request(cx) {
                    w.replace_in_files(request, window, cx);
                }
            });
            let asked = until(&this, cx, 10, |_, window, cx| window.has_active_dialog(cx)).await;
            report.push((asked, "Replace All asks before changing anything".into()));
            let untouched = read("crlf.txt") == b"foo one\r\nfoo two\r\n";
            report.push((untouched, "nothing changes while it asks".into()));
            smol::Timer::after(Duration::from_millis(200)).await;
            if let Ok(k) = Keystroke::parse("enter") {
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            }
            let done = until(&this, cx, 10, |_, _, _| std::fs::read(dir.join("crlf.txt")).unwrap_or_default() != b"foo one\r\nfoo two\r\n").await;
            report.push((done, "Enter confirms".into()));
            smol::Timer::after(Duration::from_millis(300)).await;

            let latin1 = read("latin1.txt");
            report.push((latin1 == b"caf\xe9 bar$1\n", format!("a Latin-1 file keeps é as one byte ({latin1:?})")));
            let crlf = String::from_utf8(read("crlf.txt")).unwrap_or_default();
            report.push((crlf == "bar$1 one\r\nbar$1 two\r\n", format!("a CRLF file keeps CRLF, and $1 is written as typed ({crlf:?})")));
            let big = String::from_utf8(read("big.txt")).unwrap_or_default();
            report.push((!big.contains("foo") && big.matches("bar$1").count() == 2500, format!("all 2500 matches in one file are replaced, not just the 2000 listed ({})", big.matches("bar$1").count())));
            report.push((read("ignored.txt") == b"foo stays\n", "the ignored file isn't touched".into()));
            let shown = text_of(cx);
            let dirty = this.update(cx, |w, _| w.buffers.get(open_ix).is_some_and(|b| b.dirty)).unwrap_or(false);
            report.push((shown == "bar$1 base\nbar$1 unsaved\n" && dirty && read("open.txt") == b"foo base\n", format!("the open tab changes, unsaved line included, and stays unsaved; its file on disk doesn't ({shown:?}, unsaved {dirty})")));
            let _ = this.update_in(cx, |w, window, cx| {
                w.activate(open_ix, window, cx);
            });
            smol::Timer::after(Duration::from_millis(200)).await;
            if let Ok(k) = Keystroke::parse(crate::util::intern(&crate::util::shortcut_in("cmd-z"))) {
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            }
            smol::Timer::after(Duration::from_millis(200)).await;
            let undone = text_of(cx);
            report.push((undone == "foo base\nfoo unsaved\n", format!("one ⌘Z undoes it in the tab ({undone:?})")));
            let root = history::root();
            let kept = until(&this, cx, 5, |_, _, _| history::entries(&root, &dir.join("crlf.txt")).len() == 2).await;
            let versions: Vec<String> = history::entries(&root, &dir.join("crlf.txt")).iter().filter_map(|e| history::read(&root, &dir.join("crlf.txt"), e)).collect();
            report.push((kept && versions.last().map(String::as_str) == Some("foo one\r\nfoo two\r\n"), format!("local history keeps the file from before the replace ({versions:?})")));

            // A replacement Latin-1 can't hold: that file is left as it is
            // and named; the others still change.
            let _ = this.update_in(cx, |w, window, cx| {
                w.search.update(cx, |s, cx| s.set_filters("latin1.txt, crlf.txt", "", window, cx));
                let q = w.search.read(cx).input();
                q.update(cx, |s, cx| s.set_value("bar$1", window, cx));
            });
            let request = this
                .update(cx, |w, cx| w.search.read(cx).request(cx))
                .ok()
                .flatten()
                .map(|mut r| {
                    r.replacement = "\u{2603}".into();
                    r
                });
            if let Some(request) = request {
                let files = vec![(dir.join("latin1.txt"), None), (dir.join("crlf.txt"), None)];
                let _ = this.update_in(cx, |w, window, cx| w.replace_apply(request, files, window, cx));
            }
            let snow = until(&this, cx, 5, |_, _, _| String::from_utf8(std::fs::read(dir.join("crlf.txt")).unwrap_or_default()).unwrap_or_default().contains('\u{2603}')).await;
            report.push((snow && read("latin1.txt") == b"caf\xe9 bar$1\n", "a file whose encoding can't hold the replacement is left alone; the rest change".into()));

            // Regex mode: groups.
            write_regex_case(&dir);
            let _ = this.update_in(cx, |w, window, cx| {
                w.search.update(cx, |s, cx| {
                    s.set_filters("regex.txt", "", window, cx);
                    s.set_options(find::Options { regex: true, match_case: true, whole_word: false }, cx);
                });
            });
            let request = crate::search::ReplaceRequest {
                pattern: r"(\w+)@(\w+)".into(),
                options: find::Options { regex: true, match_case: true, whole_word: false },
                replacement: "$2:$1".into(),
                include: "regex.txt".into(),
                exclude: String::new(),
            };
            let _ = this.update_in(cx, |w, window, cx| w.replace_apply(request, vec![(dir.join("regex.txt"), None)], window, cx));
            let regex_ok = until(&this, cx, 5, |_, _, _| std::fs::read_to_string(dir.join("regex.txt")).unwrap_or_default() == "home:me work:you\n").await;
            report.push((regex_ok, "in regex mode $2:$1 brings in the groups".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-replace-report.txt"), out);
            for name in ["latin1.txt", "crlf.txt", "open.txt", "big.txt", "regex.txt"] {
                history::forget(&history::root(), &dir.join(name));
            }
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}

fn write_regex_case(dir: &std::path::Path) {
    let _ = std::fs::write(dir.join("regex.txt"), "me@home you@work\n");
}
