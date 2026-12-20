//! `qstar --selftest-tabs`: preview tabs, pinned tabs and the Close commands.

use std::time::Duration;

use gpui_kit::*;

use super::{Workspace, tabs_glue::CloseWhich};
use crate::explorer::ExplorerEvent;
use crate::settings::Settings;

impl Workspace {
    pub(super) fn tabs_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-tabs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        for n in ["a", "b", "c", "d", "e"] {
            std::fs::write(dir.join(format!("{n}.txt")), format!("{n}\n")).unwrap();
        }
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms| smol::Timer::after(Duration::from_millis(ms));
            let f = |n: &str| dir.join(format!("{n}.txt"));
            // The Explorer's own events, as its clicks send them.
            let click = |cx: &mut AsyncWindowContext, path: std::path::PathBuf, double: bool| {
                let _ = this.update(cx, |w, cx| {
                    w.explorer.update(cx, |_, cx| cx.emit(if double { ExplorerEvent::Open(path) } else { ExplorerEvent::Preview(path) }));
                });
            };
            let tabs = |cx: &mut AsyncWindowContext| -> Vec<String> {
                this.update(cx, |w, _| {
                    w.buffers
                        .iter()
                        .map(|b| {
                            let name = b.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                            let mark = if w.is_pinned(b.id) { "^" } else if w.is_preview(b.id) { "~" } else { "" };
                            format!("{name}{mark}")
                        })
                        .collect()
                })
                .unwrap_or_default()
            };
            let id_of = |cx: &mut AsyncWindowContext, n: &str| -> u64 {
                let p = f(n);
                this.update(cx, |w, _| w.buffers.iter().find(|b| b.path.as_ref() == Some(&p)).map(|b| b.id).unwrap_or(0)).unwrap_or(0)
            };

            click(cx, f("a"), false);
            wait(200).await;
            let one = tabs(cx);
            click(cx, f("b"), false);
            wait(200).await;
            let two = tabs(cx);
            report.push((one == ["a~"] && two == ["b~"], format!("a single click previews; the next one replaces it ({one:?} then {two:?})")));
            let reopen = this.update(cx, |w, _| w.closed.contains(&f("a"))).unwrap_or(true);
            report.push((!reopen, "a file only previewed isn't offered by Reopen Closed Tab".into()));

            // Editing keeps it.
            let _ = this.update_in(cx, |w, window, cx| {
                let (_, e) = w.active_text().unwrap();
                e.update(cx, |e, cx| e.focus(window, cx));
            });
            wait(100).await;
            let _ = cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse("x").unwrap(), cx));
            wait(300).await;
            click(cx, f("c"), false);
            wait(200).await;
            let three = tabs(cx);
            report.push((three == ["b", "c~"], format!("editing a preview keeps it open ({three:?})")));

            click(cx, f("c"), true);
            wait(200).await;
            let kept = tabs(cx);
            report.push((kept == ["b", "c"], format!("a double click keeps it open ({kept:?})")));
            click(cx, f("d"), false);
            wait(200).await;

            // Pinning.
            let d = id_of(cx, "d");
            let _ = this.update(cx, |w, cx| w.toggle_pin(d, cx));
            wait(100).await;
            let pinned = tabs(cx);
            report.push((pinned == ["d^", "b", "c"], format!("a pinned tab moves to the front and stops being a preview ({pinned:?})")));
            // A new tab doesn't go in among the pinned ones.
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.buffers.iter().position(|x| x.id == d) {
                    w.activate(ix, window, cx);
                }
            });
            let b0 = id_of(cx, "b");
            let _ = this.update(cx, |w, cx| w.toggle_pin(b0, cx));
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.buffers.iter().position(|x| x.id == d) {
                    w.activate(ix, window, cx);
                }
            });
            click(cx, f("a"), true);
            wait(200).await;
            let among = tabs(cx);
            report.push((among == ["d^", "b^", "a", "c"], format!("a tab opened from a pinned one goes after all the pinned tabs ({among:?})")));
            let _ = this.update(cx, |w, cx| w.toggle_pin(b0, cx));
            let a0 = id_of(cx, "a");
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.buffers.iter().position(|x| x.id == a0) {
                    w.remove_buffer(ix, window, cx);
                }
            });
            wait(100).await;
            let saved = this.update(cx, |w, _| w.session.borrow().pinned.values().flatten().any(|p| *p == f("d"))).unwrap_or(false);
            report.push((saved, "pinned tabs are remembered for the folder".into()));

            let c = id_of(cx, "c");
            let _ = this.update_in(cx, |w, window, cx| w.close_tabs(c, CloseWhich::Others, window, cx));
            wait(200).await;
            let others = tabs(cx);
            report.push((others == ["d^", "b", "c"], format!("Close Others leaves pinned tabs and unsaved ones ({others:?})")));
            let _ = this.update_in(cx, |w, window, cx| w.close_tabs(c, CloseWhich::Saved, window, cx));
            wait(200).await;
            let saved_closed = tabs(cx);
            report.push((saved_closed == ["d^", "b"], format!("Close Saved closes the saved, unpinned ones ({saved_closed:?})")));

            let b = id_of(cx, "b");
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.buffers.iter().position(|x| x.id == b) {
                    w.activate(ix, window, cx);
                }
            });
            click(cx, f("e"), true);
            wait(200).await;
            let opened = tabs(cx);
            let _ = this.update_in(cx, |w, window, cx| w.close_tabs(b, CloseWhich::ToTheRight, window, cx));
            wait(200).await;
            let right = tabs(cx);
            report.push((opened == ["d^", "b", "e"] && right == ["d^", "b"], format!("a new tab opens right of the active one, and Close to the Right closes it ({opened:?} then {right:?})")));
            let _ = this.update_in(cx, |w, window, cx| w.close_tabs(b, CloseWhich::All, window, cx));
            wait(200).await;
            let all = tabs(cx);
            report.push((all == ["d^", "b"], format!("Close All passes pinned and unsaved tabs by ({all:?})")));
            let _ = this.update(cx, |w, cx| w.toggle_pin(d, cx));
            let _ = this.update_in(cx, |w, window, cx| w.close_tabs(b, CloseWhich::All, window, cx));
            wait(200).await;
            let unpinned = tabs(cx);
            report.push((unpinned == ["b"], format!("unpinned, it closes with the rest ({unpinned:?})")));

            // Preview tabs off.
            let _ = cx.update(|_, cx| Settings::update(cx, |s| s.preview_tabs = false));
            click(cx, f("a"), false);
            wait(200).await;
            click(cx, f("c"), false);
            wait(200).await;
            let off = tabs(cx);
            let _ = cx.update(|_, cx| Settings::update(cx, |s| s.preview_tabs = true));
            report.push((off == ["b", "a", "c"], format!("with preview tabs off, a single click opens for good ({off:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-tabs-report.txt"), out);
            let _ = this.update(cx, |w, _| {
                for b in w.buffers.iter_mut() {
                    b.dirty = false;
                }
                w.recovery_discard_all();
            });
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
