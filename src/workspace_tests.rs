//! Run the test at the cursor, or every test in the file, in Run's
//! terminal: from the Run menu, ⌥⌘T, ⌘. in a test, or the breadcrumbs'
//! Run test button. `testing.rs` finds the tests and builds the command.

use std::{path::Path, rc::Rc};

use gpui_kit::component::{
    WindowExt as _,
    input::{CodeActionProvider, EditorState},
    notification::Notification,
};
use gpui_kit::*;
use lsp_types::{CodeAction, CodeActionKind};
use serde_json::json;

use super::{Settings, Workspace};
use crate::runner::Shell;
use crate::testing;

struct TestNotice;

impl Workspace {
    /// Run the test around the cursor (or, with `all`, the file's tests).
    pub(super) fn run_tests(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let note = |text: String, window: &mut Window, cx: &mut App| {
            window.push_notification(Notification::info(text).title("Run Tests").id::<TestNotice>(), cx);
        };
        let Some(ix) = self.active else { return note("Open a test file first.".into(), window, cx) };
        let (Some(path), Some(editor)) = (self.buffers[ix].path.clone(), self.buffers[ix].editor().cloned()) else {
            return note("Save the file first, so its tests can run.".into(), window, cx);
        };
        let language = self.buffers[ix].language.clone();
        let (text, line) = {
            let e = editor.read(cx);
            (e.value().to_string(), e.cursor_position().line + 1)
        };
        let tests = testing::find(&text, &language, &path);
        let test = if all { None } else { testing::at(&tests, line).cloned() };
        if !all && test.is_none() {
            let text = if !testing::supported(&language, &path) {
                "QStar can't find tests in this kind of file yet. If the project has a test task, Run Task lists it.".to_string()
            } else if tests.is_empty() {
                "There are no tests in this file.".to_string()
            } else {
                format!("Put the cursor in a test, or use Run Tests in File ({} here).", tests.len())
            };
            return note(text, window, cx);
        }
        let root = self.root(cx).filter(|r| path.starts_with(r)).or_else(|| path.parent().map(Path::to_path_buf)).unwrap_or_default();
        let remote = self.remote_run_path(&path).is_some();
        let shell = if remote { Shell::Posix } else { Shell::LOCAL };
        let plan = match testing::plan(&path, &root, &text, &language, test.as_ref(), shell, !remote) {
            Ok(plan) => plan,
            Err(err) => return note(format!("{err}."), window, cx),
        };
        if self.buffers[ix].dirty && Settings::get(cx).runner_save_before_run {
            self.save_buffer(ix, false, window, cx);
        }
        log::info!("run tests: {} in {}", plan.command, plan.dir.display());
        if remote {
            // The folder as the server or container names it.
            let dir = self.remote_run_path(&plan.dir).unwrap_or_else(|| plan.dir.to_string_lossy().to_string());
            let line = Shell::Posix.in_dir(Path::new(&dir), &plan.command);
            if self.remote_run(&path, &line, window, cx) {
                return;
            }
        }
        self.with_tool(plan.tool, path, window, cx, move |this, window, cx| this.run_in_runner_terminal(Some(plan.dir), plan.command, window, cx));
    }
}

/// ⌘. in a test file: run the test around the cursor, or all of them.
pub struct TestActions {
    workspace: WeakEntity<Workspace>,
}

impl TestActions {
    pub fn new(workspace: WeakEntity<Workspace>) -> Rc<Self> {
        Rc::new(TestActions { workspace })
    }
}

impl CodeActionProvider for TestActions {
    fn id(&self) -> SharedString {
        "tests".into()
    }

    fn code_actions(&self, state: Entity<EditorState>, range: std::ops::Range<usize>, _: &mut Window, cx: &mut App) -> Task<anyhow::Result<Vec<CodeAction>>> {
        let Some(ws) = self.workspace.upgrade() else { return Task::ready(Ok(Vec::new())) };
        let Some(b) = ws.read(cx).buffers.iter().find(|b| b.editor() == Some(&state)) else { return Task::ready(Ok(Vec::new())) };
        let Some(path) = b.path.clone() else { return Task::ready(Ok(Vec::new())) };
        let language = b.language.clone();
        let text = state.read(cx).value().to_string();
        let line = text[..range.start.min(text.len())].matches('\n').count() as u32 + 1;
        let tests = testing::find(&text, &language, &path);
        let mut actions = Vec::new();
        if let Some(t) = testing::at(&tests, line) {
            let name = t.name.rsplit("::").next().unwrap_or(&t.name);
            actions.push(CodeAction {
                title: format!("Run Test {name}"),
                kind: Some(CodeActionKind::EMPTY),
                data: Some(json!({"all": false})),
                ..Default::default()
            });
        }
        if !tests.is_empty() {
            actions.push(CodeAction {
                title: format!("Run All {} Test{} in This File", tests.len(), if tests.len() == 1 { "" } else { "s" }),
                kind: Some(CodeActionKind::EMPTY),
                data: Some(json!({"all": true})),
                ..Default::default()
            });
        }
        Task::ready(Ok(actions))
    }

    fn perform_code_action(&self, _: Entity<EditorState>, action: CodeAction, _: bool, window: &mut Window, cx: &mut App) -> Task<anyhow::Result<()>> {
        let all = action.data.as_ref().and_then(|d| d["all"].as_bool()).unwrap_or(false);
        let ws = self.workspace.clone();
        // The editor is still updating (its menu called this): run after.
        window.spawn(cx, async move |cx| {
            cx.update(|window, cx| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |w, cx| w.run_tests(all, window, cx));
                }
            })?;
            Ok(())
        })
    }
}

impl Workspace {
    /// `qstar --selftest-tests`: runs one test and a file's tests in a real
    /// Cargo crate and a pytest file through the Run menu's actions and ⌘.,
    /// reading the results from the terminal. Writes
    /// $TMPDIR/qstar-tests-report.txt and quits.
    pub(super) fn tests_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        const LIB: &str = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds() {\n        assert_eq!(add(2, 2), 4);\n    }\n\n    #[test]\n    fn adds_negatives() {\n        assert_eq!(add(-2, -2), -4);\n    }\n}\n";
        const PY: &str = "def total(xs):\n    return sum(xs)\n\n\ndef test_total():\n    assert total([1, 2]) == 3\n\n\ndef test_empty():\n    assert total([]) == 0\n";
        let base = std::env::temp_dir().join(format!("qstar-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("calc/src")).unwrap();
        std::fs::create_dir_all(base.join("py/tests")).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("calc/Cargo.toml"), "[package]\nname = \"calc\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        std::fs::write(dir.join("calc/src/lib.rs"), LIB).unwrap();
        std::fs::write(dir.join("py/pyproject.toml"), "[tool.pytest.ini_options]\n").unwrap();
        std::fs::write(dir.join("py/tests/test_cart.py"), PY).unwrap();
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
                    smol::Timer::after(Duration::from_millis(200)).await;
                }
                false
            }
            let output = |w: &Workspace, cx: &App| {
                w.runner_terminal
                    .and_then(|id| w.terminals.iter().find(|t| t.entity_id() == id))
                    .map(|t| t.read(cx).text())
                    .unwrap_or_default()
            };
            let open_at = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: std::path::PathBuf, line: u32| {
                let _ = this.update_in(cx, |w, window, cx| {
                    w.open_path(path, window, cx);
                    w.go_to(line, 5, window, cx);
                });
            };
            let clear = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                let _ = this.update(cx, |w, cx| {
                    if let Some(t) = w.runner_terminal.and_then(|id| w.terminals.iter().find(|t| t.entity_id() == id)) {
                        t.update(cx, |t, _| t.run("clear", false));
                    }
                });
            };

            // Rust: the test at the cursor, then the file's.
            open_at(&this, cx, dir.join("calc/src/lib.rs"), 11);
            wait(400).await;
            let crumb = this.update(cx, |w, _| w.crumbs.as_ref().map(|c| c.3.len())).ok().flatten();
            report.push((crumb == Some(2), format!("the breadcrumbs know the file's tests ({crumb:?})")));
            let _ = this.update_in(cx, |w, window, cx| w.run_tests(false, window, cx));
            let one = until(&this, cx, 180, |w, cx| output(w, cx).contains("test result: ok. 1 passed")).await;
            let text = this.update(cx, |w, cx| output(w, cx)).unwrap_or_default();
            let ran = text.contains("tests::adds ... ok") && !text.contains("adds_negatives ... ok");
            report.push((one && ran, format!("Run Test at Cursor runs just tests::adds with cargo ({})", text.lines().filter(|l| l.contains("test ")).collect::<Vec<_>>().join(" | "))));
            clear(&this, cx);
            wait(500).await;
            let _ = this.update_in(cx, |w, window, cx| w.run_tests(true, window, cx));
            let both = until(&this, cx, 120, |w, cx| output(w, cx).contains("test result: ok. 2 passed")).await;
            report.push((both, "Run Tests in File runs both".into()));

            // Python: through ⌘. in the test.
            clear(&this, cx);
            open_at(&this, cx, dir.join("py/tests/test_cart.py"), 6);
            wait(600).await;
            let mut titles: Vec<String> = Vec::new();
            for _ in 0..5 {
                let key = Keystroke::parse(if cfg!(target_os = "macos") { "cmd-." } else { "ctrl-." }).unwrap();
                let _ = cx.update(|window, cx| window.dispatch_keystroke(key, cx));
                if until(&this, cx, 3, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).code_action_menu_state().open)).await {
                    titles = this
                        .update(cx, |w, cx| {
                            w.active_editor()
                                .map(|e| e.read(cx).code_action_menu_state().items.iter().map(|i| i.action.title.clone()).collect())
                                .unwrap_or_default()
                        })
                        .unwrap_or_default();
                    break;
                }
                wait(300).await;
            }
            let want = ["Run Test test_total", "Run All 2 Tests in This File"];
            report.push((want.iter().all(|w| titles.iter().any(|t| t == w)), format!("⌘. in a test offers to run it or the file's ({titles:?})")));
            wait(400).await;
            let enter = Keystroke::parse("enter").unwrap();
            let _ = cx.update(|window, cx| window.dispatch_keystroke(enter, cx));
            let py = until(&this, cx, 60, |w, cx| output(w, cx).contains("1 passed")).await;
            let text = this.update(cx, |w, cx| output(w, cx)).unwrap_or_default();
            let unchanged = this.update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).value().to_string())).ok().flatten();
            report.push((py && unchanged.as_deref() == Some(PY), format!("choosing it runs test_total with pytest, and types nothing ({:?})", text.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect::<Vec<_>>())));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-tests-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
