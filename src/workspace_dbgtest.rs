//! `qstar --selftest-debugger`: conditional breakpoints, hit counts,
//! logpoints, watch expressions, Run to Cursor and launch.json/tasks.json,
//! end to end with LLDB on a small C program.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::{
    Workspace,
    debug_glue::{BpSetting, LineKind, Status},
};
use crate::settings::BreakpointMeta;

const LOOP_C: &str = "#include <stdio.h>\nint main(void) {\n    int sum = 0;\n    for (int i = 0; i < 5; i++) {\n        sum += i;\n    }\n    printf(\"sum=%d\\n\", sum);\n    return 0;\n}\n";

impl Workspace {
    pub(super) fn debugger_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-debugger-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(".vscode")).unwrap();
        let dir = base.canon().unwrap();
        let w = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        w("loop.c", LOOP_C);
        w(
            ".vscode/tasks.json",
            "{\n  // builds the program\n  \"version\": \"2.0.0\",\n  \"tasks\": [\n    {\"label\": \"build\", \"type\": \"shell\", \"command\": \"clang\", \"args\": [\"-g\", \"-O0\", \"-o\", \"${workspaceFolder}/loop\", \"${workspaceFolder}/loop.c\"]},\n  ],\n}\n",
        );
        w(
            ".vscode/launch.json",
            "{\n  \"version\": \"0.2.0\",\n  \"configurations\": [\n    {\"name\": \"Loop\", \"type\": \"lldb\", \"request\": \"launch\", \"program\": \"${workspaceFolder}/loop\", \"cwd\": \"${workspaceFolder}\", \"preLaunchTask\": \"build\"},\n  ],\n}\n",
        );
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
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let file = dir.join("loop.c");
            let paused_line = |w: &Workspace| -> Option<u32> {
                let s = w.debug.session.as_ref()?;
                if !matches!(s.status, Status::Paused(_)) {
                    return None;
                }
                s.frames.iter().find(|f| Some(f.id) == s.frame).map(|f| f.line)
            };
            let var = |w: &Workspace, name: &str| -> Option<String> { w.debug.session.as_ref()?.vars.values().flatten().find(|v| v.name == name).map(|v| v.value.clone()) };
            let watch = |w: &Workspace, e: &str| -> Option<String> { w.debug.session.as_ref()?.watch.get(e)?.as_ref().ok().map(|v| v.0.clone()) };
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                if let Ok(k) = Keystroke::parse(k) {
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
            };
            let act = |cx: &mut AsyncWindowContext, a: Box<dyn Action>| {
                let _ = cx.update(|window, cx| window.dispatch_action(a, cx));
            };
            let cond = |c: &str| BreakpointMeta { condition: Some(c.into()), ..Default::default() };

            let f = file.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(f, window, cx));
            // The editor is ready for breakpoints once it has its marks.
            until(&this, cx, 10, |w, _, _| w.active.and_then(|ix| w.buffers.get(ix)).is_some_and(|b| b.editor().is_some() && w.debug.marks.contains_key(&b.id))).await;

            // ------------------------------------------- conditions follow edits
            let _ = this.update(cx, |w, cx| w.dbg_set_setting(&file, 5, BpSetting::Condition, Some("i == 3".into()), cx));
            let bps = this.update(cx, |w, cx| w.dbg_bps(&file, cx)).unwrap_or_default();
            report.push((bps == vec![(5, cond("i == 3"))], format!("a conditional breakpoint goes on line 5 ({bps:?})")));
            let editor = this.update(cx, |w, _| w.active_editor()).ok().flatten();
            if let Some(e) = editor.clone() {
                let _ = this.update_in(cx, |_, window, cx| e.update(cx, |e, cx| e.replace_text_in_ranges(&[(0..0, "// added\n".into())], window, cx)));
            }
            wait(100).await;
            let bps = this.update(cx, |w, cx| w.dbg_bps(&file, cx)).unwrap_or_default();
            report.push((bps == vec![(6, cond("i == 3"))], format!("a line added above moves it to line 6 and the condition goes with it ({bps:?})")));
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.active {
                    w.save_buffer(ix, false, window, cx);
                }
            });
            let stored = until(&this, cx, 5, |w, _, _| w.session.borrow().breakpoint_meta.get(&file).and_then(|m| m.get(&6)).and_then(|m| m.condition.clone()).as_deref() == Some("i == 3")).await;
            report.push((stored, "saving stores the condition with the new line".into()));

            // ---------------------------------------------------- tasks.json
            let tasks = this.update(cx, |w, cx| w.all_tasks(&dir, cx)).unwrap_or_default();
            let build = tasks.iter().find(|t| t.label == "build").map(|t| t.command.clone()).unwrap_or_default();
            report.push((build.contains("clang -g -O0 -o") && build.contains(&format!("{}/loop.c", dir.display())), format!("Run Task lists tasks.json's build with its variables filled in ({build})")));

            // ----------------------------------- launch.json, asked once, F5
            act(cx, Box::new(super::debug_glue::StartDebugging));
            let asked = until(&this, cx, 10, |_, window, cx| gpui_kit::component::WindowExt::has_active_dialog(window, cx)).await;
            report.push((asked, "F5 with a launch.json asks before running the project's configuration and task".into()));
            wait(200).await;
            key(cx, "enter");
            let stopped = until(&this, cx, 180, |w, _, _| paused_line(w).is_some()).await;
            let built = this.update(cx, |w, _| w.debug.console.iter().any(|(_, t)| t.starts_with("> build:"))).unwrap_or(false);
            let _ = until(&this, cx, 10, |w, _, _| var(w, "i").is_some() && var(w, "sum").is_some()).await;
            let (line, i, sum) = this.update(cx, |w, _| (paused_line(w), var(w, "i"), var(w, "sum"))).unwrap_or_default();
            let tail = this.update(cx, |w, _| w.debug.console.iter().rev().take(8).map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap_or_default();
            report.push((
                stopped && built && line == Some(6) && i.as_deref() == Some("3") && sum.as_deref() == Some("3"),
                format!("the preLaunchTask builds, then it pauses on line 6 only once i == 3 (built {built}, line {line:?}, i {i:?}, sum {sum:?}){}", if stopped { String::new() } else { format!(" {tail:?}") }),
            ));

            // ---------------------------------------------------------- watch
            let _ = this.update(cx, |w, cx| w.dbg_add_watch("sum * 10", cx));
            let watched = until(&this, cx, 10, |w, _, _| watch(w, "sum * 10").as_deref() == Some("30")).await;
            report.push((watched, format!("a watch shows sum * 10 = 30 ({:?})", this.update(cx, |w, _| watch(w, "sum * 10")).ok().flatten())));
            act(cx, Box::new(super::debug_glue::StepOver));
            let updated = until(&this, cx, 15, |w, _, _| watch(w, "sum * 10").as_deref() == Some("60")).await;
            report.push((updated, format!("after a step it shows 60 ({:?})", this.update(cx, |w, _| watch(w, "sum * 10")).ok().flatten())));

            // ------------------------------------- logpoint and Run to Cursor
            let _ = this.update(cx, |w, cx| {
                w.dbg_set_setting(&file, 6, BpSetting::Condition, None, cx);
                w.dbg_set_setting(&file, 6, BpSetting::Log, Some("i is {i}".into()), cx);
            });
            let _ = this.update_in(cx, |w, window, cx| w.go_to(8, 1, window, cx));
            act(cx, Box::new(super::debug_glue::RunToCursor));
            let reached = until(&this, cx, 20, |w, _, _| paused_line(w) == Some(8)).await;
            let _ = until(&this, cx, 10, |w, _, _| var(w, "sum").is_some()).await;
            let sum = this.update(cx, |w, _| var(w, "sum")).ok().flatten();
            report.push((reached && sum.as_deref() == Some("10"), format!("Run to Cursor runs to line 8 (sum {sum:?}), past the logpoint without pausing")));
            let logged = this.update(cx, |w, _| w.debug.console.iter().any(|(_, t)| t.contains("i is 4"))).unwrap_or(false);
            report.push((logged, "the logpoint logs \u{201c}i is 4\u{201d} in the console".into()));
            let lines = this.update(cx, |w, cx| w.dbg_lines(&file, cx)).unwrap_or_default();
            report.push((lines == vec![6], format!("Run to Cursor's stop isn't kept as a breakpoint ({lines:?})")));
            act(cx, Box::new(super::debug_glue::StartDebugging));
            let ended = until(&this, cx, 20, |w, _, _| w.debug.session.is_none()).await;
            let printed = this.update(cx, |w, _| w.debug.console.iter().any(|(k, t)| *k != LineKind::Input && t.contains("sum=10"))).unwrap_or(false);
            report.push((ended && printed, format!("F5 continues to the end: sum=10 (ended {ended}, printed {printed})")));

            // ------------------------------------------------------ hit count
            let _ = this.update(cx, |w, cx| {
                w.dbg_set_setting(&file, 6, BpSetting::Log, None, cx);
                w.dbg_set_setting(&file, 6, BpSetting::Hit, Some("3".into()), cx);
            });
            act(cx, Box::new(super::debug_glue::StartDebugging));
            let no_dialog = !this.update_in(cx, |_, window, cx| gpui_kit::component::WindowExt::has_active_dialog(window, cx)).unwrap_or(true);
            let stopped = until(&this, cx, 120, |w, _, _| paused_line(w).is_some()).await;
            let _ = until(&this, cx, 10, |w, _, _| var(w, "i").is_some()).await;
            let (line, i) = this.update(cx, |w, _| (paused_line(w), var(w, "i"))).unwrap_or_default();
            report.push((no_dialog && stopped && line == Some(6) && i.as_deref() == Some("2"), format!("a hit count of 3 pauses the third time, i == 2; no question the second time (asked again {}, line {line:?}, i {i:?})", !no_dialog)));
            let summary = super::debug_glue::bp_summary(&BreakpointMeta { condition: Some("i > 1".into()), hit: Some("2".into()), log: None });
            report.push((summary == "when i > 1 · hit 2", format!("the Breakpoints list says what a breakpoint does ({summary})")));
            act(cx, Box::new(super::debug_glue::StopDebugging));
            let gone = until(&this, cx, 10, |w, _, _| w.debug.session.is_none()).await;
            report.push((gone, "⇧F5 stops it".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-debugger-report.txt"), out);
            let _ = this.update(cx, |w, _| {
                let mut s = w.session.borrow_mut();
                s.breakpoints.remove(&file);
                s.breakpoint_meta.remove(&file);
                s.watches.retain(|x| x != "sum * 10");
                s.save();
            });
            let _ = std::fs::remove_dir_all(&dir);
            act(cx, Box::new(super::Quit));
        })
        .detach();
    }
}
