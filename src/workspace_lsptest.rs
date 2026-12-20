//! `qstar --selftest-lsp-extras`: type hierarchy, outgoing calls and
//! semantic highlighting with clangd; renaming a file in the Explorer
//! updating `mod` lines and paths with rust-analyzer.

use std::time::{Duration, Instant};

use gpui_kit::*;
use serde_json::json;

use super::{LspEntry, Workspace, nav_glue::{ShowOutgoingCalls, ShowSubtypes, ShowSupertypes}};
use crate::explorer::ExplorerEvent;
use crate::lsp;

const SHAPES: &str = "struct Shape { virtual double area() const = 0; virtual ~Shape() {} };\n\
struct Square : Shape { double s = 1; double area() const override { return s * s; } };\n\
struct Circle : Shape { double r = 1; double area() const override { return 3.0 * r * r; } };\n\
double helper(double x) { return x * 2; }\n\
double total(const Shape &a) { return helper(a.area()) + helper(1); }\n\
int main() { Square q; return (int)total(q); }\n\
// See https://en.cppreference.com/w/cpp/language/virtual.\n";
const MAIN_RS: &str = "mod util;\n\nfn main() {\n    util::hi();\n}\n";
const UTIL_RS: &str = "pub fn hi() {\n    println!(\"hi\");\n}\n";

impl Workspace {
    pub(super) fn lsp_extras_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-lspx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("shapes.cpp"), SHAPES).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"lspx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), MAIN_RS).unwrap();
        std::fs::write(dir.join("src/util.rs"), UTIL_RS).unwrap();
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
            let escape = |cx: &mut AsyncWindowContext| {
                if let Ok(k) = Keystroke::parse("escape") {
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
            };
            // Ask, until the server answers with a list (it may still be
            // indexing); the list's heading and rows.
            async fn ask(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, action: fn() -> Box<dyn Action>, want: &str) -> (String, Vec<String>) {
                let mut last = (String::new(), Vec::new());
                for _ in 0..30 {
                    let _ = cx.update(|window, cx| window.dispatch_action(action(), cx));
                    let shown = until(this, cx, 4, |w, _| w.palette.is_some()).await;
                    if shown {
                        smol::Timer::after(Duration::from_millis(150)).await;
                        last = this
                            .update(cx, |w, cx| w.palette.as_ref().map(|p| (p.read(cx).placeholder(cx), p.read(cx).prompt_labels())).unwrap_or_default())
                            .unwrap_or_default();
                        let _ = this.update_in(cx, |w, window, cx| w.close_palette(window, cx));
                        if last.1.iter().any(|l| l.contains(want)) {
                            break;
                        }
                    }
                    smol::Timer::after(Duration::from_millis(700)).await;
                }
                last
            }

            // ---------------------------------------------- clangd: C++
            let cpp = dir.join("shapes.cpp");
            let ready = open_at(&this, cx, &cpp, SHAPES.find("Square :").unwrap() + 2).await;
            report.push((ready, "shapes.cpp starts clangd".into()));
            let tokens = until(&this, cx, 30, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).semantic_token_count() > 0)).await;
            let count = this.update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).semantic_token_count()).unwrap_or(0)).unwrap_or(0);
            report.push((tokens, format!("clangd's semantic highlighting arrives without an edit ({count} names colored)")));

            let count_now = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).semantic_token_count()).unwrap_or(0);
            let _ = cx.update(|_, cx| crate::settings::Settings::update(cx, |s| s.semantic_highlighting = false));
            let off = until(&this, cx, 5, |w, cx| count_now(w, cx) == 0).await;
            let _ = cx.update(|_, cx| crate::settings::Settings::update(cx, |s| s.semantic_highlighting = true));
            let back = until(&this, cx, 20, |w, cx| count_now(w, cx) > 0).await;
            report.push((off && back, format!("turning the setting off and on clears and brings back the colors in the open file (off {off}, on {back})")));

            // Colors while typing and through a reformat, checked in the
            // same update as the edit: before clangd could answer.
            let seamless = this.update_in(cx, |w, window, cx| {
                let e = w.active_editor()?.clone();
                let ix = w.active?;
                let covers = |e: &super::EditorState, word: &str| {
                    let text = e.text().to_string();
                    e.semantic_tokens().iter().filter(|(r, _)| text.get(r.clone()) == Some(word)).count()
                };
                let at = SHAPES.find("double helper").unwrap() + "double helper".len();
                let typed = e.update(cx, |e, cx| {
                    e.set_selected_range(at..at, cx);
                    e.replace_text_in_range(None, "s", window, cx);
                    let grew = covers(e, "helpers") == 1;
                    e.set_selected_range(at..at + 1, cx);
                    e.replace_text_in_range(None, "", window, cx);
                    grew && e.text().to_string() == SHAPES
                });
                let before = e.read(cx).semantic_token_count();
                let helpers_before = covers(e.read(cx), "helper");
                // What a formatter does: the same code, re-wrapped and re-indented.
                let formatted = SHAPES.replace("double helper(double x) { return x * 2; }", "double helper(double x)\n{\n    return x * 2;\n}");
                let id = w.buffers[ix].id;
                w.ext_replace_text(id, formatted, window, cx);
                let after = e.read(cx).semantic_token_count();
                let helpers_after = covers(e.read(cx), "helper");
                // Back to the file as it is on disk, for the checks below.
                w.ext_replace_text(id, SHAPES.to_string(), window, cx);
                w.buffers[ix].dirty = false;
                Some((typed, before, after, helpers_before, helpers_after))
            });
            let (typed, before, after, hb, ha) = seamless.ok().flatten().unwrap_or_default();
            report.push((typed, "a letter typed at the end of a colored name takes the name's color at once".into()));
            report.push((
                before > 0 && after == before && ha == hb && hb > 0,
                format!("a reformat keeps every color in place until clangd answers ({before} before, {after} after; helper {hb} → {ha})"),
            ));
            // The checks below start from the cursor in Square, with clangd
            // caught up on the text.
            let _ = open_at(&this, cx, &cpp, SHAPES.find("Square :").unwrap() + 2).await;
            let _ = until(&this, cx, 20, |w, cx| count_now(w, cx) > 0).await;
            wait(1500).await;

            let (head, rows) = ask(&this, cx, || Box::new(ShowSupertypes), "Shape").await;
            report.push((rows.iter().any(|r| r.starts_with("Shape")) && head.contains("Square"), format!("Supertypes of Square lists Shape ({head:?} {rows:?})")));

            let _ = open_at(&this, cx, &cpp, SHAPES.find("struct Shape").unwrap() + 8).await;
            let (head, rows) = ask(&this, cx, || Box::new(ShowSubtypes), "Circle").await;
            report.push((
                rows.iter().any(|r| r.starts_with("Square")) && rows.iter().any(|r| r.starts_with("Circle")),
                format!("Subtypes of Shape lists Square and Circle ({head:?} {rows:?})"),
            ));

            let _ = open_at(&this, cx, &cpp, SHAPES.find("total(const").unwrap() + 1).await;
            let (head, rows) = ask(&this, cx, || Box::new(ShowOutgoingCalls), "helper").await;
            report.push((
                rows.iter().any(|r| r.starts_with("helper")) && rows.iter().any(|r| r.starts_with("area")),
                format!("Outgoing calls of total lists helper and area ({head:?} {rows:?})"),
            ));
            // Picking a row opens it at the definition.
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ShowOutgoingCalls), cx));
            let _ = until(&this, cx, 10, |w, _| w.palette.is_some()).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(p) = &w.palette {
                    p.update(cx, |p, cx| p.set_query("helper", window, cx));
                }
            });
            wait(200).await;
            if let Ok(k) = Keystroke::parse("enter") {
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            }
            let helper_line = SHAPES[..SHAPES.find("double helper").unwrap()].lines().count() as u32;
            let jumped = until(&this, cx, 5, |w, cx| w.palette.is_none() && w.active_editor().is_some_and(|e| e.read(cx).cursor_position().line == helper_line)).await;
            report.push((jumped, "picking helper goes to its definition".into()));
            escape(cx);

            // ------------------------------------- web addresses in code
            // What Cmd-hover finds under the mouse: the address, for the
            // browser, even in a file with a language server…
            async fn link_at(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, offset: usize) -> Option<String> {
                let task = this
                    .update_in(cx, |w, window, cx| {
                        let editor = w.active_editor()?;
                        let provider = editor.read(cx).lsp().definition_provider.clone()?;
                        let text = editor.read(cx).text().clone();
                        Some(provider.definitions(&text, offset, window, cx))
                    })
                    .ok()
                    .flatten()?;
                task.await.ok()?.first().map(|l| l.target_uri.to_string())
            }
            let _ = open_at(&this, cx, &cpp, 0).await;
            let url = link_at(&this, cx, SHAPES.find("cppreference").unwrap()).await;
            report.push((
                url.as_deref() == Some("https://en.cppreference.com/w/cpp/language/virtual"),
                format!("Cmd-click on a web address in a C++ comment opens it, without the closing period ({url:?})"),
            ));
            // …and in a plain text file, which has none.
            let notes = dir.join("notes.txt");
            std::fs::write(&notes, "Design notes: http://localhost:8080/admin?tab=2 for now\n").unwrap();
            let p = notes.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(p, window, cx));
            let _ = until(&this, cx, 5, |w, cx| w.active_path().as_deref() == Some(notes.as_path()) && w.active_editor().is_some_and(|e| e.read(cx).lsp().definition_provider.is_some())).await;
            let url = link_at(&this, cx, "Design notes: http://loc".len()).await;
            let none = link_at(&this, cx, 2).await;
            report.push((
                url.as_deref() == Some("http://localhost:8080/admin?tab=2") && none.is_none(),
                format!("and in a plain text file, with nothing off the address ({url:?}, {none:?})"),
            ));

            // ---------------------------------- rust-analyzer: file rename
            let main_rs = dir.join("src/main.rs");
            let util_rs = dir.join("src/util.rs");
            let helpers_rs = dir.join("src/helpers.rs");
            let _ = open_at(&this, cx, &util_rs, 0).await;
            let ready = open_at(&this, cx, &main_rs, 0).await;
            report.push((ready, "main.rs starts rust-analyzer".into()));
            // Wait until rust-analyzer has loaded the crate: it answers a
            // rename question (which changes nothing) with edits.
            let client = this
                .update(cx, |w, _| w.lsp.get("rust-analyzer").and_then(|e| if let LspEntry::Ready(c) = e { Some(c.clone()) } else { None }))
                .ok()
                .flatten();
            let mut loaded = false;
            if let Some(client) = &client {
                let files = json!({ "files": [{ "oldUri": lsp::path_to_uri(&util_rs), "newUri": lsp::path_to_uri(&helpers_rs) }] });
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(150) {
                    if let Ok(v) = client.clone().request("workspace/willRenameFiles", files.clone()).await
                        && !v.is_null()
                        && v.to_string().contains("helpers")
                    {
                        loaded = true;
                        break;
                    }
                    wait(1000).await;
                }
            }
            report.push((loaded, "rust-analyzer offers to update what refers to util.rs".into()));
            let _ = this.update(cx, |w, cx| {
                w.explorer.update(cx, |_, cx| cx.emit(ExplorerEvent::RenameRequested(util_rs.clone(), helpers_rs.clone())));
            });
            let moved = until(&this, cx, 15, |_, _| helpers_rs.exists() && !util_rs.exists()).await;
            report.push((moved, "the file is renamed on disk".into()));
            let main_text = |w: &Workspace, cx: &App| w.buffers.iter().find(|b| b.path.as_deref() == Some(main_rs.as_path())).and_then(|b| b.editor()).map(|e| e.read(cx).value().to_string());
            let want = MAIN_RS.replace("util", "helpers");
            let updated = until(&this, cx, 10, |w, cx| main_text(w, cx).as_deref() == Some(want.as_str())).await;
            let disk = std::fs::read_to_string(&main_rs).unwrap_or_default();
            let clean = this.update(cx, |w, _| w.buffers.iter().any(|b| b.path.as_deref() == Some(main_rs.as_path()) && !b.dirty)).unwrap_or(false);
            report.push((updated && disk == want && clean, format!("main.rs's mod line and path follow, saved since it had no unsaved changes (disk {disk:?}, clean {clean})")));
            let tab = this
                .update(cx, |w, _| w.buffers.iter().find(|b| b.path.as_deref() == Some(helpers_rs.as_path())).map(|b| b.doc.is_some()))
                .ok()
                .flatten();
            report.push((tab == Some(true), format!("the open util.rs tab is now helpers.rs, still connected to rust-analyzer ({tab:?})")));

            // ------------------------------- Explorer: drag to a folder
            // (The drop calls `move_into`; dragging itself is GPUI's.)
            let docs = dir.join("docs");
            std::fs::create_dir_all(docs.join("old")).unwrap();
            let moved_notes = docs.join("notes.txt");
            let (n, d) = (notes.clone(), docs.clone());
            let _ = this.update_in(cx, |w, window, cx| w.explorer.update(cx, |e, cx| e.move_into(&n, &d, window, cx)));
            let moved = until(&this, cx, 10, |w, _| {
                moved_notes.exists() && !notes.exists() && w.buffers.iter().any(|b| b.path.as_deref() == Some(moved_notes.as_path()))
            })
            .await;
            report.push((moved, "dropping notes.txt on docs moves it there, and its open tab follows".into()));
            let into_itself = crate::explorer::move_refusal(&docs, &docs.join("old"));
            std::fs::write(dir.join("notes.txt"), "another").unwrap();
            let taken = crate::explorer::move_refusal(&dir.join("notes.txt"), &docs);
            let same = crate::explorer::move_refusal(&moved_notes, &docs);
            report.push((
                into_itself.as_deref() == Some("A folder can't go inside itself.")
                    && taken.as_deref() == Some("\u{201c}notes.txt\u{201d} already exists there.")
                    && same.as_deref() == Some(""),
                format!("a folder can't go inside itself, nothing is replaced, and a drop where it already is does nothing ({into_itself:?}, {taken:?}, {same:?})"),
            ));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-lsp-extras-report.txt"), out);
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
