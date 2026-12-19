//! Self-test for split terminals.

use gpui_kit::*;

use super::Workspace;

impl Workspace {
    /// `--selftest-terms`: writes `$TMPDIR/qstar-terms-report.txt`.
    pub(super) fn terms_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::time::{Duration, Instant};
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
            let _ = this.update_in(cx, |w, window, cx| w.split_terminal(window, cx));
            let one = until(&this, cx, 5, |w, _| w.terminals.len() == 1 && w.term_split.is_none()).await;
            report.push((one, "with no terminal, Split opens one".into()));
            smol::Timer::after(Duration::from_millis(800)).await;

            // ⌘\ in the terminal splits it.
            let _ = cx.update(|window, cx| {
                if let Ok(k) = Keystroke::parse(crate::util::intern(&crate::util::shortcut_in("cmd-\\"))) {
                    window.dispatch_keystroke(k, cx);
                }
            });
            let two = until(&this, cx, 5, |w, _| w.terminals.len() == 2 && w.term_split.is_some() && w.shown_terminals().len() == 2).await;
            report.push((two, "⌘\\ in a terminal opens a second one beside it".into()));

            let (left, right) = this.update(cx, |w, _| (w.terminals[0].clone(), w.terminals[1].clone())).unwrap();
            smol::Timer::after(Duration::from_millis(800)).await;
            let _ = cx.update(|_, cx| right.update(cx, |t, _| t.run("echo QSTAR_RIGHT_SIDE", false)));
            let ran = until(&this, cx, 10, |_, cx| right.read(cx).text().contains("QSTAR_RIGHT_SIDE\n") || right.read(cx).text().matches("QSTAR_RIGHT_SIDE").count() >= 2).await;
            let separate = !left.read_with(cx, |t, _| t.text()).contains("QSTAR_RIGHT_SIDE");
            report.push((ran && separate, "each side is its own shell".into()));

            // Programs in the terminal get signals (Ctrl-C works).
            // (A shell drops the rest of a line whose program Ctrl-C ended,
            // so the marker is a command of its own.)
            let _ = cx.update(|_, cx| left.update(cx, |t, _| t.run("sh -c 'kill -INT $$; echo SURV\"\"IVED'", false)));
            smol::Timer::after(Duration::from_millis(800)).await;
            let _ = cx.update(|_, cx| left.update(cx, |t, _| t.run("echo SIG\"\"DONE", false)));
            let done = until(&this, cx, 10, |_, cx| left.read(cx).text().contains("SIGDONE")).await;
            let survived = left.read_with(cx, |t, _| t.text()).contains("SURVIVED");
            report.push((done && !survived, format!("programs in the terminal get signals: Ctrl-C works (done {done}, survived {survived})")));

            // Choosing the left one keeps both on screen.
            let _ = this.update(cx, |w, cx| {
                w.active_terminal = 0;
                cx.notify();
            });
            let both = this.update(cx, |w, _| w.shown_terminals().len()).unwrap_or(0);
            report.push((both == 2, format!("both stay on screen when either is in front ({both})")));

            let _ = this.update_in(cx, |w, window, cx| w.close_terminal(1, window, cx));
            let back = until(&this, cx, 5, |w, _| w.terminals.len() == 1 && w.term_split.is_none() && w.shown_terminals().len() == 1).await;
            report.push((back, "closing one side ends the split".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-terms-report.txt"), out);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
