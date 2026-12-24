//! `qstar --selftest-features`: drives the split editor, the change peek,
//! gutter clicks, breakpoints and real debug sessions (lldb-dap) inside the
//! running app, writes a report and quits.

use crate::util::Canonical as _;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{GutterClick, GutterLane, RopeExt as _};
use gpui_kit::*;

use super::{Workspace, debug_glue::Status};

const MAIN_C: &str = "#include <stdio.h>\nint add(int a, int b) {\n    int sum = a + b;\n    return sum;\n}\nint main(void) {\n    int x = 2;\n    int y = add(x, 3);\n    printf(\"y=%d\\n\", y);\n    return 0;\n}\n";
const APP_PY: &str = "def greet(name):\n    message = \"hi \" + name\n    return message\n\nresult = greet(\"qstar\")\nprint(result)\n";
const APP_JS: &str = "function add(a, b) {\n  const sum = a + b;\n  return sum;\n}\nconst total = add(2, 3);\nconsole.log(`total=${total}`);\n";
const APP_TS: &str = "function scale(n: number, by: number): number {\n  const out: number = n * by;\n  return out;\n}\nconst big: number = scale(7, 6);\nconsole.log(`big=${big}`);\n";
const MAIN_RS: &str = "fn main() {\n    let v = vec![1, 2, 3];\n    let total: i32 = v.iter().sum();\n    println!(\"total={total}\");\n}\n";

/// Where a click `x` into the gutter lands on line `row` (0-based).
fn gutter_point(editor: &Entity<gpui_kit::component::input::EditorState>, row: usize, x: Pixels, cx: &App) -> Option<Point<Pixels>> {
    let e = editor.read(cx);
    let start = e.text().line_start_offset(row);
    let line = e.range_to_bounds(&(start..start))?;
    Some(point(e.input_bounds().left() + x, line.top() + (line.bottom() - line.top()) / 2.))
}

/// A real mouse click, through the window's normal event dispatch.
fn click(cx: &mut AsyncWindowContext, p: Point<Pixels>) {
    let _ = cx.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, modifiers: Modifiers::default(), click_count: 1, first_mouse: false }),
            cx,
        );
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: Modifiers::default(), click_count: 1 }), cx);
    });
}

impl Workspace {
    pub(super) fn features_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = std::env::temp_dir().join(format!("qstar-features-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("rs/src")).unwrap();
        let dir = base.canon().unwrap();
        let w = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        w("main.c", MAIN_C);
        w("notes.txt", "one\ntwo\nthree\n");
        w("a.py", "print('hi')\n");
        w("rs/Cargo.toml", "[package]\nname = \"sumdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
        w("rs/src/main.rs", MAIN_RS);
        w("app.py", APP_PY);
        w("app.js", APP_JS);
        w("app.ts", APP_TS);
        let git = |args: &[&str]| crate::util::cmd("git").args(args).current_dir(&dir).output().map(|o| o.status.success()).unwrap_or(false);
        let _ = git(&["init", "-q"]) && git(&["add", "."]) && git(&["-c", "user.name=QStar Test", "-c", "user.email=qstar@test", "commit", "-qm", "first"]);
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let c = dir.join("main.c");
            let notes = dir.join("notes.txt");
            let py = dir.join("a.py");
            let id_of = |this: &Workspace, p: &std::path::Path| this.buffers.iter().find(|b| b.path.as_deref() == Some(p)).map(|b| b.id);

            // ------------------------------------------------ split editor
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_path(c.clone(), window, cx);
                this.open_path(notes.clone(), window, cx);
            });
            wait(400).await;
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::split_glue::SplitEditor), cx));
            wait(100).await;
            let (split, panes, focused) = this
                .update(cx, |this, _| {
                    let c_id = id_of(this, &c);
                    let n_id = id_of(this, &notes);
                    (this.split, this.pane_active == [c_id, n_id], this.focused_pane)
                })
                .unwrap();
            report.push((split && panes && focused == 1, format!("⌘\\ splits: notes.txt on the right, main.c on the left (split {split}, panes {panes}, focused {focused})")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.focus_pane(0, window, cx);
                this.open_path(py.clone(), window, cx);
            });
            wait(200).await;
            let (py_pane, active_ok) = this
                .update(cx, |this, _| {
                    let b = this.buffers.iter().find(|b| b.path.as_deref() == Some(py.as_path())).unwrap();
                    (b.pane, this.active.map(|a| this.buffers[a].id) == Some(b.id))
                })
                .unwrap();
            report.push((py_pane == 0 && active_ok, format!("a file opened while the left side is focused opens on the left (pane {py_pane})")));
            let _ = this.update_in(cx, |this, window, cx| {
                let n = id_of(this, &notes).unwrap();
                this.move_tab(n, 0, None, window, cx);
            });
            wait(100).await;
            let (split, all_left) = this.update(cx, |this, _| (this.split, this.buffers.iter().all(|b| b.pane == 0))).unwrap();
            report.push((!split && all_left, format!("moving the right side's last tab back closes the split (split {split})")));
            // Split again, then close the right side's only tab.
            let _ = this.update_in(cx, |this, window, cx| {
                let n = id_of(this, &notes).unwrap();
                let ix = this.buffers.iter().position(|b| b.id == n).unwrap();
                this.activate(ix, window, cx);
                window.dispatch_action(Box::new(super::split_glue::SplitEditor), cx);
            });
            wait(100).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let n = id_of(this, &notes).unwrap();
                let ix = this.buffers.iter().position(|b| b.id == n).unwrap();
                this.close_tab(ix, window, cx);
            });
            wait(100).await;
            let (split, shown) = this.update(cx, |this, _| (this.split, this.pane_active[0].is_some() && this.active.is_some())).unwrap();
            report.push((!split && shown, format!("closing the right side's last tab closes the split and keeps a tab focused (split {split})")));

            // ------------------------------------------------ change peek
            let _ = this.update_in(cx, |this, window, cx| this.open_path(c.clone(), window, cx));
            wait(300).await;
            let (c_id, editor) = this.update(cx, |this, _| this.active_text()).unwrap().unwrap();
            // Change line 3 and add a line after line 1.
            let _ = this.update_in(cx, |_, window, cx| {
                editor.update(cx, |e, cx| {
                    let text = e.value().to_string();
                    let at = text.find("a + b;").unwrap() + "a + b".len();
                    e.replace_text_in_ranges(&[(at..at, " + 0".into())], window, cx);
                    let at = text.find('\n').unwrap() + 1;
                    e.replace_text_in_ranges(&[(at..at, "// added\n".into())], window, cx);
                })
            });
            // Wait for the committed version to load.
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(5) {
                wait(150).await;
                let ready = this.update(cx, |this, _| this.ext.get(&c_id).is_some_and(|s| matches!(s.head, Some(Some(_))))).unwrap_or(false);
                if ready {
                    break;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| this.peek_at_line(c_id, 3, window, cx));
            let peek = this.update(cx, |this, _| this.peek.as_ref().map(|p| (p.old_text.clone(), p.new_text.clone(), p.index, p.total))).unwrap();
            report.push((
                peek == Some(("    int sum = a + b;\n".into(), "    int sum = a + b + 0;\n".into(), 2, 2)),
                format!("peek shows the committed line for a change: {peek:?}"),
            ));
            // A real click on the change bar (through the editor's gutter).
            let _ = this.update(cx, |this, _| this.peek = None);
            let clicked = match this.update(cx, |_, cx| gutter_point(&editor, 1, px(12.), cx)).unwrap() {
                Some(p) => {
                    click(cx, p);
                    true
                }
                None => false,
            };
            wait(150).await;
            let peek = this.update(cx, |this, _| this.peek.as_ref().map(|p| (p.new_text.clone(), p.old_text.is_empty()))).unwrap();
            report.push((clicked && peek == Some(("// added\n".into(), true)), format!("clicking the gutter bar of an added line opens its peek: {peek:?}")));
            // Revert it from the peek.
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::peek_glue::RevertChange), cx));
            wait(100).await;
            let value = this.update(cx, |_, cx| editor.read(cx).value().to_string()).unwrap();
            report.push((value == MAIN_C.replace("a + b;", "a + b + 0;"), "Revert puts back exactly that change, nothing else".into()));
            // ⌥F5 finds the remaining change, Revert again restores HEAD.
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::peek_glue::NextChange), cx));
            wait(100).await;
            let found = this.update(cx, |this, _| this.peek.as_ref().map(|p| (p.index, p.total))).unwrap();
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::peek_glue::RevertChange), cx));
            wait(100).await;
            let value = this.update(cx, |_, cx| editor.read(cx).value().to_string()).unwrap();
            report.push((found == Some((1, 1)) && value == MAIN_C, format!("⌥F5 then Revert restores the committed file ({found:?})")));
            // Undo brings the change back (Revert is one undoable edit).
            let _ = this.update_in(cx, |_, window, cx| editor.update(cx, |e, cx| e.perform_undo(window, cx)));
            wait(50).await;
            let value = this.update(cx, |_, cx| editor.read(cx).value().to_string()).unwrap();
            report.push((value.contains("a + b + 0;"), "undo after Revert brings the change back".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                editor.update(cx, |e, cx| e.set_value(MAIN_C, window, cx));
                if let Some(ix) = this.buffers.iter().position(|b| b.id == c_id) {
                    this.save_buffer(ix, false, window, cx);
                }
            });
            wait(200).await;

            // ------------------------------------------------ breakpoints
            // A real click in the dot lane of line 3.
            if let Some(p) = this.update(cx, |_, cx| gutter_point(&editor, 2, px(4.), cx)).unwrap() {
                click(cx, p);
            }
            wait(150).await;
            let (lines, cursor_line) = this.update(cx, |this, cx| (this.dbg_lines(&c, cx), editor.read(cx).cursor_position().line)).unwrap();
            report.push((lines == vec![3], format!("clicking left of line 3 adds a breakpoint ({lines:?}), caret stays (line {})", cursor_line + 1)));
            // Breakpoints follow edits above them.
            let _ = this.update_in(cx, |_, window, cx| editor.update(cx, |e, cx| e.replace_text_in_ranges(&[(0..0, "// top\n".into())], window, cx)));
            wait(50).await;
            let moved = this.update(cx, |this, cx| this.dbg_lines(&c, cx)).unwrap();
            let _ = this.update_in(cx, |_, window, cx| editor.update(cx, |e, cx| e.perform_undo(window, cx)));
            wait(50).await;
            let back = this.update(cx, |this, cx| this.dbg_lines(&c, cx)).unwrap();
            report.push((moved == vec![4] && back == vec![3], format!("a breakpoint moves with the line ({moved:?} after an edit above, {back:?} after undo)")));
            // F9 on another line, then off again.
            let _ = this.update_in(cx, |this, window, cx| {
                this.on_gutter_click(c_id, GutterClick { line: 6, lane: GutterLane::Dots }, window, cx);
            });
            let two = this.update(cx, |this, cx| this.dbg_lines(&c, cx)).unwrap();
            let _ = this.update_in(cx, |this, window, cx| {
                this.on_gutter_click(c_id, GutterClick { line: 6, lane: GutterLane::Dots }, window, cx);
            });
            let one = this.update(cx, |this, cx| this.dbg_lines(&c, cx)).unwrap();
            report.push((two == vec![3, 7] && one == vec![3], format!("toggling a second breakpoint on and off ({two:?} → {one:?})")));

            // ------------------------------------------------ debugging C
            async fn wait_for(
                this: &WeakEntity<Workspace>,
                cx: &mut AsyncWindowContext,
                secs: u64,
                f: impl Fn(&Workspace) -> bool,
            ) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |this, _| f(this)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(100)).await;
                }
                false
            }
            let paused_at = |this: &Workspace| -> Option<(String, u32)> {
                let s = this.debug.session.as_ref()?;
                if !matches!(s.status, Status::Paused(_)) {
                    return None;
                }
                let f = s.frames.iter().find(|f| Some(f.id) == s.frame)?;
                Some((f.name.clone(), f.line))
            };
            let var = |this: &Workspace, name: &str| -> Option<String> {
                let s = this.debug.session.as_ref()?;
                s.vars.values().flatten().find(|v| v.name == name).map(|v| v.value.clone())
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let ix = this.buffers.iter().position(|b| b.id == c_id).unwrap();
                this.activate(ix, window, cx);
                this.dbg_start(window, cx);
            });
            let stopped = wait_for(&this, cx, 60, |this| paused_at(this).is_some()).await;
            let at = this.update(cx, |this, _| paused_at(this)).unwrap();
            report.push((stopped && at.as_ref().is_some_and(|(n, l)| n.contains("add") && *l == 3), format!("F5 builds main.c and stops at the breakpoint: {at:?}")));
            let got = wait_for(&this, cx, 10, |this| var(this, "a").is_some() && var(this, "b").is_some()).await;
            let (a, b) = this.update(cx, |this, _| (var(this, "a"), var(this, "b"))).unwrap();
            report.push((got && a.as_deref() == Some("2") && b.as_deref() == Some("3"), format!("locals: a = {a:?}, b = {b:?}")));
            let exec = this
                .update(cx, |this, cx| this.debug.marks.get(&c_id).map(|m| m.exec_line_ranges(cx)).unwrap_or_default())
                .unwrap();
            let line3 = MAIN_C.match_indices('\n').nth(1).map(|(i, _)| i + 1).unwrap();
            report.push((exec.first().is_some_and(|r| r.start == line3), format!("the current line is highlighted ({exec:?})")));
            // Step over: now on line 4, and `sum` has its value.
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::debug_glue::StepOver), cx));
            let stepped = wait_for(&this, cx, 15, |this| paused_at(this).is_some_and(|(_, l)| l == 4)).await;
            let got = wait_for(&this, cx, 10, |this| var(this, "sum").is_some()).await;
            let sum = this.update(cx, |this, _| var(this, "sum")).unwrap();
            report.push((stepped && got && sum.as_deref() == Some("5"), format!("F10 steps to line 4; sum = {sum:?}")));
            // Evaluate in the console.
            let _ = this.update(cx, |this, cx| this.dbg_evaluate("a * 10 + b".into(), cx));
            let evaluated = wait_for(&this, cx, 10, |this| this.debug.console.iter().any(|(k, t)| *k == super::debug_glue::LineKind::Result && (t.trim() == "23" || t.trim().ends_with("= 23")))).await;
            let tail = this.update(cx, |this, _| this.debug.console.iter().rev().take(6).map(|(k, t)| format!("{k:?}:{t}")).collect::<Vec<_>>()).unwrap();
            report.push((evaluated, format!("the debug console evaluates a * 10 + b = 23 {}", if evaluated { String::new() } else { format!("{tail:?}") })));
            // Step out returns to main; continue runs to the end.
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::debug_glue::StepOut), cx));
            let out = wait_for(&this, cx, 15, |this| paused_at(this).is_some_and(|(n, _)| n.contains("main"))).await;
            report.push((out, format!("⇧F11 steps out to main ({:?})", this.update(cx, |this, _| paused_at(this)).unwrap())));
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::debug_glue::StartDebugging), cx));
            let ended = wait_for(&this, cx, 20, |this| this.debug.session.is_none()).await;
            let printed = this.update(cx, |this, _| this.debug.console.iter().any(|(_, t)| t.contains("y=5"))).unwrap();
            report.push((ended && printed, format!("F5 continues to the end; output y=5 in the console (ended {ended}, printed {printed})")));
            let cleared = this
                .update(cx, |this, cx| this.debug.marks.get(&c_id).map(|m| m.exec_line_ranges(cx).is_empty()).unwrap_or(false))
                .unwrap();
            report.push((cleared, "the current-line highlight is gone after the session".into()));

            // Stop in the middle of a session.
            let _ = this.update_in(cx, |this, window, cx| this.dbg_start(window, cx));
            let stopped = wait_for(&this, cx, 60, |this| paused_at(this).is_some()).await;
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::debug_glue::StopDebugging), cx));
            let gone = wait_for(&this, cx, 6, |this| this.debug.session.is_none()).await;
            let leftover = crate::util::cmd("pgrep").args(["-f", "qstar-debug/main"]).output().map(|o| !o.stdout.is_empty()).unwrap_or(false);
            report.push((stopped && gone && !leftover, format!("⇧F5 stops a paused session and ends the program (stopped {stopped}, ended {gone}, left running {leftover})")));

            // ------------------------------------------------ debugging Rust
            let rs = dir.join("rs/src/main.rs");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(rs.clone(), window, cx));
            wait(400).await;
            let rs_id = this.update(cx, |this, _| id_of(this, &rs)).unwrap().unwrap();
            let _ = this.update(cx, |this, cx| this.dbg_toggle_breakpoint(rs_id, 3, cx));
            let _ = this.update_in(cx, |this, window, cx| this.dbg_start(window, cx));
            let stopped = wait_for(&this, cx, 180, |this| paused_at(this).is_some()).await;
            let at = this.update(cx, |this, _| paused_at(this)).unwrap();
            let got = wait_for(&this, cx, 10, |this| var(this, "total").is_some()).await;
            let total = this.update(cx, |this, _| var(this, "total")).unwrap();
            let v = this.update(cx, |this, _| var(this, "v")).unwrap();
            report.push((
                stopped && got && at.as_ref().is_some_and(|(_, l)| *l == 4) && total.as_deref() == Some("6") && v.as_deref().is_some_and(|v| v.contains("size=3")),
                format!("Rust: cargo builds, stops on line 4, total = {total:?}, v = {v:?}"),
            ));
            // A macro line has several code locations; keep going until the end.
            let mut ended = false;
            for _ in 0..5 {
                let _ = this.update_in(cx, |this, window, cx| this.dbg_start_or_continue(window, cx));
                ended = wait_for(&this, cx, 10, |this| this.debug.session.as_ref().is_none_or(|s| matches!(s.status, Status::Paused(_)) && s.frame.is_some())).await
                    && this.update(cx, |this, _| this.debug.session.is_none()).unwrap();
                if ended {
                    break;
                }
            }
            let printed = this.update(cx, |this, _| this.debug.console.iter().any(|(_, t)| t.contains("total=6"))).unwrap();
            let tail = this.update(cx, |this, _| this.debug.console.iter().rev().take(15).map(|(k, t)| format!("{k:?}:{t}")).collect::<Vec<_>>()).unwrap();
            let status = this.update(cx, |this, _| this.debug.session.as_ref().map(|s| format!("{:?} {:?}", s.status, s.frames.first()))).unwrap();
            report.push((ended && printed, format!("Rust: runs to the end, prints total=6 (ended {ended}, printed {printed}) {}", if ended && printed { String::new() } else { format!("{status:?} {tail:?}") })));

            // ------------------------------------------- Python, JS, TS
            // Each: breakpoint on line 3, F5 (installing the adapter through
            // the panel's Install button if it's missing), check a local,
            // continue to the end and check the output.
            for (file, var_name, want, output) in [
                ("app.py", "message", "'hi qstar'", "hi qstar"),
                ("app.js", "sum", "5", "total=5"),
                ("app.ts", "out", "42", "big=42"),
            ] {
                let path = dir.join(file);
                let _ = this.update_in(cx, |this, window, cx| this.open_path(path.clone(), window, cx));
                wait(400).await;
                let id = this.update(cx, |this, _| id_of(this, &path)).unwrap().unwrap();
                let _ = this.update(cx, |this, cx| this.dbg_toggle_breakpoint(id, 2, cx));
                let _ = this.update_in(cx, |this, window, cx| this.dbg_start(window, cx));
                wait(300).await;
                let missing = this.update(cx, |this, _| this.debug.missing.clone()).unwrap();
                if let Some(m) = missing {
                    let _ = this.update_in(cx, |this, window, cx| this.dbg_install(window, cx));
                    let installed = wait_for(&this, cx, 300, |this| this.debug.busy.is_none() && this.debug.missing.is_none()).await;
                    report.push((installed, format!("{file}: Install Debugger installs {m:?} and starts the session")));
                }
                let stopped = wait_for(&this, cx, 90, |this| paused_at(this).is_some()).await;
                let at = this.update(cx, |this, _| paused_at(this)).unwrap();
                let got = wait_for(&this, cx, 15, |this| var(this, var_name).is_some()).await;
                let value = this.update(cx, |this, _| var(this, var_name)).unwrap();
                let tail = this.update(cx, |this, _| this.debug.console.iter().rev().take(8).map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
                report.push((
                    stopped && got && at.as_ref().is_some_and(|(_, l)| *l == 3) && value.as_deref() == Some(want),
                    format!("{file}: stops on line 3 ({at:?}), {var_name} = {value:?}{}", if stopped { String::new() } else { format!(" {tail:?}") }),
                ));
                let mut ended = false;
                for _ in 0..4 {
                    let _ = this.update_in(cx, |this, window, cx| this.dbg_start_or_continue(window, cx));
                    ended = wait_for(&this, cx, 15, |this| this.debug.session.as_ref().is_none_or(|s| matches!(s.status, Status::Paused(_)) && s.frame.is_some())).await
                        && this.update(cx, |this, _| this.debug.session.is_none()).unwrap();
                    if ended {
                        break;
                    }
                }
                let printed = this.update(cx, |this, _| this.debug.console.iter().any(|(_, t)| t.contains(output))).unwrap();
                report.push((ended && printed, format!("{file}: runs to the end and prints {output} (ended {ended}, printed {printed})")));
                if !ended {
                    let _ = this.update(cx, |this, cx| this.dbg_stop(cx));
                    let _ = wait_for(&this, cx, 6, |this| this.debug.session.is_none()).await;
                }
            }

            // Breakpoints are remembered for the next launch.
            let saved = this.update(cx, |this, _| this.session.borrow().breakpoints.get(&c).cloned()).unwrap();
            report.push((saved == Some(vec![3]), format!("breakpoints are saved in the session ({saved:?})")));
            // The window layout is saved for the next launch.
            let saved_windows = this.update(cx, |this, _| this.session.borrow().windows.clone()).unwrap();
            report.push((saved_windows.iter().any(|w| w.folder.as_deref() == Some(dir.as_path()) && w.bounds.is_some()), format!("the window and its folder are saved ({} window(s))", saved_windows.len())));

            // Quit with a paused session: nothing may keep running (checked
            // after exit by the caller with pgrep).
            let js = dir.join("app.js");
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_path(js.clone(), window, cx);
                this.dbg_start(window, cx);
            });
            let paused = wait_for(&this, cx, 60, |this| paused_at(this).is_some()).await;
            report.push((paused, "a JavaScript session is paused before quitting".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            log::info!("selftest: {} passed, {failed} failed", report.len() - failed);
            let _ = std::fs::write(std::env::temp_dir().join("qstar-features-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            // Quit the way ⌘Q does.
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }

    /// `qstar --selftest-update`, with `QSTAR_UPDATE_FEED` serving a newer
    /// release and `QSTAR_UPDATE_APP` naming a stand-in QStar.app: finds the
    /// update and offers it (automatic installs off), then installs it on
    /// its own (on), refuses to restart over unsaved changes, then restarts
    /// (the caller checks the stand-in app was opened).
    pub(super) fn update_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::update::{self, State};
        let app = std::path::PathBuf::from(std::env::var_os("QSTAR_UPDATE_APP").expect("QSTAR_UPDATE_APP"));
        let file = std::env::temp_dir().join(format!("qstar-update-note-{}.txt", std::process::id()));
        std::fs::write(&file, "draft\n").unwrap();
        let file = file.canon().unwrap();
        self.open_path(file.clone(), window, cx);
        // This process only (nothing is written to settings.json).
        let auto = |on: bool, cx: &mut App| {
            let mut settings = crate::settings::Settings::get(cx).clone();
            settings.auto_update = on;
            cx.set_global(settings);
        };
        auto(false, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&State) -> bool) -> State {
                let started = Instant::now();
                loop {
                    let s = cx.update(|_, cx| update::state(cx)).unwrap_or(State::Idle);
                    if f(&s) || started.elapsed() > Duration::from_secs(secs) {
                        return s;
                    }
                    smol::Timer::after(Duration::from_millis(100)).await;
                }
            }
            let notes = |cx: &mut AsyncWindowContext| cx.update(|window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap_or(0);
            smol::Timer::after(Duration::from_millis(500)).await;

            let before = notes(cx);
            let _ = cx.update(|_, cx| update::check(cx, true));
            let s = until(cx, 20, |s| matches!(s, State::Available(_))).await;
            report.push((matches!(&s, State::Available(r) if r.version == "9.9.9"), format!("finds the newer release ({s:?})")));
            smol::Timer::after(Duration::from_millis(300)).await;
            let after = notes(cx);
            report.push((after > before, format!("a notice offers the update ({before} → {after} notices)")));

            report.push((update::bundle_version(&app).as_deref() != Some("9.9.9"), "nothing is installed until asked".into()));

            // Automatic installs on: the next timed check installs it, with
            // no click (the Update button runs the same install).
            let _ = cx.update(|_, cx| {
                auto(true, cx);
                update::check(cx, false);
            });
            let s = until(cx, 20, |s| matches!(s, State::Installing(_) | State::Ready(_))).await;
            // A Homebrew that doesn't trust QStar: it is asked for, not done.
            if std::env::var_os("QSTAR_UPDATE_BREW").is_some() {
                let s = until(cx, 20, |s| matches!(s, State::Available(_) | State::Ready(_))).await;
                smol::Timer::after(Duration::from_millis(1500)).await;
                let notice = cx.update(|_, cx| cx.global::<update::Updater>().last_notice).ok().flatten();
                let trusted = app.with_file_name("trusted").exists();
                report.push((
                    matches!(s, State::Available(_)) && notice == Some("Homebrew needs your OK") && !trusted,
                    format!("a cask Homebrew doesn't trust is asked about first ({s:?}, notice {notice:?}, trusted {trusted})"),
                ));
                smol::Timer::after(Duration::from_secs(std::env::var("QSTAR_UPDATE_LOOK").ok().and_then(|s| s.parse().ok()).unwrap_or(0))).await;
                let _ = cx.update(|_, cx| cx.defer(update::trust_and_install));
                until(cx, 20, |s| matches!(s, State::Ready(_))).await;
                report.push((app.with_file_name("trusted").exists(), "Trust and Update trusts it and goes on".into()));
            }
            report.push((matches!(s, State::Installing(_) | State::Ready(_)), format!("with automatic installs on, the check installs it by itself ({s:?})")));
            let s = until(cx, 120, |s| matches!(s, State::Ready(_))).await;
            let version = update::bundle_version(&app);
            let notice = cx.update(|_, cx| cx.global::<update::Updater>().last_notice).ok().flatten();
            report.push((
                matches!(s, State::Ready(_)) && version.as_deref() == Some("9.9.9") && notice == Some("Update ready"),
                format!("installs it in place of the app and offers Restart ({s:?}, app is {version:?}, notice {notice:?})"),
            ));

            // Unsaved changes: restarting must not quit.
            let marked = this
                .update(cx, |this, _| {
                    let b = this.buffers.iter_mut().find(|b| b.path.as_deref() == Some(file.as_path()))?;
                    b.dirty = true;
                    Some(this.unsaved_count())
                })
                .ok()
                .flatten();
            if marked != Some(1) {
                report.push((false, format!("couldn't mark the test file unsaved ({marked:?})")));
            }
            let _ = cx.update(|_, cx| cx.defer(update::restart));
            smol::Timer::after(Duration::from_millis(1500)).await;
            let still = cx.update(|_, cx| update::state(cx)).unwrap_or(State::Idle);
            let notice = cx.update(|_, cx| cx.global::<update::Updater>().last_notice).ok().flatten();
            let shown = notes(cx);
            report.push((
                matches!(still, State::Ready(_)) && notice == Some("Not restarted") && shown >= 1,
                format!("doesn't restart over an unsaved file, and says why (notice {notice:?}, {shown} shown)"),
            ));
            let _ = this.update(cx, |this, _| this.buffers.iter_mut().for_each(|b| b.dirty = false));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-update-report.txt"), out);
            let _ = std::fs::remove_file(&file);
            // Restart for real: QStar quits and the (stand-in) app opens.
            if failed == 0 {
                let _ = cx.update(|_, cx| cx.defer(update::restart));
            } else {
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
            }
        })
        .detach();
    }

    /// `qstar --selftest-misc`: extension replies with several edits, and
    /// the unsaved-changes dialog on ⌘Q and on a window's close button. Ends
    /// by pressing Enter (Save All), so QStar saves and quits; the caller
    /// checks the file on disk.
    pub(super) fn misc_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt as _;
        let dir = std::env::temp_dir().join(format!("qstar-misc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canon().unwrap();
        let file = dir.join("draft.txt");
        std::fs::write(&file, "abc\n").unwrap();
        // This process only (nothing is written to settings.json): no
        // auto-save, so the edit stays unsaved until the dialog saves it.
        let mut settings = crate::settings::Settings::get(cx).clone();
        settings.auto_save = false;
        settings.format_on_save = false;
        cx.set_global(settings);
        self.set_root(Some(dir.clone()), window, cx);
        self.open_path(file.clone(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            wait(500).await;
            let (id, editor) = this.update(cx, |this, _| this.active_text()).unwrap().unwrap();

            // An extension reply with two edits applies both.
            let _ = this.update_in(cx, |this, window, cx| {
                editor.update(cx, |e, cx| e.set_selected_range(1..2, cx));
                let sent = Some(editor.read(cx).value().to_string());
                let actions = vec![
                    crate::plugins::Action::ReplaceSelection { text: "B".into() },
                    crate::plugins::Action::Insert { text: "!".into() },
                ];
                this.apply_plugin_actions("Test", Some(id), sent, actions, window, cx);
            });
            wait(200).await;
            let text = this.update(cx, |_, cx| editor.read(cx).value().to_string()).unwrap();
            report.push((text == "aB!c\n", format!("an extension reply with two edits applies both ({text:?})")));

            let dirty = this.update(cx, |this, _| this.unsaved().total()).unwrap();
            let has_dialog = |cx: &mut AsyncWindowContext| cx.update(|window, cx| window.has_active_dialog(cx)).unwrap_or(false);
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let Ok(k) = Keystroke::parse(k) else { return };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            };

            // ⌘Q with an unsaved file asks instead of quitting.
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
            wait(600).await;
            let asking = has_dialog(cx);
            let on_disk = std::fs::read_to_string(&file).unwrap_or_default();
            report.push((dirty == 1 && asking && on_disk == "abc\n", format!("⌘Q with an unsaved file asks first (unsaved {dirty}, dialog {asking}, disk {on_disk:?})")));

            // Esc keeps working: no quit, nothing saved or lost.
            key(cx, "escape");
            wait(600).await;
            let still = this.update(cx, |this, _| this.unsaved().total()).unwrap();
            let closed = !has_dialog(cx);
            report.push((closed && still == 1, format!("Esc closes the dialog and keeps the change (dialog closed {closed}, unsaved {still})")));

            // The close button asks the same way.
            let handle = cx.update(|window, _| window.window_handle()).unwrap();
            let may_close = cx.update(|_, cx| super::should_close(handle, cx)).unwrap();
            wait(600).await;
            let asking = has_dialog(cx);
            report.push((!may_close && asking, format!("closing the window with an unsaved file asks first (closed {may_close}, dialog {asking})")));
            key(cx, "escape");
            wait(600).await;

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-misc-report.txt"), out);
            // ⌘Q again and Enter (Save All): QStar saves draft.txt and quits.
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
            wait(600).await;
            key(cx, "enter");
        })
        .detach();
    }

    /// `qstar --selftest-remote` against a real SSH server, with
    /// QSTAR_TEST_SSH (host), QSTAR_TEST_SSH_DIR (folder on it, holding
    /// app.py = "v1"), and shell lines QSTAR_TEST_SSH_STOP / _START (take
    /// the server fully offline / back) and QSTAR_TEST_SSH_RUN (prefix that
    /// runs a command on the server). Connects, saves, saves while the
    /// server is down, and checks a pull never overwrites the unsent save.
    pub(super) fn remote_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is required"));
        let (host, dir) = (env("QSTAR_TEST_SSH"), env("QSTAR_TEST_SSH_DIR"));
        let (stop, start, run) = (env("QSTAR_TEST_SSH_STOP"), env("QSTAR_TEST_SSH_START"), env("QSTAR_TEST_SSH_RUN"));
        let sh = |line: &str| {
            crate::util::cmd("/bin/sh")
                .arg("-c")
                .arg(line)
                .output()
                .map(|o| (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)))
                .unwrap_or((false, String::new()))
        };
        let on_server = move |cmd: &str| sh(&format!("{run} {}", crate::remote::sh_quote(cmd)));
        let q = |p: &str| crate::remote::sh_quote(p);
        self.open_remote(host, None, dir.clone(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |this, _| f(this)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(100)).await;
                }
                false
            }
            let connected = until(&this, cx, 40, |w| w.remote.target.is_some() && w.remote.busy.is_none()).await;
            let mirror = this
                .update(cx, |w, _| match &w.remote.target {
                    Some(super::remote_glue::Target::Ssh(t)) => Some(t.mirror.clone()),
                    _ => None,
                })
                .ok()
                .flatten();
            let local = mirror.as_ref().map(|m| m.join("app.py"));
            let first = local.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
            report.push((connected && first.as_deref() == Some("v1\n"), format!("connects and mirrors the folder (connected {connected}, app.py {first:?})")));
            let Some((mirror, local)) = mirror.zip(local) else { return finish(report, cx) };

            // Edit and save: the save goes to the server.
            let save = |text: &'static str, this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                let local = local.clone();
                let _ = this.update_in(cx, |w, window, cx| {
                    w.open_path(local.clone(), window, cx);
                    let Some(ix) = w.buffers.iter().position(|b| b.path.as_deref() == Some(local.as_path())) else { return };
                    if let Some(editor) = w.buffers[ix].editor().cloned() {
                        editor.update(cx, |e, cx| e.set_value(text, window, cx));
                    }
                    w.save_buffer(ix, false, window, cx);
                });
            };
            save("v2 saved online\n", &this, cx);
            let uploaded = until(&this, cx, 20, |w| w.remote.pushing == 0).await;
            let (_, server) = on_server(&format!("cat {}", q(&format!("{dir}/app.py"))));
            report.push((uploaded && server == "v2 saved online\n", format!("a save uploads to the server (server has {server:?})")));

            // Server offline: the save fails, is remembered, and a pull refuses.
            let (stopped, out) = sh(&stop);
            save("v3 saved offline\n", &this, cx);
            let done = until(&this, cx, 30, |w| w.remote.pushing == 0).await;
            let pending = crate::remote::pending(&mirror);
            report.push((stopped && done && pending == vec!["app.py".to_string()], format!("a save while the server is down is kept for later (stopped {stopped} {out}, pending {pending:?})")));
            let _ = this.update_in(cx, |w, window, cx| w.pull_from_host(window, cx));
            let _ = until(&this, cx, 40, |w| w.remote.busy.is_none()).await;
            let kept = std::fs::read_to_string(&local).unwrap_or_default();
            report.push((kept == "v3 saved offline\n" && crate::remote::pending(&mirror).len() == 1, format!("pulling while offline changes nothing here (app.py {kept:?})")));

            // Back online, with a newer copy and a new file on the server.
            let (started, out) = sh(&start);
            let (changed, _) = on_server(&format!("printf 'v4 changed on server\\n' > {} && printf 'hi\\n' > {}", q(&format!("{dir}/app.py")), q(&format!("{dir}/new.txt"))));
            let _ = this.update_in(cx, |w, window, cx| w.pull_from_host(window, cx));
            let pulled = until(&this, cx, 60, |w| w.remote.busy.is_none()).await;
            let mine = std::fs::read_to_string(&local).unwrap_or_default();
            let (_, theirs) = on_server(&format!("cat {}", q(&format!("{dir}/app.py"))));
            let new_here = std::fs::read_to_string(mirror.join("new.txt")).unwrap_or_default();
            report.push((
                started && changed && pulled && mine == "v3 saved offline\n" && theirs == "v3 saved offline\n" && new_here == "hi\n" && crate::remote::pending(&mirror).is_empty(),
                format!("back online, the kept save goes up before the pull, and new files come down (started {started} {out}; here {mine:?}, server {theirs:?}, new.txt {new_here:?})"),
            ));

            // The file list's rename, new file/folder and Move to Trash reach the server.
            use crate::explorer::ExplorerEvent as E;
            let emit = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, e: E| {
                let _ = this.update(cx, |w, cx| w.explorer.update(cx, |_, cx| cx.emit(e)));
            };
            let _ = std::fs::rename(mirror.join("new.txt"), mirror.join("it's renamed.txt"));
            emit(&this, cx, E::Renamed(mirror.join("new.txt"), mirror.join("it's renamed.txt")));
            let _ = std::fs::create_dir_all(mirror.join("made"));
            emit(&this, cx, E::Created(mirror.join("made"), true));
            let _ = std::fs::write(mirror.join("made/empty.py"), "");
            emit(&this, cx, E::Created(mirror.join("made/empty.py"), false));
            let synced = until(&this, cx, 20, |w| w.remote.pushing == 0).await;
            let (_, listing) = on_server(&format!("cd {} && ls -1 . made", q(&dir)));
            let renamed = listing.lines().any(|l| l == "it's renamed.txt") && !listing.lines().any(|l| l == "new.txt");
            let made = listing.contains("made:\nempty.py");
            report.push((synced && renamed && made, format!("renaming and new files and folders in the file list happen on the server too ({listing:?})")));
            let _ = std::fs::remove_file(mirror.join("it's renamed.txt"));
            emit(&this, cx, E::Deleted(mirror.join("it's renamed.txt")));
            let synced = until(&this, cx, 20, |w| w.remote.pushing == 0).await;
            let (gone, _) = on_server(&format!("test ! -e {}", q(&format!("{dir}/it's renamed.txt"))));
            let (_, trashed) = on_server("cat \"${XDG_DATA_HOME:-$HOME/.local/share}/Trash/files/it's renamed.txt\"");
            report.push((synced && gone && trashed == "hi\n", format!("Move to Trash moves it to the server's Trash, not away for good (gone {gone}, in Trash {trashed:?})")));
            let _ = this.update_in(cx, |w, window, cx| w.pull_from_host(window, cx));
            let pulled = until(&this, cx, 60, |w| w.remote.busy.is_none()).await;
            let back = mirror.join("it's renamed.txt").exists() || mirror.join("new.txt").exists();
            report.push((pulled && !back && mirror.join("made/empty.py").is_file(), format!("a pull afterwards agrees with the file list (deleted file back: {back})")));
            finish(report, cx);

            fn finish(report: Vec<(bool, String)>, cx: &mut AsyncWindowContext) {
                let failed = report.iter().filter(|(ok, _)| !ok).count();
                let mut out = String::new();
                for (ok, line) in &report {
                    out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
                }
                out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
                let _ = std::fs::write(std::env::temp_dir().join("qstar-remote-report.txt"), out);
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
            }
        })
        .detach();
    }

    /// `qstar --selftest-collab-host` / `--selftest-collab-guest`: two QStar
    /// processes in one Live Share session, coordinating through files in
    /// QSTAR_TEST_COLLAB (the host shares its `project` folder there). Both
    /// edit at once, the guest saves, the guest asks for files the host
    /// didn't list, and the guest's copy must start no git or language
    /// server. Each writes `<role>-report` there and quits.
    pub(super) fn collab_selftest(&mut self, host: bool, window: &mut Window, cx: &mut Context<Self>) {
        let coord = std::path::PathBuf::from(std::env::var("QSTAR_TEST_COLLAB").expect("QSTAR_TEST_COLLAB"));
        let project = coord.join("project").canon().unwrap_or(coord.join("project"));
        if host {
            self.set_root(Some(project.clone()), window, cx);
        }
        const START: &str = "hello\n";
        const FINAL: &str = "HOST hello\nGUEST\n";
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let flag = |name: &str| coord.join(name);
            let wait_file = async |name: &str, secs: u64| {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if coord.join(name).exists() {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            };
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
            let text_of = |w: &Workspace, path: &std::path::Path, cx: &App| -> Option<String> {
                let b = w.buffers.iter().find(|b| b.path.as_deref() == Some(path))?;
                Some(b.editor()?.read(cx).value().to_string())
            };
            let edit = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: std::path::PathBuf, at_end: bool, text: &'static str| {
                let _ = this.update_in(cx, |w, window, cx| {
                    let Some(editor) = w.buffers.iter().find(|b| b.path.as_deref() == Some(path.as_path())).and_then(|b| b.editor().cloned()) else { return };
                    editor.update(cx, |e, cx| {
                        let at = if at_end { e.value().len() } else { 0 };
                        e.replace_text_in_ranges(&[(at..at, text.to_string())], window, cx);
                    });
                });
            };

            if host {
                let notes = project.join("notes.txt");
                let indexed = until(&this, cx, 30, |w, _| w.files_index.iter().any(|f| f == "notes.txt")).await;
                let listed = this.update(cx, |w, _| w.files_index.clone()).unwrap_or_default();
                let _ = this.update_in(cx, |w, window, cx| w.start_sharing(window, cx));
                let invite = this.update(cx, |w, _| w.collab_probe().0).ok().flatten();
                report.push((indexed && invite.is_some() && !listed.iter().any(|f| f == "secret.txt"), format!("shares the folder (invite {invite:?}; ignored secret.txt not listed: {listed:?})")));
                let Some(invite) = invite else { return collab_finish(true, &coord, report, cx) };
                let _ = std::fs::write(flag("invite"), &invite);
                let joined = until(&this, cx, 30, |w, _| w.collab_probe().1.len() == 1).await;
                report.push((joined, format!("the guest joins ({:?})", this.update(cx, |w, _| w.collab_probe().1).unwrap_or_default())));
                // A Python file starts its language server here, on the host
                // (so the guest's check below can fail).
                let _ = this.update_in(cx, |w, window, cx| w.open_path(project.join("app.py"), window, cx));
                let lsp_here = until(&this, cx, 30, |w, _| !w.lsp.is_empty()).await;
                let servers: Vec<&str> = this.update(cx, |w, _| w.lsp.keys().copied().collect()).unwrap_or_default();
                report.push((lsp_here, format!("on the host, app.py starts a language server ({servers:?})")));
                let _ = this.update_in(cx, |w, window, cx| w.open_path(notes.clone(), window, cx));
                let _ = wait_file("guest-opened", 30).await;
                let _ = std::fs::write(flag("go"), "");
                edit(&this, cx, notes.clone(), false, "HOST ");
                let met = until(&this, cx, 20, |w, cx| text_of(w, &notes, cx).as_deref() == Some(FINAL)).await;
                let mine = this.update(cx, |w, cx| text_of(w, &notes, cx)).ok().flatten();
                report.push((met, format!("edits made at once on both sides meet here ({mine:?})")));
                let _ = wait_file("guest-saved", 30).await;
                let started = Instant::now();
                let mut disk = String::new();
                while started.elapsed() < Duration::from_secs(10) {
                    disk = std::fs::read_to_string(&notes).unwrap_or_default();
                    if disk == FINAL {
                        break;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                report.push((disk == FINAL, format!("the guest's save writes the host's file ({disk:?})")));
                let _ = wait_file("guest-done", 40).await;
                let left = until(&this, cx, 15, |w, _| w.collab_probe().1.is_empty()).await;
                let secret = std::fs::read_to_string(project.join("secret.txt")).unwrap_or_default();
                report.push((left && secret == "TOPSECRET\n", format!("the guest leaves; secret.txt untouched ({secret:?})")));
                let _ = this.update_in(cx, |w, window, cx| w.end_session(false, window, cx));
            } else {
                let _ = wait_file("invite", 60).await;
                let invite = std::fs::read_to_string(flag("invite")).unwrap_or_default();
                let _ = this.update_in(cx, |w, window, cx| w.join_link(invite.clone(), window, cx));
                let joined = until(&this, cx, 30, |w, cx| {
                    let (_, _, root) = w.collab_probe();
                    root.is_some_and(|r| w.root(cx).as_deref() == Some(r.as_path()) && r.join("notes.txt").exists())
                })
                .await;
                let mirror = this.update(cx, |w, _| w.collab_probe().2).ok().flatten();
                report.push((joined, format!("joins with the invite link {invite} (copy in {mirror:?})")));
                let Some(mirror) = mirror else { return collab_finish(false, &coord, report, cx) };
                let notes = mirror.join("notes.txt");
                let _ = this.update_in(cx, |w, window, cx| w.open_path(notes.clone(), window, cx));
                let got = until(&this, cx, 20, |w, cx| text_of(w, &notes, cx).as_deref() == Some(START)).await;
                report.push((got, format!("opening a file fetches it from the host ({:?})", this.update(cx, |w, cx| text_of(w, &notes, cx)).ok().flatten())));
                let _ = std::fs::write(flag("guest-opened"), "");
                let _ = wait_file("go", 30).await;
                edit(&this, cx, notes.clone(), true, "GUEST\n");
                let met = until(&this, cx, 20, |w, cx| text_of(w, &notes, cx).as_deref() == Some(FINAL)).await;
                let mine = this.update(cx, |w, cx| text_of(w, &notes, cx)).ok().flatten();
                report.push((met, format!("edits made at once on both sides meet here ({mine:?})")));
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(ix) = w.buffers.iter().position(|b| b.path.as_deref() == Some(notes.as_path())) {
                        w.save_buffer(ix, false, window, cx);
                    }
                });
                let _ = std::fs::write(flag("guest-saved"), "");
                // Ask for files the host didn't list, straight over the wire.
                let _ = this.update(cx, |w, _| {
                    if let Some(super::collab_glue::Role::Guest(g)) = &w.collab.role {
                        for path in ["secret.txt", ".git/config", "../outside.txt"] {
                            g.send(&crate::collab::Msg::Open { path: path.into() });
                        }
                    }
                });
                smol::Timer::after(Duration::from_secs(2)).await;
                let leaked: Vec<String> = ["secret.txt", ".git/config"]
                    .iter()
                    .filter(|p| std::fs::read_to_string(mirror.join(p)).is_ok_and(|t| !t.is_empty()))
                    .map(|p| p.to_string())
                    .collect();
                let still_in = this.update(cx, |w, _| w.collab.role.is_some()).unwrap_or(false);
                report.push((leaked.is_empty() && !mirror.join("secret.txt").exists() && still_in, format!("unlisted files never arrive, and the session carries on (leaked {leaked:?}, still in {still_in})")));
                let app = mirror.join("app.py");
                let _ = this.update_in(cx, |w, window, cx| w.open_path(app.clone(), window, cx));
                let fetched = until(&this, cx, 20, |w, cx| text_of(w, &app, cx).as_deref() == Some("x = 1\n")).await;
                smol::Timer::after(Duration::from_secs(6)).await;
                let quiet = this.update(cx, |w, _| (fetched && w.is_collab_copy(&app), w.branch.clone(), w.lsp.len())).ok();
                report.push((matches!(quiet, Some((true, None, 0))), format!("the copy runs no git or language server (copy, branch, servers: {quiet:?})")));
                let _ = this.update_in(cx, |w, window, cx| w.end_session(false, window, cx));
                let _ = std::fs::write(flag("guest-done"), "");
            }
            collab_finish(host, &coord, report, cx);

            fn collab_finish(host: bool, coord: &std::path::Path, report: Vec<(bool, String)>, cx: &mut AsyncWindowContext) {
                let failed = report.iter().filter(|(ok, _)| !ok).count();
                let mut out = String::new();
                for (ok, line) in &report {
                    out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
                }
                out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
                let _ = std::fs::write(coord.join(if host { "host-report" } else { "guest-report" }), out);
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
            }
        })
        .detach();
    }
}
