//! Commands and the self-test for the minimap and sticky scroll.

use gpui_kit::*;

use super::Workspace;
use crate::settings::Settings;

actions!(view_chrome, [ToggleMinimap, ToggleStickyScroll]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("View: Toggle Minimap", None, Box::new(ToggleMinimap)),
        ("View: Toggle Sticky Scroll", None, Box::new(ToggleStickyScroll)),
    ]
}

impl Workspace {
    pub(super) fn minimap_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|_, _: &ToggleMinimap, _, cx| {
            Settings::update(cx, |s| s.minimap = !s.minimap);
        }))
        .on_action(cx.listener(|_, _: &ToggleStickyScroll, _, cx| {
            Settings::update(cx, |s| s.sticky_scroll = !s.sticky_scroll);
        }))
    }

    /// `--selftest-minimap`: writes `$TMPDIR/qstar-minimap-report.txt`.
    pub(super) fn minimap_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-minimap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        // impl on line 1, fn on line 3, a long body.
        let mut src = String::from("struct S;\n\nimpl S {\n    fn long(&self) {\n");
        for i in 0..400 {
            src.push_str(&format!("        let v{i} = {i};\n"));
        }
        src.push_str("    }\n}\n");
        std::fs::write(dir.join("long.rs"), &src).unwrap();
        let saved = (Settings::get(cx).minimap, Settings::get(cx).sticky_scroll);
        Settings::update(cx, |s| {
            s.minimap = true;
            s.sticky_scroll = true;
        });
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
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
            let file = dir.join("long.rs");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(file.clone(), window, cx));
            let laid_out = until(&this, cx, 10, |w, cx| {
                w.active_editor().is_some_and(|e| e.read(cx).visible_row_range().is_some_and(|r| !r.is_empty()))
            })
            .await;
            report.push((laid_out, "long.rs opens and lays out".into()));
            let chrome = this.update(cx, |w, _| w.active.and_then(|ix| w.chrome.borrow().get(&w.buffers[ix].id).cloned())).ok().flatten();
            report.push((chrome.is_some(), "the minimap and sticky scroll are made for it".into()));
            let pinned = |w: &Workspace, cx: &App| w.active_editor().map(|e| crate::minimap::StickyScroll::lines(e.read(cx))).unwrap_or_default();
            let p = this.update(cx, |w, cx| pinned(w, cx)).unwrap_or_default();
            report.push((p.is_empty(), format!("at the top nothing is pinned ({p:?})")));

            // Scroll to line 200, inside impl S > fn long.
            let _ = this.update(cx, |w, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        let lh = e.line_height().map(f32::from).unwrap_or(16.);
                        e.set_scroll_y_f64(-((200. * lh) as f64), cx);
                    });
                }
            });
            let ok = until(&this, cx, 5, |w, cx| pinned(w, cx) == vec![2, 3]).await;
            let p = this.update(cx, |w, cx| pinned(w, cx)).unwrap_or_default();
            report.push((ok, format!("scrolled into the function, “impl S” and “fn long” are pinned ({p:?})")));

            // Moving around, in and out of pinned lines and to line numbers of
            // every length, draws the editor again and not the window around it.
            smol::Timer::after(Duration::from_millis(1500)).await;
            let builds = |cx: &mut AsyncWindowContext| this.update(cx, |w, _| w.builds).unwrap_or_default();
            let before = builds(cx);
            let mut moved = 0;
            for line in [300, 5, 60, 0, 98, 104, 8, 250, 1, 399] {
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(e) = w.active_editor() {
                        e.update(cx, |e, cx| e.set_cursor_position(gpui_kit::component::input::Position::new(line, 0), window, cx));
                    }
                });
                smol::Timer::after(Duration::from_millis(150)).await;
                moved += usize::from(this.update(cx, |w, cx| w.active_editor().and_then(|e| e.read(cx).visible_row_range()).is_some_and(|r| r.contains(&(line as usize)))).unwrap_or(false));
            }
            let built = builds(cx) - before;
            report.push((moved == 10 && built == 0, format!("moving to 10 places ({moved} shown) builds the whole window {built} times")));

            // Clicking the minimap near its top scrolls back up.
            let top_before = this.update(cx, |w, cx| w.active_editor().and_then(|e| e.read(cx).visible_row_range())).ok().flatten();
            if let Some((map, _, _)) = &chrome {
                let _ = cx.update(|_, cx| {
                    map.update(cx, |m, cx| {
                        let b = m.bounds_for_test();
                        m.scroll_for_test(b.origin.y + px(10.), cx);
                    })
                });
            }
            let ok = until(&this, cx, 5, |w, cx| w.active_editor().and_then(|e| e.read(cx).visible_row_range()).is_some_and(|r| r.start < 20)).await;
            let top_after = this.update(cx, |w, cx| w.active_editor().and_then(|e| e.read(cx).visible_row_range())).ok().flatten();
            report.push((ok, format!("clicking the top of the minimap scrolls up ({top_before:?} → {top_after:?})")));

            // Turning the minimap off removes it from the pane.
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ToggleMinimap), cx));
            let off = until(&this, cx, 3, |_, cx| !Settings::get(cx).minimap).await;
            report.push((off, "View: Toggle Minimap turns it off".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-minimap-report.txt"), out);
            let _ = cx.update(|_, cx| {
                Settings::update(cx, |s| {
                    s.minimap = saved.0;
                    s.sticky_scroll = saved.1;
                })
            });
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
