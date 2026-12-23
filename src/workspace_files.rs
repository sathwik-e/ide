//! A text tab's language, encoding and line endings: the status bar items
//! and the palette commands that change them.

use gpui_kit::{
    assets::IconName,
    component::{WindowExt as _, notification::Notification},
    *,
};

use super::{BufferKind, Workspace, prompt_glue::Answer};
use crate::{
    i18n::tr,
    palette::Prompt,
    textfile::{Encoding, Eol},
};

actions!(file_format, [ChangeLanguageMode, ChangeEncoding, ReopenWithEncoding, SaveWithEncoding, ChangeEol]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Change Language Mode", Some("cmd-k m"), Box::new(ChangeLanguageMode)),
        ("Change File Encoding", None, Box::new(ChangeEncoding)),
        ("File: Reopen with Encoding…", None, Box::new(ReopenWithEncoding)),
        ("File: Save with Encoding…", None, Box::new(SaveWithEncoding)),
        ("Change End of Line Sequence", None, Box::new(ChangeEol)),
    ]
}

/// Every language the editor can color, by id, plus plain text.
pub fn languages() -> Vec<String> {
    let mut all: Vec<String> = gpui_kit::component::highlighter::LanguageRegistry::singleton()
        .languages()
        .into_iter()
        .map(|l| l.to_string())
        .collect();
    all.push("text".into());
    all.sort_by_key(|l| crate::icons::language_label(l).to_lowercase());
    all.dedup();
    all
}

impl Workspace {
    pub(super) fn files_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &ChangeLanguageMode, window, cx| this.pick_language(window, cx)))
            .on_action(cx.listener(|this, _: &ChangeEncoding, window, cx| this.pick_encoding_action(window, cx)))
            .on_action(cx.listener(|this, _: &ReopenWithEncoding, window, cx| this.pick_encoding(false, window, cx)))
            .on_action(cx.listener(|this, _: &SaveWithEncoding, window, cx| this.pick_encoding(true, window, cx)))
            .on_action(cx.listener(|this, _: &ChangeEol, window, cx| this.pick_eol(window, cx)))
    }

    /// The active tab, if it's a text file in the editor.
    pub(super) fn text_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        let ix = self.active.filter(|ix| matches!(self.buffers[*ix].kind, BufferKind::Text(_)));
        if ix.is_none() {
            window.push_notification(Notification::info(tr("Open a text file first.")), cx);
        }
        ix
    }

    fn pick_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let current = self.buffers[ix].language.clone();
        let detected = self.buffers[ix].path.as_deref().map(|p| self.language_of(p));
        let items: Vec<(String, String)> = languages()
            .into_iter()
            .map(|l| {
                let mut label = crate::icons::language_label(&l);
                if l == current {
                    label = format!("{label}  ·  {}", tr("current"));
                } else if detected.as_deref() == Some(l.as_str()) {
                    label = format!("{label}  ·  {}", tr("detected from the file name"));
                }
                (label, l)
            })
            .collect();
        let prompt = Prompt { placeholder: tr("Select a language for this file").to_string(), icon: Some(IconName::Code), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(language) = answer else { return };
                this.set_language(ix, &language, window, cx);
            },
            window,
            cx,
        );
    }

    /// Color the tab as `language` and give it that language's server.
    pub(super) fn set_language(&mut self, ix: usize, language: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.get_mut(ix) else { return };
        if b.language == language {
            return;
        }
        b.language = language.to_string();
        if let Some(doc) = b.doc.take() {
            doc.close();
        }
        let id = b.id;
        if let Some(editor) = b.editor().cloned() {
            let language = language.to_string();
            editor.update(cx, |e, cx| e.set_highlighter(language, cx));
        }
        self.attach_lsp(id, window, cx);
        self.refresh_crumbs(cx);
        cx.notify();
    }

    fn pick_encoding_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let label = self.buffers[ix].format.encoding.label();
        let items = vec![
            (tr("Reopen with Encoding").to_string(), "reopen".to_string()),
            (tr("Save with Encoding").to_string(), "save".to_string()),
        ];
        let prompt = Prompt { placeholder: tr("This file is {}. Reopen or save it with another encoding?").replacen("{}", &label, 1), icon: Some(IconName::File), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(what) = answer else { return };
                this.pick_encoding(what == "save", window, cx);
            },
            window,
            cx,
        );
    }

    fn pick_encoding(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let current = self.buffers[ix].format.encoding;
        let items: Vec<(String, String)> = crate::textfile::choices()
            .into_iter()
            .enumerate()
            .map(|(n, (label, e))| (if e == current { format!("{}  ·  {}", tr(label), tr("current")) } else { tr(label).to_string() }, n.to_string()))
            .collect();
        let placeholder = if save { tr("Save with Encoding") } else { tr("Reopen with Encoding") }.to_string();
        let prompt = Prompt { placeholder, icon: Some(IconName::File), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(n) = answer else { return };
                let Some((_, encoding)) = n.parse::<usize>().ok().and_then(|n| crate::textfile::choices().into_iter().nth(n)) else { return };
                if save {
                    this.save_with_encoding(ix, encoding, window, cx);
                } else {
                    this.reopen_with_encoding(ix, encoding, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Read the file's bytes again as `encoding`.
    pub(super) fn reopen_with_encoding(&mut self, ix: usize, encoding: Encoding, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.get(ix) else { return };
        let Some(path) = b.path.clone() else {
            window.push_notification(Notification::info(tr("Save the file first; there's nothing on disk to reopen.")), cx);
            return;
        };
        if b.dirty {
            window.push_notification(Notification::warning(tr("Save or undo your changes first: reopening reads the file from disk again.")).title(tr("Reopen with Encoding")), cx);
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                window.push_notification(Notification::error(format!("{}: {err}", path.display())), cx);
                return;
            }
        };
        let text = encoding.decode(&bytes);
        let id = b.id;
        self.buffers[ix].format.encoding = encoding;
        self.ext_replace_text(id, text, window, cx);
        if let Some(b) = self.buffers.iter_mut().find(|b| b.id == id) {
            b.dirty = false;
        }
        cx.notify();
    }

    /// Write the file in `encoding` from now on, if it can hold the text.
    pub(super) fn save_with_encoding(&mut self, ix: usize, encoding: Encoding, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.get(ix) else { return };
        let Some(editor) = b.editor().cloned() else { return };
        let text = editor.read(cx).value().to_string();
        if let Err(ch) = encoding.encode(&text) {
            window.push_notification(
                Notification::warning(tr("\u{201c}{}\u{201d} can't be stored in {}. Choose an encoding that has it, like UTF-8.").replacen("{}", &ch.to_string(), 1).replacen("{}", &encoding.label(), 1))
                    .title(tr("Save with Encoding")),
                cx,
            );
            return;
        }
        self.buffers[ix].format.encoding = encoding;
        if self.buffers[ix].path.is_some() {
            self.save_buffer(ix, false, window, cx);
        } else {
            self.buffers[ix].dirty = true;
        }
        cx.notify();
    }

    fn pick_eol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.text_tab(window, cx) else { return };
        let current = self.buffers[ix].format.eol;
        let items: Vec<(String, String)> = [(Eol::Lf, "LF (macOS, Linux)"), (Eol::Crlf, "CRLF (Windows)")]
            .into_iter()
            .map(|(e, label)| (if e == current { format!("{}  ·  {}", tr(label), tr("current")) } else { tr(label).to_string() }, e.label().to_string()))
            .collect();
        let prompt = Prompt { placeholder: tr("Select the line endings for this file").to_string(), icon: Some(IconName::File), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, _, cx| {
                let Answer::Picked(label) = answer else { return };
                let eol = if label == "CRLF" { Eol::Crlf } else { Eol::Lf };
                this.set_eol(ix, eol, cx);
            },
            window,
            cx,
        );
    }

    /// Use `eol` for the whole file; it changes on disk at the next save.
    pub(super) fn set_eol(&mut self, ix: usize, eol: Eol, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.get_mut(ix) else { return };
        if b.format.eol == eol {
            return;
        }
        b.format.eol = eol;
        b.dirty = true;
        cx.notify();
    }
}

impl Workspace {
    /// `--selftest-files`: writes `$TMPDIR/qstar-files-report.txt`.
    pub(super) fn files_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        // café in Windows 1252, CRLF lines, UTF-16 LE with a BOM, Shift JIS 日本.
        std::fs::write(dir.join("latin1.txt"), [b'c', b'a', b'f', 0xE9, b'\n']).unwrap();
        std::fs::write(dir.join("crlf.txt"), b"one\r\ntwo\r\n").unwrap();
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("h\u{e9}llo\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(dir.join("wide.txt"), &utf16).unwrap();
        std::fs::write(dir.join("sjis.txt"), [0x93, 0xFA, 0x96, 0x7B]).unwrap();
        std::fs::write(dir.join("script"), b"print('hi')\n").unwrap();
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
            let open = async |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: std::path::PathBuf| -> Option<usize> {
                let p = path.clone();
                let _ = this.update_in(cx, |w, window, cx| w.open_path(p, window, cx));
                until(this, cx, 10, |w, _| w.active_path().as_deref() == Some(path.as_path())).await;
                this.update(cx, |w, _| w.active).ok().flatten()
            };
            let text = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
            // Type at the end of the first line, then save.
            let type_and_save = |cx: &mut AsyncWindowContext, ix: usize, typed: &'static str| {
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(e) = w.active_editor() {
                        e.update(cx, |e, cx| {
                            let end = e.value().find(['\r', '\n']).unwrap_or(e.value().len());
                            e.set_selected_range(end..end, cx);
                            e.insert(typed, window, cx);
                        });
                    }
                    w.save_buffer(ix, false, window, cx);
                });
            };
            let read = |name: &str| std::fs::read(dir.join(name)).unwrap_or_default();

            // Latin-1: read as the letters it holds, saved back as Latin-1.
            let ix = open(&this, cx, dir.join("latin1.txt")).await.unwrap_or(usize::MAX);
            let (shown, label) = this.update(cx, |w, cx| (text(w, cx), w.buffers.get(ix).map(|b| b.format.encoding.label()))).unwrap_or_default();
            report.push((shown == "caf\u{e9}\n" && label.as_deref() == Some("Western (Windows 1252)"), format!("a Latin-1 file shows its letters and says so ({shown:?}, {label:?})")));
            type_and_save(cx, ix, "!");
            smol::Timer::after(Duration::from_millis(300)).await;
            let bytes = read("latin1.txt");
            report.push((bytes == [b'c', b'a', b'f', 0xE9, b'!', b'\n'], format!("an edit saves it back in Latin-1, é still one byte ({bytes:?})")));

            // Refused: a character Windows 1252 doesn't have.
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.insert("\u{2603}", window, cx));
                }
                w.save_buffer(ix, false, window, cx);
            });
            smol::Timer::after(Duration::from_millis(300)).await;
            let (dirty, bytes) = (this.update(cx, |w, _| w.buffers.get(ix).is_some_and(|b| b.dirty)).unwrap_or(false), read("latin1.txt"));
            report.push((dirty && bytes == [b'c', b'a', b'f', 0xE9, b'!', b'\n'], format!("a character Latin-1 can't hold isn't saved as junk (still unsaved: {dirty})")));
            // Save with Encoding UTF-8 stores it.
            let _ = this.update_in(cx, |w, window, cx| w.save_with_encoding(ix, Encoding::Utf8, window, cx));
            smol::Timer::after(Duration::from_millis(300)).await;
            let saved = String::from_utf8(read("latin1.txt")).unwrap_or_default();
            report.push((saved.contains('\u{2603}') && saved.contains('\u{e9}'), format!("Save with Encoding UTF-8 writes it all ({saved:?})")));

            // CRLF: a new line typed (the editor inserts \n) is saved as CRLF.
            let ix = open(&this, cx, dir.join("crlf.txt")).await.unwrap_or(usize::MAX);
            let eol = this.update(cx, |w, _| w.buffers.get(ix).map(|b| b.format.eol.label())).ok().flatten();
            report.push((eol == Some("CRLF"), format!("a Windows file is seen as CRLF ({eol:?})")));
            type_and_save(cx, ix, "\nadded");
            smol::Timer::after(Duration::from_millis(300)).await;
            let bytes = String::from_utf8(read("crlf.txt")).unwrap_or_default();
            report.push((bytes == "one\r\nadded\r\ntwo\r\n", format!("a line typed in it is saved with CRLF too ({bytes:?})")));
            // Switch to LF.
            let _ = this.update_in(cx, |w, window, cx| {
                w.set_eol(ix, Eol::Lf, cx);
                w.save_buffer(ix, false, window, cx);
            });
            smol::Timer::after(Duration::from_millis(300)).await;
            let bytes = String::from_utf8(read("crlf.txt")).unwrap_or_default();
            report.push((bytes == "one\nadded\ntwo\n", format!("Change End of Line Sequence to LF rewrites every line ({bytes:?})")));

            // UTF-16 keeps its encoding and BOM.
            let ix = open(&this, cx, dir.join("wide.txt")).await.unwrap_or(usize::MAX);
            type_and_save(cx, ix, "!");
            smol::Timer::after(Duration::from_millis(300)).await;
            let want: Vec<u8> = [0xFF, 0xFE].into_iter().chain("h\u{e9}llo!\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
            report.push((read("wide.txt") == want, "a UTF-16 file is saved as UTF-16 with its BOM and CRLF".into()));

            // Shift JIS: read wrongly at first, then reopened right.
            let ix = open(&this, cx, dir.join("sjis.txt")).await.unwrap_or(usize::MAX);
            let _ = this.update_in(cx, |w, window, cx| w.reopen_with_encoding(ix, Encoding::Legacy(encoding_rs::SHIFT_JIS), window, cx));
            let reopened = until(&this, cx, 3, |w, cx| text(w, cx) == "\u{65e5}\u{672c}").await;
            report.push((reopened, format!("Reopen with Encoding Shift JIS shows 日本 ({:?})", this.update(cx, |w, cx| text(w, cx)).unwrap_or_default())));

            // Change Language Mode.
            let ix = open(&this, cx, dir.join("script")).await.unwrap_or(usize::MAX);
            let before = this.update(cx, |w, _| w.buffers.get(ix).map(|b| b.language.clone())).ok().flatten();
            let _ = this.update_in(cx, |w, window, cx| w.set_language(ix, "python", window, cx));
            let after = this
                .update(cx, |w, cx| w.buffers.get(ix).map(|b| (b.language.clone(), b.editor().map(|e| e.read(cx).language_name().to_string()))))
                .ok()
                .flatten();
            report.push((after == Some(("python".into(), Some("python".into()))), format!("Change Language Mode colors a file as Python ({before:?} → {after:?})")));
            let listed = languages();
            report.push((listed.len() > 20 && listed.iter().any(|l| l == "rust") && listed.iter().any(|l| l == "text"), format!("the language list has every language ({})", listed.len())));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-files-report.txt"), out);
            // Leave nothing unsaved behind, so Quit doesn't stop to ask.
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
