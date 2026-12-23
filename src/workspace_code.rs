//! Code intelligence on top of the language server: Find All References
//! (⇧F12), Rename Symbol (F2) and quick fixes (⌘. / Ctrl+.), plus applying
//! the multi-file edits those produce.

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{WindowExt as _, input::EditorState, notification::Notification};
use gpui_kit::*;
use lsp_types::{Location, WorkspaceEdit};
use serde_json::json;

use super::{LspEntry, Workspace, prompt_glue::Answer};
use crate::{editing, lsp, palette::Prompt};

actions!(code, [FindReferences, RenameSymbol, ShowSignatureHelp]);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("shift-f12", FindReferences, Some(super::EDITOR_CTX)),
        KeyBinding::new("f2", RenameSymbol, Some(super::EDITOR_CTX)),
        KeyBinding::new("ctrl-shift-space", ShowSignatureHelp, Some(super::EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-shift-space"), ShowSignatureHelp, Some(super::EDITOR_CTX)),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Go to Definition", Some("f12"), Box::new(gpui_kit::component::input::GoToDefinition)),
        ("Find All References", Some("shift-f12"), Box::new(FindReferences)),
        ("Rename Symbol", Some("f2"), Box::new(RenameSymbol)),
        ("Quick Fix…", Some("cmd-."), Box::new(gpui_kit::component::input::ToggleCodeActions)),
        ("Show Parameter Hints", Some("cmd-shift-space"), Box::new(ShowSignatureHelp)),
    ]
}

/// Identity for code-intelligence notifications, so a new one replaces the last.
struct CodeNotice;

/// The identifier around byte `offset` (letters, digits, `_` and `$`).
pub(super) fn word_at(text: &str, offset: usize) -> Option<std::ops::Range<usize>> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = text[offset..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| offset + i);
    (start < end).then_some(start..end)
}

/// What `textDocument/prepareRename` says about the spot: the range to
/// rename and its current text, or why it can't be renamed.
fn prepared_name(text: &str, value: &serde_json::Value) -> Option<String> {
    let range = value.get("range").unwrap_or(value);
    if let Some(placeholder) = value.get("placeholder").and_then(|p| p.as_str()) {
        return Some(placeholder.to_string());
    }
    let range: lsp_types::Range = serde_json::from_value(range.clone()).ok()?;
    let a = lsp::to_offset(text, range.start);
    let b = lsp::to_offset(text, range.end);
    (a < b).then(|| text[a..b].to_string())
}

/// One line of a reference list: where, then the code on that line.
fn reference_label(rel: &str, line: u32, code: &str) -> String {
    let code = code.trim();
    let code: String = if code.chars().count() > 90 { code.chars().take(90).chain(['…']).collect() } else { code.to_string() };
    format!("{rel}:{}    {code}", line + 1)
}

impl Workspace {
    pub(super) fn code_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &FindReferences, window, cx| this.find_references(window, cx)))
            .on_action(cx.listener(|this, _: &RenameSymbol, window, cx| this.rename_symbol(window, cx)))
            .on_action(cx.listener(|this, _: &ShowSignatureHelp, window, cx| {
                if let Some(id) = this.active.and_then(|ix| this.buffers.get(ix)).map(|b| b.id) {
                    this.request_signature(id, true, window, cx);
                }
            }))
    }

    // -------------------------------------------------------- signature help

    /// After an edit in tab `id`: typing `(` or `,` asks for signature help,
    /// and while it shows, every edit refreshes it (the bold parameter moves
    /// on, and it closes once the cursor leaves the call).
    pub(super) fn signature_on_change(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), true) = (b.editor(), b.doc.is_some()) else { return };
        let state = editor.read(cx);
        if self.signature == Some(id) && state.hover_popover().is_none() {
            // Escape (or the mouse) closed it: wait for the next ( or ,.
            self.signature = None;
        }
        let at = state.selected_range();
        let typed = state.value().to_string().get(..at.start).and_then(|t| t.chars().last());
        if self.signature == Some(id) || (at.is_empty() && matches!(typed, Some('(' | ','))) {
            self.request_signature(id, false, window, cx);
        }
    }

    /// Ask the server for signature help at the cursor of tab `id` and show
    /// it in the hover popup there. `asked` is the shortcut: say so when
    /// there's nothing to show.
    pub(super) fn request_signature(&mut self, id: u64, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), Some(doc)) = (b.editor().cloned(), b.doc.clone()) else {
            if asked {
                let _ = self.code_target("Parameter Hints", window, cx);
            }
            return;
        };
        let (text, cursor) = {
            let e = editor.read(cx);
            (e.value().to_string(), e.selected_range().end)
        };
        self.signature_seq += 1;
        let seq = self.signature_seq;
        let mut params = doc.at(&text, cursor);
        params["context"] = json!({"triggerKind": 1, "isRetrigger": self.signature == Some(id)});
        let client = doc.client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = client.request("textDocument/signatureHelp", params).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.signature_seq != seq {
                    return;
                }
                let markdown = result
                    .ok()
                    .and_then(|v| serde_json::from_value::<lsp_types::SignatureHelp>(v).ok())
                    .and_then(|help| lsp::signature_markdown(&help));
                let still_there = editor.read(cx).selected_range().end == cursor;
                match markdown.filter(|_| still_there) {
                    Some(value) => {
                        let hover = lsp_types::Hover {
                            contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
                                kind: lsp_types::MarkupKind::Markdown,
                                value,
                            }),
                            range: None,
                        };
                        editor.update(cx, |e, cx| e.show_hover(cursor..cursor, hover, cx));
                        this.signature = Some(id);
                    }
                    None => {
                        if this.signature == Some(id) {
                            editor.update(cx, |e, cx| e.clear_hover_state(cx));
                            this.signature = None;
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// The active tab's language-server document, editor, text and cursor;
    /// tells the person when the file has no language server.
    pub(super) fn code_target(
        &self,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(std::rc::Rc<lsp::Document>, Entity<EditorState>, String, usize)> {
        let b = self.active.and_then(|ix| self.buffers.get(ix))?;
        let editor = b.editor()?.clone();
        let Some(doc) = b.doc.clone() else {
            let message = match lsp::resolve(&b.language) {
                Some((spec, _)) => match self.lsp.get(spec.name) {
                    Some(LspEntry::Starting(_)) => format!("{} is still starting. Try again in a moment.", spec.name),
                    _ => format!("{} isn't running for this file.", spec.name),
                },
                None => {
                    if let Some(kit) = crate::kits::for_language(&b.language) {
                        cx.defer_in(window, move |this, window, cx| this.offer_kit(kit, None, window, cx));
                        return None;
                    }
                    format!("{what} needs a language server for this kind of file, and none is installed.")
                }
            };
            window.push_notification(Notification::info(message).title(what.to_string()).id::<CodeNotice>(), cx);
            return None;
        };
        let state = editor.read(cx);
        let text = state.value().to_string();
        let offset = state.selected_range().start;
        Some((doc, editor, text, offset))
    }

    pub(super) fn code_error(&self, title: &str, err: impl std::fmt::Display, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(Notification::error(err.to_string()).title(title.to_string()).id::<CodeNotice>(), cx);
    }

    // ------------------------------------------------------------ references

    pub(super) fn find_references(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((doc, _, text, offset)) = self.code_target("Find All References", window, cx) else { return };
        let name = word_at(&text, offset).map(|r| text[r].to_string()).unwrap_or_default();
        let mut params = doc.at(&text, offset);
        params["context"] = json!({"includeDeclaration": true});
        let client = doc.client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = client.request("textDocument/references", params).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(value) => {
                    let locations: Vec<Location> = serde_json::from_value(value).unwrap_or_default();
                    this.show_references(&name, locations, window, cx);
                }
                Err(err) => this.code_error("Find All References", err, window, cx),
            });
        })
        .detach();
    }

    /// The text of `path`: the open tab's if there is one, else the file.
    fn current_text(&self, path: &std::path::Path, cx: &App) -> Option<String> {
        match self.buffers.iter().find(|b| b.path.as_deref() == Some(path)).and_then(|b| b.editor()) {
            Some(editor) => Some(editor.read(cx).value().to_string()),
            None => std::fs::read_to_string(path).ok(),
        }
    }

    pub(super) fn show_references(&mut self, name: &str, mut locations: Vec<Location>, window: &mut Window, cx: &mut Context<Self>) {
        let quoted = if name.is_empty() { "this".to_string() } else { format!("\u{201c}{name}\u{201d}") };
        if locations.is_empty() {
            window.push_notification(
                Notification::info(format!("No references to {quoted} found.")).title("Find All References").id::<CodeNotice>(),
                cx,
            );
            return;
        }
        let root = self.root(cx);
        // By real path: a server may name one file two ways.
        let mut places: Vec<(PathBuf, lsp_types::Position)> = locations
            .drain(..)
            .filter_map(|loc| Some((lsp::real_path(lsp::uri_to_path(loc.uri.as_str())?), loc.range.start)))
            .collect();
        places.sort_by(|a, b| (&a.0, a.1.line, a.1.character).cmp(&(&b.0, b.1.line, b.1.character)));
        places.dedup();
        let mut texts: HashMap<PathBuf, Option<String>> = HashMap::new();
        let mut items = Vec::new();
        let hits: Vec<_> = places.iter().map(|(p, pos)| (p.clone(), pos.line as usize)).collect();
        for (path, pos) in places {
            let text = texts.entry(path.clone()).or_insert_with(|| self.current_text(&path, cx));
            let (code, col) = match text {
                Some(text) => {
                    let offset = lsp::to_offset(text, pos);
                    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
                    let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
                    (text[line_start..line_end].to_string(), text[line_start..offset].chars().count() as u32)
                }
                None => (String::new(), pos.character),
            };
            let rel = match &root {
                Some(root) if path.starts_with(root) => path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned(),
                _ => path.to_string_lossy().into_owned(),
            };
            let value = format!("{}\n{}\n{}", path.to_string_lossy(), pos.line + 1, col + 1);
            items.push((reference_label(&rel, pos.line, &code), value));
        }
        let files = texts.len();
        let count = items.len();
        let placeholder = format!(
            "{count} reference{} to {quoted} in {files} file{}  ·  type to filter",
            if count == 1 { "" } else { "s" },
            if files == 1 { "" } else { "s" },
        );
        let prompt = Prompt {
            placeholder,
            empty_hint: "No reference matches".into(),
            icon: Some(Lucide::Search),
            ..Default::default()
        };
        // Preserve first/last navigation in the references picker.
        if !items.is_empty() {
            items.insert(1, ("Edit references in one tab".into(), String::new()));
        }
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(value) = answer else { return };
                if value.is_empty() {
                    return this.open_results("References", hits, window, cx);
                }
                let mut parts = value.split('\n');
                let (Some(path), Some(line), Some(col)) = (parts.next(), parts.next(), parts.next()) else { return };
                let (Ok(line), Ok(col)) = (line.parse(), col.parse()) else { return };
                this.open_path(PathBuf::from(path), window, cx);
                this.go_to(line, col, window, cx);
            },
            window,
            cx,
        );
    }

    // ---------------------------------------------------------------- rename

    pub(super) fn rename_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((doc, _, text, offset)) = self.code_target("Rename Symbol", window, cx) else { return };
        let word = word_at(&text, offset).map(|r| text[r].to_string()).unwrap_or_default();
        let params = doc.at(&text, offset);
        let client = doc.client.clone();
        cx.spawn_in(window, async move |this, cx| {
            // Ask first whether this spot can be renamed, and what it's called.
            let prepared = client.clone().request("textDocument/prepareRename", params.clone()).await;
            let old = match prepared {
                Ok(value) if value.is_null() => Err("This can't be renamed.".to_string()),
                Ok(value) => Ok(prepared_name(&text, &value).unwrap_or(word)),
                // Servers without prepareRename answer "method not found".
                Err(err) if err.to_string().to_lowercase().contains("method not found") || err.to_string().contains("Unhandled method") => {
                    if word.is_empty() { Err("Put the cursor on a name to rename it.".to_string()) } else { Ok(word) }
                }
                Err(err) => Err(err.to_string()),
            };
            let _ = this.update_in(cx, |this, window, cx| match old {
                Ok(old) => this.ask_new_name(client, params, old, window, cx),
                Err(err) => this.code_error("Rename Symbol", err, window, cx),
            });
        })
        .detach();
    }

    fn ask_new_name(
        &mut self,
        client: std::sync::Arc<lsp::LspClient>,
        params: serde_json::Value,
        old: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = Prompt {
            placeholder: format!("New name for \u{201c}{old}\u{201d}"),
            empty_hint: "Type the new name, then press Enter".into(),
            free_text: true,
            initial: old.clone(),
            icon: Some(Lucide::Replace),
            typed_verb: Some("Rename to".into()),
        };
        self.ask_with(
            prompt,
            Vec::new(),
            move |_, answer, window, cx| {
                let new = match answer {
                    Answer::Typed(t) | Answer::Picked(t) => t.trim().to_string(),
                };
                if new.is_empty() || new == old {
                    return;
                }
                let mut params = params;
                params["newName"] = json!(new);
                cx.spawn_in(window, async move |this, cx| {
                    let result = client.request("textDocument/rename", params).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        let edit = result.and_then(|v| {
                            if v.is_null() {
                                return Err(anyhow::anyhow!("The language server didn't rename anything."));
                            }
                            Ok(serde_json::from_value::<WorkspaceEdit>(v)?)
                        });
                        match edit {
                            Ok(edit) => {
                                let (files, places) = this.apply_workspace_edit(&edit, "Rename Symbol", window, cx);
                                if places > 0 {
                                    window.push_notification(
                                        Notification::success(format!(
                                            "Renamed \u{201c}{old}\u{201d} to \u{201c}{new}\u{201d} in {places} place{} across {files} file{}.",
                                            if places == 1 { "" } else { "s" },
                                            if files == 1 { "" } else { "s" },
                                        ))
                                        .title("Rename Symbol")
                                        .id::<CodeNotice>(),
                                        cx,
                                    );
                                }
                            }
                            Err(err) => this.code_error("Rename Symbol", err, window, cx),
                        }
                    });
                })
                .detach();
            },
            window,
            cx,
        );
    }

    // ----------------------------------------------------------- apply edits

    /// Apply a language server's workspace edit: open tabs change in the
    /// editor (one undo step each, left unsaved), other files change on disk.
    /// Returns how many files and places changed; failures are shown.
    pub(super) fn apply_workspace_edit(
        &mut self,
        edit: &WorkspaceEdit,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (usize, usize) {
        let mut files = 0;
        let mut places = 0;
        let mut failed: Vec<String> = Vec::new();
        let mut written: Vec<PathBuf> = Vec::new();
        for (path, edits) in lsp::file_edits(edit) {
            if edits.is_empty() {
                continue;
            }
            let editor = self.buffers.iter().find(|b| b.path.as_deref() == Some(path.as_path())).and_then(|b| b.editor().cloned());
            match editor {
                Some(editor) => {
                    let text = editor.read(cx).value().to_string();
                    let ranges = lsp::edit_ranges(&text, &edits);
                    editor.update(cx, |e, cx| {
                        let sel = e.selected_range();
                        e.replace_text_in_ranges(&ranges, window, cx);
                        let start = editing::shift_offset(sel.start, &ranges);
                        let end = editing::shift_offset(sel.end, &ranges);
                        e.set_selected_range(start..end, cx);
                    });
                }
                None => {
                    let result = std::fs::read_to_string(&path)
                        .and_then(|text| std::fs::write(&path, lsp::apply_edits(&text, &edits)));
                    if let Err(err) = result {
                        failed.push(format!("{}: {err}", path.display()));
                        continue;
                    }
                    written.push(path.clone());
                }
            }
            files += 1;
            places += edits.len();
        }
        // Tell the servers about files changed behind their backs.
        if !written.is_empty() {
            let changes: Vec<_> = written.iter().map(|p| json!({"uri": lsp::path_to_uri(p), "type": 2})).collect();
            for entry in self.lsp.values() {
                if let LspEntry::Ready(client) = entry {
                    let _ = client.notify("workspace/didChangeWatchedFiles", json!({"changes": changes}));
                }
            }
        }
        if !failed.is_empty() {
            self.code_error(title, format!("Couldn't change {}", failed.join("; ")), window, cx);
        }
        cx.notify();
        (files, places)
    }
}

impl Workspace {
    /// `qstar --selftest-code`: drives Find All References, Rename Symbol and
    /// a quick fix through the real UI with real language servers (pyright,
    /// clangd), writes `qstar-code-report.txt` to the temp folder and quits.
    pub(super) fn code_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        const LIB: &str = "def greet(name: str) -> str:\n    return 'hi ' + name\n";
        const APP: &str = "from lib import greet\n\nprint(greet('a'))\nprint(greet('b'))\n";
        const MAIN_C: &str = "int add(int a, int b) { return a + b; }\nint main(void) {\n  int total = add(1, 2);\n  total = add(total, 3)\n  return total;\n}\n";
        let base = std::env::temp_dir().join(format!("qstar-code-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("lib.py"), LIB).unwrap();
        std::fs::write(dir.join("app.py"), APP).unwrap();
        std::fs::write(dir.join("main.c"), MAIN_C).unwrap();
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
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
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let Ok(k) = Keystroke::parse(k) else { return };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            };
            let app = dir.join("app.py");
            let lib = dir.join("lib.py");
            let c = dir.join("main.c");
            let text_of = |w: &Workspace, p: &std::path::Path, cx: &App| {
                w.buffers.iter().find(|b| b.path.as_deref() == Some(p)).and_then(|b| b.editor()).map(|e| e.read(cx).value().to_string())
            };
            // Open `path`, wait for its language server, put the cursor at `at`.
            async fn open_at(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: &std::path::Path, at: usize) -> bool {
                let p = path.to_path_buf();
                let _ = this.update_in(cx, |w, window, cx| w.open_path(p.clone(), window, cx));
                let ready = until(this, cx, 60, |w, _| w.active_path().as_deref() == Some(path) && w.active.is_some_and(|ix| w.buffers[ix].doc.is_some())).await;
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(editor) = w.active_editor() {
                        editor.update(cx, |e, cx| {
                            e.set_selected_range(at..at, cx);
                            e.focus(window, cx);
                        });
                    }
                });
                smol::Timer::after(Duration::from_millis(150)).await;
                ready
            }
            let palette_input = |w: &Workspace, cx: &App| w.palette.as_ref().map(|p| p.read(cx).input().read(cx).value().to_string());

            // ------------------------------------------- find all references
            let ready = open_at(&this, cx, &app, APP.find("greet('a')").unwrap() + 2).await;
            report.push((ready, "app.py starts its Python language server".into()));
            // Pyright may still be reading lib.py: try until both files show.
            let mut shown = false;
            let mut placeholder = String::new();
            for _ in 0..20 {
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(FindReferences), cx));
                shown = until(&this, cx, 10, |w, _| w.palette.is_some()).await;
                placeholder = this.update(cx, |w, cx| w.palette.as_ref().map(|p| p.read(cx).placeholder(cx)).unwrap_or_default()).unwrap_or_default();
                if placeholder.contains("in 2 files") {
                    break;
                }
                key(cx, "escape");
                wait(500).await;
            }
            report.push((shown && placeholder.starts_with("4 references to \u{201c}greet\u{201d} in 2 files"), format!("⇧F12 lists every use of greet in both files ({placeholder:?})")));
            // The list runs app.py, app.py, app.py, lib.py: ↑ wraps to the
            // last, lib.py's definition, and Enter opens it.
            key(cx, "up");
            wait(100).await;
            key(cx, "enter");
            let opened = until(&this, cx, 5, |w, cx| {
                w.palette.is_none()
                    && w.active_path().as_deref() == Some(lib.as_path())
                    && w.active_editor().is_some_and(|e| e.read(cx).cursor_position().line == 0)
            })
            .await;
            let state = this
                .update(cx, |w, cx| (w.palette.is_some(), w.active_path(), w.active_editor().map(|e| e.read(cx).cursor_position())))
                .ok();
            report.push((opened, format!("picking the lib.py reference opens it at the definition ({state:?})")));

            // --------------------------------------------------- rename (F2)
            // Close lib.py so the rename has to change it on disk.
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.buffers.iter().position(|b| b.path.as_deref() == Some(lib.as_path())) {
                    w.close_tab(ix, window, cx);
                }
            });
            wait(200).await;
            let _ = open_at(&this, cx, &app, APP.find("greet('b')").unwrap() + 1).await;
            // On a cold start the server may still be busy: ask again.
            let mut asked = false;
            for _ in 0..6 {
                key(cx, "f2");
                asked = until(&this, cx, 10, |w, cx| palette_input(w, cx).as_deref() == Some("greet")).await;
                if asked {
                    break;
                }
                key(cx, "escape");
                wait(500).await;
            }
            report.push((asked, "F2 asks for the new name, with the old one filled in".into()));
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(p) = &w.palette {
                    let input = p.read(cx).input();
                    input.update(cx, |i, cx| i.set_value("welcome", window, cx));
                }
            });
            wait(150).await;
            key(cx, "enter");
            let want_app = APP.replace("greet", "welcome");
            let renamed = until(&this, cx, 40, |w, cx| text_of(w, &app, cx).as_deref() == Some(want_app.as_str())).await;
            let disk_lib = std::fs::read_to_string(&lib).unwrap_or_default();
            let dirty = this.update(cx, |w, _| w.buffers.iter().any(|b| b.path.as_deref() == Some(app.as_path()) && b.dirty)).unwrap_or(false);
            report.push((
                renamed && dirty && disk_lib == LIB.replace("greet", "welcome"),
                format!("Enter renames in the open tab (left unsaved: {dirty}) and in closed lib.py on disk ({disk_lib:?})"),
            ));
            key(cx, if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
            let undone = until(&this, cx, 5, |w, cx| text_of(w, &app, cx).as_deref() == Some(APP)).await;
            report.push((undone, "one undo puts the whole rename in the tab back".into()));

            // ------------------------------------------------ signature help
            let _ = open_at(&this, cx, &app, APP.len()).await;
            let typing = |cx: &mut AsyncWindowContext, this: &WeakEntity<Workspace>, s: &str| {
                for ch in s.chars() {
                    let _ = this.update_in(cx, |w, window, cx| {
                        if let Some(e) = w.active_editor() {
                            e.update(cx, |e, cx| e.replace_text_in_range(None, &ch.to_string(), window, cx));
                        }
                    });
                }
            };
            let hover_text = |w: &Workspace, cx: &App| {
                w.active_editor().and_then(|e| {
                    e.read(cx).hover_popover().map(|h| match &h.hover.contents {
                        lsp_types::HoverContents::Markup(m) => m.value.clone(),
                        other => format!("{other:?}"),
                    })
                })
            };
            // `greet` was renamed in lib.py above, so use a built-in.
            typing(cx, &this, "print(");
            let shown = until(&this, cx, 30, |w, cx| hover_text(w, cx).is_some_and(|t| t.contains("**\\*values: object**"))).await;
            let text = this.update(cx, |w, cx| hover_text(w, cx)).ok().flatten();
            report.push((shown, format!("typing print( shows its parameters, the first in bold ({text:?})")));
            typing(cx, &this, "'x', sep=");
            let moved = until(&this, cx, 30, |w, cx| hover_text(w, cx).is_some_and(|t| t.contains("**sep: str"))).await;
            let text = this.update(cx, |w, cx| hover_text(w, cx)).ok().flatten();
            report.push((moved, format!("typing sep= moves the bold to sep ({text:?})")));
            typing(cx, &this, "'-')");
            let closed = until(&this, cx, 10, |w, cx| hover_text(w, cx).is_none()).await;
            let text = this.update(cx, |w, cx| hover_text(w, cx)).ok().flatten();
            report.push((closed, format!("closing the brackets closes it ({text:?})")));
            typing(cx, &this, "\nprint(");
            let again = until(&this, cx, 10, |w, cx| hover_text(w, cx).is_some()).await;
            key(cx, "escape");
            let escaped = until(&this, cx, 3, |w, cx| hover_text(w, cx).is_none()).await;
            typing(cx, &this, "'y'");
            wait(800).await;
            let stays_closed = this.update(cx, |w, cx| hover_text(w, cx).is_none()).unwrap_or(false);
            report.push((again && escaped && stays_closed, format!("Escape closes it until the next ( or , (shown {again}, closed {escaped}, stays closed {stays_closed})")));

            // ---------------------------------------------------- completions
            // Enter accepts the highlighted item and types nothing else.
            typing(cx, &this, "\nprin");
            let menu = until(&this, cx, 30, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).completion_menu_state().open)).await;
            wait(400).await;
            let before = this.update(cx, |w, cx| text_of(w, &app, cx)).ok().flatten().unwrap_or_default();
            key(cx, "enter");
            let accepted = until(&this, cx, 10, |w, cx| text_of(w, &app, cx).is_some_and(|t| t != before)).await;
            wait(300).await;
            let after = this.update(cx, |w, cx| text_of(w, &app, cx)).ok().flatten().unwrap_or_default();
            let tail = after.rsplit('\n').take(2).collect::<Vec<_>>();
            let same_lines = after.matches('\n').count() == before.matches('\n').count();
            report.push((menu && accepted && same_lines, format!("Enter accepts a completion without adding a line (menu {menu}, last lines {tail:?})")));

            // ----------------------------------------------------- quick fix
            // The cursor on the squiggle (clangd puts it on `return`).
            let ready = open_at(&this, cx, &c, MAIN_C.find("return total").unwrap() + 2).await;
            let diagnosed = until(&this, cx, 30, |w, _| w.diagnostics.get(&c).is_some_and(|d| !d.is_empty())).await;
            report.push((ready && diagnosed, "main.c starts clangd and shows the missing ;".into()));
            let mut titles: Vec<String> = Vec::new();
            for _ in 0..10 {
                key(cx, if cfg!(target_os = "macos") { "cmd-." } else { "ctrl-." });
                let open = until(&this, cx, 5, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).code_action_menu_state().open)).await;
                if open {
                    titles = this
                        .update(cx, |w, cx| {
                            w.active_editor()
                                .map(|e| e.read(cx).code_action_menu_state().items.iter().map(|i| i.action.title.clone()).collect())
                                .unwrap_or_default()
                        })
                        .unwrap_or_default();
                    break;
                }
                wait(500).await;
            }
            let probe = this
                .update_in(cx, |w, window, cx| {
                    let e = w.active_editor()?;
                    let focused = e.read(cx).focus_handle(cx).is_focused(window);
                    let doc = w.active.and_then(|ix| w.buffers[ix].doc.clone())?;
                    let diags = doc.diagnostics.lock().map(|d| d.len()).unwrap_or(0);
                    let providers = e.update(cx, |e, _| e.lsp_mut().code_action_providers.len());
                    let range = e.read(cx).selected_range();
                    let provider = e.update(cx, |e, _| e.lsp_mut().code_action_providers.iter().find(|p| p.id() == "lsp").cloned())?;
                    let task = provider.code_actions(e.clone(), range.clone(), window, cx);
                    Some((focused, diags, providers, range, task))
                })
                .ok()
                .flatten();
            let probe = match probe {
                Some((focused, diags, providers, range, task)) => {
                    let got = task.await.map(|a| a.into_iter().map(|a| a.title).collect::<Vec<_>>());
                    format!("focused {focused}, diagnostics {diags}, providers {providers}, range {range:?}, direct {got:?}")
                }
                None => "no editor/doc".into(),
            };
            report.push((!titles.is_empty(), format!("⌘. shows the fixes for the line ({titles:?}; {probe})")));
            key(cx, "enter");
            let want = MAIN_C.replace("add(total, 3)\n", "add(total, 3);\n");
            let fixed = until(&this, cx, 10, |w, cx| text_of(w, &c, cx).is_some_and(|t| t == want)).await;
            let got = this.update(cx, |w, cx| text_of(w, &c, cx)).ok().flatten();
            report.push((fixed, format!("Enter applies the first fix: the ; is added and nothing else ({got:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-code-report.txt"), out);
            // Leave nothing unsaved behind, then quit.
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

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings gpui's `test` macro in place of Rust's.
    use super::{prepared_name, reference_label, word_at};
    use serde_json::json;

    #[test]
    fn word_at_finds_identifiers() {
        let text = "let total_sum = a + $b;";
        assert_eq!(word_at(text, 6).map(|r| &text[r]), Some("total_sum"));
        assert_eq!(word_at(text, 4).map(|r| &text[r]), Some("total_sum"));
        assert_eq!(word_at(text, 13).map(|r| &text[r]), Some("total_sum"));
        assert_eq!(word_at(text, 20).map(|r| &text[r]), Some("$b"));
        assert_eq!(word_at(text, 14), None);
        assert_eq!(word_at("名前 = 1", 3).map(|r| &"名前 = 1"[r]), Some("名前"));
    }

    #[test]
    fn prepare_rename_answers() {
        let text = "fn alpha() {}\n";
        let range = json!({"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 8}});
        assert_eq!(prepared_name(text, &range).as_deref(), Some("alpha"));
        assert_eq!(prepared_name(text, &json!({"range": range, "placeholder": "alpha"})).as_deref(), Some("alpha"));
        assert_eq!(prepared_name(text, &json!({"range": range})).as_deref(), Some("alpha"));
        assert_eq!(prepared_name(text, &json!({"defaultBehavior": true})), None);
    }

    #[test]
    fn reference_labels() {
        assert_eq!(reference_label("src/a.rs", 9, "    let x = total;  "), "src/a.rs:10    let x = total;");
        let long = "x".repeat(200);
        assert!(reference_label("a", 0, &long).ends_with('…'));
    }
}
