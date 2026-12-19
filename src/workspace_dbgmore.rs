//! Self-tests for debugging C# (netcoredbg) and Java (jdtls + java-debug)
//! end to end.

use gpui_kit::*;

use super::{Workspace, debug_glue::Status};

/// One language's end-to-end debug check: a project of `files`, a
/// breakpoint on `main`'s 0-based line `bp`, expecting a pause on 1-based
/// line `bp + 1`, `sum` = 5, and "sum=5" printed.
struct Case {
    tag: &'static str,
    language: &'static str,
    files: &'static [(&'static str, &'static str)],
    main: &'static str,
    bp: u32,
    how: &'static str,
}

impl Workspace {
    /// `--selftest-csharp`: writes `$TMPDIR/qstar-csharp-report.txt`.
    pub(super) fn csharp_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debug_case(
            Case {
                tag: "csharp",
                language: "csharp",
                files: &[
                    ("App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework><Nullable>enable</Nullable></PropertyGroup></Project>\n"),
                    ("Program.cs", "int a = 2;\nint b = 3;\nint sum = a + b;\nSystem.Console.WriteLine($\"sum={sum}\");\n"),
                ],
                main: "Program.cs",
                bp: 3,
                how: "builds with dotnet",
            },
            window,
            cx,
        );
    }

    /// `--selftest-java`: writes `$TMPDIR/qstar-java-report.txt`.
    pub(super) fn java_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debug_case(
            Case {
                tag: "java",
                language: "java",
                files: &[(
                    "Main.java",
                    "public class Main {\n    public static void main(String[] args) {\n        int a = 2, b = 3;\n        int sum = a + b;\n        System.out.println(\"sum=\" + sum);\n    }\n}\n",
                )],
                main: "Main.java",
                bp: 4,
                how: "builds with jdtls",
            },
            window,
            cx,
        );
    }

    fn debug_case(&mut self, case: Case, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-dbg-{}-{}", case.tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        for (name, text) in case.files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn wait_for(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace) -> bool) -> bool {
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
            let file = dir.join(case.main);
            let _ = this.update_in(cx, |this, window, cx| this.open_path(file.clone(), window, cx));
            let opened = wait_for(&this, cx, 10, |this| this.active_path().as_deref() == Some(file.as_path())).await;
            let lang = this.update(cx, |this, _| this.active.map(|ix| this.buffers[ix].language.clone())).ok().flatten();
            report.push((opened && lang.as_deref() == Some(case.language), format!("{} opens as {} ({lang:?})", case.main, case.language)));
            let id = this.update(cx, |this, _| this.active.map(|ix| this.buffers[ix].id)).unwrap().unwrap();
            let _ = this.update(cx, |this, cx| this.dbg_toggle_breakpoint(id, case.bp, cx));
            let _ = this.update_in(cx, |this, window, cx| this.dbg_start(window, cx));
            smol::Timer::after(Duration::from_millis(400)).await;
            if let Some(m) = this.update(cx, |this, _| this.debug.missing.clone()).unwrap() {
                let _ = this.update_in(cx, |this, window, cx| this.dbg_install(window, cx));
                let installed = wait_for(&this, cx, 300, |this| this.debug.busy.is_none() && this.debug.missing.is_none()).await;
                let tail = this.update(cx, |this, _| this.debug.console.iter().rev().take(6).map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
                report.push((installed, format!("Install Debugger installs {m:?} and starts the session {}", if installed { String::new() } else { format!("{tail:?}") })));
            }
            let stopped = wait_for(&this, cx, 180, |this| paused_at(this).is_some()).await;
            let at = this.update(cx, |this, _| paused_at(this)).unwrap();
            let tail = this.update(cx, |this, _| this.debug.console.iter().rev().take(10).map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
            report.push((
                stopped && at.as_ref().is_some_and(|(_, l)| *l == case.bp + 1),
                format!("F5 {} and stops on line {} ({at:?}){}", case.how, case.bp + 1, if stopped { String::new() } else { format!(" {tail:?}") }),
            ));
            let got = wait_for(&this, cx, 20, |this| var(this, "sum").is_some()).await;
            let sum = this.update(cx, |this, _| var(this, "sum")).unwrap();
            report.push((got && sum.as_deref() == Some("5"), format!("locals: sum = {sum:?}")));
            let mut ended = false;
            for _ in 0..4 {
                let _ = this.update_in(cx, |this, window, cx| this.dbg_start_or_continue(window, cx));
                ended = wait_for(&this, cx, 20, |this| this.debug.session.as_ref().is_none_or(|s| matches!(s.status, Status::Paused(_)) && s.frame.is_some())).await
                    && this.update(cx, |this, _| this.debug.session.is_none()).unwrap();
                if ended {
                    break;
                }
            }
            let printed = this.update(cx, |this, _| this.debug.console.iter().any(|(_, t)| t.contains("sum=5"))).unwrap();
            report.push((ended && printed, format!("runs to the end and prints sum=5 (ended {ended}, printed {printed})")));
            if !ended {
                let _ = this.update(cx, |this, cx| this.dbg_stop(cx));
            }

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join(format!("qstar-{}-report.txt", case.tag)), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
