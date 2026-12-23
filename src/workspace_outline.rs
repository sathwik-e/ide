//! The Outline: the active file's symbols as a tree in the sidebar, with
//! the one around the cursor marked; click one to go there. From the
//! language server when one is attached (textDocument/documentSymbol),
//! otherwise from the same symbol scan as breadcrumbs and Go to Symbol.

use std::hash::{Hash, Hasher};

use gpui_kit::{component::{ActiveTheme as _, h_flex}, prelude::FluentBuilder as _, *};
use serde_json::{Value, json};

use super::{SidebarMode, Workspace};
use crate::{i18n::tr, symbols};

actions!(outline, [ShowOutline]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![("View: Show Outline", None, Box::new(ShowOutline))]
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutlineItem {
    pub name: String,
    pub kind: String,
    /// 1-based first and last line.
    pub line: u32,
    pub end: u32,
    pub depth: usize,
}

/// The outline of one version of one tab.
#[derive(Default)]
pub struct OutlineState {
    /// (tab id, text hash) the items are for.
    key: Option<(u64, u64)>,
    items: Vec<OutlineItem>,
    from_server: bool,
    /// The version a server request is out for.
    asked: Option<(u64, u64)>,
    _task: Option<Task<()>>,
}

fn text_hash(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// The scan's symbols, nested by where each one ends.
pub fn scanned(text: &str, language: &str) -> Vec<OutlineItem> {
    let syms = symbols::extract(text, language);
    let ends = symbols::ends(text, &syms);
    syms.iter()
        .zip(&ends)
        .map(|(s, end)| {
            let depth = symbols::path_at(&syms, &ends, s.line).len().saturating_sub(1);
            OutlineItem { name: s.name.trim_start_matches('#').trim().to_string(), kind: s.kind.to_string(), line: s.line, end: *end, depth }
        })
        .collect()
}

/// LSP SymbolKind as a word.
fn kind_name(kind: u64) -> &'static str {
    match kind {
        2 => "module",
        3 => "namespace",
        4 => "package",
        5 => "class",
        6 => "method",
        7 => "property",
        8 => "field",
        9 => "constructor",
        10 => "enum",
        11 => "interface",
        12 => "fn",
        13 => "variable",
        14 => "constant",
        22 => "enum member",
        23 => "struct",
        26 => "type",
        _ => "symbol",
    }
}

/// A documentSymbol answer as outline items: the nested form, or the flat
/// one (nested here by which symbol's range holds which).
pub fn from_server(value: &Value) -> Option<Vec<OutlineItem>> {
    let list = value.as_array()?;
    let mut out = Vec::new();
    fn line_of(v: &Value, key: &str) -> Option<u32> {
        Some(v.get(key)?.get("line")?.as_u64()? as u32 + 1)
    }
    fn walk(items: &[Value], depth: usize, out: &mut Vec<OutlineItem>) {
        for s in items {
            let (Some(name), Some(range)) = (s.get("name").and_then(Value::as_str), s.get("range")) else { continue };
            let line = s.get("selectionRange").and_then(|r| line_of(r, "start")).or_else(|| line_of(range, "start")).unwrap_or(1);
            let end = line_of(range, "end").unwrap_or(line);
            out.push(OutlineItem { name: name.to_string(), kind: kind_name(s.get("kind").and_then(Value::as_u64).unwrap_or(0)).into(), line, end, depth });
            if let Some(children) = s.get("children").and_then(Value::as_array) {
                walk(children, depth + 1, out);
            }
        }
    }
    if list.first().is_some_and(|s| s.get("location").is_some()) {
        // SymbolInformation: flat, in any order.
        let mut flat: Vec<OutlineItem> = list
            .iter()
            .filter_map(|s| {
                let range = s.get("location")?.get("range")?;
                let line = line_of(range, "start")?;
                Some(OutlineItem { name: s.get("name")?.as_str()?.to_string(), kind: kind_name(s.get("kind").and_then(Value::as_u64).unwrap_or(0)).into(), line, end: line_of(range, "end").unwrap_or(line), depth: 0 })
            })
            .collect();
        flat.sort_by_key(|i| (i.line, std::cmp::Reverse(i.end)));
        for i in 0..flat.len() {
            let (line, end) = (flat[i].line, flat[i].end);
            flat[i].depth = flat[..i].iter().filter(|p| p.line <= line && end <= p.end && (p.line, p.end) != (line, end)).count();
        }
        out = flat;
    } else {
        walk(list, 0, &mut out);
    }
    Some(out)
}

/// Variables, fields and the like: inside a definition, not one.
fn is_leaf(kind: &str) -> bool {
    matches!(kind, "variable" | "field" | "property" | "constant" | "enum member" | "symbol")
}

/// The innermost definition around 1-based `line` (a function, a class…;
/// the variables on that line only when nothing else holds it).
pub fn current(items: &[OutlineItem], line: u32) -> Option<usize> {
    let around = |leaves: bool| {
        items
            .iter()
            .enumerate()
            .filter(|(_, i)| i.line <= line && line <= i.end && (leaves || !is_leaf(&i.kind)))
            .max_by_key(|(_, i)| (i.depth, i.line))
            .map(|(ix, _)| ix)
    };
    around(false).or_else(|| around(true))
}

impl Workspace {
    pub(super) fn outline_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &ShowOutline, _, cx| {
            this.sidebar_visible = true;
            this.sidebar_mode = SidebarMode::Outline;
            cx.notify();
        }))
    }

    /// Bring the outline up to date with the active tab; ask the server in
    /// the background when it has one.
    fn outline_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(b) = self.active.and_then(|ix| self.buffers.get(ix)) else {
            self.outline.key = None;
            self.outline.items.clear();
            return;
        };
        let Some(editor) = b.editor() else {
            self.outline.key = None;
            self.outline.items.clear();
            return;
        };
        let text = editor.read(cx).value().to_string();
        let key = (b.id, text_hash(&text));
        if self.outline.key == Some(key) {
            return;
        }
        // Until the server answers (or if there's none), the scan.
        let keep_server = self.outline.from_server && self.outline.key.is_some_and(|k| k.0 == b.id);
        if !keep_server {
            self.outline.items = scanned(&text, &b.language);
            self.outline.from_server = false;
        }
        self.outline.key = Some(key);
        let Some(doc) = b.doc.clone() else {
            if keep_server {
                self.outline.items = scanned(&text, &b.language);
                self.outline.from_server = false;
            }
            return;
        };
        if self.outline.asked == Some(key) {
            return;
        }
        self.outline.asked = Some(key);
        doc.sync(&text);
        let client = doc.client.clone();
        let params = json!({"textDocument": {"uri": doc.uri}});
        let language = b.language.clone();
        self.outline._task = Some(cx.spawn(async move |this, cx| {
            // A little after the last keystroke, not on every one.
            smol::Timer::after(std::time::Duration::from_millis(250)).await;
            let answer = client.request("textDocument/documentSymbol", params).await;
            let _ = this.update(cx, |this, cx| {
                if this.outline.key != Some(key) {
                    return;
                }
                match answer.ok().as_ref().and_then(from_server) {
                    Some(items) if !items.is_empty() => {
                        this.outline.items = items;
                        this.outline.from_server = true;
                    }
                    _ => {
                        if this.outline.from_server {
                            this.outline.items = scanned(&text, &language);
                            this.outline.from_server = false;
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    /// The outline items as they are, without refreshing them.
    pub(super) fn outline_items_now(&self) -> &[OutlineItem] {
        &self.outline.items
    }

    /// The outline, as the sidebar shows it (refreshing it first).
    pub(super) fn outline_items(&mut self, cx: &mut Context<Self>) -> Vec<OutlineItem> {
        self.outline_refresh(cx);
        self.outline.items.clone()
    }

    pub(super) fn render_outline(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let items = self.outline_items(cx);
        let cursor_line = self.active.and_then(|ix| self.buffers.get(ix)).filter(|b| b.editor().is_some()).map(|b| self.cursor_line(b.id) + 1).unwrap_or(0);
        let here = current(&items, cursor_line);
        if items.is_empty() {
            let message = if self.active_editor().is_some() { tr("No symbols in this file.") } else { tr("Open a file to see its outline.") };
            return div().p_3().text_sm().text_color(theme.muted_foreground).child(message).into_any_element();
        }
        div()
            .id("outline")
            .role(Role::Tree)
            .aria_label(tr("Outline"))
            .size_full()
            .overflow_y_scroll()
            .py_1()
            .children(items.into_iter().enumerate().map(|(ix, item)| {
                let selected = here == Some(ix);
                let line = item.line;
                let (letter, color) = kind_badge(&item.kind, &theme);
                h_flex()
                    .id(("outline-item", ix))
                    .role(Role::TreeItem)
                    .aria_label(format!("{}, {}, {}", item.name, item.kind, tr("line {}").replacen("{}", &line.to_string(), 1)))
                    .aria_selected(selected)
                    .h(px(24.))
                    .pl(px(12. + item.depth as f32 * 14.))
                    .pr_2()
                    .gap_1p5()
                    .text_sm()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.list_active).text_color(theme.foreground))
                    .when(!selected, |d| d.hover(|d| d.bg(theme.list_hover)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(16.))
                            .h(px(16.))
                            .rounded(px(4.))
                            .bg(color.opacity(0.16))
                            .text_color(color)
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(letter),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                    .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(line.to_string()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go_to(line, 1, window, cx);
                        if let Some(e) = this.active_editor() {
                            e.update(cx, |e, cx| e.focus(window, cx));
                        }
                    }))
            }))
            .into_any_element()
    }
}

/// A letter and color for a kind of symbol.
fn kind_badge(kind: &str, theme: &gpui_kit::component::Theme) -> (&'static str, Hsla) {
    match kind {
        "class" | "struct" | "interface" | "type" | "enum" | "trait" | "impl" => ("C", theme.warning),
        "fn" | "function" | "method" | "constructor" | "def" | "func" => ("ƒ", theme.primary),
        "heading" => ("#", theme.muted_foreground),
        "module" | "namespace" | "package" | "mod" => ("M", theme.success),
        "constant" | "const" | "static" | "enum member" => ("K", theme.danger),
        _ => ("•", theme.muted_foreground),
    }
}

#[cfg(test)]
mod tests {
    use super::{OutlineItem, current, from_server, scanned};
    use serde_json::json;

    #[test]
    fn scan_nests_by_indentation() {
        let py = "class Cart:\n    def total(self):\n        return 1\n\n    def add(self):\n        pass\n\ndef main():\n    pass\n";
        let items = scanned(py, "python");
        let shape: Vec<(&str, usize)> = items.iter().map(|i| (i.name.as_str(), i.depth)).collect();
        assert_eq!(shape, vec![("Cart", 0), ("total", 1), ("add", 1), ("main", 0)]);
        assert_eq!(current(&items, 3).map(|i| items[i].name.as_str()), Some("total"));
        assert_eq!(current(&items, 9).map(|i| items[i].name.as_str()), Some("main"));
    }

    #[test]
    fn server_answers_nested_and_flat() {
        let nested = json!([{
            "name": "Cart", "kind": 5,
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}},
            "selectionRange": {"start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 10}},
            "children": [{"name": "total", "kind": 6,
                "range": {"start": {"line": 1, "character": 4}, "end": {"line": 2, "character": 0}},
                "selectionRange": {"start": {"line": 1, "character": 8}, "end": {"line": 1, "character": 13}}}]
        }]);
        let items = from_server(&nested).unwrap();
        assert_eq!(current(&items, 2).map(|i| items[i].name.as_str()), Some("total"));
        assert_eq!(items[0], OutlineItem { name: "Cart".into(), kind: "class".into(), line: 1, end: 10, depth: 0 });
        assert_eq!((items[1].name.as_str(), items[1].kind.as_str(), items[1].line, items[1].depth), ("total", "method", 2, 1));
        let loc = |s: u64, e: u64| json!({"uri": "file:///a.py", "range": {"start": {"line": s, "character": 0}, "end": {"line": e, "character": 0}}});
        let flat = json!([
            {"name": "total", "kind": 6, "location": loc(1, 2)},
            {"name": "Cart", "kind": 5, "location": loc(0, 9)},
        ]);
        let items = from_server(&flat).unwrap();
        let shape: Vec<(&str, usize)> = items.iter().map(|i| (i.name.as_str(), i.depth)).collect();
        assert_eq!(shape, vec![("Cart", 0), ("total", 1)]);
        assert!(from_server(&json!(null)).is_none());
        // A parameter on the method's line doesn't take the mark from it.
        let with_param = vec![
            OutlineItem { name: "add".into(), kind: "method".into(), line: 5, end: 6, depth: 0 },
            OutlineItem { name: "cost".into(), kind: "variable".into(), line: 5, end: 5, depth: 1 },
        ];
        assert_eq!(current(&with_param, 5), Some(0));
        let only_vars = vec![OutlineItem { name: "x".into(), kind: "variable".into(), line: 1, end: 1, depth: 0 }];
        assert_eq!(current(&only_vars, 1), Some(0));
    }
}

impl Workspace {
    /// `--selftest-outline`: the Outline on a real file. Writes
    /// `$TMPDIR/qstar-outline-report.txt`.
    pub(super) fn outline_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-outline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let file = dir.join("cart.py");
        std::fs::write(&file, "class Cart:\n    def total(self):\n        return 1\n\n    def add(self, item):\n        pass\n\n\ndef main():\n    Cart().total()\n").unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&mut Workspace, &mut Context<Workspace>) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            }
            let shape = |w: &mut Workspace, cx: &mut Context<Workspace>| w.outline_items(cx).iter().map(|i| format!("{}{}", "  ".repeat(i.depth), i.name)).collect::<Vec<_>>().join(",");
            let _ = this.update_in(cx, |w, window, cx| {
                window.dispatch_action(Box::new(ShowOutline), cx);
                w.open_path(file.clone(), window, cx);
            });
            let shown = until(&this, cx, 10, |w, _| w.sidebar_mode == SidebarMode::Outline && w.sidebar_visible).await;
            report.push((shown, "View: Show Outline opens the Outline in the sidebar".into()));
            let tree = until(&this, cx, 10, |w, cx| shape(w, cx) == "Cart,  total,  add,main").await;
            let got = this.update(cx, |w, cx| shape(w, cx)).unwrap_or_default();
            report.push((tree, format!("it lists the file's symbols, nested ({got})")));

            // The symbol around the cursor is the marked one.
            let _ = this.update_in(cx, |w, window, cx| w.go_to(6, 9, window, cx));
            let here = this
                .update(cx, |w, cx| {
                    let items = w.outline_items(cx);
                    let line = w.active_editor().map(|e| e.read(cx).cursor_position().line + 1).unwrap_or(0);
                    current(&items, line).map(|i| items[i].name.clone())
                })
                .ok()
                .flatten();
            report.push((here.as_deref() == Some("add"), format!("with the cursor in add, add is marked ({here:?})")));

            // Typing updates it; clearing empties it.
            let editor = this.update(cx, |w, _| w.active_editor()).ok().flatten();
            if let Some(e) = editor.clone() {
                let _ = this.update_in(cx, |_, window, cx| e.update(cx, |e, cx| {
                    let len = e.value().len();
                    e.replace_text_in_ranges(&[(len..len, "\ndef extra():\n    pass\n".into())], window, cx);
                }));
            }
            let grew = until(&this, cx, 5, |w, cx| shape(w, cx).ends_with(",main,extra")).await;
            report.push((grew, "a new function shows up as it's typed".into()));
            if let Some(e) = editor.clone() {
                let _ = this.update_in(cx, |_, window, cx| e.update(cx, |e, cx| e.set_value("", window, cx)));
            }
            let empty = until(&this, cx, 5, |w, cx| w.outline_items(cx).is_empty()).await;
            report.push((empty, "clearing the file empties it".into()));

            // Picking an entry moves the cursor there.
            if let Some(e) = editor.clone() {
                let _ = this.update_in(cx, |_, window, cx| e.update(cx, |e, cx| e.set_value("x = 1\n\ndef late():\n    pass\n", window, cx)));
            }
            let line = this.update(cx, |w, cx| w.outline_items(cx).first().map(|i| i.line)).ok().flatten().unwrap_or(0);
            let _ = this.update_in(cx, |w, window, cx| w.go_to(line, 1, window, cx));
            let at = this.update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).cursor_position().line + 1)).ok().flatten();
            report.push((line == 3 && at == Some(3), format!("an entry's line is where the cursor goes ({line}, {at:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-outline-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            // Not the Quit action: it asks about the edited file.
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}
