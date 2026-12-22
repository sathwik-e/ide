//! `qstar --selftest-rough-edges`: the fixes from the Linux test report
//! that aren't covered elsewhere: typing straight after Ctrl+F, a tab for a
//! file that doesn't exist yet, the tour's keys on first launch, and ⌘W /
//! Ctrl+W on a viewer tab.

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use super::Workspace;

impl Workspace {
    pub(super) fn rough_edges_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-rough-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let text = "alpha\nbeta host\ngamma\n".repeat(20_000);
        std::fs::write(dir.join("big.txt"), &text).unwrap();
        std::fs::write(dir.join("blob.bin"), (0..4096u32).map(|i| (i * 7 % 256) as u8).collect::<Vec<u8>>()).unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let mut report: Vec<(bool, String)> = Vec::new();
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let _ = cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse(k).unwrap(), cx));
            };
            let cmd = |k: &'static str| -> &'static str {
                if cfg!(target_os = "macos") {
                    match k {
                        "f" => "cmd-f",
                        _ => "cmd-w",
                    }
                } else {
                    match k {
                        "f" => "ctrl-f",
                        _ => "ctrl-w",
                    }
                }
            };

            // ------------------------------------- typing right after Ctrl+F
            let big = dir.join("big.txt");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(big, window, cx));
            wait(800).await;
            // Ctrl+F and the query in one go, with no frame drawn between:
            // the find field can't have focus yet.
            let _ = cx.update(|window, cx| {
                window.dispatch_keystroke(Keystroke::parse(cmd("f")).unwrap(), cx);
                for k in ["h", "o", "s", "t"] {
                    window.dispatch_keystroke(Keystroke::parse(k).unwrap(), cx);
                }
            });
            wait(600).await;
            key(cx, "s");
            wait(300).await;
            let (unchanged, query) = this
                .update(cx, |this, cx| {
                    let e = this.active_editor().unwrap();
                    let e = e.read(cx);
                    (e.value().as_ref() == text.as_str(), e.search_session().query.clone())
                })
                .unwrap_or_default();
            report.push((unchanged, "keys typed right after Ctrl+F don't go into the file".into()));
            report.push((query == "hosts", format!("they're the search, and typing goes on after them once the field has focus ({query:?})")));
            key(cx, "escape");
            wait(200).await;

            // ------------------------------- a tab for a file not there yet
            let missing = dir.join("notes.md");
            let _ = this.update_in(cx, |this, window, cx| this.open_new_file_at(missing.clone(), window, cx));
            wait(200).await;
            let dirty = this.update(cx, |this, _| this.buffers.iter().find(|b| b.path.as_ref() == Some(&missing)).map(|b| b.dirty)).ok().flatten();
            report.push((dirty == Some(false), format!("a tab for a file that doesn't exist yet isn't marked unsaved ({dirty:?})")));
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(ix) = this.buffers.iter().position(|b| b.path.as_ref() == Some(&missing)) {
                    this.save_buffer(ix, false, window, cx);
                }
            });
            wait(300).await;
            report.push((missing.is_file(), "saving it still creates the file".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(ix) = this.active {
                    this.remove_buffer(ix, window, cx);
                }
            });

            // ------------------------------- ⌘W / Ctrl+W on a binary file's tab
            let blob = dir.join("blob.bin");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(blob.clone(), window, cx));
            wait(800).await;
            let viewer = this.update(cx, |this, _| this.active.map(|ix| matches!(this.buffers[ix].kind, super::BufferKind::Binary(..)))).ok().flatten();
            let before = this.update(cx, |this, _| this.buffers.len()).unwrap_or(0);
            key(cx, cmd("w"));
            wait(300).await;
            let after = this.update(cx, |this, _| (this.buffers.len(), this.buffers.iter().any(|b| b.path.as_ref() == Some(&blob)))).unwrap_or_default();
            report.push((viewer == Some(true) && after.0 + 1 == before && !after.1, format!("{} closes a binary (hex view) tab (hex {viewer:?}, tabs {before} → {})", cmd("w"), after.0)));
            report.push((
                crate::viewer::passed_key("ctrl-w").is_some() && crate::viewer::passed_key("ctrl-c").is_none(),
                "inside the viewer, its tab shortcuts are passed back and copy stays with the page".into(),
            ));

            // ------------------------------------- the tour on first launch
            let tour = this.update_in(cx, |_, window, cx| crate::tour::Tour::open(cx.entity().downgrade(), window, cx)).ok();
            // Something else takes focus while the window starts up.
            let _ = this.update_in(cx, |this, window, cx| this.focus_handle.focus(window, cx));
            wait(500).await;
            if let Some(tour) = tour {
                let focused = cx.update(|window, cx| tour.read(cx).has_focus(window, cx)).unwrap_or(false);
                report.push((focused, "the tour takes the keyboard when it opens, even if something else took it first".into()));
                key(cx, "right");
                wait(300).await;
                let step = cx.update(|_, cx| tour.read(cx).step()).unwrap_or(0);
                report.push((step == 1, format!("→ moves to the next step without a click (step {step})")));
                key(cx, "escape");
                wait(500).await;
                let open = cx.update(|window, cx| window.has_active_dialog(cx)).unwrap_or(true);
                report.push((!open, "Esc closes it".into()));
            }

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-rough-edges-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
