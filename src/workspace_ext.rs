//! Workspace glue for the built-in extensions (see `crate::ext`): wiring each
//! text editor up, reacting to edits, the blame timer, bookmarks, the TODOs
//! panel and the text tools.

use crate::util::Canonical as _;
use std::{path::PathBuf, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::component::{
    ActiveTheme as _, h_flex,
    input::{EditorState, GutterDecoration, LineAnnotation, RangeDecoration, RangeDecorationStyle, RopeExt as _},
    v_flex,
};
use gpui_kit::*;

use super::{BottomTab, Workspace};
use crate::{
    ext::{self, BufferExt, editorconfig, git_lines, tags, text_tools, todos},
    lsp,
    settings::Settings,
};

actions!(
    ext,
    [
        ToggleBookmark,
        NextBookmark,
        PrevBookmark,
        ClearBookmarks,
        ShowTodos,
        SortLinesAscending,
        SortLinesDescending,
        ReverseLines,
        UniqueLines,
        UpperCase,
        LowerCase,
        TitleCase,
        CamelCase,
        PascalCase,
        SnakeCase,
        KebabCase,
        ConstantCase,
    ]
);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(crate::util::shortcut("cmd-alt-k"), ToggleBookmark, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-l"), NextBookmark, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-j"), PrevBookmark, None),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Bookmarks: Toggle", Some("cmd-alt-k"), Box::new(ToggleBookmark)),
        ("Bookmarks: Next", Some("cmd-alt-l"), Box::new(NextBookmark)),
        ("Bookmarks: Previous", Some("cmd-alt-j"), Box::new(PrevBookmark)),
        ("Bookmarks: Clear in File", None, Box::new(ClearBookmarks)),
        ("TODOs: Show All", None, Box::new(ShowTodos)),
        ("Sort Lines Ascending", None, Box::new(SortLinesAscending)),
        ("Sort Lines Descending", None, Box::new(SortLinesDescending)),
        ("Reverse Lines", None, Box::new(ReverseLines)),
        ("Remove Duplicate Lines", None, Box::new(UniqueLines)),
        ("Transform to UPPERCASE", None, Box::new(UpperCase)),
        ("Transform to lowercase", None, Box::new(LowerCase)),
        ("Transform to Title Case", None, Box::new(TitleCase)),
        ("Transform to camelCase", None, Box::new(CamelCase)),
        ("Transform to PascalCase", None, Box::new(PascalCase)),
        ("Transform to snake_case", None, Box::new(SnakeCase)),
        ("Transform to kebab-case", None, Box::new(KebabCase)),
        ("Transform to CONSTANT_CASE", None, Box::new(ConstantCase)),
    ]
}

/// The cursor rests on a symbol this long before its other uses are found.
const CURSOR_REST: Duration = Duration::from_millis(75);
/// The same, after typing.
const EDIT_REST: Duration = Duration::from_millis(250);
/// Typing rests this long before inlay hints are asked for again.
const HINTS_REST: Duration = Duration::from_millis(400);
/// How often to ask a server that wouldn't answer for the same hints again.
const HINTS_REFUSALS: u32 = 5;

/// The project-wide TODO list shown in the bottom panel.
#[derive(Default)]
pub struct TodoList {
    pub items: Vec<todos::ProjectTodo>,
    pub scanning: bool,
    pub generation: u64,
    visible: bool,
    pending: Option<Task<()>>,
    live: Option<Arc<()>>,
}

/// The commit HEAD points at, read straight from `.git` (no process).
fn head_id(root: &std::path::Path) -> Option<String> {
    let git = root.join(".git");
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    let Some(reference) = head.strip_prefix("ref: ") else { return Some(head.to_string()) };
    if let Ok(id) = std::fs::read_to_string(git.join(reference)) {
        return Some(id.trim().to_string());
    }
    let packed = std::fs::read_to_string(git.join("packed-refs")).ok()?;
    packed
        .lines()
        .find(|l| l.ends_with(reference))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_string)
}

fn dark(cx: &App) -> bool {
    cx.theme().is_dark()
}

impl Workspace {
    /// Called whenever a text editor is created for buffer `id`.
    pub(super) fn ext_attach(&mut self, id: u64, editor: &Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) {
        let state = BufferExt::new(editor, cx);
        self.ext.insert(id, state);
        // The buffer may not be in the list yet; finish once it is.
        cx.spawn_in(window, async move |this, cx| {
            let _ = this.update_in(cx, |this, window, cx| this.ext_setup(id, window, cx));
        })
        .detach();
    }

    pub(super) fn ext_setup(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.buffers.iter().position(|b| b.id == id) else { return };
        let Some(editor) = self.buffers[ix].editor().cloned() else { return };
        // Cmd-click opens web addresses in any file; a language server's
        // provider, once attached, does that too.
        editor.update(cx, |e, _| {
            if e.lsp().definition_provider.is_none() {
                e.lsp_mut().definition_provider = Some(std::rc::Rc::new(crate::lsp::Links));
            }
        });
        // Breakpoints and gutter clicks (debugger, change peek).
        if !self.debug.marks.contains_key(&id) {
            let language = self.buffers[ix].language.clone();
            let path = self.buffers[ix].path.clone();
            self.dbg_attach(id, &editor, &language, path.as_deref(), cx);
        }
        let settings = Settings::get(cx).extensions.clone();
        let path = self.buffers[ix].path.clone();
        self.ext_set_completions(id, cx);
        if let Some(path) = &path {
            let lang = self.buffers[ix].language.clone();
            let ext_name = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if tags::is_markup(&lang, &ext_name)
                && let Some(state) = self.ext.get_mut(&id)
            {
                state.last_text = Some(editor.read(cx).text().to_string());
            }
            if settings.editorconfig {
                let props = editorconfig::resolve(path);
                if props.hard_tabs.is_some() || props.indent_size.is_some() {
                    let b = &mut self.buffers[ix];
                    let tab = gpui_kit::component::input::TabSize {
                        tab_size: props.indent_size.unwrap_or(b.tab.tab_size),
                        hard_tabs: props.hard_tabs.unwrap_or(b.tab.hard_tabs),
                    };
                    b.tab = tab.clone();
                    editor.update(cx, |e, cx| e.set_tab_size(tab, cx));
                }
                if let Some(state) = self.ext.get_mut(&id) {
                    state.editorconfig = props;
                }
            }
            // Restore bookmarks saved for this file.
            let saved = self.session.borrow().bookmarks.get(path).cloned();
            if let Some(lines) = saved {
                self.ext_set_bookmark_lines(id, &lines, cx);
            }
        }
        self.ext_refresh(id, window, cx);
    }

    /// (Re)attach the completion provider: Path Intellisense plus the
    /// buffer's language server when it has one.
    pub(super) fn ext_set_completions(&mut self, id: u64, cx: &mut Context<Self>) {
        let root = self.root(cx);
        let paths = Settings::get(cx).extensions.path_intellisense;
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), Some(path)) = (b.editor().cloned(), b.path.clone()) else { return };
        let language = b.language.clone();
        let snippets = Rc::new(if Settings::get(cx).extensions.snippets { crate::snippets::for_language(&language) } else { Vec::new() });
        let emmet = if Settings::get(cx).extensions.emmet {
            crate::snippets::Emmet::for_file(&language, &path)
        } else {
            crate::snippets::Emmet::Off
        };
        let inline = Some(crate::ai_inline::InlineSuggestions::new(path.clone(), language));
        // Snippet variables such as $TM_FILENAME in snippets from the server.
        let (vpath, vroot) = (path.clone(), root.clone());
        editor.update(cx, |e, _| {
            e.set_snippet_variables(move |name| crate::snippets::variable(name, Some(&vpath), vroot.as_deref()));
        });
        let provider = ext::Completions {
            lsp: b.doc.clone().map(|d| Rc::new(lsp::Provider(d))),
            file: path,
            root,
            paths,
            snippets,
            emmet,
            inline,
        };
        ext::set_completions(&editor, provider, cx);
    }

    pub(super) fn ext_detach(&mut self, id: u64) {
        self.ext.remove(&id);
        if self.peek.as_ref().is_some_and(|p| p.buffer == id) {
            self.peek = None;
        }
    }

    /// React to an edit. Runs Auto Rename Tag / Auto Close Tag, then
    /// schedules the decoration refresh.
    pub(super) fn ext_on_change(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor().cloned());
        if let (Some(editor), Some(state)) = (editor, self.ext.get_mut(&id)) {
            state.edited = Some(std::time::Instant::now());
            let e = editor.read(cx);
            let (text, lines) = (e.text(), e.text().lines_len());
            if lines != state.hints_lines && !state.hints.is_empty() {
                let cursor = e.cursor_position().line;
                let start = (cursor as usize).saturating_sub(lines.saturating_sub(state.hints_lines));
                let start_empty = text.slice_line(start).to_string().trim().is_empty();
                ext::shift_hints(&mut state.hints, state.hints_lines, lines, cursor, start_empty);
            }
            state.hints_lines = lines;
            if Settings::get(cx).extensions.bracket_colors {
                let lang = self.buffers.iter().find(|b| b.id == id).map(|b| b.language.clone()).unwrap_or_default();
                ext::color_typed_pair(state, &editor, &lang, dark(cx), cx);
            }
        }
        self.ext_cursor_changed(id, cx);
        self.ext_tags(id, window, cx);
        self.ext_schedule_refresh(id, window, cx);
    }

    fn ext_tags(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::get(cx).extensions.clone();
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let Some(editor) = b.editor().cloned() else { return };
        let lang = b.language.clone();
        let ext_name = b
            .path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(state) = self.ext.get_mut(&id) else { return };
        let Some(old) = state.last_text.take() else { return };
        let (new, cursor, selection_empty) = {
            let e = editor.read(cx);
            (e.text().to_string(), e.cursor(), e.selected_range().is_empty())
        };
        if new == old || !selection_empty {
            state.last_text = Some(new);
            return;
        }
        let mut edit: Option<(std::ops::Range<usize>, String, bool)> = None;
        if settings.auto_rename_tag
            && let Some((range, name)) = tags::mirror(&old, &new, cursor, &mut state.pair)
        {
            edit = Some((range, name, false));
        }
        if edit.is_none() && settings.auto_close_tag {
            let (start, old_end, new_end) = tags::diff(&old, &new, cursor);
            if start == old_end && new_end == cursor {
                let jsx = matches!(ext_name.as_str(), "jsx" | "tsx");
                match &new[start..new_end] {
                    ">" => {
                        if let Some(close) = tags::close_after_gt(&new, cursor, jsx) {
                            edit = Some((cursor..cursor, close, false));
                        }
                    }
                    "/" if tags::completes_closing_slash(&lang, &ext_name) => {
                        if let Some(rest) = tags::close_after_slash(&new, cursor) {
                            edit = Some((cursor..cursor, rest, true));
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some((range, text, cursor_after)) = edit else {
            state.last_text = Some(new);
            return;
        };
        editor.update(cx, |e, cx| {
            e.apply_linked_edits(&[(range.clone(), text.clone())], window, cx);
            if cursor_after {
                let c = range.start + text.len();
                e.set_selected_range(c..c, cx);
            }
        });
        // The Change event for our own edit arrives later; with the snapshot
        // already matching, it is a no-op.
        if let Some(state) = self.ext.get_mut(&id) {
            state.last_text = Some(editor.read(cx).text().to_string());
        }
    }

    pub(super) fn ext_schedule_refresh(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.ext.get_mut(&id) else { return };
        state.refresh_gen += 1;
        let generation = state.refresh_gen;
        cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(Duration::from_millis(180)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.ext.get(&id).is_some_and(|s| s.refresh_gen == generation) {
                    this.ext_refresh(id, window, cx);
                }
            });
        })
        .detach();
    }

    /// Recompute brackets, TODOs, colors and git markers off the main thread.
    pub(super) fn ext_refresh(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::get(cx).extensions.clone();
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let Some(editor) = b.editor().cloned() else { return };
        let path = b.path.clone();
        let lang = b.language.clone();
        // No git for copies of someone else's Live Share files.
        let allow_git = !path.as_deref().is_some_and(|p| self.is_collab_copy(p));
        let Some(state) = self.ext.get_mut(&id) else { return };
        state.refresh_gen += 1;
        let generation = state.refresh_gen;
        let snapshot = editor.read(cx).text().clone();
        let repo = if allow_git { state.repo.clone() } else { Some(None) };
        let head = state.head.clone();
        let git_gutter = settings.git_gutter;
        let task = cx.background_spawn(async move {
            let repo = match repo {
                Some(r) => r,
                None => path.as_deref().and_then(git_lines::repo_root),
            };
            let head = match head {
                Some(h) => h,
                None if settings.git_gutter => match (&repo, &path) {
                    (Some(root), Some(path)) => git_lines::head_contents(root, path).map(Arc::new),
                    _ => None,
                },
                None => None,
            };
            let scan = ext::scan(&snapshot.to_string(), &lang, &settings, head.as_deref().map(|s| s.as_str()));
            (repo, head, scan)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (repo, head, scan) = task.await;
            let _ = this.update(cx, |this, cx| {
                let dark = dark(cx);
                let accent = cx.theme().primary;
                let Some(state) = this.ext.get_mut(&id) else { return };
                if state.refresh_gen != generation {
                    return;
                }
                let found_repo = state.repo.is_none() && repo.is_some();
                state.repo = Some(repo);
                if git_gutter {
                    state.head = Some(head);
                }
                let started = std::time::Instant::now();
                ext::apply(state, &scan, dark, accent, cx);
                state.last_apply = started.elapsed();
                if state.last_apply > Duration::from_millis(8) {
                    log::warn!("extensions: slow decoration update {:.1}ms", state.last_apply.as_secs_f64() * 1000.0);
                }
                if found_repo && this.active.and_then(|ix| this.buffers.get(ix)).is_some_and(|b| b.id == id) {
                    this.ext_start(cx);
                }
            });
        })
        .detach();
    }

    /// Replace a buffer's whole text (formatting, reload from disk) while
    /// keeping the cursor, bookmarks and Error Lens notes on their lines.
    /// A whole-document replacement would otherwise collapse them to the top.
    pub(super) fn ext_replace_text(&mut self, id: u64, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let Some(editor) = b.editor().cloned() else { return };
        let path = b.path.clone();
        let bookmarks = self.ext_bookmark_lines(id, cx);
        let pos = editor.read(cx).cursor_position();
        // The semantic colors, moved onto the new text so they don't flash
        // off while the language server re-analyzes it.
        let colors = {
            let e = editor.read(cx);
            let tokens = e.semantic_tokens();
            (!tokens.is_empty()).then(|| crate::carry::carry_ranges(&e.text().to_string(), &text, tokens))
        };
        editor.update(cx, |e, cx| {
            e.set_value(text, window, cx);
            e.set_cursor_position(pos, window, cx);
            if let Some(colors) = colors {
                e.carry_semantic_tokens(colors, cx);
            }
        });
        if self.active.and_then(|ix| self.buffers.get(ix)).is_some_and(|b| b.id == id) {
            self.refresh_crumbs(cx);
        }
        if !bookmarks.is_empty() {
            self.ext_set_bookmark_lines(id, &bookmarks, cx);
        }
        if let Some(state) = self.ext.get_mut(&id) {
            state.pair = None;
            state.blame = None;
            if state.last_text.is_some() {
                state.last_text = Some(editor.read(cx).text().to_string());
            }
        }
        let diagnostics = path.and_then(|p| self.diagnostics.get(&p).cloned()).unwrap_or_default();
        self.ext_diagnostics(id, &diagnostics, cx);
        self.ext_cursor_changed(id, cx);
        self.ext_schedule_refresh(id, window, cx);
    }

    /// Git status changed; if HEAD moved (commit, checkout, pull), the
    /// committed contents behind the gutter markers changed too.
    pub(super) fn ext_head_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let head = head_id(&root);
        if head != self.last_head {
            let first = self.last_head.is_none();
            self.last_head = head;
            if !first {
                self.ext_git_changed(window, cx);
            }
        }
    }

    /// After a commit, checkout or pull, committed contents change.
    pub(super) fn ext_git_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.ext.keys().copied().collect();
        for id in ids {
            if let Some(state) = self.ext.get_mut(&id) {
                state.head = None;
                state.blame_gen += 1;
                state.blame = None;
            }
            self.ext_annotate(id, cx);
            self.ext_schedule_refresh(id, window, cx);
        }
        self.ext_start(cx);
    }

    pub(super) fn ext_settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.ext.keys().copied().collect();
        let settings = Settings::get(cx).extensions.clone();
        for id in ids {
            self.ext_set_completions(id, cx);
            if let Some(state) = self.ext.get_mut(&id) {
                if !settings.error_lens {
                    state.errors.clear();
                }
                if !settings.git_blame {
                    state.blame = None;
                }
                if !settings.git_gutter {
                    state.head = None;
                }
            }
            self.ext_annotate(id, cx);
            self.ext_refresh(id, window, cx);
        }
        self.ext_sync_todos(cx);
        self.ext_start(cx);
    }

    /// Error Lens: called with the buffer's current diagnostics.
    pub(super) fn ext_diagnostics(&mut self, id: u64, diagnostics: &[lsp_types::Diagnostic], cx: &mut Context<Self>) {
        let enabled = Settings::get(cx).extensions.error_lens;
        let Some(editor) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor().cloned()) else { return };
        let dark = dark(cx);
        let errors = if enabled { ext::error_lens(editor.read(cx).text(), diagnostics, dark) } else { Vec::new() };
        if let Some(state) = self.ext.get_mut(&id) {
            state.errors = errors;
        }
        self.ext_annotate(id, cx);
        // New diagnostics mean the server has looked at the latest text. They
        // keep coming while you type, and an answer for a text that changes
        // again is thrown away. So ask once typing rests.
        self.ext_hints_after_rest(id, cx);
    }

    /// Ask for type hints again once typing has rested.
    fn ext_hints_after_rest(&mut self, id: u64, cx: &mut Context<Self>) {
        let wait = cx.spawn(async move |this, cx| loop {
            let left = this.update(cx, |this, _| this.ext_until_rest(id, HINTS_REST)).ok().flatten();
            match left {
                Some(left) => smol::Timer::after(left).await,
                None => {
                    let _ = this.update(cx, |this, cx| this.ext_inlay_hints(id, cx));
                    break;
                }
            };
        });
        if let Some(state) = self.ext.get_mut(&id) {
            state.hints_wait = Some(wait);
        }
    }

    /// The language server would answer differently now (see
    /// [`lsp::ServerEvent::Refresh`]). Servers say so in bursts, and some
    /// after every edit, so gather them for a moment.
    pub(super) fn ext_server_refresh(&mut self, client: std::sync::Weak<lsp::LspClient>, colors: bool, window: &mut Window, cx: &mut Context<Self>) {
        let now = std::time::Instant::now();
        self.server_refreshes.retain(|r| !(r.1 == colors && r.0.ptr_eq(&client)));
        self.server_refreshes.push((client, colors, now));
        self.server_refresh_wait = Some(cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(Duration::from_millis(150)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                for (client, colors, said) in std::mem::take(&mut this.server_refreshes) {
                    if let Some(client) = client.upgrade() {
                        this.ext_refresh_from(&client, colors, said, window, cx);
                    }
                }
            });
        }));
    }

    /// Ask `client` again about the files on screen, unless they were asked
    /// about since it `said` its answers changed. The other tabs' turn comes
    /// when they are shown.
    fn ext_refresh_from(&mut self, client: &std::sync::Arc<lsp::LspClient>, colors: bool, said: std::time::Instant, window: &mut Window, cx: &mut Context<Self>) {
        let theirs: Vec<(u64, Entity<EditorState>)> = self
            .buffers
            .iter()
            .filter(|b| b.doc.as_ref().is_some_and(|d| std::sync::Arc::ptr_eq(&d.client, client)))
            .filter_map(|b| Some((b.id, b.editor()?.clone())))
            .collect();
        for (id, editor) in theirs {
            let on_screen = self.is_showing(id);
            if colors {
                editor.update(cx, |e, cx| {
                    if e.semantic_tokens_asked_at().is_some_and(|asked| asked > said) {
                    } else if on_screen {
                        e.refresh_lsp_decorations(window, cx);
                    } else {
                        e.stale_semantic_tokens();
                    }
                });
            } else if self.ext.get(&id).is_none_or(|s| s.hints_asked.is_some_and(|asked| asked > said)) {
            } else if on_screen {
                self.ext_hints_after_rest(id, cx);
            } else {
                editor.update(cx, |e, _| e.stale_hint_parts());
            }
        }
    }

    /// How long until tab `id` has gone `rest` without an edit; `None` when
    /// it already has.
    pub(super) fn ext_until_rest(&self, id: u64, rest: Duration) -> Option<Duration> {
        let edited = self.ext.get(&id)?.edited?;
        rest.checked_sub(edited.elapsed()).filter(|left| !left.is_zero())
    }

    /// Ask the buffer's language server for inlay hints again and show the
    /// type hints at the end of their lines. The old ones stay until the
    /// answer comes.
    pub(super) fn ext_inlay_hints(&mut self, id: u64, cx: &mut Context<Self>) {
        let enabled = Settings::get(cx).extensions.inlay_hints;
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), has_server) = (b.editor().cloned(), b.doc.is_some()) else { return };
        let Some(state) = self.ext.get_mut(&id) else { return };
        state.hints_task = None;
        if !enabled || !has_server {
            editor.update(cx, |e, _| e.clear_hint_parts());
            if !state.hints.is_empty() {
                state.hints.clear();
                self.ext_annotate(id, cx);
            }
            return;
        }
        let this = cx.weak_entity();
        editor.update(cx, |e, _| {
            e.stale_hint_parts();
            e.on_hints_needed(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.ext_hints_needed(id, cx));
            });
        });
        self.ext_ask_hints(id, cx);
    }

    /// Lines without their hints came into view.
    fn ext_hints_needed(&mut self, id: u64, cx: &mut Context<Self>) {
        // While typing, and when an answer is on its way, the next part is
        // asked for afterwards anyway.
        let asking = self.ext.get(&id).is_none_or(|s| s.hints_task.is_some());
        if asking || !Settings::get(cx).extensions.inlay_hints {
            return;
        }
        if self.ext_until_rest(id, HINTS_REST).is_some() {
            self.ext_hints_after_rest(id, cx);
        } else {
            self.ext_ask_hints(id, cx);
        }
    }

    /// Ask for the hints of what is on screen, then of what is around it,
    /// until nothing near is missing.
    fn ext_ask_hints(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), Some(doc)) = (b.editor().cloned(), b.doc.clone()) else { return };
        let Some(state) = self.ext.get_mut(&id) else { return };
        let e = editor.read(cx);
        let Some(part) = e.next_hint_part() else {
            state.hints_task = None;
            return;
        };
        let rope = e.text().clone();
        let revision = e.hint_revision();
        let text = rope.to_string();
        let (start, end) = (lsp::to_position(&text, part.start), lsp::to_position(&text, part.end));
        let rows = start.line..end.line + u32::from(end.character > 0);
        doc.sync(&text);
        state.hints_asked = Some(std::time::Instant::now());
        let params = serde_json::json!({
            "textDocument": {"uri": doc.uri},
            "range": {"start": start, "end": end},
        });
        let client = doc.client.clone();
        state.hints_task = Some(cx.spawn(async move |this, cx| {
            let hints = match client.request("textDocument/inlayHint", params).await {
                Ok(value) => Some(cx.background_spawn(async move { ext::inlay_hint_lines(&text, &value) }).await),
                Err(_) => None,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.ext.get_mut(&id) else { return };
                // Only for the text they were computed for.
                if editor.read(cx).hint_revision() != revision {
                    state.hints_task = None;
                    return;
                }
                // Servers refuse while they load a project: ask again soon.
                if hints.is_none() && state.hints_refused < HINTS_REFUSALS {
                    state.hints_refused += 1;
                    let wait = HINTS_REST * state.hints_refused;
                    state.hints_task = Some(cx.spawn(async move |this, cx| {
                        smol::Timer::after(wait).await;
                        let _ = this.update(cx, |this, cx| this.ext_ask_hints(id, cx));
                    }));
                    return;
                }
                if hints.is_some() {
                    state.hints_refused = 0;
                }
                editor.update(cx, |e, _| e.hint_part_answered(&part));
                if let Some(hints) = hints
                    && ext::replace_hints(&mut state.hints, &rows, hints)
                {
                    state.hints_lines = rope.lines_len();
                    this.ext_annotate(id, cx);
                }
                this.ext_ask_hints(id, cx);
            });
        }));
    }

    /// Highlight the other uses of the symbol at `offset`: the language
    /// server's answer when there is one, else the same whole word.
    fn ext_symbol_highlight(&mut self, id: u64, offset: usize, cx: &mut Context<Self>) {
        let enabled = Settings::get(cx).extensions.symbol_highlight;
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), doc) = (b.editor().cloned(), b.doc.clone()) else { return };
        let Some(state) = self.ext.get_mut(&id) else { return };
        state.highlight_gen += 1;
        let generation = state.highlight_gen;
        let collection = state.highlights.clone();
        if !enabled || !editor.read(cx).selected_range().is_empty() {
            collection.clear(cx);
            return;
        }
        let snapshot = editor.read(cx).text().clone();
        let color = cx.theme().primary.opacity(0.16);
        let paint = move |ranges: Vec<std::ops::Range<usize>>, cx: &mut App| {
            // One use alone isn't worth marking.
            if ranges.len() < 2 {
                collection.clear(cx);
                return;
            }
            let decorations = ranges
                .into_iter()
                .map(|r| RangeDecoration::new(r).with_style(RangeDecorationStyle::Fill).with_color(color))
                .collect();
            collection.set(decorations, cx);
        };
        let Some(doc) = doc else {
            let task = cx.background_spawn(async move { ext::word_occurrences(&snapshot.to_string(), offset) });
            cx.spawn(async move |this, cx| {
                let ranges = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.ext.get(&id).is_some_and(|s| s.highlight_gen == generation) {
                        paint(ranges, cx);
                    }
                });
            }).detach();
            return;
        };
        let text = snapshot.to_string();
        let params = doc.at(&text, offset);
        let client = doc.client.clone();
        cx.spawn(async move |this, cx| {
            let result = client.request("textDocument/documentHighlight", params).await;
            // Off the main thread: in a long file each place takes a moment to find.
            let ranges = cx.background_spawn(async move {
                match result {
                    Ok(value) if value.is_array() => value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|h| {
                            let r: lsp_types::Range = serde_json::from_value(h.get("range")?.clone()).ok()?;
                            Some(lsp::to_offset(&text, r.start)..lsp::to_offset(&text, r.end))
                        })
                        .collect(),
                    // No answer (or the server doesn't do it): same word.
                    _ => ext::word_occurrences(&text, offset),
                }
            }).await;
            let _ = this.update(cx, |this, cx| {
                if this.ext.get(&id).is_none_or(|s| s.highlight_gen != generation) || *editor.read(cx).text() != snapshot {
                    return;
                }
                paint(ranges, cx);
            });
        })
        .detach();
    }

    /// Push the combined end-of-line notes (Error Lens + blame) to the editor.
    fn ext_annotate(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(editor) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor().cloned()) else { return };
        let Some(state) = self.ext.get(&id) else { return };
        let mut notes: Vec<LineAnnotation> = state.errors.clone();
        let text = editor.read(cx).text().clone();
        let error_rows: std::collections::HashSet<usize> = notes.iter().map(|n| text.offset_to_point(n.offset()).row).collect();
        let blame = state.blame.as_ref().filter(|(_, l)| !l.is_empty()).map(|(line, l)| (*line as usize, l.clone()));
        // Inlay hints and the blame note share a line's note; errors win.
        let mut rows: std::collections::BTreeMap<usize, Vec<String>> = Default::default();
        for (line, hint) in &state.hints {
            rows.entry(*line as usize).or_default().push(hint.clone());
        }
        let hint_color = cx.theme().muted_foreground.opacity(0.85);
        let blame_color = cx.theme().muted_foreground.opacity(0.75);
        let mut blamed = false;
        for (row, hints) in rows {
            if row >= text.lines_len() || error_rows.contains(&row) {
                continue;
            }
            let mut label = hints.join("  ");
            let mut color = hint_color;
            if let Some((brow, b)) = &blame
                && *brow == row
            {
                label = format!("{label}    {b}");
                color = blame_color;
                blamed = true;
            }
            notes.push(LineAnnotation::new(text.line_start_offset(row), label, color));
        }
        if let Some((row, label)) = blame
            && !blamed
            && row < text.lines_len()
            && !error_rows.contains(&row)
        {
            notes.push(LineAnnotation::new(text.line_start_offset(row), label, blame_color));
        }
        editor.update(cx, |e, cx| e.set_line_annotations(notes, cx));
    }

    pub(super) fn ext_cursor_changed(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(state) = self.ext.get_mut(&id) {
            state.highlight_at = None;
            state.highlight_gen += 1;
        }
        if self.active.and_then(|ix| self.buffers.get(ix)).is_some_and(|b| b.id == id) {
            self.ext_start(cx);
        }
    }

    /// One cancellable rest timer after a cursor, document or provider change.
    /// A stationary window has no periodic highlighting or blame timer.
    pub(super) fn ext_start(&mut self, cx: &mut Context<Self>) {
        self.cursor_idle = None;
        let Some(b) = self.active.and_then(|ix| self.buffers.get(ix)) else { return };
        let id = b.id;
        if b.editor().is_none() { return; }
        let line = self.ext_cursor_line(cx);
        let Some(state) = self.ext.get_mut(&id) else { return };
        let clear = state.blame.as_ref().is_some_and(|(l, _)| line != Some((id, *l)));
        if clear {
            state.blame = None;
            state.blame_gen += 1;
        }
        let blame = line.is_some() && state.blame.is_none() && matches!(&state.repo, Some(Some(_)));
        let highlight = Settings::get(cx).extensions.symbol_highlight;
        if !highlight {
            state.highlights.clear(cx);
            state.highlight_gen += 1;
            state.highlight_at = None;
        }
        if clear {
            self.ext_annotate(id, cx);
        }
        if !highlight && !blame { return; }
        // Longer after an edit than after a move: a fast typist's keys are
        // 50 ms apart, and each question about a long file costs the server
        // (and copying the text) more than a key should.
        let rest = CURSOR_REST.max(self.ext_until_rest(id, EDIT_REST).unwrap_or_default());
        self.cursor_idle = Some(cx.spawn(async move |this, cx| {
            smol::Timer::after(rest).await;
            let _ = this.update(cx, |this, cx| {
                let Some(b) = this.active.and_then(|ix| this.buffers.get(ix)).filter(|b| b.id == id) else { return };
                if highlight && let Some(editor) = b.editor() {
                    let e = editor.read(cx);
                    let spot = (e.cursor(), e.text().len());
                    if let Some(state) = this.ext.get_mut(&id) && state.highlight_at != Some(spot) {
                        state.highlight_at = Some(spot);
                        this.ext_symbol_highlight(id, spot.0, cx);
                    }
                }
                if blame && let Some((_, row)) = this.ext_cursor_line(cx) {
                    this.ext_blame(id, row, cx);
                }
            });
        }));
    }

    fn ext_cursor_line(&self, cx: &App) -> Option<(u64, u32)> {
        if !Settings::get(cx).extensions.git_blame {
            return None;
        }
        let b = self.active.and_then(|ix| self.buffers.get(ix))?;
        let editor = b.editor()?;
        b.path.as_ref()?;
        Some((b.id, editor.read(cx).cursor_position().line))
    }

    fn ext_blame(&mut self, id: u64, line: u32, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(editor), Some(path)) = (b.editor().cloned(), b.path.clone()) else { return };
        let Some(state) = self.ext.get_mut(&id) else { return };
        let Some(Some(root)) = state.repo.clone() else { return };
        // Only one blame in flight per buffer; mark the line as handled.
        state.blame_gen += 1;
        let generation = state.blame_gen;
        state.blame = Some((line, String::new()));
        let snapshot = editor.read(cx).text().clone();
        let task = cx.background_spawn(async move { git_lines::blame_line(&root, &path, line + 1, &snapshot.to_string()) });
        cx.spawn(async move |this, cx| {
            let blame = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.ext.get_mut(&id) else { return };
                if state.blame_gen != generation || state.blame.as_ref().map(|b| b.0) != Some(line) {
                    return;
                }
                state.blame = blame.map(|b| (line, b.label()));
                if state.blame.is_none() {
                    // Not tracked or not blameable: remember so we don't retry.
                    state.blame = Some((line, String::new()));
                }
                this.ext_annotate(id, cx);
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ bookmarks

    pub(super) fn ext_bookmark_lines(&self, id: u64, cx: &App) -> Vec<u32> {
        let (Some(state), Some(editor)) = (
            self.ext.get(&id),
            self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor()),
        ) else {
            return Vec::new();
        };
        let text = editor.read(cx).text();
        let mut lines: Vec<u32> = state
            .bookmarks
            .get_ranges(cx)
            .into_iter()
            .map(|r| text.offset_to_point(r.start.min(text.len())).row as u32 + 1)
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    fn ext_set_bookmark_lines(&mut self, id: u64, lines: &[u32], cx: &mut Context<Self>) {
        let Some(editor) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor().cloned()) else { return };
        let accent = cx.theme().primary;
        let text = editor.read(cx).text().clone();
        let marks: Vec<GutterDecoration> = lines
            .iter()
            .filter(|l| **l >= 1 && (**l as usize) <= text.lines_len())
            .map(|l| {
                let start = text.line_start_offset(*l as usize - 1);
                let end = (start + 1).min(text.len());
                GutterDecoration::new(start..end).with_color(accent).with_folded_color(accent)
            })
            .collect();
        let Some(state) = self.ext.get_mut(&id) else { return };
        state.bookmarks.set(marks, cx);
        ext::rebuild_ruler(state, accent, cx);
        cx.notify();
    }

    /// Save bookmarks for buffer `id` into the session (by line number).
    pub(super) fn ext_persist_bookmarks(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(path) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.path.clone()) else { return };
        if !self.ext.contains_key(&id) {
            return;
        }
        let lines = self.ext_bookmark_lines(id, cx);
        let mut session = self.session.borrow_mut();
        let changed = if lines.is_empty() {
            session.bookmarks.remove(&path).is_some()
        } else {
            session.bookmarks.insert(path, lines.clone()) != Some(lines)
        };
        if changed {
            session.save();
        }
    }

    pub(super) fn active_text(&self) -> Option<(u64, Entity<EditorState>)> {
        let b = self.active.and_then(|ix| self.buffers.get(ix))?;
        Some((b.id, b.editor()?.clone()))
    }

    fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some((id, editor)) = self.active_text() else { return };
        let line = editor.read(cx).cursor_position().line + 1;
        let mut lines = self.ext_bookmark_lines(id, cx);
        match lines.binary_search(&line) {
            Ok(pos) => {
                lines.remove(pos);
            }
            Err(pos) => lines.insert(pos, line),
        }
        self.ext_set_bookmark_lines(id, &lines, cx);
        self.ext_persist_bookmarks(id, cx);
    }

    fn jump_bookmark(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, editor)) = self.active_text() else { return };
        let line = editor.read(cx).cursor_position().line + 1;
        let lines = self.ext_bookmark_lines(id, cx);
        let target = if forward {
            lines.iter().find(|l| **l > line).or(lines.first())
        } else {
            lines.iter().rev().find(|l| **l < line).or(lines.last())
        };
        if let Some(target) = target.copied() {
            self.go_to(target, 1, window, cx);
        }
    }

    pub(super) fn render_bookmarks_section(&self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let lines = self.ext_bookmark_lines(id, cx);
        if lines.is_empty() {
            return None;
        }
        let editor = self.buffers.iter().find(|b| b.id == id)?.editor()?.clone();
        let text = editor.read(cx).text().clone();
        Some(
            v_flex()
                .child(
                    div()
                        .px_3()
                        .pt_4()
                        .pb_1p5()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child("Bookmarks"),
                )
                .children(lines.into_iter().map(|line| {
                    let preview: String = text.slice_line(line as usize - 1).to_string().trim().chars().take(80).collect();
                    h_flex()
                        .id(("insp-bm", line as usize))
                        .mx_1p5()
                        .px_1p5()
                        .h(px(24.))
                        .gap_2()
                        .rounded(px(6.))
                        .text_xs()
                        .cursor_pointer()
                        .hover(|d| d.bg(theme.list_hover))
                        .child(div().w(px(3.)).h(px(12.)).rounded(px(1.)).bg(theme.primary))
                        .child(div().flex_1().truncate().child(if preview.is_empty() { "(empty line)".to_string() } else { preview }))
                        .child(div().text_color(theme.muted_foreground).child(line.to_string()))
                        .on_click(cx.listener(move |this, _, window, cx| this.go_to(line, 1, window, cx)))
                }))
                .into_any_element(),
        )
    }

    // ---------------------------------------------------------------- TODOs

    fn todos_requested(&self, cx: &App) -> bool {
        self.terminal_visible && self.bottom_tab == BottomTab::Todos && Settings::get(cx).extensions.todo_highlight
    }

    /// Also handles restoring the panel after Zen mode.
    pub(super) fn ext_sync_todos(&mut self, cx: &mut Context<Self>) {
        if self.todo_list.visible != self.todos_requested(cx) {
            self.ext_scan_todos(cx);
        }
    }

    pub(super) fn ext_scan_todos(&mut self, cx: &mut Context<Self>) {
        let visible = self.todos_requested(cx);
        self.todo_list = TodoList { visible, generation: self.todo_list.generation + 1, ..Default::default() };
        if !visible { return; }
        let Some(root) = self.root(cx) else { return };
        let trace = crate::demand_start();
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        self.todo_list.live = Some(token);
        self.todo_list.scanning = true;
        let generation = self.todo_list.generation;
        let task = cx.background_spawn(async move { todos::scan_project(&root, || weak.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let items = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.todo_list.generation == generation && this.todos_requested(cx) {
                    this.todo_list.items = items;
                    this.todo_list.scanning = false;
                    this.todo_list.live = None;
                    if let Some(t) = trace {
                        crate::demand_elapsed("todo-scan", t);
                        this.demand_frame = Some(("todo-results", t));
                    }
                    cx.notify();
                }
            });
        }).detach();
    }

    pub(super) fn ext_schedule_todo_scan(&mut self, cx: &mut Context<Self>) {
        if !self.todos_requested(cx) { return; }
        self.todo_list.pending = Some(cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(800)).await;
            let _ = this.update(cx, |this, cx| this.ext_scan_todos(cx));
        }));
    }

    pub(super) fn render_todos(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let root = self.root(cx);
        let dark = theme.is_dark();
        if self.todo_list.items.is_empty() {
            let msg = if !Settings::get(cx).extensions.todo_highlight {
                "TODO Highlight is off (Settings → Extensions)."
            } else if self.todo_list.scanning {
                "Scanning…"
            } else if root.is_none() {
                "Open a folder to list its TODOs."
            } else {
                "No TODO, FIXME, BUG, HACK or NOTE comments in this project."
            };
            return div().p_3().text_sm().text_color(theme.muted_foreground).child(msg).into_any_element();
        }
        let mut groups: Vec<(PathBuf, Vec<&todos::ProjectTodo>)> = Vec::new();
        for t in &self.todo_list.items {
            match groups.last_mut() {
                Some((p, v)) if *p == t.path => v.push(t),
                _ => groups.push((t.path.clone(), vec![t])),
            }
        }
        div()
            .id("todos")
            .size_full()
            .overflow_y_scroll()
            .py_1()
            .children(groups.into_iter().enumerate().map(|(gi, (path, items))| {
                let rel = root
                    .as_ref()
                    .and_then(|r| path.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                v_flex()
                    .child(
                        h_flex()
                            .h(px(24.))
                            .px_3()
                            .gap_1p5()
                            .text_sm()
                            .child(crate::ui::file_badge(&path, 14., cx))
                            .child(rel)
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_full()
                                    .bg(theme.secondary)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(items.len().to_string()),
                            ),
                    )
                    .children(items.into_iter().enumerate().map(|(i, t)| {
                        let path = t.path.clone();
                        let (line, col) = (t.line, t.column);
                        let color = ext::todo_color(t.tag, dark);
                        h_flex()
                            .id(("todo", gi * 10_000 + i))
                            .h(px(24.))
                            .pl(px(30.))
                            .pr_3()
                            .gap_2()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.list_hover))
                            .child(
                                div()
                                    .w(px(46.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color)
                                    .child(t.tag.label()),
                            )
                            .child(div().flex_1().truncate().child(if t.text.is_empty() { "—".to_string() } else { t.text.clone() }))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{line}:{col}")))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_path(path.clone(), window, cx);
                                this.go_to(line, col, window, cx);
                            }))
                    }))
            }))
            .into_any_element()
    }

    // ----------------------------------------------------------- text tools

    fn transform_lines(&mut self, op: text_tools::LineOp, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, editor)) = self.active_text() else { return };
        editor.update(cx, |e, cx| {
            let text = e.text().clone();
            let sel = e.selected_range();
            // Whole lines covered by the selection, or the whole document.
            let (start, end) = if sel.is_empty() {
                (0, text.len())
            } else {
                let first = text.offset_to_point(sel.start).row;
                let mut last = text.offset_to_point(sel.end).row;
                // A selection ending at column 0 doesn't include that line.
                if last > first && text.line_start_offset(last) == sel.end {
                    last -= 1;
                }
                (text.line_start_offset(first), text.line_end_offset(last))
            };
            let old = text.slice(start..end).to_string();
            let new = text_tools::lines(&old, op);
            if new != old {
                e.replace_text_in_ranges(&[(start..end, new.clone())], window, cx);
                e.set_selected_range(start..start + new.len(), cx);
            }
        });
    }

    fn transform_case(&mut self, case: text_tools::Case, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, editor)) = self.active_text() else { return };
        editor.update(cx, |e, cx| {
            let text = e.text().clone();
            let mut range = e.selected_range();
            if range.is_empty() {
                match text.word_range(range.start) {
                    Some(word) => range = word,
                    None => return,
                }
            }
            let old = text.slice(range.clone()).to_string();
            let new = text_tools::convert(&old, case);
            if new != old {
                e.replace_text_in_ranges(&[(range.clone(), new.clone())], window, cx);
                e.set_selected_range(range.start..range.start + new.len(), cx);
            }
        });
    }

    /// Register the extension actions on the workspace root.
    pub(super) fn ext_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        use text_tools::{Case, LineOp};
        root.on_action(cx.listener(|this, _: &ToggleBookmark, _, cx| this.toggle_bookmark(cx)))
            .on_action(cx.listener(|this, _: &NextBookmark, window, cx| this.jump_bookmark(true, window, cx)))
            .on_action(cx.listener(|this, _: &PrevBookmark, window, cx| this.jump_bookmark(false, window, cx)))
            .on_action(cx.listener(|this, _: &ClearBookmarks, _, cx| {
                if let Some((id, _)) = this.active_text() {
                    this.ext_set_bookmark_lines(id, &[], cx);
                    this.ext_persist_bookmarks(id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowTodos, _, cx| {
                this.terminal_visible = true;
                this.bottom_tab = BottomTab::Todos;
                this.ext_scan_todos(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SortLinesAscending, w, cx| this.transform_lines(LineOp::SortAsc, w, cx)))
            .on_action(cx.listener(|this, _: &SortLinesDescending, w, cx| this.transform_lines(LineOp::SortDesc, w, cx)))
            .on_action(cx.listener(|this, _: &ReverseLines, w, cx| this.transform_lines(LineOp::Reverse, w, cx)))
            .on_action(cx.listener(|this, _: &UniqueLines, w, cx| this.transform_lines(LineOp::Unique, w, cx)))
            .on_action(cx.listener(|this, _: &UpperCase, w, cx| this.transform_case(Case::Upper, w, cx)))
            .on_action(cx.listener(|this, _: &LowerCase, w, cx| this.transform_case(Case::Lower, w, cx)))
            .on_action(cx.listener(|this, _: &TitleCase, w, cx| this.transform_case(Case::Title, w, cx)))
            .on_action(cx.listener(|this, _: &CamelCase, w, cx| this.transform_case(Case::Camel, w, cx)))
            .on_action(cx.listener(|this, _: &PascalCase, w, cx| this.transform_case(Case::Pascal, w, cx)))
            .on_action(cx.listener(|this, _: &SnakeCase, w, cx| this.transform_case(Case::Snake, w, cx)))
            .on_action(cx.listener(|this, _: &KebabCase, w, cx| this.transform_case(Case::Kebab, w, cx)))
            .on_action(cx.listener(|this, _: &ConstantCase, w, cx| this.transform_case(Case::Constant, w, cx)))
    }

    /// EditorConfig overrides for trimming and final newline on save.
    pub(super) fn ext_save_options(&self, id: u64, trim: bool, final_nl: bool, cx: &App) -> (bool, bool) {
        if !Settings::get(cx).extensions.editorconfig {
            return (trim, final_nl);
        }
        match self.ext.get(&id) {
            Some(state) => (
                state.editorconfig.trim_trailing_whitespace.unwrap_or(trim),
                state.editorconfig.insert_final_newline.unwrap_or(final_nl),
            ),
            None => (trim, final_nl),
        }
    }

}

// ------------------------------------------------------------------ self-test

/// `qstar --selftest-ext`: drive every extension through real editors in the
/// running app, write PASS/FAIL lines to the log, then quit.
impl Workspace {
    fn buffer_for(&self, path: &std::path::Path) -> Option<(u64, Entity<EditorState>)> {
        let b = self.buffers.iter().find(|b| b.path.as_deref() == Some(path))?;
        Some((b.id, b.editor()?.clone()))
    }

    pub(super) fn ext_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::EntityInputHandler as _;
        let base = std::env::temp_dir().join(format!("qstar-selftest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("assets")).unwrap();
        let dir = base.canon().unwrap();
        let w = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        w("index.html", "<div class=\"a\">\n  <p>hi</p>\n</div>\n");
        w("style.css", "a { color: #ff0000; background: rgb(0, 0, 255); }\n");
        w("main.rs", "fn main() { let v = vec![(1, 2)]; } // TODO: x\n");
        w("list.txt", "pear\napple\nfig10\nfig2\n");
        w(".editorconfig", "root = true\n[*.rs]\nindent_style = tab\n");
        w("assets/logo.png", "");
        let git = |args: &[&str]| {
            crate::util::cmd("git").args(args).current_dir(&dir).output().map(|o| o.status.success()).unwrap_or(false)
        };
        let _ = git(&["init", "-q"]) && git(&["add", "."]) && git(&["-c", "user.name=QStar Test", "-c", "user.email=qstar@test", "commit", "-qm", "first commit"]);

        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let html = dir.join("index.html");
            let original = "<div class=\"a\">\n  <p>hi</p>\n</div>\n".to_string();

            // Type one character per update so each edit gets its own Change.
            async fn type_chars(
                this: &WeakEntity<Workspace>,
                cx: &mut AsyncWindowContext,
                editor: &Entity<EditorState>,
                text: &str,
            ) {
                for ch in text.chars() {
                    let _ = this.update_in(cx, |_, window, cx| {
                        editor.update(cx, |e, cx| e.replace_text_in_range(None, &ch.to_string(), window, cx));
                    });
                    smol::Timer::after(Duration::from_millis(15)).await;
                }
            }

            let _ = this.update_in(cx, |this, window, cx| this.open_path(html.clone(), window, cx));
            wait(500).await;
            let Ok(Some((_, editor))) = this.update(cx, |this, _| this.buffer_for(&html)) else {
                log::error!("selftest: index.html did not open");
                return;
            };

            // Auto Rename Tag.
            let _ = this.update(cx, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(4..4, cx)));
            type_chars(&this, cx, &editor, "v").await;
            wait(50).await;
            let (value, cursor) = this.update(cx, |_, cx| (editor.read(cx).text().to_string(), editor.read(cx).cursor())).unwrap();
            report.push((
                value == "<divv class=\"a\">\n  <p>hi</p>\n</divv>\n" && cursor == 5,
                format!("auto rename tag (open→close): {value:?} cursor {cursor}"),
            ));

            // One undo reverts the keystroke and the mirrored rename together.
            let _ = this.update_in(cx, |_, window, cx| editor.update(cx, |e, cx| e.perform_undo(window, cx)));
            wait(50).await;
            let value = this.update(cx, |_, cx| editor.read(cx).text().to_string()).unwrap();
            report.push((value == original, format!("undo reverts rename in one step: {value:?}")));

            // Rename from the closing tag.
            let close_at = original.rfind("div").unwrap() + 3;
            let _ = this.update(cx, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(close_at..close_at, cx)));
            type_chars(&this, cx, &editor, "x").await;
            wait(50).await;
            let value = this.update(cx, |_, cx| editor.read(cx).text().to_string()).unwrap();
            report.push((value.starts_with("<divx class") && value.contains("</divx>"), format!("auto rename tag (close→open): {value:?}")));

            // Auto Close Tag on `>`, then `</` completion.
            let end = value.len();
            let _ = this.update(cx, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(end..end, cx)));
            type_chars(&this, cx, &editor, "<section>").await;
            wait(50).await;
            let (value, cursor) = this.update(cx, |_, cx| (editor.read(cx).text().to_string(), editor.read(cx).cursor())).unwrap();
            report.push((
                value.ends_with("<section></section>") && cursor == value.len() - "</section>".len(),
                format!("auto close tag: …{:?} cursor at {}", &value[value.len().saturating_sub(20)..], value.len() - cursor),
            ));
            let end = value.len();
            let _ = this.update(cx, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(end..end, cx)));
            // Pasted (one edit, so nothing auto-closes), then `</` typed.
            let _ = this.update_in(cx, |_, window, cx| editor.update(cx, |e, cx| e.replace_text_in_range(None, "<ul><li>a", window, cx)));
            wait(30).await;
            type_chars(&this, cx, &editor, "</").await;
            wait(50).await;
            let value = this.update(cx, |_, cx| editor.read(cx).text().to_string()).unwrap();
            report.push((value.ends_with("<ul><li>a</li>"), format!("closing tag on </: …{:?}", &value[value.len().saturating_sub(22)..])));
            // With the closer already there (auto-closed), `</` adds nothing.
            let end = value.len();
            let _ = this.update(cx, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(end..end, cx)));
            type_chars(&this, cx, &editor, "<b>x</").await;
            wait(50).await;
            let value = this.update(cx, |_, cx| editor.read(cx).text().to_string()).unwrap();
            report.push((value.ends_with("<b>x</</b>"), format!("no duplicate closer: …{:?}", &value[value.len().saturating_sub(12)..])));

            // Path IntelliSense.
            let end = value.len();
            let _ = this.update(cx, |_, cx| editor.update(cx, |e, cx| e.set_selected_range(end..end, cx)));
            type_chars(&this, cx, &editor, "<img src=\"./as").await;
            let items = this
                .update(cx, |this, cx| {
                    let rope = editor.read(cx).text().clone();
                    let offset = editor.read(cx).cursor();
                    let provider = ext::Completions {
                        lsp: None,
                        file: html.clone(),
                        root: this.root(cx),
                        paths: true,
                        snippets: Rc::new(Vec::new()),
                        emmet: crate::snippets::Emmet::Off,
                        inline: None,
                    };
                    provider.path_items(&rope, offset).unwrap_or_default()
                })
                .unwrap();
            report.push((
                items.first().map(|i| i.label.as_str()) == Some("assets/"),
                format!("path intellisense: {:?}", items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()),
            ));

            // Color Highlight.
            let css = dir.join("style.css");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(css.clone(), window, cx));
            wait(600).await;
            let colors = this
                .update(cx, |this, cx| {
                    let (id, editor) = this.buffer_for(&css)?;
                    let text = editor.read(cx).text().to_string();
                    Some(this.ext.get(&id)?.colors.get_ranges(cx).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>())
                })
                .ok()
                .flatten()
                .unwrap_or_default();
            report.push((colors == ["#ff0000", "rgb(0, 0, 255)"], format!("color highlight: {colors:?}")));

            // Brackets, TODOs, EditorConfig, git gutter, blame, Error Lens.
            let rs = dir.join("main.rs");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(rs.clone(), window, cx));
            wait(700).await;
            let info = this
                .update(cx, |this, cx| {
                    let (id, _) = this.buffer_for(&rs)?;
                    let state = this.ext.get(&id)?;
                    let tabs = this.buffers.iter().find(|b| b.id == id)?.tab.hard_tabs;
                    Some((state.brackets.get_ranges(cx).len(), state.todos.get_ranges(cx).len(), tabs, state.repo.clone()))
                })
                .ok()
                .flatten();
            let (brackets, todo_ranges, hard_tabs, repo) = info.unwrap_or((0, 0, false, None));
            report.push((brackets == 8, format!("bracket colors: {brackets} brackets")));
            report.push((todo_ranges == 2, format!("todo highlight: {todo_ranges} ranges")));
            report.push((hard_tabs, format!("editorconfig indent_style=tab: {hard_tabs}")));
            report.push((matches!(repo, Some(Some(_))), format!("git repo detected: {repo:?}")));

            let Ok(Some((rs_id, rs_editor))) = this.update(cx, |this, _| this.buffer_for(&rs)) else { return };
            let _ = this.update(cx, |_, cx| rs_editor.update(cx, |e, cx| e.set_selected_range(0..0, cx)));
            wait(1500).await;
            let blame = this.update(cx, |this, _| this.ext.get(&rs_id).and_then(|s| s.blame.clone())).ok().flatten();
            report.push((
                blame.as_ref().is_some_and(|(l, label)| *l == 0 && label.contains("first commit")),
                format!("git blame: {blame:?}"),
            ));
            let notes = this
                .update(cx, |_, cx| rs_editor.read(cx).line_annotations().iter().map(|a| a.text().to_string()).collect::<Vec<_>>())
                .unwrap_or_default();
            report.push((notes.iter().any(|n| n.contains("first commit")), format!("blame drawn as line note: {notes:?}")));

            let end = this.update(cx, |_, cx| rs_editor.read(cx).text().len()).unwrap_or(0);
            let _ = this.update(cx, |_, cx| rs_editor.update(cx, |e, cx| e.set_selected_range(end..end, cx)));
            type_chars(&this, cx, &rs_editor, "// added\n").await;
            wait(600).await;
            let gutter = this.update(cx, |this, cx| this.ext.get(&rs_id).map(|s| s.git.get_ranges(cx).len())).ok().flatten();
            report.push((gutter.is_some_and(|n| n >= 1), format!("git gutter after edit: {gutter:?} marks")));

            let _ = this.update(cx, |this, cx| {
                let diag = lsp_types::Diagnostic {
                    range: lsp_types::Range::new(lsp_types::Position::new(0, 3), lsp_types::Position::new(0, 7)),
                    severity: Some(lsp_types::DiagnosticSeverity::ERROR),
                    message: "unused variable: `v`\nhelp: prefix it".into(),
                    ..Default::default()
                };
                this.ext_diagnostics(rs_id, &[diag], cx);
            });
            wait(50).await;
            let notes = this
                .update(cx, |_, cx| rs_editor.read(cx).line_annotations().iter().map(|a| a.text().to_string()).collect::<Vec<_>>())
                .unwrap_or_default();
            report.push((notes == ["unused variable: `v`"], format!("error lens (wins over blame on its line): {notes:?}")));

            // Bookmarks.
            let _ = this.update(cx, |this, cx| {
                rs_editor.update(cx, |e, cx| e.set_selected_range(0..0, cx));
                this.toggle_bookmark(cx);
            });
            let (lines, saved) = this
                .update(cx, |this, cx| (this.ext_bookmark_lines(rs_id, cx), this.session.borrow().bookmarks.get(&rs).cloned()))
                .unwrap();
            report.push((lines == [1] && saved == Some(vec![1]), format!("bookmark toggled on line 1 and saved: {lines:?} {saved:?}")));
            let _ = this.update(cx, |this, cx| this.toggle_bookmark(cx));
            let (lines, saved) = this
                .update(cx, |this, cx| (this.ext_bookmark_lines(rs_id, cx), this.session.borrow().bookmarks.get(&rs).cloned()))
                .unwrap();
            report.push((lines.is_empty() && saved.is_none(), format!("bookmark toggled off: {lines:?} {saved:?}")));

            // Text tools.
            let list = dir.join("list.txt");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(list.clone(), window, cx));
            wait(300).await;
            let _ = this.update_in(cx, |this, window, cx| this.transform_lines(text_tools::LineOp::SortAsc, window, cx));
            let Ok(Some((_, list_editor))) = this.update(cx, |this, _| this.buffer_for(&list)) else { return };
            let value = this.update(cx, |_, cx| list_editor.read(cx).text().to_string()).unwrap();
            report.push((value == "apple\nfig2\nfig10\npear\n", format!("sort lines (natural): {value:?}")));
            let _ = this.update_in(cx, |this, window, cx| {
                list_editor.update(cx, |e, cx| e.set_selected_range(1..1, cx));
                this.transform_case(text_tools::Case::Upper, window, cx);
            });
            let value = this.update(cx, |_, cx| list_editor.read(cx).text().to_string()).unwrap();
            report.push((value.starts_with("APPLE\n"), format!("uppercase word at cursor: {value:?}")));

            // Whole-text replacement (format on save, reload) keeps bookmarks.
            let list_id = this.update(cx, |this, _| this.buffer_for(&list).map(|b| b.0)).ok().flatten().unwrap_or(0);
            let _ = this.update_in(cx, |this, window, cx| {
                this.ext_set_bookmark_lines(list_id, &[2, 4], cx);
                this.ext_replace_text(list_id, "a\nb\nc\nd\ne\n".into(), window, cx);
            });
            wait(50).await;
            let marks = this.update(cx, |this, cx| this.ext_bookmark_lines(list_id, cx)).unwrap_or_default();
            report.push((marks == [2, 4], format!("bookmarks survive a whole-text replace: {marks:?}")));
            let _ = this.update(cx, |this, cx| this.ext_set_bookmark_lines(list_id, &[], cx));

            // TODOs panel.
            let _ = this.update(cx, |this, cx| {
                this.terminal_visible = true;
                this.bottom_tab = BottomTab::Todos;
                this.ext_scan_todos(cx);
                cx.notify();
            });
            wait(800).await;
            let todos = this
                .update(cx, |this, _| this.todo_list.items.iter().map(|t| (t.line, t.text.clone())).collect::<Vec<_>>())
                .unwrap_or_default();
            report.push((todos.iter().any(|(l, t)| *l == 1 && t == "x"), format!("TODOs panel: {todos:?}")));

            // Large file: typing latency and decoration cost stay low.
            let big = dir.join("big.rs");
            let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/gpui-base/src/input/base/state.rs")).unwrap_or_default();
            let lines = source.lines().count();
            std::fs::write(&big, &source).unwrap();
            let _ = this.update_in(cx, |this, window, cx| this.open_path(big.clone(), window, cx));
            wait(2500).await;
            if let Ok(Some((big_id, big_editor))) = this.update(cx, |this, _| this.buffer_for(&big)) {
                let mid = source.len() / 2;
                let mid = (0..=mid).rev().find(|i| source.is_char_boundary(*i)).unwrap_or(0);
                let _ = this.update(cx, |_, cx| big_editor.update(cx, |e, cx| e.set_selected_range(mid..mid, cx)));
                let mut worst = Duration::ZERO;
                for ch in "let typed = (1, [2]);".chars() {
                    let started = std::time::Instant::now();
                    let _ = this.update_in(cx, |_, window, cx| {
                        big_editor.update(cx, |e, cx| e.replace_text_in_range(None, &ch.to_string(), window, cx));
                    });
                    worst = worst.max(started.elapsed());
                    wait(20).await;
                }
                wait(1500).await;
                let (apply, brackets) = this
                    .update(cx, |this, cx| this.ext.get(&big_id).map(|s| (s.last_apply, s.brackets.get_ranges(cx).len())).unwrap_or_default())
                    .unwrap_or_default();
                // Typed brackets have their colors before the typing rests.
                let end = this.update(cx, |_, cx| big_editor.read(cx).text().len()).unwrap_or(0);
                let _ = this.update(cx, |_, cx| big_editor.update(cx, |e, cx| e.set_selected_range(end..end, cx)));
                type_chars(&this, cx, &big_editor, "\nfn typed(a: [u8; 2").await;
                let colored = this
                    .update(cx, |this, cx| {
                        let text = big_editor.read(cx).text().slice(end..).to_string();
                        let ranges = this.ext.get(&big_id).map(|s| s.brackets.get_ranges(cx)).unwrap_or_default();
                        ranges.into_iter().filter(|r| r.start >= end).map(|r| text[r.start - end..r.end - end].to_string()).collect::<String>()
                    })
                    .unwrap_or_default();
                report.push((colored == "()[]", format!("typed brackets colored at once: {colored}")));
                report.push((
                    worst < Duration::from_millis(16),
                    format!("typing in a {lines}-line file: worst keystroke {:.2}ms", worst.as_secs_f64() * 1000.0),
                ));
                report.push((
                    apply < Duration::from_millis(30) && brackets > 1000,
                    format!("decoration refresh for {brackets} brackets: {:.2}ms on the main thread", apply.as_secs_f64() * 1000.0),
                ));
            }

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            log::info!("selftest: {} passed, {failed} failed", report.len() - failed);
            let _ = std::fs::write(std::env::temp_dir().join("qstar-selftest-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}
