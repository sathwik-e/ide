//! `qstar --bench`: measures, on this machine, what the README says about
//! QStar's speed, so anyone can check it. Writes `qstar-bench.txt` to the
//! temp folder (or the path after `--bench-out`) and quits.
//!
//! Frame times are GPUI's own measure of a whole frame (`Window::draw`:
//! building, layout, prepaint and paint), not just QStar's part of it.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Workspace;
use crate::settings::Settings;

/// Lines in the generated test file.
const LINES: usize = 12_000;
/// Extra tabs opened for the memory reading.
const EXTRA_TABS: usize = 20;

/// When the first frame was drawn.
static FIRST_FRAME: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Realistic Rust: types, impls, functions, comments, strings, numbers.
fn generate(lines: usize) -> String {
    let mut out = String::from("//! Generated for `qstar --bench`.\n\nuse std::collections::HashMap;\n\n");
    let mut n = 0;
    while out.lines().count() < lines {
        out.push_str(&format!(
            "/// A record kept by shelf {n}.\n\
#[derive(Debug, Clone, Default)]\n\
pub struct Record{n} {{\n    pub id: u64,\n    pub name: String,\n    pub tags: Vec<String>,\n    pub score: f64,\n}}\n\n\
impl Record{n} {{\n    /// Builds one from a line like `id,name,score`.\n    pub fn parse(line: &str) -> Option<Self> {{\n        let mut parts = line.split(',');\n        let id = parts.next()?.trim().parse().ok()?;\n        let name = parts.next()?.trim().to_string();\n        let score: f64 = parts.next()?.trim().parse().unwrap_or({n}.5);\n        Some(Self {{ id, name, tags: vec![\"shelf-{n}\".into()], score }})\n    }}\n\n    pub fn rank(&self, weights: &HashMap<String, f64>) -> f64 {{\n        let bonus: f64 = self.tags.iter().filter_map(|t| weights.get(t)).sum();\n        if self.score > 0.0 {{ self.score * 1.25 + bonus }} else {{ bonus - {n} as f64 * 0.01 }}\n    }}\n}}\n\n\
pub fn total_{n}(records: &[Record{n}]) -> f64 {{\n    // Skip the empty names: they come from blank lines.\n    records.iter().filter(|r| !r.name.is_empty()).map(|r| r.score).sum()\n}}\n\n"
        ));
        n += 1;
    }
    out.lines().take(lines).collect::<Vec<_>>().join("\n") + "\n"
}

/// Milliseconds at `q` of a histogram of nanoseconds.
fn ms(h: &hdrhistogram::Histogram<u64>, q: f64) -> f64 {
    h.value_at_quantile(q) as f64 / 1_000_000.0
}

fn frames(window: &Window) -> hdrhistogram::Histogram<u64> {
    window.frame_duration_snapshot().draw_duration_histogram
}

/// This process's CPU time (user + system) so far.
#[cfg(unix)]
fn cpu_time() -> Option<Duration> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return None;
    }
    let tv = |t: libc::timeval| Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64);
    Some(tv(usage.ru_utime) + tv(usage.ru_stime))
}
#[cfg(not(unix))]
fn cpu_time() -> Option<Duration> {
    None
}

fn machine() -> String {
    #[cfg(target_os = "macos")]
    {
        let run = |cmd: &str, args: &[&str]| {
            std::process::Command::new(cmd).args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
        };
        let chip = run("sysctl", &["-n", "machdep.cpu.brand_string"]);
        let mem = run("sysctl", &["-n", "hw.memsize"]).parse::<u64>().map(|b| format!("{} GB", b >> 30)).unwrap_or_default();
        let model = run("sysctl", &["-n", "hw.model"]);
        return format!("{chip}, {mem} memory ({model}), macOS {}", run("sw_vers", &["-productVersion"]));
    }
    #[cfg(not(target_os = "macos"))]
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

impl Workspace {
    /// Note when the first frame is drawn (called from `Workspace::new`).
    pub(super) fn bench_mark_first_frame(window: &mut Window) {
        window.on_next_frame(|_, _| {
            let _ = FIRST_FRAME.set(Instant::now());
        });
    }

    pub(super) fn bench(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let dir = base.canon().unwrap();
        let big = dir.join("src/main.rs");
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"bench\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        std::fs::write(&big, generate(LINES)).unwrap();
        for i in 0..EXTRA_TABS {
            std::fs::write(dir.join(format!("src/extra{i}.rs")), generate(1_500)).unwrap();
        }
        let out_path = std::env::args()
            .skip_while(|a| a != "--bench-out")
            .nth(1)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("qstar-bench.txt"));
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                if let Ok(k) = Keystroke::parse(k) {
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
            };
            let snapshot = |cx: &mut AsyncWindowContext| cx.update(|window, _| frames(window)).ok();
            // Frames drawn between two snapshots.
            let since = |before: &Option<hdrhistogram::Histogram<u64>>, after: Option<hdrhistogram::Histogram<u64>>| {
                let mut after = after?;
                if let Some(before) = before {
                    after.subtract(before).ok()?;
                }
                Some(after)
            };
            let mut rows: Vec<(String, hdrhistogram::Histogram<u64>)> = Vec::new();
            // Where the frames' time went, per phase (measurement builds only).
            #[cfg(feature = "frame-stats")]
            let mut breakdown: Vec<(String, LayoutStats, Duration)> = Vec::new();
            #[cfg(feature = "frame-stats")]
            let reset_stats = |cx: &mut AsyncWindowContext| {
                let _ = cx.update(|window, _| window.reset_layout_stats());
            };
            #[cfg(feature = "frame-stats")]
            let read_stats = |cx: &mut AsyncWindowContext| cx.update(|window, _| window.layout_stats()).ok();
            wait(500).await;
            let startup = FIRST_FRAME.get().zip(crate::STARTED.get()).map(|(f, s)| f.duration_since(*s));

            // Open the big file and wait for its language server and the
            // semantic colors, so the frames below include that work.
            let opened_at = Instant::now();
            let p = big.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(p, window, cx));
            let mut server = false;
            let mut tokens = 0;
            while opened_at.elapsed() < Duration::from_secs(120) {
                let (has_doc, count) = this
                    .update(cx, |w, cx| {
                        let doc = w.active.is_some_and(|ix| w.buffers[ix].doc.is_some());
                        (doc, w.active_editor().map(|e| e.read(cx).semantic_token_count()).unwrap_or(0))
                    })
                    .unwrap_or((false, 0));
                server = has_doc;
                tokens = count;
                if count > 1000 {
                    break;
                }
                wait(250).await;
            }
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        e.set_selected_range(0..0, cx);
                        e.focus(window, cx);
                    });
                }
            });
            wait(1000).await;

            // Scrolling: Page Down to the end and Page Up back, one page per
            // keystroke, faster than anyone reads.
            let before = snapshot(cx);
            #[cfg(feature = "frame-stats")]
            reset_stats(cx);
            for _ in 0..260 {
                key(cx, "pagedown");
                wait(16).await;
            }
            for _ in 0..260 {
                key(cx, "pageup");
                wait(16).await;
            }
            wait(300).await;
            #[cfg(feature = "frame-stats")]
            let stats = read_stats(cx);
            if let Some(h) = since(&before, snapshot(cx)) {
                #[cfg(feature = "frame-stats")]
                if let Some(s) = stats {
                    breakdown.push(("Scrolling".into(), s, Duration::from_nanos(h.mean() as u64)));
                }
                rows.push(("Scrolling (Page Down/Up through all 12,000 lines)".into(), h));
            }

            // Typing in the middle of the file, at about 40 keys a second,
            // with the language server and semantic colors following.
            let middle = this
                .update(cx, |w, cx| {
                    w.active_editor().map(|e| {
                        let text = e.read(cx).value().to_string();
                        text.match_indices('\n').nth(LINES / 2).map(|(i, _)| i + 1).unwrap_or(0)
                    })
                })
                .ok()
                .flatten()
                .unwrap_or(0);
            let _ = this.update_in(cx, |w, _, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.set_selected_range(middle..middle, cx));
                }
            });
            wait(300).await;
            let before = snapshot(cx);
            // A marker for a profiler to attach to just the typing.
            #[cfg(feature = "frame-stats")]
            let _ = std::fs::write(std::env::temp_dir().join("qstar-bench-typing"), "");
            #[cfg(feature = "frame-stats")]
            reset_stats(cx);
            const TYPED: &str = "let total = count;\n";
            // The frame each keystroke drew, on its own: a key whose 25 ms
            // also drew another frame (a language server's answer arriving,
            // say) is left out, so these are keystroke frames only.
            let mut keystroke_frames = hdrhistogram::Histogram::<u64>::new(3).expect("histogram");
            for _ in 0..30 {
                for (i, ch) in TYPED.char_indices() {
                    let at_key = snapshot(cx);
                    key(cx, match ch {
                        ' ' => "space",
                        '\n' => "enter",
                        _ => &TYPED[i..i + ch.len_utf8()],
                    });
                    wait(25).await;
                    if let Some(drawn) = since(&at_key, snapshot(cx)).filter(|h| h.len() == 1) {
                        let _ = keystroke_frames.record(drawn.max());
                    }
                }
            }
            wait(600).await;
            let landed = this
                .update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).value().matches("let total = count;").count()).unwrap_or(0))
                .unwrap_or(0);
            #[cfg(feature = "frame-stats")]
            let stats = read_stats(cx);
            if let Some(h) = since(&before, snapshot(cx)) {
                #[cfg(feature = "frame-stats")]
                if let Some(s) = stats {
                    breakdown.push(("Typing".into(), s, Duration::from_nanos(h.mean() as u64)));
                }
                rows.push((format!("Typing ({} keystrokes mid-file, {landed}/30 lines landed)", TYPED.len() * 30), h));
            }
            rows.push((format!("  of which keystroke frames only ({} keys)", keystroke_frames.len()), keystroke_frames));

            // Idle: with the cursor blinking in the editor, then with nothing
            // focused (no blinking), 10 s each.
            async fn idle(cx: &mut AsyncWindowContext, snapshot: impl Fn(&mut AsyncWindowContext) -> Option<hdrhistogram::Histogram<u64>>) -> (u64, Option<Duration>) {
                let before = snapshot(cx);
                let cpu_before = cpu_time();
                smol::Timer::after(Duration::from_secs(10)).await;
                let mut after = snapshot(cx);
                if let (Some(a), Some(b)) = (after.as_mut(), before.as_ref()) {
                    let _ = a.subtract(b);
                }
                (after.map(|h| h.len()).unwrap_or(0), cpu_time().zip(cpu_before).map(|(a, b)| a.saturating_sub(b)))
            }
            let idle_typing = idle(cx, snapshot).await;
            let _ = cx.update(|window, cx| window.blur(cx));
            let idle_unfocused = idle(cx, snapshot).await;

            let memory_one = super::memory_glue::rss_mib();
            for i in 0..EXTRA_TABS {
                let p = dir.join(format!("src/extra{i}.rs"));
                let _ = this.update_in(cx, |w, window, cx| {
                    w.open_path(p, window, cx);
                    if let Some(ix) = w.active {
                        let id = w.buffers[ix].id;
                        w.keep_tab(id, cx);
                    }
                });
                wait(150).await;
            }
            wait(5_000).await;
            let memory_more = super::memory_glue::rss_mib();
            let tabs = this.update(cx, |w, _| w.buffers.len()).unwrap_or(0);
            let semantic = cx.update(|_, cx| Settings::get(cx).semantic_highlighting).unwrap_or(false);

            let mut out = String::new();
            out.push_str(&format!("QStar {} benchmark ({}, {})\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
            out.push_str(&format!("Machine: {}\n", machine()));
            out.push_str(&format!(
                "Test file: {LINES} lines of generated Rust. Language server attached: {}. Semantic highlighting: {} ({tokens} names colored).\n\n",
                if server { "yes (rust-analyzer)" } else { "no" },
                if semantic { "on" } else { "off" },
            ));
            if let Some(s) = startup {
                out.push_str(&format!("Startup, main() to first frame: {:.0} ms\n\n", s.as_secs_f64() * 1000.0));
            }
            out.push_str("Whole-frame time (GPUI Window::draw: build, layout, prepaint, paint), in ms:\n");
            out.push_str(&format!("{:<52} {:>7} {:>8} {:>8} {:>8} {:>8}\n", "", "frames", "median", "p95", "p99", "max"));
            for (name, h) in &rows {
                out.push_str(&format!(
                    "{:<52} {:>7} {:>8.2} {:>8.2} {:>8.2} {:>8.2}\n",
                    name,
                    h.len(),
                    ms(h, 0.5),
                    ms(h, 0.95),
                    ms(h, 0.99),
                    h.max() as f64 / 1_000_000.0
                ));
            }
            #[cfg(feature = "frame-stats")]
            {
                // Averages per frame. Prepaint includes layout (Taffy's solving
                // plus measuring), and measuring includes shaping done then.
                let per = |d: Duration, n: u64| d.as_secs_f64() * 1000.0 / n.max(1) as f64;
                out.push_str("\nWhere a frame's time goes (average per frame, ms):\n");
                out.push_str(&format!(
                    "{:<10} {:>7} {:>8} {:>8} {:>9} {:>8} {:>8} {:>8} {:>8} {:>10} {:>12} {:>13}\n",
                    "", "frames", "whole", "build", "prepaint", "layout", "measure", "shaping", "paint", "other", "views built", "lines shaped"
                ));
                for (name, s, whole) in &breakdown {
                    let n = s.frames;
                    let phases = (s.build_time + s.prepaint_time + s.paint_time).as_secs_f64() * 1000.0 / n.max(1) as f64;
                    out.push_str(&format!(
                        "{:<10} {:>7} {:>8.3} {:>8.3} {:>9.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>10.3} {:>12.1} {:>13.1}\n",
                        name,
                        n,
                        whole.as_secs_f64() * 1000.0,
                        per(s.build_time, n),
                        per(s.prepaint_time, n),
                        per(s.compute_layout_time, n),
                        per(s.measure_time, n),
                        per(s.shape_time, n),
                        per(s.paint_time, n),
                        (whole.as_secs_f64() * 1000.0 - phases).max(0.0),
                        s.views_built as f64 / n.max(1) as f64,
                        s.lines_shaped as f64 / n.max(1) as f64,
                    ));
                    out.push_str(&format!(
                        "{:<10} views reused {:.1}/frame, layout nodes created {:.0} reused {:.0} per frame, styles written {:.0}/frame\n",
                        "",
                        s.views_reused as f64 / n.max(1) as f64,
                        s.nodes_created as f64 / n.max(1) as f64,
                        s.nodes_reused as f64 / n.max(1) as f64,
                        s.style_writes as f64 / n.max(1) as f64,
                    ));
                }
            }
            let frames_word = |n: u64| if n == 1 { "1 frame".to_string() } else { format!("{n} frames") };
            let cpu = |d: Option<Duration>| d.map_or("unknown".to_string(), |d| format!("{:.0} ms", d.as_secs_f64() * 1000.0));
            out.push_str(&format!(
                "\nIdle, 10 s with the cursor blinking in the editor: {} drawn, {} of CPU time.\n",
                frames_word(idle_typing.0),
                cpu(idle_typing.1)
            ));
            out.push_str(&format!(
                "Idle, 10 s with nothing focused: {} drawn, {} of CPU time.\n",
                frames_word(idle_unfocused.0),
                cpu(idle_unfocused.1)
            ));
            out.push_str(&format!(
                "Memory (this process's footprint; language servers run as their own processes): {memory_one:.0} MiB with the test file open, {memory_more:.0} MiB with {tabs} tabs open.\n"
            ));
            log::info!("bench:\n{out}");
            let _ = std::fs::write(&out_path, &out);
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
