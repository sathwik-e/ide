//! Inline change peek: click a change marker in the gutter (or press ⌥F5)
//! to see what the committed file had there, and put it back with Revert.

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{GutterClick, GutterLane, RopeExt as _},
    v_flex,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{prelude::FluentBuilder as _, *};
use gpui_kit::component::WindowExt as _;

use super::Workspace;
use crate::ext::git_lines::{self, Change, Hunk};

actions!(peek, [NextChange, PrevChange, RevertChange, StageChange, ClosePeek]);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("alt-f5", NextChange, None),
        KeyBinding::new("shift-alt-f5", PrevChange, None),
        KeyBinding::new("escape", ClosePeek, Some("ChangePeek")),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Git: Show Next Change", Some("alt-f5"), Box::new(NextChange)),
        ("Git: Show Previous Change", Some("shift-alt-f5"), Box::new(PrevChange)),
        ("Git: Revert Change", None, Box::new(RevertChange)),
        ("Git: Stage Change", None, Box::new(StageChange)),
    ]
}

/// The change shown under its lines.
#[derive(Clone)]
pub struct ChangePeek {
    pub buffer: u64,
    pub hunk: Hunk,
    /// 1-based position among the file's changes, and how many there are.
    pub index: usize,
    pub total: usize,
    pub old_text: String,
    pub new_text: String,
}

impl Workspace {
    /// A click on the gutter strip of buffer `id`: dots toggle breakpoints,
    /// bars show the change.
    pub(super) fn on_gutter_click(&mut self, id: u64, click: GutterClick, window: &mut Window, cx: &mut Context<Self>) {
        match click.lane {
            GutterLane::Dots => self.dbg_toggle_breakpoint(id, click.line as u32, cx),
            GutterLane::Bars => {
                if self.peek.as_ref().is_some_and(|p| p.buffer == id && p.hunk.touches(click.line)) {
                    self.peek = None;
                    cx.notify();
                } else {
                    self.peek_at_line(id, click.line, window, cx);
                }
            }
        }
    }

    /// The committed text and the editor's text, when the file is tracked.
    pub(super) fn peek_texts(&self, id: u64, cx: &App) -> Option<(std::sync::Arc<String>, String)> {
        let base = self.ext.get(&id)?.head.clone().flatten()?;
        let editor = self.buffers.iter().find(|b| b.id == id)?.editor()?;
        Some((base, editor.read(cx).value().to_string()))
    }

    fn make_peek(id: u64, base: &str, current: &str, hunks: &[Hunk], ix: usize) -> ChangePeek {
        let hunk = hunks[ix].clone();
        ChangePeek {
            buffer: id,
            old_text: git_lines::slice_lines(base, &hunk.old).to_string(),
            new_text: git_lines::slice_lines(current, &hunk.new).to_string(),
            hunk,
            index: ix + 1,
            total: hunks.len(),
        }
    }

    pub(super) fn peek_at_line(&mut self, id: u64, line: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((base, current)) = self.peek_texts(id, cx) else { return };
        let hunks = git_lines::hunks(&base, &current);
        let Some(ix) = hunks.iter().position(|h| h.touches(line)) else {
            self.peek = None;
            cx.notify();
            return;
        };
        self.peek = Some(Self::make_peek(id, &base, &current, &hunks, ix));
        cx.notify();
    }

    /// Show the next (or previous) change after the open peek or the cursor,
    /// wrapping around, and move the cursor to it.
    fn peek_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, editor)) = self.active_text() else { return };
        let Some((base, current)) = self.peek_texts(id, cx) else {
            window.push_notification("No committed version of this file to compare with.", cx);
            return;
        };
        let hunks = git_lines::hunks(&base, &current);
        if hunks.is_empty() {
            self.peek = None;
            window.push_notification("No changes in this file.", cx);
            cx.notify();
            return;
        }
        let from = match &self.peek {
            Some(p) if p.buffer == id => p.hunk.new.start,
            _ => editor.read(cx).cursor_position().line as usize,
        };
        let peeked = self.peek.as_ref().filter(|p| p.buffer == id).map(|p| p.hunk.clone());
        let ix = if forward {
            hunks
                .iter()
                .position(|h| h.new.start > from || (peeked.is_none() && h.touches(from) && h.new.start == from))
                .unwrap_or(0)
        } else {
            hunks.iter().rposition(|h| h.new.start < from).unwrap_or(hunks.len() - 1)
        };
        let hunk = hunks[ix].clone();
        self.peek = Some(Self::make_peek(id, &base, &current, &hunks, ix));
        let line = hunk.new.start.min(editor.read(cx).text().lines_len().saturating_sub(1));
        editor.update(cx, |e, cx| {
            e.set_cursor_position(gpui_kit::component::input::Position::new(line as u32, 0), window, cx);
        });
        cx.notify();
    }

    /// Put the committed lines back (one undo step).
    fn peek_revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(peek) = self.peek.take() else {
            // No peek open: revert the change at the cursor.
            if let Some((id, editor)) = self.active_text() {
                let line = editor.read(cx).cursor_position().line as usize;
                self.peek_at_line(id, line, window, cx);
                if self.peek.is_some() {
                    self.peek_revert(window, cx);
                }
            }
            return;
        };
        let Some((base, current)) = self.peek_texts(peek.buffer, cx) else { return };
        // The text may have changed since the peek opened: find the hunk again.
        let hunks = git_lines::hunks(&base, &current);
        let Some(hunk) = hunks.iter().find(|h| **h == peek.hunk).or_else(|| hunks.iter().find(|h| h.touches(peek.hunk.new.start))) else {
            cx.notify();
            return;
        };
        let (range, text) = git_lines::revert_edit(&base, &current, hunk);
        if let Some(editor) = self.buffers.iter().find(|b| b.id == peek.buffer).and_then(|b| b.editor().cloned()) {
            editor.update(cx, |e, cx| {
                e.replace_text_in_ranges(&[(range.clone(), text)], window, cx);
                let line = e.text().offset_to_point(range.start.min(e.text().len())).row;
                e.set_cursor_position(gpui_kit::component::input::Position::new(line as u32, 0), window, cx);
            });
        }
        cx.notify();
    }

    /// Stage just this change: the index gets it, the file and the other
    /// changes stay as they are.
    pub(super) fn peek_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::notification::Notification;
        let Some(peek) = self.peek.clone().or_else(|| {
            let (id, editor) = self.active_text()?;
            let line = editor.read(cx).cursor_position().line as usize;
            let (base, current) = self.peek_texts(id, cx)?;
            let hunks = git_lines::hunks(&base, &current);
            let ix = hunks.iter().position(|h| h.touches(line))?;
            Some(Self::make_peek(id, &base, &current, &hunks, ix))
        }) else {
            window.push_notification(crate::i18n::tr("Put the cursor on a changed line to stage that change."), cx);
            return;
        };
        let Some(buffer) = self.buffers.iter().find(|b| b.id == peek.buffer) else { return };
        let (Some(path), Some(editor)) = (buffer.path.clone(), buffer.editor().cloned()) else { return };
        let Some(root) = git_lines::repo_root(&path) else { return };
        // Compared with plain \n line ends either side; the index keeps
        // the ends it had.
        let current = editor.read(cx).value().replace("\r\n", "\n");
        let result = (|| -> Result<bool, String> {
            let index = git_lines::index_contents(&root, &path).ok_or_else(|| crate::i18n::tr("This file isn't in the index: stage it from Source Control.").to_string())?;
            let index = String::from_utf8(index).map_err(|_| crate::i18n::tr("This file isn't UTF-8 text, so stage it whole from Source Control.").to_string())?;
            let crlf = index.contains("\r\n");
            let index = if crlf { index.replace("\r\n", "\n") } else { index };
            let want = &peek.hunk.new;
            let Some(hunk) = git_lines::hunks(&index, &current)
                .into_iter()
                .find(|h| h.touches(want.start) || (h.new.start < want.end && want.start < h.new.end))
            else {
                return Ok(false);
            };
            let staged = git_lines::apply_hunk(&index, &current, &hunk);
            let staged = if crlf { staged.replace('\n', "\r\n") } else { staged };
            git_lines::stage_contents(&root, &path, staged.as_bytes())?;
            Ok(true)
        })();
        match result {
            Ok(true) => {
                self.peek = None;
                self.git.update(cx, |g, cx| g.refresh(cx));
                window.push_notification(Notification::success(crate::i18n::tr("Staged this change. The rest of the file isn't staged.")).title(crate::i18n::tr("Change staged")), cx);
            }
            Ok(false) => window.push_notification(crate::i18n::tr("This change is already staged."), cx),
            Err(e) => window.push_notification(Notification::error(e).title(crate::i18n::tr("Couldn't stage the change")), cx),
        }
        cx.notify();
    }

    /// Editing the file closes its peek (the change it showed moves or
    /// goes away; ⌥F5 shows it again).
    pub(super) fn peek_on_change(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.peek.as_ref().is_some_and(|p| p.buffer == id) {
            self.peek = None;
            cx.notify();
        }
    }

    pub(super) fn peek_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.when(self.peek.is_some(), |d| d.key_context("ChangePeek"))
            .on_action(cx.listener(|this, _: &NextChange, window, cx| this.peek_step(true, window, cx)))
            .on_action(cx.listener(|this, _: &PrevChange, window, cx| this.peek_step(false, window, cx)))
            .on_action(cx.listener(|this, _: &RevertChange, window, cx| this.peek_revert(window, cx)))
            .on_action(cx.listener(|this, _: &StageChange, window, cx| this.peek_stage(window, cx)))
            .on_action(cx.listener(|this, _: &ClosePeek, _, cx| {
                if this.peek.take().is_some() {
                    cx.notify();
                } else {
                    cx.propagate();
                }
            }))
    }

    /// The peek card, anchored under the change's last line. Hidden while the
    /// change is scrolled out of view or its tab isn't showing.
    pub(super) fn render_peek(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let peek = self.peek.as_ref()?;
        let b = self.buffers.iter().find(|b| b.id == peek.buffer)?;
        if !self.is_showing(peek.buffer) {
            return None;
        }
        let editor = b.editor()?.read(cx);
        let text = editor.text();
        let lines = text.lines_len();
        // The anchor: the start of the line after the change.
        let anchor_line = peek.hunk.new.end.max(peek.hunk.new.start);
        let (offset, below) = if anchor_line < lines {
            (text.line_start_offset(anchor_line), false)
        } else {
            (text.line_start_offset(lines.saturating_sub(1)), true)
        };
        let anchor = editor.range_to_bounds(&(offset..offset))?;
        let area = editor.input_bounds();
        let top = if below { anchor.bottom() } else { anchor.top() };
        if top < area.top() || top > area.bottom() - px(20.) {
            return None;
        }
        let left = area.left() + editor.text_origin_offset().unwrap_or(px(48.)) - px(6.);
        let width = (area.right() - left - px(18.)).max(px(320.));
        let max_height = (area.bottom() - top - px(8.)).clamp(px(90.), px(320.));

        let theme = cx.theme().clone();
        let dark = theme.is_dark();
        let kind = peek.hunk.kind();
        let removed = crate::ext::git_color(Change::Deleted);
        let added = crate::ext::git_color(Change::Added);
        let font = theme.mono_font_family.clone();
        let font_size = crate::settings::Settings::get(cx).font_size - 0.5;
        let row = |sign: &'static str, line: &str, color: Hsla| {
            h_flex()
                .min_h(px(font_size * 1.55))
                .bg(color.opacity(if dark { 0.13 } else { 0.10 }))
                .child(div().w(px(22.)).flex_shrink_0().text_center().text_color(color).child(sign))
                .child(div().flex_1().whitespace_nowrap().text_color(theme.foreground.opacity(0.92)).child(line.replace('\t', "    ")))
        };
        let old_lines: Vec<&str> = peek.old_text.lines().collect();
        let new_lines: Vec<&str> = peek.new_text.lines().collect();
        let summary = match kind {
            Change::Added => format!("{} added", plural(new_lines.len(), "line")),
            Change::Deleted => format!("{} removed", plural(old_lines.len(), "line")),
            Change::Modified => format!("{} → {}", plural(old_lines.len(), "line"), new_lines.len()),
        };
        let card = v_flex()
            .id("change-peek")
            .occlude()
            .w(width)
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .h(px(32.))
                    .px_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border.opacity(0.7))
                    .child(div().size(px(8.)).rounded_full().bg(crate::ext::git_color(kind)))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(match kind {
                        Change::Added => "Added",
                        Change::Deleted => "Removed",
                        Change::Modified => "Changed",
                    }))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(summary))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} of {}", peek.index, peek.total)))
                    .child(
                        Button::new("peek-prev")
                            .xsmall()
                            .ghost()
                            .icon(Lucide::ChevronUp)
                            .tooltip(crate::util::keys("Previous Change (⇧⌥F5)"))
                            .on_click(cx.listener(|this, _, window, cx| this.peek_step(false, window, cx))),
                    )
                    .child(
                        Button::new("peek-next")
                            .xsmall()
                            .ghost()
                            .icon(Lucide::ChevronDown)
                            .tooltip(crate::util::keys("Next Change (⌥F5)"))
                            .on_click(cx.listener(|this, _, window, cx| this.peek_step(true, window, cx))),
                    )
                    .child(
                        Button::new("peek-stage")
                            .xsmall()
                            .outline()
                            .icon(Lucide::Plus)
                            .label(crate::i18n::tr("Stage"))
                            .tooltip(crate::i18n::tr("Stage just this change"))
                            .on_click(cx.listener(|this, _, window, cx| this.peek_stage(window, cx))),
                    )
                    .child(
                        Button::new("peek-revert")
                            .xsmall()
                            .outline()
                            .icon(Lucide::Undo2)
                            .label("Revert")
                            .on_click(cx.listener(|this, _, window, cx| this.peek_revert(window, cx))),
                    )
                    .child(
                        Button::new("peek-close")
                            .xsmall()
                            .ghost()
                            .icon(Lucide::X)
                            .tooltip("Close (Esc)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.peek = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("change-peek-lines")
                    .max_h(max_height - px(32.))
                    .overflow_y_scroll()
                    .py_1()
                    .font_family(font)
                    .text_size(px(font_size))
                    .when(old_lines.is_empty(), |d| {
                        d.child(div().px_3().py_1().text_xs().text_color(theme.muted_foreground).child("Not in the last commit."))
                    })
                    .children(old_lines.iter().map(|l| row("−", l, removed)))
                    .when(kind == Change::Deleted, |d| d.child(div().px_3().py_1().text_xs().text_color(theme.muted_foreground).child("Revert puts these lines back.")))
                    .children(new_lines.iter().map(|l| row("+", l, added))),
            );
        Some(
            deferred(anchored().position(point(left, top)).snap_to_window().child(card))
                .with_priority(5)
                .into_any_element(),
        )
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
