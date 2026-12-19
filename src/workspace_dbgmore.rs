//! Self-test for debugging C# (netcoredbg) end to end.

use gpui_kit::*;

use super::{Workspace, debug_glue::Status};

impl Workspace {
    /// `--selftest-csharp`: writes `$TMPDIR/qstar-csharp-report.txt`.
    pub(super) fn csharp_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-cs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(
            dir.join("App.csproj"),
            "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework><Nullable>enable</Nullable></PropertyGroup></Project>\n",
        )
        .unwrap();
        std::fs::write(dir.join("Program.cs"), "int a = 2;\nint b = 3;\nint sum = a + b;\nSystem.Console.WriteLine($\"sum={sum}\");\n").unwrap();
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
            let file = dir.join("Program.cs");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(file.clone(), window, cx));
            let opened = wait_for(&this, cx, 10, |this| this.active_path().as_deref() == Some(file.as_path())).await;
            let lang = this.update(cx, |this, _| this.active.map(|ix| this.buffers[ix].language.clone())).ok().flatten();
            report.push((opened && lang.as_deref() == Some("csharp"), format!("Program.cs opens as C# ({lang:?})")));
            let id = this.update(cx, |this, _| this.active.map(|ix| this.buffers[ix].id)).unwrap().unwrap();
            let _ = this.update(cx, |this, cx| this.dbg_toggle_breakpoint(id, 3, cx));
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
                stopped && at.as_ref().is_some_and(|(_, l)| *l == 4),
                format!("F5 builds with dotnet and stops on line 4 ({at:?}){}", if stopped { String::new() } else { format!(" {tail:?}") }),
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
            let _ = std::fs::write(std::env::temp_dir().join("qstar-csharp-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
