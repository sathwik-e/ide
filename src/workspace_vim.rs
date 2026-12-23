//! Vim mode in the code editor: keys go to `crate::vim` before the editor
//! sees them, and its outcomes are applied here.

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::{Workspace, prompt_glue::Answer};
use crate::{
    palette::Prompt,
    settings::Settings,
    vim::{Act, Ctx, Mode, Outcome, Vim},
};

actions!(vim_mode, [ToggleVimMode, ToggleHelixMode]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![("Vim: Toggle Vim Mode", None, Box::new(ToggleVimMode)), ("Helix: Toggle Selection Mode (Preview)", None, Box::new(ToggleHelixMode))]
}

#[derive(Default)]
pub struct VimState {
    pub vim: Vim,
    sub: Option<Subscription>,
    /// The editor the block caret was last drawn in.
    shown_in: Option<u64>,
    helix: bool,
}

struct VimNotice;

/// A key as the engine names it: the character typed, or `escape`,
/// `ctrl-r`, `backspace`… `None` for keys Vim leaves to the editor.
fn token(k: &Keystroke) -> Option<String> {
    let m = &k.modifiers;
    if m.platform || m.alt || m.function {
        return None;
    }
    if m.control {
        return match k.key.as_str() {
            "r" | "d" | "u" | "a" | "x" | "n" | "p" | "[" => Some(format!("ctrl-{}", k.key)),
            _ => None,
        };
    }
    match k.key.as_str() {
        "escape" | "enter" | "backspace" => Some(k.key.clone()),
        "space" => Some(" ".into()),
        "tab" | "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown" | "delete" => None,
        _ => k.key_char.clone().filter(|c| c.chars().count() == 1),
    }
}

impl Workspace {
    pub(super) fn vim_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &ToggleVimMode, window, cx| {
            let on = !Settings::get(cx).vim_mode;
            Settings::update(cx, |s| { s.vim_mode = on; s.helix_mode = false; });
            this.vim.vim.reset();
            this.vim_sync_caret(cx);
            window.push_notification(
                Notification::info(if on { "Vim mode on: Esc for Normal mode, i to type" } else { "Vim mode off" }).id::<VimNotice>(),
                cx,
            );
        })).on_action(cx.listener(|this, _: &ToggleHelixMode, window, cx| {
            let on = !Settings::get(cx).helix_mode;
            Settings::update(cx, |s| { s.helix_mode = on; s.vim_mode = false; });
            this.vim.vim.reset();
            this.vim_sync_caret(cx);
            window.push_notification(Notification::info(if on { "Helix preview on · w selects a word, d deletes, i inserts" } else { "Helix preview off" }).id::<VimNotice>(), cx);
        }))
    }

    /// Listen for keys in this window (once).
    pub(super) fn vim_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vim.sub.is_some() {
            return;
        }
        let ws = cx.weak_entity();
        let handle = window.window_handle();
        self.vim.sub = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let Some(ws) = ws.upgrade() else { return };
            let keystroke = event.keystroke.clone();
            ws.update(cx, |this, cx| this.vim_key(&keystroke, window, cx));
        }));
    }

    /// Draw the block caret in Normal and Visual modes, the bar in Insert
    /// mode or with Vim off.
    pub(super) fn vim_sync_caret(&mut self, cx: &mut Context<Self>) {
        let helix = Settings::get(cx).helix_mode;
        if helix != self.vim.helix {
            self.vim.helix = helix;
            self.vim.vim.reset();
        }
        let on = Settings::get(cx).vim_mode || helix;
        let block = on && self.vim.vim.mode != Mode::Insert;
        let active = self.active.and_then(|ix| self.buffers.get(ix)).map(|b| b.id);
        // The editor that had it, if another is in front now.
        if let Some(old) = self.vim.shown_in.filter(|old| Some(*old) != active)
            && let Some(e) = self.buffers.iter().find(|b| b.id == old).and_then(|b| b.editor().cloned())
        {
            e.update(cx, |e, cx| e.set_block_cursor(false, cx));
        }
        if !on {
            self.vim.vim.reset();
            // Only the active and previously active editor can have a block caret.
            self.vim.shown_in = None;
        }
        if let Some(b) = self.active.and_then(|ix| self.buffers.get(ix))
            && let Some(e) = b.editor().cloned()
        {
            e.update(cx, |e, cx| e.set_block_cursor(block, cx));
        }
        if self.vim.shown_in != active {
            // A new tab starts in Normal mode.
            if self.vim.shown_in.is_some() && self.vim.vim.mode != Mode::Normal {
                self.vim.vim.reset();
                if let Some(e) = self.active_editor() {
                    e.update(cx, |e, cx| e.set_block_cursor(on, cx));
                }
            }
            self.vim.shown_in = active;
        }
    }

    /// The status bar's mode label, when Vim mode is on.
    pub(super) fn vim_status(&self, cx: &App) -> Option<String> {
        if !(Settings::get(cx).vim_mode || Settings::get(cx).helix_mode) || self.active_editor().is_none() {
            return None;
        }
        let pending = self.vim.vim.pending();
        let prefix = if Settings::get(cx).helix_mode { "HX " } else { "" };
        let label = self.vim.vim.mode.label();
        Some(if pending.is_empty() { format!("{prefix}{label}") } else { format!("{prefix}{label}  {pending}") })
    }

    fn vim_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let helix = Settings::get(cx).helix_mode;
        if !Settings::get(cx).vim_mode && !helix {
            return;
        }
        let Some(editor) = self.active_editor() else { return };
        if !editor.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(tok) = token(keystroke) else { return };
        // While a completion or quick-fix menu is open in Insert mode, its
        // keys (Enter, arrows) are the menu's.
        let menu_open = {
            let e = editor.read(cx);
            e.completion_menu_state().open || e.code_action_menu_state().open
        };
        if self.vim.vim.mode == Mode::Insert && tok != "escape" && tok != "ctrl-[" {
            return;
        }
        if menu_open && self.vim.vim.mode != Mode::Insert && tok != "escape" {
            // A menu left open in Normal mode: let the editor have Enter.
            if tok == "enter" {
                return;
            }
        }
        let indent = self
            .active
            .and_then(|ix| self.buffers.get(ix))
            .map(|b| if b.tab.hard_tabs { "\t".to_string() } else { " ".repeat(b.tab.tab_size.max(1)) })
            .unwrap_or_else(|| "    ".into());
        let ctx = Ctx {
            indent,
            clipboard: if matches!(tok.as_str(), "p" | "P" | "R") {
                cx.read_from_clipboard().and_then(|c| c.text())
            } else { None },
            half_page: 15,
        };
        let (text, cursor, selection) = {
            let e = editor.read(cx);
            (e.text().to_string(), e.cursor(), e.selected_range())
        };
        let out = if helix {
            self.vim.vim.helix_key(&tok, &text, cursor, selection, &ctx)
        } else {
            self.vim.vim.key(&tok, &text, cursor, &ctx)
        };
        if out.consumed {
            cx.stop_propagation();
        }
        self.vim_apply(out, &text, window, cx);
    }

    /// Apply an outcome to the active editor.
    fn vim_apply(&mut self, out: Outcome, old: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor() else { return };
        if let Some(y) = &out.yanked {
            cx.write_to_clipboard(ClipboardItem::new_string(y.clone()));
        }
        if let Some(new) = &out.text {
            // One edit around what changed, so it's one undo step.
            let prefix = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
            let max_suffix = old.len().min(new.len()) - prefix;
            let suffix = old.bytes().rev().zip(new.bytes().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
            let mut start = prefix;
            while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
                start -= 1;
            }
            let (mut old_end, mut new_end) = (old.len() - suffix, new.len() - suffix);
            while !old.is_char_boundary(old_end) || !new.is_char_boundary(new_end) {
                old_end += 1;
                new_end += 1;
            }
            let replacement = new[start..new_end].to_string();
            editor.update(cx, |e, cx| e.replace_text_in_ranges(&[(start..old_end, replacement)], window, cx));
        }
        if let Some(sel) = out.select.clone() {
            // Show the selection with the caret on Vim's end of it.
            let c = self.vim.vim.visual_cursor();
            editor.update(cx, |e, cx| {
                let len = e.text().len();
                let (s, t) = (sel.start.min(len), sel.end.min(len));
                e.set_selected_range_with_direction(s..t, c <= s, cx);
            });
        } else if let Some(c) = out.cursor {
            editor.update(cx, |e, cx| {
                let c = c.min(e.text().len());
                e.set_selected_range(c..c, cx);
            });
        }
        if let Some(act) = out.act {
            self.vim_act(act, window, cx);
        }
        self.vim_sync_caret(cx);
        cx.notify();
    }

    fn vim_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor() else { return };
        match act {
            Act::Undo | Act::Redo => {
                let focus = editor.read(cx).focus_handle(cx);
                focus.focus(window, cx);
                if act == Act::Undo {
                    window.dispatch_action(Box::new(gpui_kit::component::input::Undo), cx);
                } else {
                    window.dispatch_action(Box::new(gpui_kit::component::input::Redo), cx);
                }
                // Undo may leave a selection behind; Normal mode has a caret.
                let editor = editor.clone();
                cx.defer(move |cx| {
                    editor.update(cx, |e, cx| {
                        let r = e.selected_range();
                        if !r.is_empty() {
                            e.set_selected_range(r.start..r.start, cx);
                        }
                    });
                });
            }
            Act::Save => window.dispatch_action(Box::new(super::Save), cx),
            Act::SaveAll => window.dispatch_action(Box::new(super::SaveAll), cx),
            Act::Close => window.dispatch_action(Box::new(super::CloseTab), cx),
            Act::SaveClose => {
                if let Some(ix) = self.active {
                    self.save_buffer(ix, false, window, cx);
                }
                window.dispatch_action(Box::new(super::CloseTab), cx);
            }
            Act::GoToDefinition => window.dispatch_action(Box::new(gpui_kit::component::input::GoToDefinition), cx),
            Act::NextTab => window.dispatch_action(Box::new(super::NextTab), cx),
            Act::PrevTab => window.dispatch_action(Box::new(super::PrevTab), cx),
            Act::Message(m) => window.push_notification(Notification::info(m).id::<VimNotice>(), cx),
            Act::CommandLine | Act::Search { .. } => {
                let search = match act {
                    Act::Search { forward } => Some(forward),
                    _ => None,
                };
                let prompt = Prompt {
                    placeholder: match search {
                        Some(true) => "/  search forward".into(),
                        Some(false) => "?  search backward".into(),
                        None => ":  w, q, wq, a line number, s/old/new/g, %s/old/new/g".into(),
                    },
                    empty_hint: "Type, then press Enter".into(),
                    free_text: true,
                    ..Default::default()
                };
                self.ask_with(
                    prompt,
                    Vec::new(),
                    move |this, answer, window, cx| {
                        let (Answer::Typed(text) | Answer::Picked(text)) = answer;
                        let Some(editor) = this.active_editor() else { return };
                        let (value, cursor) = {
                            let e = editor.read(cx);
                            (e.value().to_string(), e.cursor())
                        };
                        let out = match search {
                            Some(forward) => this.vim.vim.search_for(&text, forward, &value, cursor),
                            None => this.vim.vim.ex(&text, &value, cursor),
                        };
                        editor.update(cx, |e, cx| e.focus(window, cx));
                        this.vim_apply(out, &value, window, cx);
                    },
                    window,
                    cx,
                );
            }
        }
    }
}

impl Workspace {
    /// `--selftest-vim`: Vim mode with real keys. Writes
    /// `$TMPDIR/qstar-vim-report.txt`.
    pub(super) fn vim_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        const SRC: &str = "def add(a, b):\n    return a + b\n\nx = add(1, 2)\n";
        let base = std::env::temp_dir().join(format!("qstar-vim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("a.py"), SRC).unwrap();
        let was_on = Settings::get(cx).vim_mode;
        let was_helix = Settings::get(cx).helix_mode;
        // The yank below goes to the system clipboard: put it back after.
        let clipboard = cx.read_from_clipboard();
        Settings::update(cx, |s| { s.vim_mode = true; s.helix_mode = false; });
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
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
            let keys = |cx: &mut AsyncWindowContext, ks: &[&str]| {
                for k in ks {
                    let Ok(k) = Keystroke::parse(crate::util::intern(&crate::util::shortcut_in(k))) else { continue };
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
            };
            let text = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
            let cursor = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).cursor()).unwrap_or(usize::MAX);
            let state = |w: &Workspace, cx: &App| {
                (w.vim_status(cx), w.active_editor().map(|e| e.read(cx).block_cursor()), w.active_editor().map(|e| e.read(cx).cursor()))
            };
            let a = dir.join("a.py");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(a.clone(), window, cx));
            let opened = until(&this, cx, 10, |w, _| w.active_path().as_deref() == Some(a.as_path())).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        e.set_selected_range(0..0, cx);
                        e.focus(window, cx);
                    });
                }
            });
            wait(300).await;
            report.push((opened, "a.py opens".into()));

            keys(cx, &["escape"]);
            wait(100).await;
            let st = this.update(cx, |w, cx| state(w, cx)).ok();
            report.push((
                st.as_ref().is_some_and(|s| s.0.as_deref() == Some("NORMAL") && s.1 == Some(true)),
                format!("Normal mode: the status bar says so and the caret is a block ({st:?})"),
            ));
            keys(cx, &["w"]);
            let c = this.update(cx, |w, cx| cursor(w, cx)).unwrap_or(0);
            report.push((c == 4, format!("w moves to the next word ({c})")));
            keys(cx, &["q", "z"]);
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t == SRC, "letters that aren't commands type nothing in Normal mode".into()));

            keys(cx, &["c", "w"]);
            let st = this.update(cx, |w, cx| state(w, cx)).ok();
            report.push((
                st.as_ref().is_some_and(|s| s.0.as_deref() == Some("INSERT") && s.1 == Some(false)),
                format!("cw deletes the word and enters Insert mode with a bar caret ({st:?})"),
            ));
            keys(cx, &["p", "l", "u", "s", "escape"]);
            wait(100).await;
            let (t, c) = this.update(cx, |w, cx| (text(w, cx), cursor(w, cx))).unwrap_or_default();
            report.push((
                t.starts_with("def plus(a, b):\n") && c == 7,
                format!("typing in Insert mode, then Esc: back to Normal on the last letter ({:?}, {c})", t.lines().next()),
            ));

            keys(cx, &["j", "d", "d"]);
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t == "def plus(a, b):\n\nx = add(1, 2)\n", format!("dd deletes the line ({t:?})")));
            keys(cx, &["u"]);
            let undone = until(&this, cx, 3, |w, cx| text(w, cx) == "def plus(a, b):\n    return a + b\n\nx = add(1, 2)\n").await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((undone, format!("u undoes it in one step ({t:?})")));
            keys(cx, &["ctrl-r"]);
            let redone = until(&this, cx, 3, |w, cx| text(w, cx) == "def plus(a, b):\n\nx = add(1, 2)\n").await;
            report.push((redone, "Ctrl-R redoes it".into()));
            keys(cx, &["u"]);
            let _ = until(&this, cx, 3, |w, cx| text(w, cx).contains("return")).await;

            keys(cx, &["G", "y", "y", "P"]);
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t.ends_with("\nx = add(1, 2)\nx = add(1, 2)\n"), format!("G, yy, P copies the last line above it ({t:?})")));
            let clip = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).ok().flatten();
            report.push((clip.as_deref() == Some("x = add(1, 2)\n"), format!("the yank is on the system clipboard ({clip:?})")));

            keys(cx, &["g", "g", "V", "j"]);
            let sel = this.update(cx, |w, cx| w.active_editor().map(|e| e.read(cx).selected_range())).ok().flatten();
            let st = this.update(cx, |w, cx| state(w, cx)).ok();
            report.push((
                sel == Some(0..33) && st.as_ref().is_some_and(|s| s.0.as_deref() == Some("VISUAL LINE")),
                format!("gg V j selects the first two lines ({sel:?}, {st:?})"),
            ));
            keys(cx, &[">"]);
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            let st = this.update(cx, |w, cx| state(w, cx)).ok();
            report.push((
                t.starts_with("    def plus(a, b):\n        return a + b\n") && st.as_ref().is_some_and(|s| s.0.as_deref() == Some("NORMAL")),
                format!("> indents them and goes back to Normal ({:?})", t.lines().take(2).collect::<Vec<_>>()),
            ));

            keys(cx, &[":"]);
            let shown = until(&this, cx, 3, |w, _| w.palette.is_some()).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(p) = &w.palette {
                    p.update(cx, |p, cx| p.set_query("s/plus/total/", window, cx));
                }
            });
            wait(150).await;
            keys(cx, &["enter"]);
            let subbed = until(&this, cx, 3, |w, cx| text(w, cx).starts_with("    def total(a, b):\n")).await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((shown && subbed, format!(": opens the command line and s/plus/total/ changes the line ({:?})", t.lines().next())));

            // ⌘S still saves: Vim leaves Command-key shortcuts alone.
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
            });
            wait(150).await;
            keys(cx, &["cmd-s"]);
            let saved = until(&this, cx, 3, |w, cx| std::fs::read_to_string(&a).ok().is_some_and(|d| d == text(w, cx))).await;
            report.push((saved, "⌘S saves as usual".into()));

            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ToggleVimMode), cx));
            wait(150).await;
            let st = this.update(cx, |w, cx| state(w, cx)).ok();
            report.push((st.as_ref().is_some_and(|s| s.0.is_none() && s.1 == Some(false)), format!("turning Vim off brings the bar caret back ({st:?})")));
            let before = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            keys(cx, &["z"]);
            let typed = until(&this, cx, 2, |w, cx| text(w, cx).len() == before.len() + 1).await;
            report.push((typed, "with Vim off, letters type again".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-vim-report.txt"), out);
            let _ = this.update_in(cx, |w, _, cx| {
                Settings::update(cx, |s| { s.vim_mode = was_on; s.helix_mode = was_helix; });
                if let Some(c) = clipboard {
                    cx.write_to_clipboard(c);
                }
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

#[cfg(test)]
mod tests {
    use super::token;
    use gpui_kit::Keystroke;

    #[core::prelude::v1::test]
    fn keys_become_tokens() {
        let t = |s: &'static str| token(&Keystroke::parse(s).unwrap());
        assert_eq!(t("escape").as_deref(), Some("escape"));
        assert_eq!(t("ctrl-r").as_deref(), Some("ctrl-r"));
        assert_eq!(t("cmd-s"), None);
        assert_eq!(t("left"), None);
        assert_eq!(t("ctrl-z"), None);
    }
}
