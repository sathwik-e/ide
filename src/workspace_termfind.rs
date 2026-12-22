//! `qstar --selftest-terminal`: find in the terminal, and its links.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Workspace;

impl Workspace {
    pub(super) fn terminal_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-termfind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn one() -> i32 {\n    let x = 1;\n    x\n}\n").unwrap();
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
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let _ = cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse(k).unwrap(), cx));
            };
            let find_key = if crate::util::MAC { "cmd-f" } else { "ctrl-shift-f" };

            let term = this.update_in(cx, |w, window, cx| w.new_terminal(None, window, cx)).unwrap();
            smol::Timer::after(Duration::from_millis(1200)).await;
            // The command line itself mustn't contain the words looked for.
            let _ = cx.update(|_, cx| {
                term.update(cx, |t, _| t.run(r"cd src && printf 'error at lib.rs:2:9 here\nsee https://example.com/docs/x.\nn\145edle one\nn\145edle two\nn\145edle three\n'", true))
            });
            let printed = until(&this, cx, 10, |_, cx| term.read(cx).text().contains("needle three")).await;
            report.push((printed, "the test output is in the terminal".into()));
            smol::Timer::after(Duration::from_millis(300)).await;

            // ------------------------------------------------------- find
            let _ = cx.update(|window, cx| term.read(cx).focus_handle(cx).focus(window, cx));
            key(cx, find_key);
            let open = until(&this, cx, 3, |_, cx| term.read(cx).find_status().is_some()).await;
            report.push((open, format!("{find_key} in the terminal opens find")));
            smol::Timer::after(Duration::from_millis(200)).await;
            for k in ["n", "e", "e", "d", "l", "e"] {
                key(cx, k);
            }
            let found = until(&this, cx, 3, |_, cx| term.read(cx).find_status() == Some((3, Some(3)))).await;
            let status = term.read_with(cx, |t, _| t.find_status());
            report.push((found, format!("typing finds every match and starts at the newest ({status:?})")));
            let typed = term.read_with(cx, |t, _| t.text()).matches("needle").count();
            report.push((typed == 3, format!("what's typed in find doesn't go to the shell ({typed} \"needle\" in the terminal)")));
            key(cx, "enter");
            smol::Timer::after(Duration::from_millis(200)).await;
            let wrapped = term.read_with(cx, |t, _| t.find_status());
            key(cx, "shift-enter");
            smol::Timer::after(Duration::from_millis(200)).await;
            let back = term.read_with(cx, |t, _| t.find_status());
            report.push((wrapped == Some((3, Some(1))) && back == Some((3, Some(3))), format!("Enter goes to the next match, round to the first; ⇧Enter goes back ({wrapped:?}, {back:?})")));
            key(cx, "escape");
            smol::Timer::after(Duration::from_millis(200)).await;
            let closed = term.read_with(cx, |t, _| t.find_status().is_none());
            let focus = cx.update(|window, cx| term.read(cx).focus_handle(cx).is_focused(window)).unwrap_or(false);
            report.push((closed && focus, "Esc closes find and gives the terminal the keyboard back".into()));

            // ------------------------------------------------------ links
            let url_at = term.read_with(cx, |t, _| t.locate("https://"));
            let url = match url_at {
                Some((line, col)) => cx.update(|_, cx| term.update(cx, |t, _| t.link_text_at(line, col + 10))).ok().flatten(),
                None => None,
            };
            report.push((url.as_deref() == Some("https://example.com/docs/x"), format!("a web address is a link, without the full stop after it ({url:?})")));
            let file_at = term.read_with(cx, |t, _| t.locate("lib.rs:2:9"));
            let file = match file_at {
                Some((line, col)) => cx.update(|_, cx| term.update(cx, |t, _| t.link_text_at(line, col + 2))).ok().flatten(),
                None => None,
            };
            report.push((file.as_deref() == Some("lib.rs:2:9"), format!("file:line:column is a link, found from the shell's current folder ({file:?})")));
            let clicked = match file_at {
                Some((line, col)) => cx.update(|_, cx| term.update(cx, |t, cx| t.click_link_at(line, col, cx))).unwrap_or(false),
                None => false,
            };
            let lib = dir.join("src/lib.rs");
            let opened = until(&this, cx, 3, |w, _| w.active_path().as_ref() == Some(&lib)).await;
            smol::Timer::after(Duration::from_millis(300)).await;
            let at = this.update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).cursor_position())).ok().flatten().map(|p| (p.line + 1, p.character + 1));
            report.push((clicked && opened && at == Some((2, 9)), format!("clicking it opens the file at that line and column ({at:?})")));
            let plain = match term.read_with(cx, |t, _| t.locate("error at")) {
                Some((line, col)) => cx.update(|_, cx| term.update(cx, |t, _| t.link_text_at(line, col))).ok().flatten(),
                None => Some("not found".into()),
            };
            report.push((plain.is_none(), format!("plain words aren't links ({plain:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-terminal-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
