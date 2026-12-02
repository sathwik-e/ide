//! `qstar --selftest-features`: drives the split editor, the change peek,
//! gutter clicks, breakpoints and real debug sessions (lldb-dap) inside the
//! running app, writes a report and quits.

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
        let dir = base.canonicalize().unwrap();
        let w = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        w("main.c", MAIN_C);
        w("notes.txt", "one\ntwo\nthree\n");
        w("a.py", "print('hi')\n");
        w("rs/Cargo.toml", "[package]\nname = \"sumdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n");
        w("rs/src/main.rs", MAIN_RS);
        w("app.py", APP_PY);
        w("app.js", APP_JS);
        w("app.ts", APP_TS);
        let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&dir).output().map(|o| o.status.success()).unwrap_or(false);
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
            let leftover = std::process::Command::new("pgrep").args(["-f", "qstar-debug/main"]).output().map(|o| !o.stdout.is_empty()).unwrap_or(false);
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
    /// update, installs it, refuses to restart over unsaved changes, then
    /// restarts (the caller checks the stand-in app was opened).
    pub(super) fn update_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::update::{self, State};
        let app = std::path::PathBuf::from(std::env::var_os("QSTAR_UPDATE_APP").expect("QSTAR_UPDATE_APP"));
        let file = std::env::temp_dir().join(format!("qstar-update-note-{}.txt", std::process::id()));
        std::fs::write(&file, "draft\n").unwrap();
        let file = file.canonicalize().unwrap();
        self.open_path(file.clone(), window, cx);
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

            // The notice's Update button and the status bar run this.
            let _ = cx.update(|_, cx| cx.defer(update::install));
            let s = until(cx, 90, |s| matches!(s, State::Ready(_) | State::Available(_)) && !matches!(s, State::Installing(_))).await;
            let s = if matches!(s, State::Available(_)) { until(cx, 90, |s| matches!(s, State::Ready(_))).await } else { s };
            let version = update::bundle_version(&app);
            report.push((matches!(s, State::Ready(_)) && version.as_deref() == Some("9.9.9"), format!("installs it in place of the app ({s:?}, app is {version:?})")));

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
        let dir = dir.canonicalize().unwrap();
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
}
