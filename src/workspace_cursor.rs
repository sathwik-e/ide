//! Where each editor's caret is, kept without the workspace reading its
//! editors as it draws. The UI framework draws a view again when an entity it
//! read changes, and an editor changes on every keystroke, so a workspace that
//! read the caret would rebuild the whole window for each one. Instead:
//!
//! - the status bar's "Ln, Col" is its own small view, [`CursorStatus`], which
//!   is all that draws again as the caret moves;
//! - so are the breadcrumbs above each editor, [`Crumbs`];
//! - an observer on each editor keeps [`Workspace::cursors`] (line and offset)
//!   current. As a shown editor's caret moves to another function it has the
//!   breadcrumbs draw again, and the workspace only when the outline is open
//!   and highlights another item.

use super::*;
use gpui_kit::component::RopeExt as _;

impl Workspace {
    /// Keep tab `id`'s caret in [`Workspace::cursors`], and the Go Back history,
    /// as the editor changes.
    pub(super) fn observe_cursor(&mut self, id: u64, editor: &Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        self.note_cursor(id, editor, cx);
        cx.observe_in(editor, window, move |this, editor, _, cx| {
            let moved = this.cursor_offset(id) != editor.read(cx).cursor();
            if this.note_cursor(id, &editor, cx) && this.is_showing(id) {
                this.redraw_line_view(id, cx);
            }
            if this.active.and_then(|ix| this.buffers.get(ix)).is_some_and(|b| b.id == id) {
                if moved {
                    this.ext_cursor_changed(id, cx);
                }
                this.nav_track(cx);
            }
        })
    }

    /// Store tab `id`'s caret; whether its line changed.
    fn note_cursor(&mut self, id: u64, editor: &Entity<EditorState>, cx: &App) -> bool {
        let e = editor.read(cx);
        let now = (e.cursor_position().line, e.cursor());
        self.cursors.insert(id, now).is_none_or(|was| was.0 != now.0)
    }

    /// What tab `id`'s caret line decides on screen.
    pub(super) fn line_view(&self, id: u64) -> LineView {
        let line = self.cursor_line(id) + 1;
        let (crumbs, test) = match &self.crumbs {
            Some((crumb_id, syms, ends, tests)) if *crumb_id == id => (
                crate::symbols::path_at(syms, ends, line).into_iter().map(|s| (s.line, s.name.clone())).collect(),
                crate::testing::at(tests, line).map(|t| t.name.clone()),
            ),
            _ => (Vec::new(), None),
        };
        let active = self.active.and_then(|ix| self.buffers.get(ix)).is_some_and(|b| b.id == id);
        let outline = (active && self.sidebar_visible && self.sidebar_mode == SidebarMode::Outline)
            .then(|| super::outline_glue::current(self.outline_items_now(), line))
            .flatten();
        LineView { crumbs, test, outline }
    }

    /// Draw again whatever tab `id`'s caret line decides, if it changed.
    pub(super) fn redraw_line_view(&mut self, id: u64, cx: &mut Context<Self>) {
        let now = self.line_view(id);
        let Some(was) = self.line_views.get(&id) else { return cx.notify() };
        if was.outline != now.outline {
            cx.notify();
        } else if *was != now {
            if let Some(crumbs) = self.crumb_views.borrow().get(&id) {
                crumbs.update(cx, |_, cx| cx.notify());
            }
        }
        self.line_views.insert(id, now);
    }

    /// As the workspace draws: what each shown tab's caret line decides.
    pub(super) fn note_line_views(&mut self) {
        let shown: Vec<u64> = [self.pane_active[0], if self.split { self.pane_active[1] } else { None }].into_iter().flatten().collect();
        self.line_views.retain(|id, _| shown.contains(id));
        for id in shown {
            let view = self.line_view(id);
            self.line_views.insert(id, view);
        }
    }

    /// Tab `id`'s caret line (0-based), from what the observer stored.
    pub(super) fn cursor_line(&self, id: u64) -> u32 {
        self.cursors.get(&id).map_or(0, |c| c.0)
    }

    /// Tab `id`'s caret offset, from what the observer stored.
    pub(super) fn cursor_offset(&self, id: u64) -> usize {
        self.cursors.get(&id).map_or(0, |c| c.1)
    }
}

/// The breadcrumbs' symbols (line, name) and test, and the outline item
/// highlighted, for a caret line.
#[derive(Clone, PartialEq, Default)]
pub(super) struct LineView {
    crumbs: Vec<(u32, String)>,
    test: Option<String>,
    outline: Option<usize>,
}

/// The status bar's caret position, a view of its own so that only it draws
/// again as the caret moves.
pub(super) struct CursorStatus {
    pub(super) workspace: WeakEntity<Workspace>,
}

impl Render for CursorStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.workspace.upgrade().and_then(|w| w.read(cx).active_editor());
        let Some(editor) = editor else { return div().into_any_element() };
        let e = editor.read(cx);
        let pos = e.cursor_position();
        let (line, col) = (pos.line + 1, pos.character + 1);
        // Room for any line of the file, so that moving the caret doesn't push
        // the rest of the status bar around: besides the jitter, a view that
        // changes size has the window around it built again.
        let zeros = |n: usize, least: usize| "0".repeat(n.to_string().len().max(least));
        let widest = format!("Ln {}, Col {}", zeros(e.text().lines_len().max(line as usize), 2), zeros(col as usize, 2));
        let theme = cx.theme();
        let workspace = self.workspace.clone();
        h_flex()
            .id("sb-pos")
            .role(gpui_kit::Role::Button)
            .aria_label(format!("Line {}, column {}. Go to line", pos.line + 1, pos.character + 1))
            .gap_1()
            .px_1p5()
            .h(px(20.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|d| d.bg(theme.list_hover).text_color(theme.foreground))
            .font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
            .child(
                div()
                    .relative()
                    .child(div().invisible().child(widest))
                    .child(h_flex().absolute().inset_0().justify_end().whitespace_nowrap().child(format!("Ln {line}, Col {col}"))),
            )
            .on_click(move |_, window, cx| {
                let _ = workspace.update(cx, |this, cx| this.open_palette(":", window, cx));
            })
            .into_any_element()
    }
}

impl Workspace {
    /// The view that shows text tab `id`'s editor, made the first time it's
    /// shown. A view of its own, so a keystroke builds the editor again and
    /// not the whole window around it.
    pub(super) fn editor_pane(&self, id: u64, cx: &mut Context<Self>) -> Entity<EditorPane> {
        if let Some(view) = self.editor_views.borrow().get(&id) {
            return view.clone();
        }
        let workspace = cx.entity().downgrade();
        let view = cx.new(|_| EditorPane { workspace, id });
        self.editor_views.borrow_mut().insert(id, view.clone());
        view
    }

    /// The breadcrumbs above text tab `ix`'s editor, unless they are off or
    /// the tab has no file.
    pub(super) fn crumbs_pane(&self, ix: usize, cx: &mut Context<Self>) -> Option<Entity<Crumbs>> {
        let buffer = self.buffers.get(ix).filter(|b| b.path.is_some() && b.editor().is_some() && Settings::get(cx).breadcrumbs)?;
        let id = buffer.id;
        if let Some(view) = self.crumb_views.borrow().get(&id) {
            return Some(view.clone());
        }
        let workspace = cx.entity().downgrade();
        let view = cx.new(|_| Crumbs { workspace, id });
        self.crumb_views.borrow_mut().insert(id, view.clone());
        Some(view)
    }

    /// Forget the views of tabs that are gone or no longer text.
    pub(super) fn prune_editor_panes(&mut self) {
        let buffers = &self.buffers;
        let text = |id: &u64| buffers.iter().any(|b| b.id == *id && matches!(b.kind, BufferKind::Text(_)));
        self.editor_views.get_mut().retain(|id, _| text(id));
        self.crumb_views.get_mut().retain(|id, _| text(id));
    }
}

/// The breadcrumbs above a text tab's editor, as a view of their own, so that
/// moving into another function draws them again and not the whole window.
pub(super) struct Crumbs {
    workspace: WeakEntity<Workspace>,
    id: u64,
}

impl Render for Crumbs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only read: an update while drawing would have the whole window drawn
        // again at the next frame.
        let shown = self.workspace.upgrade().and_then(|workspace| {
            let ws = workspace.read(cx);
            ws.render_crumbs(ws.buffers.iter().position(|b| b.id == self.id)?, &self.workspace, cx)
        });
        shown.unwrap_or_else(|| div().into_any_element())
    }
}

/// A text tab's editor, as a view of its own (see [`Workspace::editor_pane`]).
/// It reads what it shows from the workspace, so it is built again when the
/// workspace changes as well as when the editor does.
pub(super) struct EditorPane {
    workspace: WeakEntity<Workspace>,
    id: u64,
}

impl Render for EditorPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(workspace) = self.workspace.upgrade() else { return div().into_any_element() };
        let ws = workspace.read(cx);
        let Some(buffer) = ws.buffers.iter().find(|b| b.id == self.id) else { return div().into_any_element() };
        let BufferKind::Text(editor) = &buffer.kind else { return div().into_any_element() };
        let theme = cx.theme();
        let font_size = Settings::get(cx).font_size;
        Editor::new(editor)
            .aria_label(format!("Editor, {}", buffer.title()))
            .context_menu({
                // Weak: the editor keeps this menu, so a strong handle
                // here would keep a closed tab's editor alive for good.
                let editor = editor.downgrade();
                let smart = buffer.doc.is_some();
                move |menu, _, cx| {
                    use gpui_kit::component::input as i;
                    let selected = editor.upgrade().is_some_and(|e| !e.read(cx).selected_range().is_empty());
                    menu.menu_with_disabled("Go to Definition", !smart, Box::new(i::GoToDefinition))
                        .menu_with_disabled("Find All References", !smart, Box::new(code_glue::FindReferences))
                        .menu_with_disabled("Rename Symbol…", !smart, Box::new(code_glue::RenameSymbol))
                        .menu_with_disabled("Quick Fix…", !smart, Box::new(i::ToggleCodeActions))
                        .separator()
                        .menu_with_disabled("Cut", !selected, Box::new(i::Cut))
                        .menu_with_disabled("Copy", !selected, Box::new(i::Copy))
                        .menu("Paste", Box::new(i::Paste))
                        .separator()
                        .menu("Select All", Box::new(i::SelectAll))
                }
            })
            .bordered(false)
            .p_0()
            .h_full()
            .font_family(theme.mono_font_family.clone())
            .text_size(px(font_size))
            .into_any_element()
    }
}
