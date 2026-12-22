//! `qstar --selftest-stage`: staging one change from the change peek.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Workspace;

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    crate::git::run(dir, args).unwrap_or_else(|e| format!("ERR {e}"))
}

impl Workspace {
    pub(super) fn stage_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join(format!("qstar-stage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "user.email", "t@example.com"]);
        git(&dir, &["config", "user.name", "T"]);
        git(&dir, &["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten").unwrap();
        std::fs::write(dir.join("win.txt"), "alpha\r\nbeta\r\ngamma\r\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-qm", "start"]);
        // Already staged, before QStar opens it: line nine.
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nNINE\nten").unwrap();
        git(&dir, &["add", "a.txt"]);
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
            let wait = |ms| smol::Timer::after(Duration::from_millis(ms));
            let a = dir.join("a.txt");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(a.clone(), window, cx));
            let ready = until(&this, cx, 10, |w, cx| w.active_text().is_some_and(|(id, _)| w.peek_texts(id, cx).is_some())).await;
            report.push((ready, "the committed version is read for the gutter".into()));
            // Two more changes in the editor, not saved: line two, and the
            // last line (no newline after it).
            let _ = this.update_in(cx, |w, window, cx| {
                let (_, e) = w.active_text().unwrap();
                e.update(cx, |e, cx| e.set_value("one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\nNINE\nTEN", window, cx));
            });
            wait(600).await;
            let stage_line = |line: usize| {
                move |w: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                    let (id, _) = w.active_text().unwrap();
                    w.peek_at_line(id, line, window, cx);
                    w.peek_stage(window, cx);
                }
            };
            let _ = this.update_in(cx, stage_line(1));
            wait(300).await;
            let cached = git(&dir, &["diff", "--cached", "--", "a.txt"]);
            let unstaged = git(&dir, &["diff", "--", "a.txt"]);
            report.push((cached.contains("+TWO") && cached.contains("+NINE") && !cached.contains("+TEN"), format!("Stage puts just that change in the index, next to what was staged before ({:?})", cached.lines().filter(|l| l.starts_with('+') || l.starts_with('-')).collect::<Vec<_>>())));
            let disk = std::fs::read_to_string(&a).unwrap_or_default();
            report.push((disk == "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nNINE\nten", "the file on disk isn't touched".into()));
            report.push((!unstaged.contains("TEN"), "(the editor's changes aren't saved, so the disk diff doesn't have them)".into()));

            let _ = this.update_in(cx, stage_line(9));
            wait(300).await;
            let index = git(&dir, &["show", ":a.txt"]);
            report.push((index == "one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\nNINE\nTEN", format!("the last line stages without a newline added ({:?})", index.lines().last())));

            let before = git(&dir, &["show", ":a.txt"]);
            let _ = this.update_in(cx, stage_line(1));
            wait(200).await;
            report.push((git(&dir, &["show", ":a.txt"]) == before, "staging a change that's already staged leaves the index alone".into()));

            // A CRLF file.
            let win = dir.join("win.txt");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(win.clone(), window, cx));
            let ready = until(&this, cx, 10, |w, cx| w.active_path().as_ref() == Some(&win) && w.active_text().is_some_and(|(id, _)| w.peek_texts(id, cx).is_some())).await;
            let hunks = this.update(cx, |w, cx| w.active_text().and_then(|(id, _)| w.peek_texts(id, cx)).map(|(b, c)| crate::ext::git_lines::hunks(&b, &c).len())).ok().flatten();
            report.push((ready && hunks == Some(0), format!("an unchanged CRLF file shows no changes in the gutter ({hunks:?})")));
            let _ = this.update_in(cx, |w, window, cx| {
                let (_, e) = w.active_text().unwrap();
                e.update(cx, |e, cx| e.set_value("alpha\r\nBETA\r\ngamma\r\n", window, cx));
            });
            wait(600).await;
            let _ = this.update_in(cx, stage_line(1));
            wait(300).await;
            let index = git(&dir, &["show", ":win.txt"]);
            report.push((index == "alpha\r\nBETA\r\ngamma\r\n", format!("staging in a CRLF file keeps its line endings ({index:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-stage-report.txt"), out);
            let _ = this.update(cx, |w, _| w.recovery_discard_all());
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
