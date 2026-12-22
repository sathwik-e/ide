//! Giving memory back after big tabs close, and `--selftest-memory`.

use std::time::Duration;

use gpui_kit::*;

use super::Workspace;

/// This process's memory in MiB (resident; the footprint on macOS).
pub fn rss_mib() -> f64 {
    #[cfg(target_os = "linux")]
    {
        if let Some(kb) = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()))
        {
            return kb / 1024.0;
        }
    }
    // macOS: the footprint (what Activity Monitor shows), which leaves out
    // memory already freed that the system can take back whenever it likes.
    #[cfg(target_os = "macos")]
    if let Some(mib) = std::process::Command::new("footprint")
        .args(["-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout).to_string();
            let after = text.split("Footprint: ").nth(1)?.to_string();
            let mut words = after.split_whitespace();
            let n: f64 = words.next()?.parse().ok()?;
            Some(match words.next()? {
                "KB" => n / 1024.0,
                "MB" => n,
                "GB" => n * 1024.0,
                _ => return None,
            })
        })
    {
        return mib;
    }
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok())
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

/// Hand freed memory back to the system. glibc keeps what a big file used
/// for the next allocation, so after closing one QStar's memory would never
/// come down; other allocators already give it back.
pub fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Once the closed tab's editor is dropped (at the end of this update),
/// hand its memory back, off the main thread.
pub fn release_freed_memory_soon(cx: &mut App) {
    if cfg!(all(target_os = "linux", target_env = "gnu")) {
        cx.background_spawn(async {
            smol::Timer::after(Duration::from_millis(400)).await;
            release_freed_memory();
        })
        .detach();
    }
}

/// Draw the window twice, as a visible window would be on its next frames
/// (two, since the frame before last is kept until the next one starts).
fn redraw(cx: &mut AsyncWindowContext) {
    for _ in 0..2 {
        let _ = cx.update(|window, cx| {
            let token = window.draw(cx);
            token.clear(cx);
        });
    }
}

impl Workspace {
    pub(super) fn memory_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = std::env::temp_dir().join(format!("qstar-memory-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut log = String::with_capacity(80 << 20);
        for i in 0..1_000_000 {
            log.push_str(&format!("2026-12-20 06:19:{:02}.{:03} INFO worker-{} handled request {i} in 12ms ok\n", i % 60, i % 1000, i % 8));
        }
        std::fs::write(dir.join("huge.log"), &log).unwrap();
        drop(log);
        std::fs::write(dir.join("longline.txt"), "x".repeat(2 << 20)).unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let mut report: Vec<(bool, String)> = Vec::new();
            wait(1500).await;
            // Opened and closed before it's ever drawn.
            std::fs::write(dir.join("small.txt"), "small\n").unwrap();
            let small = dir.join("small.txt");
            let quick = this
                .update_in(cx, |this, window, cx| {
                    this.open_path(small, window, cx);
                    let w = this.active_editor().map(|e| e.downgrade());
                    if let Some(ix) = this.active {
                        this.remove_buffer(ix, window, cx);
                    }
                    w
                })
                .ok()
                .flatten();
            wait(500).await;
            report.push((quick.as_ref().is_some_and(|w| w.upgrade().is_none()), "a tab closed before it's drawn is freed".into()));
            // Opened, drawn, closed.
            let small = dir.join("small.txt");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(small, window, cx));
            wait(800).await;
            let drawn = this
                .update_in(cx, |this, window, cx| {
                    let w = this.active_editor().map(|e| e.downgrade());
                    if let Some(ix) = this.active {
                        this.remove_buffer(ix, window, cx);
                    }
                    w
                })
                .ok()
                .flatten();
            redraw(cx);
            wait(800).await;
            #[cfg(gpui_leak_detection)]
            if let Some(w) = &drawn {
                if w.upgrade().is_some() {
                    w.assert_released();
                }
            }
            report.push((drawn.as_ref().is_some_and(|w| w.upgrade().is_none()), "a small tab closed after it's drawn is freed".into()));
            let start = rss_mib();
            let mut weak = Vec::new();
            for name in ["huge.log", "longline.txt"] {
                let p = dir.join(name);
                let _ = this.update_in(cx, |this, window, cx| this.open_path(p, window, cx));
                wait(1500).await;
                if let Some(e) = this.update(cx, |this, _| this.active_editor()).ok().flatten() {
                    weak.push(e.downgrade());
                }
            }
            // Scroll to the end so layout for the whole file is built.
            let _ = this.update_in(cx, |this, window, cx| this.go_to(1_000_000, 1, window, cx));
            wait(1000).await;
            let open = rss_mib();
            for _ in 0..2 {
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(ix) = this.active {
                        this.remove_buffer(ix, window, cx);
                    }
                });
                wait(300).await;
            }
            // A covered window isn't redrawn on macOS, and its last frame
            // still holds the closed editors: draw one, as showing it would.
            redraw(cx);
            wait(3000).await;
            let alive = weak.iter().filter(|w| w.upgrade().is_some()).count();
            report.push((weak.len() == 2 && alive == 0, format!("closing the tabs frees both editors ({alive} of {} still alive)", weak.len())));
            let closed = rss_mib();
            let used = (open - start).max(1.0);
            let back = (open - closed) / used;
            report.push((
                back >= 0.6,
                format!("memory comes back down after closing: {start:.0} MiB → {open:.0} MiB with the files open → {closed:.0} MiB closed ({:.0}% returned)", back * 100.0),
            ));
            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-memory-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
