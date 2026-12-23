//! Beside and above the code editor: the minimap (the whole file in
//! miniature; click or drag to scroll) and sticky scroll (the lines that
//! open the scopes around the top of the view, pinned there).

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    input::{EditorState, Position, RopeExt as _},
};
use gpui_kit::*;

/// Pixels per line in the minimap.
const PITCH: f32 = 2.0;
/// Width of one character in the minimap.
const CHAR: f32 = 1.0;
pub const WIDTH: f32 = 84.;
/// Most scope lines sticky scroll pins.
const MAX_STICKY: usize = 4;

/// Leading whitespace, tabs as four columns; `None` for a blank line.
fn indent(line: &str) -> Option<usize> {
    let mut n = 0;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4,
            '\r' | '\n' => return None,
            _ => return Some(n),
        }
    }
    None
}

/// A line that can open a scope: not a comment, not only closing brackets.
fn opens_scope(line: &str) -> bool {
    let t = line.trim();
    if t.starts_with("//") || t.starts_with('#') && !t.starts_with("#[") || t.starts_with("/*") || t.starts_with('*') || t.starts_with("--") {
        return false;
    }
    let closing = t.starts_with(['}', ')', ']']);
    !closing || t.ends_with(['{', '(', '[', ':'])
}

/// The lines (0-based, outermost first) that open the scopes around
/// `top`: each the nearest line above with less indentation than the one
/// after it.
pub fn scope_lines(line: &dyn Fn(usize) -> String, lines: usize, top: usize) -> Vec<usize> {
    if top == 0 || top >= lines {
        return Vec::new();
    }
    // The indentation the view starts at: the first line that has some.
    let Some(mut level) = (top..lines.min(top + 50)).find_map(|i| indent(&line(i))) else { return Vec::new() };
    let mut out = Vec::new();
    let mut i = top;
    let floor = top.saturating_sub(3000);
    while i > floor && level > 0 {
        i -= 1;
        let text = line(i);
        if let Some(n) = indent(&text)
            && n < level
        {
            level = n;
            if opens_scope(&text) {
                out.push(i);
            }
        }
    }
    out.reverse();
    if out.len() > MAX_STICKY {
        out.drain(..out.len() - MAX_STICKY);
    }
    out
}

/// What sticky scroll shows when `top` is the first line in view: the
/// pinned lines cover the first few rows, so the scopes are those of the
/// line just below them.
pub fn sticky_lines(line: &dyn Fn(usize) -> String, lines: usize, top: usize) -> Vec<usize> {
    let first = scope_lines(line, lines, top);
    let below = top + first.len();
    scope_lines(line, lines, below).into_iter().filter(|&l| l < below).collect()
}

fn line_of(e: &EditorState, i: usize) -> String {
    e.text().slice_line(i).to_string()
}

pub struct Minimap {
    editor: Entity<EditorState>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    _sub: Subscription,
}

impl Minimap {
    pub fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&editor, |_, _, cx| cx.notify());
        Self { editor, bounds: Rc::default(), dragging: false, _sub: sub }
    }

    /// Where the minimap's own scroll starts, in minimap pixels.
    fn offset(e: &EditorState, height: f32) -> f32 {
        let lines = e.text().lines_len();
        let content = e.content_height_f64() as f32;
        let lh = e.line_height().map(f32::from).unwrap_or(16.);
        let view = e.visible_row_range().map(|r| r.len() as f32 * lh).unwrap_or(height);
        let room = (content - view).max(1.);
        let fraction = (-(e.scroll_y_f64() as f32) / room).clamp(0., 1.);
        fraction * (lines as f32 * PITCH - height).max(0.)
    }

    /// Scroll the editor so the line under `y` (window coordinates) is in
    /// the middle of the view.
    fn scroll_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let local = f32::from(y - b.origin.y);
        let height = f32::from(b.size.height);
        self.editor.update(cx, |e, cx| {
            let lh = e.line_height().map(f32::from).unwrap_or(16.);
            let offset = Self::offset(e, height);
            let lines = e.text().lines_len().max(1);
            let line = ((local + offset) / PITCH).clamp(0., (lines - 1) as f32);
            let view = e.visible_row_range().map(|r| r.len() as f32 * lh).unwrap_or(height);
            let content = e.content_height_f64() as f32;
            let y = (line * lh - view / 2.).clamp(0., (content - view).max(0.));
            e.set_scroll_y_f64(-(y as f64), cx);
        });
    }
}

impl Minimap {
    pub fn bounds_for_test(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }

    pub fn scroll_for_test(&mut self, y: Pixels, cx: &mut Context<Self>) {
        self.scroll_to(y, cx);
    }
}

impl Render for Minimap {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let ink = theme.foreground.opacity(0.32);
        let faint = theme.muted_foreground.opacity(0.22);
        let lens = theme.foreground.opacity(0.07);
        let caret = theme.primary.opacity(0.7);
        let e = self.editor.read(cx);
        let height = f32::from(self.bounds.get().size.height).max(1.);
        let offset = Self::offset(e, height);
        let lines = e.text().lines_len();
        let first = (offset / PITCH) as usize;
        let count = (height / PITCH) as usize + 2;
        let cursor_line = e.cursor_position().line as usize;
        let max_chars = ((WIDTH - 10.) / CHAR) as usize;
        // (x, y, width, comment)
        // Seek once, then walk only the visible LF lines. The iterator
        // includes line endings, which indent and trim already handle.
        let first = first.min(lines);
        let count = count.min(lines - first);
        let mut bars = Vec::with_capacity(count);
        for (row, slice) in e.text().lines_at(first, ropey::LineType::LF).take(count).enumerate() {
            let i = first + row;
            let owned;
            let text: &str = match slice.as_str() {
                Some(text) => text,
                None => {
                    owned = slice.to_string();
                    &owned
                }
            };
            let Some(ind) = indent(text) else { continue };
            if ind >= max_chars { continue }
            let len = text.trim().chars().take(max_chars - ind).count();
            let t = text.trim_start();
            let comment = t.starts_with("//") || t.starts_with('#') && !t.starts_with("#[") || t.starts_with("/*") || t.starts_with('*');
            bars.push((ind as f32 * CHAR, i as f32 * PITCH - offset, len as f32 * CHAR, comment));
        }
        let shown = e.visible_row_range().unwrap_or(0..0);
        let lens_rect = (shown.start as f32 * PITCH - offset, (shown.len() as f32 * PITCH).max(6.));
        let caret_y = cursor_line as f32 * PITCH - offset;
        let bounds = self.bounds.clone();
        let view = cx.entity();
        div()
            .id("minimap")
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .relative()
            .cursor_pointer()
            .border_l_1()
            .border_color(theme.border.opacity(0.35))
            .child(
                canvas(
                    move |b, _, cx| {
                        let old = bounds.replace(b);
                        if old.size != b.size {
                            view.update(cx, |_, cx| cx.notify());
                        }
                    },
                    move |b, _, window, _| {
                        let o = b.origin;
                        let w = b.size.width;
                        // One layer: painted in this order, and placed among the
                        // window's shapes once instead of once per line.
                        window.paint_layer(b, |window| {
                            window.paint_quad(fill(Bounds::new(point(o.x, o.y + px(lens_rect.0)), size(w, px(lens_rect.1))), lens));
                            for (x, y, len, comment) in &bars {
                                if *len <= 0. {
                                    continue;
                                }
                                let r = Bounds::new(point(o.x + px(6. + x), o.y + px(*y)), size(px(*len), px(PITCH * 0.75)));
                                window.paint_quad(fill(r, if *comment { faint } else { ink }));
                            }
                            window.paint_quad(fill(Bounds::new(point(o.x, o.y + px(caret_y)), size(w, px(PITCH))), caret));
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.dragging = true;
                    this.scroll_to(ev.position.y, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.dragging && ev.pressed_button == Some(MouseButton::Left) {
                    this.scroll_to(ev.position.y, cx);
                } else {
                    this.dragging = false;
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                let lh = this.editor.read(cx).line_height().unwrap_or(px(16.));
                let dy = f32::from(ev.delta.pixel_delta(lh).y);
                this.editor.update(cx, |e, cx| e.scroll_by_y_f64(dy as f64, cx));
                let _ = window;
            }))
    }
}

pub struct StickyScroll {
    editor: Entity<EditorState>,
    _sub: Subscription,
}

impl StickyScroll {
    pub fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&editor, |_, _, cx| cx.notify());
        Self { editor, _sub: sub }
    }

    /// The pinned lines for the editor's current scroll.
    pub fn lines(e: &EditorState) -> Vec<usize> {
        let Some(range) = e.visible_row_range() else { return Vec::new() };
        let lh = e.line_height().map(f32::from).unwrap_or(16.);
        // The first line whose top is at or below the view's top.
        let top = ((-(e.scroll_y_f64() as f32)) / lh).ceil() as usize;
        let top = top.max(range.start);
        let lines = e.text().lines_len();
        sticky_lines(&|i| line_of(e, i), lines, top)
    }
}

impl Render for StickyScroll {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let e = self.editor.read(cx);
        let rows = Self::lines(e);
        if rows.is_empty() {
            return div().id("sticky").into_any_element();
        }
        let lh = e.line_height().unwrap_or(px(16.));
        let gutter = e.gutter_width().unwrap_or(px(40.));
        let tab = 4;
        let font_size = crate::settings::Settings::get(cx).font_size;
        gpui_kit::component::v_flex()
            .id("sticky")
            // The same face and size as the code under it.
            .font_family(theme.mono_font_family.clone())
            .text_size(px(font_size))
            // Lines as high as their rows. Text sticking out of the first one
            // would have the whole window laid out again whenever it shows.
            .line_height(lh)
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border.opacity(0.7))
            .shadow_sm()
            .children(rows.into_iter().map(|line| {
                let text = line_of(e, line).trim_end().replace('\t', &" ".repeat(tab));
                h_flex()
                    .id(("sticky-line", line))
                    .h(lh)
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.foreground.opacity(0.04)))
                    .child(
                        div()
                            .w(gutter)
                            .flex_none()
                            .pr_3()
                            .text_right()
                            .text_color(theme.muted_foreground.opacity(0.7))
                            .child((line + 1).to_string()),
                    )
                    .child(div().whitespace_nowrap().overflow_hidden().text_color(theme.foreground.opacity(0.9)).child(text))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.editor.update(cx, |e, cx| {
                            e.set_cursor_position(Position::new(line as u32, 0), window, cx);
                            let lh = e.line_height().map(f32::from).unwrap_or(16.);
                            e.set_scroll_y_f64(-((line as f32 * lh) as f64), cx);
                        });
                    }))
            }))
            .into_any_element()
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn at(src: &str) -> impl Fn(usize) -> String + '_ {
        move |i| src.split('\n').nth(i).unwrap_or("").to_string()
    }

    #[core::prelude::v1::test]
    fn finds_the_scopes_around_a_line() {
        let src = "impl A {\n    fn run(&self) {\n        let x = 1;\n\n        if x > 0 {\n            go();\n        }\n    }\n}\n";
        let n = src.split('\n').count();
        assert_eq!(scope_lines(&at(src), n, 5), vec![0, 1, 4]);
        assert_eq!(scope_lines(&at(src), n, 2), vec![0, 1]);
        assert_eq!(scope_lines(&at(src), n, 0), Vec::<usize>::new());
        // A blank line takes the indentation of the next one.
        assert_eq!(scope_lines(&at(src), n, 3), vec![0, 1]);
    }

    #[core::prelude::v1::test]
    fn skips_comments_and_closing_brackets() {
        let src = "class A:\n    # helper\n    def f(self):\n        pass\n    }\n        x\n";
        let n = src.split('\n').count();
        assert_eq!(scope_lines(&at(src), n, 3), vec![0, 2]);
        let src = "fn a() {\n}\nfn b() {\n    one();\n}\n";
        assert_eq!(scope_lines(&at(src), 5, 3), vec![2]);
    }

    #[core::prelude::v1::test]
    fn pinned_lines_leave_out_what_is_in_view() {
        let src = "fn a() {\n    if x {\n        b();\n        c();\n    }\n}\n";
        let n = src.split('\n').count();
        // Top line 1 ("if x {"): pinning "fn a" covers it, so both pin.
        assert_eq!(sticky_lines(&at(src), n, 1), vec![0, 1]);
        assert_eq!(sticky_lines(&at(src), n, 0), Vec::<usize>::new());
    }
}
