//! More language-server navigation: Go to Implementation, Go to Type
//! Definition, Show Call Hierarchy, Go to Symbol in Workspace and Format
//! Selection. Highlights of the symbol under the cursor and inlay hints live
//! in `workspace_ext.rs` with the other per-editor decorations.

use std::path::PathBuf;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;
use lsp_types::{GotoDefinitionResponse, Location};
use serde_json::{Value, json};

use super::{Workspace, prompt_glue::Answer};
use crate::{lsp, palette::Prompt, settings::Settings};

actions!(
    nav,
    [GoToImplementation, GoToTypeDefinition, ShowCallHierarchy, ShowOutgoingCalls, ShowSupertypes, ShowSubtypes, GoToWorkspaceSymbol, FormatSelection, ToggleInlayHints]
);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(crate::util::shortcut("cmd-f12"), GoToImplementation, Some(super::EDITOR_CTX)),
        KeyBinding::new("shift-alt-h", ShowCallHierarchy, Some(super::EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-t"), GoToWorkspaceSymbol, Some(super::EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-k cmd-f"), FormatSelection, Some(super::EDITOR_CTX)),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Go to Implementation", Some("cmd-f12"), Box::new(GoToImplementation)),
        ("Go to Type Definition", None, Box::new(GoToTypeDefinition)),
        ("Show Call Hierarchy (Incoming Calls)", Some("shift-alt-h"), Box::new(ShowCallHierarchy)),
        ("Show Outgoing Calls", None, Box::new(ShowOutgoingCalls)),
        ("Show Type Hierarchy: Supertypes", None, Box::new(ShowSupertypes)),
        ("Show Type Hierarchy: Subtypes", None, Box::new(ShowSubtypes)),
        ("Go to Symbol in Workspace…", Some("cmd-t"), Box::new(GoToWorkspaceSymbol)),
        ("Format Selection", Some("cmd-k cmd-f"), Box::new(FormatSelection)),
        ("Toggle Inlay Hints", None, Box::new(ToggleInlayHints)),
    ]
}

struct NavNotice;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Hierarchy {
    Outgoing,
    Supertypes,
    Subtypes,
}

impl Hierarchy {
    fn title(self) -> &'static str {
        match self {
            Hierarchy::Outgoing => "Outgoing Calls",
            Hierarchy::Supertypes => "Supertypes",
            Hierarchy::Subtypes => "Subtypes",
        }
    }

    fn heading(self) -> String {
        crate::i18n::tr(match self {
            Hierarchy::Outgoing => "What \u{201c}{}\u{201d} calls",
            Hierarchy::Supertypes => "What \u{201c}{}\u{201d} extends or implements",
            Hierarchy::Subtypes => "What extends or implements \u{201c}{}\u{201d}",
        })
        .to_string()
    }

    fn nothing(self) -> String {
        crate::i18n::tr(match self {
            Hierarchy::Outgoing => "\u{201c}{}\u{201d} calls nothing, or the server can't tell.",
            Hierarchy::Supertypes => "\u{201c}{}\u{201d} has no supertypes, or the server can't tell.",
            Hierarchy::Subtypes => "Nothing extends \u{201c}{}\u{201d}, or the server can't tell.",
        })
        .to_string()
    }
}

/// Locations from a definition-style answer (one, a list, or links).
pub fn locations_from(value: Value) -> Vec<Location> {
    if value.is_null() {
        return Vec::new();
    }
    match serde_json::from_value::<GotoDefinitionResponse>(value) {
        Ok(GotoDefinitionResponse::Scalar(l)) => vec![l],
        Ok(GotoDefinitionResponse::Array(ls)) => ls,
        Ok(GotoDefinitionResponse::Link(links)) => links
            .into_iter()
            .map(|l| Location { uri: l.target_uri, range: l.target_selection_range })
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// A workspace symbol's kind as a word.
fn kind_name(kind: u64) -> &'static str {
    match kind {
        2 => "module",
        3 => "namespace",
        5 => "class",
        6 => "method",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 => "variable",
        14 => "constant",
        22 => "enum member",
        23 => "struct",
        26 => "type",
        _ => "symbol",
    }
}

impl Workspace {
    pub(super) fn nav_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &GoToImplementation, window, cx| {
            this.goto_locations("textDocument/implementation", "Go to Implementation", window, cx)
        }))
        .on_action(cx.listener(|this, _: &GoToTypeDefinition, window, cx| {
            this.goto_locations("textDocument/typeDefinition", "Go to Type Definition", window, cx)
        }))
        .on_action(cx.listener(|this, _: &ShowCallHierarchy, window, cx| this.call_hierarchy(window, cx)))
        .on_action(cx.listener(|this, _: &ShowOutgoingCalls, window, cx| this.hierarchy(Hierarchy::Outgoing, window, cx)))
        .on_action(cx.listener(|this, _: &ShowSupertypes, window, cx| this.hierarchy(Hierarchy::Supertypes, window, cx)))
        .on_action(cx.listener(|this, _: &ShowSubtypes, window, cx| this.hierarchy(Hierarchy::Subtypes, window, cx)))
        .on_action(cx.listener(|this, _: &GoToWorkspaceSymbol, window, cx| this.workspace_symbols(window, cx)))
        .on_action(cx.listener(|this, _: &FormatSelection, window, cx| this.format_selection(window, cx)))
        .on_action(cx.listener(|this, _: &ToggleInlayHints, window, cx| {
            let on = !Settings::get(cx).extensions.inlay_hints;
            Settings::update(cx, |s| s.extensions.inlay_hints = on);
            let ids: Vec<u64> = this.buffers.iter().map(|b| b.id).collect();
            for id in ids {
                this.ext_inlay_hints(id, cx);
            }
            window.push_notification(
                Notification::info(if on { "Inlay hints on" } else { "Inlay hints off" }).id::<NavNotice>(),
                cx,
            );
        }))
    }

    /// Ask for definition-style locations; one opens, several are listed.
    fn goto_locations(&mut self, method: &'static str, title: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((doc, _, text, offset)) = self.code_target(title, window, cx) else { return };
        let name = super::code_glue::word_at(&text, offset).map(|r| text[r].to_string()).unwrap_or_default();
        let params = doc.at(&text, offset);
        let client = doc.client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = client.request(method, params).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(value) => {
                    let locations = locations_from(value);
                    match locations.len() {
                        0 => window.push_notification(
                            Notification::info(format!("No {} found for this symbol.", title.trim_start_matches("Go to ").to_lowercase()))
                                .title(title)
                                .id::<NavNotice>(),
                            cx,
                        ),
                        1 => {
                            let loc = &locations[0];
                            if let Some(path) = lsp::uri_to_path(loc.uri.as_str()) {
                                this.open_path(lsp::real_path(path), window, cx);
                                this.go_to(loc.range.start.line + 1, loc.range.start.character + 1, window, cx);
                            }
                        }
                        _ => this.show_references(&name, locations, window, cx),
                    }
                }
                Err(err) => this.code_error(title, err, window, cx),
            });
        })
        .detach();
    }

    /// Who calls the function under the cursor (`callHierarchy/incomingCalls`).
    fn call_hierarchy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Call Hierarchy";
        let Some((doc, _, text, offset)) = self.code_target(TITLE, window, cx) else { return };
        let name = super::code_glue::word_at(&text, offset).map(|r| text[r].to_string()).unwrap_or_default();
        let params = doc.at(&text, offset);
        let client = doc.client.clone();
        let root = self.root(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Vec<(String, String)>> = async {
                let items = client.clone().request("textDocument/prepareCallHierarchy", params).await?;
                let Some(item) = items.as_array().and_then(|a| a.first()).cloned() else { return Ok(Vec::new()) };
                let calls = client.request("callHierarchy/incomingCalls", json!({ "item": item })).await?;
                let mut out = Vec::new();
                for call in calls.as_array().into_iter().flatten() {
                    let from = &call["from"];
                    let caller = from["name"].as_str().unwrap_or("?");
                    let Some(path) = from["uri"].as_str().and_then(lsp::uri_to_path) else { continue };
                    let path = lsp::real_path(path);
                    let rel = match &root {
                        Some(r) if path.starts_with(r) => path.strip_prefix(r).unwrap_or(&path).to_string_lossy().to_string(),
                        _ => path.to_string_lossy().to_string(),
                    };
                    // Each place the call happens, or the caller itself.
                    let ranges: Vec<&Value> = call["fromRanges"].as_array().map(|r| r.iter().collect()).unwrap_or_default();
                    let ranges = if ranges.is_empty() { vec![&from["selectionRange"]] } else { ranges };
                    for r in ranges {
                        let line = r["start"]["line"].as_u64().unwrap_or(0) as u32;
                        let col = r["start"]["character"].as_u64().unwrap_or(0) as u32;
                        out.push((
                            format!("{caller}    {rel}:{}", line + 1),
                            format!("{}\n{}\n{}", path.to_string_lossy(), line + 1, col + 1),
                        ));
                    }
                }
                Ok(out)
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(items) if items.is_empty() => window.push_notification(
                    Notification::info(format!("Nothing calls \u{201c}{name}\u{201d}, or the server can't tell."))
                        .title(TITLE)
                        .id::<NavNotice>(),
                    cx,
                ),
                Ok(items) => {
                    let count = items.len();
                    let prompt = Prompt {
                        placeholder: format!("{count} call{} to \u{201c}{name}\u{201d}  ·  type to filter", if count == 1 { "" } else { "s" }),
                        empty_hint: "No call matches".into(),
                        icon: Some(Lucide::GitFork),
                        ..Default::default()
                    };
                    this.ask_with(prompt, items, open_picked, window, cx);
                }
                Err(err) => this.code_error(TITLE, err, window, cx),
            });
        })
        .detach();
    }

    /// What the function under the cursor calls, or the types above or below
    /// the type under it.
    pub(super) fn hierarchy(&mut self, which: Hierarchy, window: &mut Window, cx: &mut Context<Self>) {
        let title = which.title();
        let Some((doc, _, text, offset)) = self.code_target(title, window, cx) else { return };
        let name = super::code_glue::word_at(&text, offset).map(|r| text[r].to_string()).unwrap_or_default();
        let params = doc.at(&text, offset);
        let client = doc.client.clone();
        let root = self.root(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Vec<(String, String)>> = async {
                let (prepare, ask) = match which {
                    Hierarchy::Outgoing => ("textDocument/prepareCallHierarchy", "callHierarchy/outgoingCalls"),
                    Hierarchy::Supertypes => ("textDocument/prepareTypeHierarchy", "typeHierarchy/supertypes"),
                    Hierarchy::Subtypes => ("textDocument/prepareTypeHierarchy", "typeHierarchy/subtypes"),
                };
                let items = client.clone().request(prepare, params).await?;
                let Some(item) = items.as_array().and_then(|a| a.first()).cloned() else { return Ok(Vec::new()) };
                let answer = client.request(ask, json!({ "item": item })).await?;
                let mut out = Vec::new();
                for entry in answer.as_array().into_iter().flatten() {
                    // Outgoing calls wrap the callee in "to".
                    let target = if which == Hierarchy::Outgoing { &entry["to"] } else { entry };
                    let label = target["name"].as_str().unwrap_or("?");
                    let detail = target["detail"].as_str().filter(|d| !d.is_empty() && *d != label).map(|d| format!(" {d}")).unwrap_or_default();
                    let Some(path) = target["uri"].as_str().and_then(lsp::uri_to_path) else { continue };
                    let path = lsp::real_path(path);
                    let rel = match &root {
                        Some(r) if path.starts_with(r) => path.strip_prefix(r).unwrap_or(&path).to_string_lossy().to_string(),
                        _ => path.to_string_lossy().to_string(),
                    };
                    let at = &target["selectionRange"]["start"];
                    let line = at["line"].as_u64().unwrap_or(0) as u32;
                    let col = at["character"].as_u64().unwrap_or(0) as u32;
                    out.push((format!("{label}{detail}    {rel}:{}", line + 1), format!("{}\n{}\n{}", path.to_string_lossy(), line + 1, col + 1)));
                }
                Ok(out)
            }
            .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(items) if items.is_empty() => window.push_notification(
                    Notification::info(which.nothing().replacen("{}", &name, 1)).title(crate::i18n::tr(title)).id::<NavNotice>(),
                    cx,
                ),
                Ok(items) => {
                    let prompt = Prompt {
                        placeholder: format!("{}  ·  {}", which.heading().replacen("{}", &name, 1), crate::i18n::tr("type to filter")),
                        empty_hint: crate::i18n::tr("Nothing matches").into(),
                        icon: Some(if which == Hierarchy::Outgoing { Lucide::GitFork } else { Lucide::Network }),
                        ..Default::default()
                    };
                    this.ask_with(prompt, items, open_picked, window, cx);
                }
                Err(err) => this.code_error(title, err, window, cx),
            });
        })
        .detach();
    }

    /// Every symbol in the project: the language server's when it answers,
    /// else QStar's own outline of each source file.
    fn workspace_symbols(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else {
            window.push_notification(Notification::info("Open a folder first.").title("Go to Symbol in Workspace").id::<NavNotice>(), cx);
            return;
        };
        // Any running server for the project answers for its language.
        let clients: Vec<std::sync::Arc<lsp::LspClient>> = self
            .buffers
            .iter()
            .filter_map(|b| b.doc.as_ref().map(|d| d.client.clone()))
            .fold(Vec::new(), |mut acc, c| {
                if !acc.iter().any(|a| std::sync::Arc::ptr_eq(a, &c)) {
                    acc.push(c);
                }
                acc
            });
        cx.spawn_in(window, async move |this, cx| {
            let mut items: Vec<(String, String)> = Vec::new();
            for client in clients {
                // Most servers answer an empty query with everything (or a
                // capped list); a server that needs a word answers nothing.
                if let Ok(value) = client.request("workspace/symbol", json!({ "query": "" })).await {
                    for s in value.as_array().into_iter().flatten() {
                        let name = s["name"].as_str().unwrap_or("");
                        let kind = kind_name(s["kind"].as_u64().unwrap_or(0));
                        let loc = &s["location"];
                        let Some(path) = loc["uri"].as_str().and_then(lsp::uri_to_path) else { continue };
                        if !path.starts_with(&root) && !lsp::real_path(path.clone()).starts_with(&root) {
                            continue;
                        }
                        let line = loc["range"]["start"]["line"].as_u64().unwrap_or(0) as u32;
                        let col = loc["range"]["start"]["character"].as_u64().unwrap_or(0) as u32;
                        let rel = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().to_string();
                        items.push((
                            format!("{name}    {kind} · {rel}:{}", line + 1),
                            format!("{}\n{}\n{}", path.to_string_lossy(), line + 1, col + 1),
                        ));
                    }
                }
            }
            if items.is_empty() {
                let scan_root = root.clone();
                items = cx.background_spawn(async move { scan_symbols(&scan_root) }).await;
            }
            items.sort();
            items.dedup();
            let _ = this.update_in(cx, |this, window, cx| {
                let count = items.len();
                let prompt = Prompt {
                    placeholder: format!("{count} symbols in the project  ·  type to filter"),
                    empty_hint: "No symbol matches".into(),
                    icon: Some(Lucide::Hash),
                    ..Default::default()
                };
                this.ask_with(prompt, items, open_picked, window, cx);
            });
        })
        .detach();
    }

    /// Format just the selected lines (`textDocument/rangeFormatting`).
    fn format_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const TITLE: &str = "Format Selection";
        let Some((doc, editor, text, _)) = self.code_target(TITLE, window, cx) else { return };
        let sel = editor.read(cx).selected_range();
        if sel.is_empty() {
            window.push_notification(Notification::info("Select the lines to format first.").title(TITLE).id::<NavNotice>(), cx);
            return;
        }
        doc.sync(&text);
        let (a, b) = (lsp::to_position(&text, sel.start), lsp::to_position(&text, sel.end));
        let tab = Settings::get(cx).tab_size;
        let params = json!({
            "textDocument": {"uri": doc.uri},
            "range": {"start": {"line": a.line, "character": a.character}, "end": {"line": b.line, "character": b.character}},
            "options": {"tabSize": tab, "insertSpaces": true},
        });
        let client = doc.client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = client.request("textDocument/rangeFormatting", params).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(value) => {
                    let edits: Vec<lsp_types::TextEdit> = serde_json::from_value(value).unwrap_or_default();
                    // Only if nothing changed while the server worked.
                    if editor.read(cx).value().to_string() != text {
                        return;
                    }
                    if edits.is_empty() {
                        window.push_notification(Notification::info("Already formatted.").title(TITLE).id::<NavNotice>(), cx);
                        return;
                    }
                    let ranges = lsp::edit_ranges(&text, &edits);
                    // One undo step puts the lines back.
                    editor.update(cx, |e, cx| {
                        let sel = e.selected_range();
                        e.replace_text_in_ranges(&ranges, window, cx);
                        let start = crate::editing::shift_offset(sel.start, &ranges);
                        let end = crate::editing::shift_offset(sel.end, &ranges);
                        e.set_selected_range(start..end, cx);
                    });
                    let _ = this;
                }
                Err(err) => this.code_error(TITLE, err, window, cx),
            });
        })
        .detach();
    }
}

impl Workspace {
    /// `--selftest-nav`: every navigation command against clangd in a
    /// scratch project. Writes `$TMPDIR/qstar-nav-report.txt`.
    pub(super) fn nav_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        const MAIN: &str = "struct Shape {\n  virtual double area() const = 0;\n};\nstruct Square : Shape {\n  double side = 2;\n  double area() const override { return side * side; }\n};\ndouble report(const Shape &s) { return s.area(); }\nSquare make() { return Square(); }\nint main() {\n  auto sq = make();\n  auto total = report(sq);\n  return report(sq) + report(sq) > total;\n}\n";
        const C: &str = "int  main( void ){\nint   x=1;\nreturn x;}\n";
        let base = std::env::temp_dir().join(format!("qstar-nav-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("main.cpp"), MAIN).unwrap();
        std::fs::write(dir.join("fmt.c"), C).unwrap();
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
            async fn open_at(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: &std::path::Path, at: usize) -> bool {
                let p = path.to_path_buf();
                let _ = this.update_in(cx, |w, window, cx| w.open_path(p.clone(), window, cx));
                let ready = until(this, cx, 90, |w, _| w.active_path().as_deref() == Some(path) && w.active.is_some_and(|ix| w.buffers[ix].doc.is_some())).await;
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
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let Ok(k) = Keystroke::parse(k) else { return };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            };
            let act = |cx: &mut AsyncWindowContext, a: Box<dyn Action>| {
                let _ = cx.update(|window, cx| window.dispatch_action(a, cx));
            };
            let placeholder = |w: &Workspace, cx: &App| w.palette.as_ref().map(|p| p.read(cx).placeholder(cx));
            let cursor_line = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).cursor_position().line);
            let main = dir.join("main.cpp");
            let c = dir.join("fmt.c");

            // ---------------------------------------------- inlay hints
            let ready = open_at(&this, cx, &main, MAIN.find("report(sq)").unwrap() + 2).await;
            report.push((ready, "main.cpp starts clangd".into()));
            let notes = |w: &Workspace, cx: &App| {
                w.active_editor().map(|e| e.read(cx).line_annotations().iter().map(|a| a.text().to_string()).collect::<Vec<_>>()).unwrap_or_default()
            };
            // Hints come once the server has parsed the file.
            let hinted = until(&this, cx, 60, |w, cx| {
                let n = notes(w, cx);
                n.iter().any(|t| t.contains("sq: Square")) && n.iter().any(|t| t.contains("total: double"))
            })
            .await;
            let got = this.update(cx, |w, cx| notes(w, cx)).unwrap_or_default();
            report.push((hinted, format!("inlay hints show the inferred types at the end of the line ({got:?})")));

            // ------------------------------------------ symbol highlights
            let hl = |w: &Workspace, cx: &App| {
                let id = w.active.and_then(|ix| w.buffers.get(ix)).map(|b| b.id)?;
                Some(w.ext.get(&id)?.highlights.get_ranges(cx))
            };
            let lit = until(&this, cx, 20, |w, cx| hl(w, cx).is_some_and(|r| r.len() == 4)).await;
            let got = this.update(cx, |w, cx| hl(w, cx)).ok().flatten().unwrap_or_default();
            let words: Vec<&str> = got.iter().filter_map(|r| MAIN.get(r.clone())).collect();
            report.push((lit && words.iter().all(|w| *w == "report"), format!("the cursor on report marks all 4 uses ({words:?})")));
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    let at = MAIN.find("int main").unwrap();
                    e.update(cx, |e, cx| {
                        e.set_selected_range(at..at, cx);
                        e.focus(window, cx);
                    });
                }
            });
            let cleared = until(&this, cx, 10, |w, cx| hl(w, cx).is_some_and(|r| r.is_empty())).await;
            report.push((cleared, "moving to a keyword clears the marks".into()));

            // ----------------------------------------- call hierarchy
            let _ = open_at(&this, cx, &main, MAIN.find("double report").unwrap() + 8).await;
            let mut got = None;
            for _ in 0..10 {
                act(cx, Box::new(ShowCallHierarchy));
                if until(&this, cx, 10, |w, _| w.palette.is_some()).await {
                    got = this.update(cx, |w, cx| placeholder(w, cx)).ok().flatten();
                    break;
                }
                wait(500).await;
            }
            report.push((
                got.as_deref().is_some_and(|p| p.starts_with("3 calls to \u{201c}report\u{201d}")),
                format!("Show Call Hierarchy lists the 3 calls to report ({got:?})"),
            ));
            key(cx, "enter");
            let jumped = until(&this, cx, 5, |w, cx| w.palette.is_none() && cursor_line(w, cx) == Some(11)).await;
            let line = this.update(cx, |w, cx| cursor_line(w, cx)).ok().flatten();
            report.push((jumped, format!("Enter goes to the first call, in main ({line:?})")));

            // --------------------------------------- go to implementation
            let _ = open_at(&this, cx, &main, MAIN.find("area() const = 0").unwrap() + 1).await;
            act(cx, Box::new(GoToImplementation));
            let went = until(&this, cx, 20, |w, cx| cursor_line(w, cx) == Some(5)).await;
            let at = this.update(cx, |w, cx| (w.active_path(), cursor_line(w, cx))).ok();
            report.push((went, format!("Go to Implementation on the virtual area() goes to Square's override ({at:?})")));

            // -------------------------------------- go to type definition
            let _ = open_at(&this, cx, &main, MAIN.find("auto sq").unwrap() + 6).await;
            act(cx, Box::new(GoToTypeDefinition));
            let went = until(&this, cx, 20, |w, cx| cursor_line(w, cx) == Some(3)).await;
            let at = this.update(cx, |w, cx| (w.active_path(), cursor_line(w, cx))).ok();
            report.push((went, format!("Go to Type Definition on sq opens struct Square ({at:?})")));

            // ------------------------------------ go to symbol in workspace
            act(cx, Box::new(GoToWorkspaceSymbol));
            let shown = until(&this, cx, 20, |w, _| w.palette.is_some()).await;
            let got = this.update(cx, |w, cx| placeholder(w, cx)).ok().flatten().unwrap_or_default();
            let count: usize = got.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
            report.push((shown && count >= 4, format!("Go to Symbol in Workspace lists the project's symbols ({got:?})")));
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(p) = &w.palette {
                    p.update(cx, |p, cx| p.set_query("make", window, cx));
                }
            });
            wait(300).await;
            key(cx, "enter");
            let went = until(&this, cx, 5, |w, cx| w.palette.is_none() && w.active_path().as_deref() == Some(main.as_path()) && cursor_line(w, cx) == Some(8)).await;
            let at = this.update(cx, |w, cx| (w.active_path(), cursor_line(w, cx))).ok();
            report.push((went, format!("typing make and Enter opens it ({at:?})")));

            // -------------------------------------------- format selection
            let ready = open_at(&this, cx, &c, 0).await;
            report.push((ready, "fmt.c starts clangd".into()));
            let line2 = C.find("int   x").unwrap();
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        e.set_selected_range(line2..line2 + "int   x=1;".len(), cx);
                        e.focus(window, cx);
                    });
                }
            });
            let text_now = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
            let mut formatted = false;
            for _ in 0..10 {
                act(cx, Box::new(FormatSelection));
                if until(&this, cx, 5, |w, cx| text_now(w, cx).contains("  int x = 1;")).await {
                    formatted = true;
                    break;
                }
            }
            let got = this.update(cx, |w, cx| text_now(w, cx)).unwrap_or_default();
            report.push((
                formatted && got.starts_with("int  main( void ){\n") && got.contains("return x;}"),
                format!("Format Selection tidies only the selected line ({got:?})"),
            ));
            key(cx, if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
            let undone = until(&this, cx, 5, |w, cx| text_now(w, cx) == C).await;
            report.push((undone, "one undo puts it back".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-nav-report.txt"), out);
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

fn open_picked(this: &mut Workspace, answer: Answer, window: &mut Window, cx: &mut Context<Workspace>) {
    let Answer::Picked(value) = answer else { return };
    let mut parts = value.split('\n');
    let (Some(path), Some(line), Some(col)) = (parts.next(), parts.next(), parts.next()) else { return };
    let (Ok(line), Ok(col)) = (line.parse(), col.parse()) else { return };
    this.open_path(PathBuf::from(path), window, cx);
    this.go_to(line, col, window, cx);
}

/// QStar's own symbols for every source file under `root` (respecting
/// .gitignore), for servers that don't answer workspace/symbol.
fn scan_symbols(root: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in ignore::WalkBuilder::new(root).hidden(true).build().flatten() {
        if out.len() > 20_000 {
            break;
        }
        let path = entry.path();
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if entry.metadata().map(|m| m.len() > 1_000_000).unwrap_or(true) {
            continue;
        }
        let language = crate::icons::language_for(path);
        if matches!(language.as_str(), "text" | "json" | "yaml" | "toml" | "markdown" | "csv" | "lock" | "svg" | "png") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().to_string();
        for s in crate::symbols::extract(&text, &language) {
            out.push((
                // `Symbol::line` is already 1-based.
                format!("{}    {} · {rel}:{}", s.name, s.kind, s.line),
                format!("{}\n{}\n1", path.to_string_lossy(), s.line),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn definition_answers_of_every_shape() {
        let loc = json!({"uri": "file:///a.rs", "range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 5}}});
        assert_eq!(locations_from(loc.clone()).len(), 1);
        assert_eq!(locations_from(json!([loc.clone(), loc.clone()])).len(), 2);
        let link = json!([{
            "targetUri": "file:///b.rs",
            "targetRange": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}},
            "targetSelectionRange": {"start": {"line": 3, "character": 4}, "end": {"line": 3, "character": 8}}
        }]);
        let l = locations_from(link);
        assert_eq!(l[0].range.start.line, 3);
        assert!(locations_from(Value::Null).is_empty());
        assert!(locations_from(json!([])).is_empty());
    }

    #[core::prelude::v1::test]
    fn scans_symbols_when_no_server_answers() {
        let dir = std::env::temp_dir().join(format!("qstar-wsym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.py"), "class Cart:\n    def add(self):\n        pass\n").unwrap();
        let items = scan_symbols(&dir);
        assert!(items.iter().any(|(label, value)| label.starts_with("Cart") && value.ends_with("\n1\n1")), "{items:?}");
        assert!(items.iter().any(|(label, _)| label.starts_with("add")), "{items:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
