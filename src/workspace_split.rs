//! Split editor: two tab groups side by side. ⌘\ splits (moving the
//! focused tab to the other side), ⌘1 / ⌘2 focus a side, tabs can be dragged
//! between sides, and closing a side's last tab closes the split.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::Workspace;

actions!(split, [SplitEditor, FocusLeftEditor, FocusRightEditor, MoveTabToOtherSide, CloseSplit]);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(crate::util::shortcut("cmd-\\"), SplitEditor, None),
        KeyBinding::new(crate::util::shortcut("cmd-1"), FocusLeftEditor, None),
        KeyBinding::new(crate::util::shortcut("cmd-2"), FocusRightEditor, None),
        KeyBinding::new(crate::util::shortcut("cmd-k cmd-\\"), CloseSplit, None),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("View: Split Editor", Some("cmd-\\"), Box::new(SplitEditor)),
        ("View: Move Tab to Other Side", None, Box::new(MoveTabToOtherSide)),
        ("View: Focus Left Editor", Some("cmd-1"), Box::new(FocusLeftEditor)),
        ("View: Focus Right Editor", Some("cmd-2"), Box::new(FocusRightEditor)),
        ("View: Close Split", Some("cmd-k cmd-\\"), Box::new(CloseSplit)),
    ]
}

/// A tab being dragged (to another side, or to a new place in a tab bar).
#[derive(Clone)]
pub struct DraggedTab {
    pub id: u64,
    pub title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2p5()
            .py_1()
            .rounded(px(8.))
            .text_sm()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .text_color(theme.foreground)
            .child(self.title.clone())
    }
}

impl Workspace {
    /// Back to one group: every tab joins the left side.
    pub(super) fn unsplit(&mut self) {
        let shown = self.pane_active[self.focused_pane].or(self.pane_active[0]).or(self.pane_active[1]);
        for b in self.buffers.iter_mut() {
            b.pane = 0;
        }
        self.split = false;
        self.focused_pane = 0;
        self.pane_active = [shown.or(self.buffers.first().map(|b| b.id)), None];
    }

    /// Move tab `id` to `pane`, before tab `before` (or at the end), and show it.
    pub(super) fn move_tab(&mut self, id: u64, pane: usize, before: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if before == Some(id) {
            return;
        }
        let Some(from) = self.buffers.iter().position(|b| b.id == id) else { return };
        if !self.ensure_loaded(from, window, cx) { return; }
        let old_pane = self.buffers[from].pane;
        // Dropping on the only side's own bar or content changes nothing.
        if !self.split && pane == 0 && before.is_none() {
            return;
        }
        if old_pane != pane {
            self.keep_tab(id, cx);
        }
        let mut tab = self.buffers.remove(from);
        tab.pane = pane;
        if pane == 1 {
            self.split = true;
        }
        let at = before
            .and_then(|b| self.buffers.iter().position(|x| x.id == b))
            .or_else(|| self.buffers.iter().rposition(|b| b.pane == pane).map(|i| i + 1))
            .unwrap_or(self.buffers.len());
        self.buffers.insert(at, tab);
        if old_pane != pane && self.pane_active[old_pane] == Some(id) {
            let left: Vec<usize> = (0..self.buffers.len()).filter(|i| self.buffers[*i].pane == old_pane).collect();
            let next = left.iter().copied().filter(|i| *i >= from)
                .chain(left.iter().rev().copied().filter(|i| *i < from))
                .find(|&i| self.ensure_loaded(i, window, cx));
            self.pane_active[old_pane] = next.map(|i| self.buffers[i].id);
        }
        if self.split && !self.buffers.iter().any(|b| b.pane == old_pane) {
            self.unsplit();
        }
        if let Some(ix) = self.buffers.iter().position(|b| b.id == id) {
            self.activate(ix, window, cx);
        }
        cx.notify();
    }

    /// ⌘\: split, moving the focused tab to the right. With one tab, the
    /// right side starts empty and the next file opens there. When already
    /// split, the focused tab moves to the other side.
    fn split_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.active.and_then(|ix| self.buffers.get(ix)).map(|b| (b.id, b.pane));
        if self.split {
            if let Some((id, pane)) = focused {
                self.move_tab(id, 1 - pane, None, window, cx);
            }
            return;
        }
        let tabs = self.buffers.len();
        match focused {
            Some((id, _)) if tabs >= 2 => self.move_tab(id, 1, None, window, cx),
            _ => {
                self.split = true;
                self.focused_pane = 1;
                self.pane_active[1] = None;
                self.active = None;
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn focus_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.split || pane == self.focused_pane && self.active.is_some() {
            return;
        }
        match self.pane_active[pane].and_then(|id| self.buffers.iter().position(|b| b.id == id)) {
            Some(ix) => self.activate(ix, window, cx),
            None => {
                self.focused_pane = pane;
                self.active = None;
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
        }
    }

    /// ⌃Tab / ⌃⇧Tab: the next tab on the focused side.
    pub(super) fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let pane = if self.split { self.focused_pane } else { 0 };
        let same: Vec<usize> = (0..self.buffers.len()).filter(|i| self.buffers[*i].pane == pane).collect();
        if same.is_empty() {
            return;
        }
        let at = self.active.and_then(|a| same.iter().position(|i| *i == a)).unwrap_or(0);
        let n = same.len();
        let next = if forward { (at + 1) % n } else { (at + n - 1) % n };
        self.activate(same[next], window, cx);
    }

    pub(super) fn split_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &SplitEditor, window, cx| this.split_editor(window, cx)))
            .on_action(cx.listener(|this, _: &MoveTabToOtherSide, window, cx| this.split_editor(window, cx)))
            .on_action(cx.listener(|this, _: &FocusLeftEditor, window, cx| this.focus_pane(0, window, cx)))
            .on_action(cx.listener(|this, _: &FocusRightEditor, window, cx| {
                if this.split {
                    this.focus_pane(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseSplit, window, cx| {
                if this.split {
                    this.unsplit();
                    if let Some(ix) = this.pane_active[0].and_then(|id| this.buffers.iter().position(|b| b.id == id)) {
                        this.activate(ix, window, cx);
                    }
                    cx.notify();
                }
            }))
    }

    /// The trailing buttons of a pane's tab bar.
    pub(super) fn render_split_buttons(&self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        if !self.split {
            if self.buffers.is_empty() {
                return div().into_any_element();
            }
            return Button::new("split-right")
                .xsmall()
                .ghost()
                .icon(Lucide::Columns2)
                .tooltip(crate::util::keys("Split Editor (⌘\\)"))
                .on_click(cx.listener(|this, _, window, cx| this.split_editor(window, cx)))
                .into_any_element();
        }
        if pane == 1 {
            return Button::new("close-split")
                .xsmall()
                .ghost()
                .icon(Lucide::X)
                .tooltip(crate::util::keys("Close Split (⌘K ⌘\\)"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.unsplit();
                    if let Some(ix) = this.pane_active[0].and_then(|id| this.buffers.iter().position(|b| b.id == id)) {
                        this.activate(ix, window, cx);
                    }
                    cx.notify();
                }))
                .into_any_element();
        }
        div().into_any_element()
    }

    /// One side: its tab bar and the tab it shows.
    fn render_pane(&self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let shown = self.pane_active[pane].and_then(|id| self.buffers.iter().position(|b| b.id == id && b.pane == pane));
        let content: AnyElement = match shown {
            Some(ix) => self.render_pane_content(ix, cx),
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Open a file here")
                .child(
                    h_flex()
                        .gap_3()
                        .text_xs()
                        .text_color(theme.muted_foreground.opacity(0.7))
                        .child(crate::util::keys("⌘P Go to File"))
                        .child("or drag a tab"),
                )
                .into_any_element(),
        };
        let focused = self.focused_pane == pane;
        v_flex()
            .id(("pane", pane))
            .size_full()
            .when(self.split && focused, |d| d.border_t_2().border_color(theme.primary.opacity(0.55)))
            .when(self.split && !focused, |d| d.border_t_2().border_color(gpui_kit::transparent_black()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| this.focus_pane(pane, window, cx)),
            )
            .child(self.render_tabs(pane, cx))
            .children(shown.and_then(|ix| self.render_crumbs(ix, cx)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .drag_over::<DraggedTab>(|d, _, _, cx| d.bg(cx.theme().primary.opacity(0.06)))
                    .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                        // Onto the content of the only side: split to the right.
                        let target = if this.split { pane } else { 1 };
                        this.move_tab(tab.id, target, None, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// The editor area: the welcome page, one side, or both.
    pub(super) fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        if !self.split {
            if self.buffers.is_empty() {
                return self.render_welcome(cx).into_any_element();
            }
            return self.render_pane(0, cx);
        }
        h_resizable("editor-split")
            .child(resizable_panel().size_range(px(200.)..Pixels::MAX).child(self.render_pane(0, cx)))
            .child(resizable_panel().size_range(px(200.)..Pixels::MAX).child(self.render_pane(1, cx)))
            .into_any_element()
    }
}
