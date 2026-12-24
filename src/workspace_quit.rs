//! Asking before unsaved changes are lost: on Quit (every window) and when a
//! window is closed (that window). Save All saves every named file (and
//! waits for format-on-save to finish); Don't Save goes ahead; Cancel, Esc
//! or the close button keeps everything open.

use std::time::{Duration, Instant};

use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::Notification,
};
use gpui_kit::*;

use super::Workspace;

struct QuitNotice;

/// What a window would lose.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Unsaved {
    /// Named files with changes.
    pub named: Vec<String>,
    /// Untitled tabs with changes (they need a name before they can be saved).
    pub untitled: usize,
}

impl Unsaved {
    pub fn total(&self) -> usize {
        self.named.len() + self.untitled
    }

    fn add(&mut self, other: Unsaved) {
        self.named.extend(other.named);
        self.untitled += other.untitled;
    }
}

/// "main.rs", "main.rs and notes.txt", "main.rs, notes.txt and 3 others".
pub fn describe(u: &Unsaved) -> String {
    let mut names: Vec<String> = u.named.iter().map(|n| format!("\u{201c}{n}\u{201d}")).collect();
    let untitled = match u.untitled {
        0 => None,
        1 => Some("an untitled tab".to_string()),
        n => Some(format!("{n} untitled tabs")),
    };
    let shown = 2;
    let more = names.len().saturating_sub(shown);
    names.truncate(shown);
    if more > 0 {
        names.push(format!("{more} other file{}", if more == 1 { "" } else { "s" }));
    }
    names.extend(untitled);
    match names.len() {
        0 => String::new(),
        1 => names.remove(0),
        _ => {
            let last = names.pop().unwrap_or_default();
            format!("{} and {last}", names.join(", "))
        }
    }
}

/// Quitting without asking: the self-tests (other than the one for this)
/// quit with edits on purpose.
fn skip_checks() -> bool {
    std::env::args().any(|a| {
        matches!(a.as_str(), "--selftest-features" | "--selftest-recovery" | "--selftest-replace" | "--selftest-stage" | "--selftest-ext" | "--selftest-update" | "--selftest-restore" | "--selftest-collab-host" | "--selftest-collab-guest" | "--bench-tabs" | "--bench" | "--screenshots")
    })
}

impl Workspace {
    pub fn unsaved(&self) -> Unsaved {
        let mut u = Unsaved::default();
        for b in self.buffers.iter().filter(|b| b.dirty) {
            match &b.path {
                None if b.results.is_some() => u.named.push(b.title()),
                Some(_) => u.named.push(b.title().to_string()),
                None => u.untitled += 1,
            }
        }
        u
    }

    /// Save every named file with changes (untitled ones are left).
    fn save_named(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ixs: Vec<usize> = (0..self.buffers.len()).filter(|&ix| self.buffers[ix].dirty && (self.buffers[ix].path.is_some() || self.buffers[ix].results.is_some())).collect();
        for ix in ixs {
            self.save_buffer(ix, false, window, cx);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    /// Every window, then quit.
    Quit,
    /// One window, then close it.
    Window(AnyWindowHandle),
}

fn workspaces(scope: Scope, cx: &mut App) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    crate::opener::Windows::all(cx)
        .into_iter()
        .filter(|(h, _)| scope == Scope::Quit || scope == Scope::Window(*h))
        .filter_map(|(h, ws)| Some((h, ws.upgrade()?)))
        .collect()
}

fn unsaved_in(scope: Scope, cx: &mut App) -> Unsaved {
    let mut total = Unsaved::default();
    for (_, ws) in workspaces(scope, cx) {
        total.add(ws.read(cx).unsaved());
    }
    total
}

fn finish(scope: Scope, cx: &mut App) {
    // Unsaved tabs were saved or deliberately not saved: their crash
    // backups aren't wanted any more.
    for (_, ws) in workspaces(scope, cx) {
        ws.update(cx, |ws, _| ws.recovery_discard_all());
    }
    match scope {
        Scope::Quit => crate::quit_now(cx),
        Scope::Window(handle) => {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
}

/// ⌘Q / Quit QStar: ask first when anything is unsaved. Call it outside any
/// window update (e.g. from `cx.defer`).
pub fn request_quit(cx: &mut App) {
    if skip_checks() || unsaved_in(Scope::Quit, cx).total() == 0 {
        crate::quit_now(cx);
        return;
    }
    // Ask in the window that has unsaved files (the most recent one).
    let target = workspaces(Scope::Quit, cx).into_iter().rev().find(|(_, ws)| ws.read(cx).unsaved().total() > 0);
    if let Some((handle, _)) = target {
        ask(Scope::Quit, handle, cx);
    }
}

/// The window's close button: returns whether it may close now. When it has
/// unsaved files it asks instead (and closes itself after the answer).
pub fn should_close(handle: AnyWindowHandle, cx: &mut App) -> bool {
    if cx.has_global::<crate::opener::Quitting>() || skip_checks() || unsaved_in(Scope::Window(handle), cx).total() == 0 {
        return true;
    }
    // Ask once the platform's close call is over.
    cx.defer(move |cx| ask(Scope::Window(handle), handle, cx));
    false
}

fn ask(scope: Scope, handle: AnyWindowHandle, cx: &mut App) {
    let unsaved = unsaved_in(scope, cx);
    let _ = handle.update(cx, |_, window, cx| {
        window.activate_window();
        if window.has_active_dialog(cx) {
            return; // already asking
        }
        let title = match scope {
            Scope::Quit => "Save changes before quitting?",
            Scope::Window(_) => "Save changes before closing this window?",
        };
        let mut detail = format!("Your changes to {} will be lost if you don't save them.", describe(&unsaved));
        if unsaved.untitled > 0 {
            detail.push_str(" Untitled tabs need a name first, so Save All leaves them open.");
        }
        window.open_alert_dialog(cx, move |dialog, _, _| {
            dialog
                .title(title)
                .description(detail.clone())
                .close_button(true)
                .on_ok(move |_, window, cx| {
                    // Enter: the same as Save All.
                    window.close_dialog(cx);
                    cx.defer(move |cx| save_all_then(scope, cx));
                    false
                })
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(Button::new("unsaved-discard").label("Don't Save").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cx.defer(move |cx| finish(scope, cx));
                        }))
                        .child(div().flex_1())
                        .child(Button::new("unsaved-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("unsaved-save").primary().label("Save All").on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            cx.defer(move |cx| save_all_then(scope, cx));
                        })),
                )
        });
    });
}

/// Save every named file in scope; quit or close once they're all written
/// (format-on-save finishes asynchronously). Stops, and says why, when
/// something is still unsaved.
fn save_all_then(scope: Scope, cx: &mut App) {
    for (handle, ws) in workspaces(scope, cx) {
        let _ = handle.update(cx, |_, window, cx| ws.update(cx, |this, cx| this.save_named(window, cx)));
    }
    cx.spawn(async move |cx| {
        let started = Instant::now();
        loop {
            let left = cx.update(|cx| unsaved_in(scope, cx));
            if left.named.is_empty() || started.elapsed() > Duration::from_secs(20) {
                let _ = cx.update(|cx| {
                    if left.total() == 0 {
                        finish(scope, cx);
                        return;
                    }
                    let why = if left.named.is_empty() {
                        format!("{} still need{} a name: save or close {}, then try again.",
                            describe(&left), if left.untitled == 1 { "s" } else { "" }, if left.untitled == 1 { "it" } else { "them" })
                    } else {
                        format!("Couldn't save {}.", describe(&Unsaved { named: left.named.clone(), untitled: 0 }))
                    };
                    let what = if scope == Scope::Quit { "QStar didn't quit" } else { "The window stayed open" };
                    let target = workspaces(scope, cx).into_iter().find(|(_, ws)| ws.read(cx).unsaved().total() > 0).map(|(h, _)| h);
                    if let Some(handle) = target {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.push_notification(Notification::warning(why).title(what).id::<QuitNotice>(), cx);
                        });
                    }
                });
                return;
            }
            smol::Timer::after(Duration::from_millis(100)).await;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{Unsaved, describe};

    fn u(named: &[&str], untitled: usize) -> Unsaved {
        Unsaved { named: named.iter().map(|s| s.to_string()).collect(), untitled }
    }

    #[test]
    fn describes_what_would_be_lost() {
        assert_eq!(describe(&u(&["a.rs"], 0)), "\u{201c}a.rs\u{201d}");
        assert_eq!(describe(&u(&["a.rs", "b.py"], 0)), "\u{201c}a.rs\u{201d} and \u{201c}b.py\u{201d}");
        assert_eq!(describe(&u(&["a.rs", "b.py", "c.go"], 0)), "\u{201c}a.rs\u{201d}, \u{201c}b.py\u{201d} and 1 other file");
        assert_eq!(describe(&u(&["a", "b", "c", "d"], 2)), "\u{201c}a\u{201d}, \u{201c}b\u{201d}, 2 other files and 2 untitled tabs");
        assert_eq!(describe(&u(&[], 1)), "an untitled tab");
        assert_eq!(u(&["a"], 2).total(), 3);
    }
}
