//! Built-in extensions. Each one is a native feature rather than a plugin:
//!
//! | Extension          | Module          |
//! |--------------------|-----------------|
//! | Error Lens         | `workspace` (uses [`LineAnnotation`]) |
//! | Git blame / gutter | [`git_lines`]   |
//! | TODO Highlight/Tree| [`todos`]       |
//! | Color Highlight    | [`colors`]      |
//! | Bracket colors     | [`brackets`]    |
//! | Auto Rename/Close Tag | [`tags`]     |
//! | Path Intellisense  | [`paths`]       |
//! | EditorConfig       | [`editorconfig`]|
//! | Text tools         | [`text_tools`]  |

pub mod brackets;
pub mod colors;
pub mod editorconfig;
pub mod git_lines;
pub mod lexer;
pub mod paths;
pub mod tags;
pub mod text_tools;
pub mod todos;

use std::{ops::Range, path::PathBuf, rc::Rc, sync::Arc};

use anyhow::Result;
use gpui_kit::component::input::{
    CompletionProvider, EditorState, GutterDecoration, GutterDecorationCollection, LineAnnotation,
    OverviewRulerDecoration, OverviewRulerDecorationCollection, OverviewRulerLane, Rope, RopeExt as _,
    TextDecoration, TextDecorationCollection,
};
use gpui_kit::{App, AppContext as _, Context, Entity, FontWeight, HighlightStyle, Hsla, Task, Window, hsla};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, TextEdit,
};

use crate::settings::Extensions;

/// Per-editor extension state. Collections are handles into the editor; they
/// follow edits on their own between refreshes.
pub struct BufferExt {
    pub colors: TextDecorationCollection,
    pub todos: TextDecorationCollection,
    pub brackets: TextDecorationCollection,
    pub git: GutterDecorationCollection,
    pub bookmarks: GutterDecorationCollection,
    pub ruler: OverviewRulerDecorationCollection,
    /// Other uses of the symbol under the cursor.
    pub highlights: gpui_kit::component::input::RangeDecorationCollection,
    /// Where the highlights were asked for (cursor offset and text length).
    pub highlight_at: Option<(usize, usize)>,
    pub highlight_gen: u64,
    /// Inlay hints by line: (0-based line, text).
    pub hints: Vec<(u32, String)>,
    /// Asking the language server for hints, one part of the file at a time.
    pub hints_task: Option<gpui_kit::Task<()>>,
    pub hints_asked: Option<std::time::Instant>,
    /// How often in a row the server wouldn't answer.
    pub hints_refused: u32,
    /// How many lines the text had when `hints` was last lined up with it.
    pub hints_lines: usize,
    /// Waiting for typing to rest before asking for inlay hints.
    pub hints_wait: Option<gpui_kit::Task<()>>,
    /// When the text last changed: what asks the language server about the
    /// text waits until typing rests.
    pub edited: Option<std::time::Instant>,
    /// Text before the latest edit, for Auto Rename Tag (markup files only).
    pub last_text: Option<String>,
    pub pair: Option<tags::Pair>,
    pub refresh_gen: u64,
    /// Repository root, once looked up.
    pub repo: Option<Option<PathBuf>>,
    /// Committed contents, once loaded (`None` inside = untracked).
    pub head: Option<Option<Arc<String>>>,
    /// Error Lens notes for the current diagnostics.
    pub errors: Vec<LineAnnotation>,
    /// Blame note: (0-based line, label).
    pub blame: Option<(u32, String)>,
    pub blame_gen: u64,
    pub editorconfig: editorconfig::Props,
    /// Gutter/ruler data from the last refresh, so bookmark changes can
    /// rebuild the ruler without recomputing everything.
    pub todo_rows: Vec<(Range<usize>, Hsla)>,
    pub git_rows: Vec<(Range<usize>, git_lines::Change)>,
    /// How long the last `apply` took on the main thread (for diagnostics).
    pub last_apply: std::time::Duration,
}

impl BufferExt {
    pub fn new(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        editor.update(cx, |e, cx| {
            e.set_gutter_decorations_width(gpui_kit::px(3.), cx);
            // Earlier collections win where styles overlap: a color swatch
            // beats a TODO tint, which beats a bracket color.
            Self {
                colors: e.create_decorations_collection(Vec::new(), cx),
                todos: e.create_decorations_collection(Vec::new(), cx),
                brackets: e.create_decorations_collection(Vec::new(), cx),
                git: e.create_gutter_decorations_collection(Vec::new(), cx),
                bookmarks: e.create_gutter_decorations_collection(Vec::new(), cx),
                ruler: e.create_overview_ruler_decorations_collection(Vec::new(), cx),
                highlights: e.create_range_decorations_collection(Vec::new(), cx),
                highlight_at: None,
                highlight_gen: 0,
                hints: Vec::new(),
                hints_task: None,
                hints_asked: None,
                hints_refused: 0,
                hints_lines: 0,
                hints_wait: None,
                edited: None,
                last_text: None,
                pair: None,
                refresh_gen: 0,
                repo: None,
                head: None,
                errors: Vec::new(),
                blame: None,
                blame_gen: 0,
                editorconfig: editorconfig::Props::default(),
                todo_rows: Vec::new(),
                git_rows: Vec::new(),
                last_apply: std::time::Duration::ZERO,
            }
        })
    }
}

/// Everything computed off the main thread for one refresh.
#[derive(Default)]
pub struct Scan {
    pub colors: Vec<(Range<usize>, colors::Rgba)>,
    pub todos: Vec<todos::Hit>,
    pub brackets: Vec<(Range<usize>, brackets::Bracket)>,
    pub git: Option<Vec<(Range<usize>, git_lines::Change)>>,
    /// Byte offset where each line starts, for converting lines to offsets.
    pub line_starts: Vec<usize>,
}

/// Files larger than this skip per-character scans (brackets, colors).
pub const MAX_SCAN_BYTES: usize = 3 * 1024 * 1024;

pub fn scan(text: &str, lang: &str, ext: &Extensions, head: Option<&str>) -> Scan {
    let mut out = Scan::default();
    let small = text.len() <= MAX_SCAN_BYTES;
    if ext.color_highlight && small {
        out.colors = colors::scan(text, lang);
    }
    let syntax = lexer::syntax_for(lang);
    let brackets = ext.bracket_colors && small && has_brackets(lang);
    // Both skip strings or comments, and finding those is most of the work.
    let regions = if brackets || ext.todo_highlight && !syntax.prose { lexer::regions(text, &syntax) } else { Vec::new() };
    if ext.todo_highlight {
        out.todos = todos::scan_in(text, &syntax, &regions);
    }
    if brackets {
        out.brackets = brackets::scan_in(text, &regions);
    }
    if ext.git_gutter
        && let Some(head) = head
    {
        out.git = Some(git_lines::changed_lines(head, text));
    }
    // Only gutter changes consume byte offsets. Avoid a second full scan
    // for files outside Git, clean files and disabled gutters.
    if out.git.as_ref().is_some_and(|changes| !changes.is_empty()) {
        out.line_starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
    }
    out
}

fn has_brackets(lang: &str) -> bool {
    !matches!(lang, "markdown" | "text" | "csv" | "log")
}

/// The pair of brackets just typed around the cursor gets its color now, from
/// the bracket before it. The whole file is looked at once the typing rests.
pub fn color_typed_pair(state: &BufferExt, editor: &Entity<EditorState>, lang: &str, dark: bool, cx: &mut App) {
    use gpui_kit::component::input::SyntaxContext;
    if !has_brackets(lang) {
        return;
    }
    let e = editor.read(cx);
    let (text, cursor) = (e.text(), e.cursor());
    let Some(open) = cursor.checked_sub(1) else { return };
    let opens = |b: Option<u8>| matches!(b, Some(b'(' | b'[' | b'{'));
    let byte = |at: usize| (at < text.len()).then(|| text.byte(at));
    let pair = matches!((byte(open), byte(cursor)), (Some(b'('), Some(b')')) | (Some(b'['), Some(b']')) | (Some(b'{'), Some(b'}')));
    if !pair || e.syntax_context_at(open) != SyntaxContext::Code {
        return;
    }
    let palette = bracket_palette(dark);
    let mut known = false;
    let mut depth = 0;
    state.brackets.each_before(cursor, cx, |before| {
        if before.range.start == open {
            known = true;
            return false;
        }
        // One without a partner says nothing about how deep this is.
        let Some(at) = palette.iter().position(|color| before.style.color == Some(*color)) else { return true };
        depth = at + opens(byte(before.range.start)) as usize;
        false
    });
    if !known {
        let style = HighlightStyle { color: Some(palette[depth % palette.len()]), ..Default::default() };
        let pair = [open, cursor].map(|at| TextDecoration::new(at..at + 1, style));
        state.brackets.append(pair.to_vec(), cx);
    }
}

fn bracket_palette(dark: bool) -> [Hsla; 3] {
    let c = |hex: u32| gpui_kit::rgb(hex).into();
    if dark { [c(0xFFD700), c(0xDA70D6), c(0x179FFF)] } else { [c(0x0431FA), c(0x319331), c(0x7B3814)] }
}

pub fn todo_color(tag: todos::Tag, dark: bool) -> Hsla {
    hsla(tag.hue() / 360., 0.75, if dark { 0.62 } else { 0.42 }, 1.)
}

/// Apply a finished scan to the editor's decoration collections.
pub fn apply(state: &mut BufferExt, scan: &Scan, dark: bool, bookmarks_color: Hsla, cx: &mut App) {
    let colors: Vec<TextDecoration> = scan
        .colors
        .iter()
        .map(|(range, c)| {
            let bg: Hsla = gpui_kit::Rgba { r: c.r, g: c.g, b: c.b, a: c.a }.into();
            let fg = if c.a < 0.45 {
                None
            } else if c.luminance() > 0.4 {
                Some(hsla(0., 0., 0.08, 1.))
            } else {
                Some(hsla(0., 0., 0.97, 1.))
            };
            TextDecoration::new(range.clone(), HighlightStyle { color: fg, background_color: Some(bg), ..Default::default() })
        })
        .collect();
    state.colors.set(colors, cx);

    let mut todo_decos = Vec::with_capacity(scan.todos.len() * 2);
    state.todo_rows.clear();
    for hit in &scan.todos {
        let color = todo_color(hit.tag, dark);
        todo_decos.push(TextDecoration::new(
            hit.keyword.clone(),
            HighlightStyle {
                color: Some(if dark { hsla(0., 0., 0.08, 1.) } else { hsla(0., 0., 1., 1.) }),
                background_color: Some(color),
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
        ));
        if !hit.rest.is_empty() {
            todo_decos.push(TextDecoration::new(hit.rest.clone(), HighlightStyle { color: Some(color), ..Default::default() }));
        }
        state.todo_rows.push((hit.keyword.clone(), color));
    }
    state.todos.set(todo_decos, cx);

    let palette = bracket_palette(dark);
    let unmatched: Hsla = gpui_kit::rgb(0xFF4D4D).into();
    let brackets = scan.brackets.iter().map(|(range, kind)| {
        let color = match kind {
            brackets::Bracket::Depth(d) => palette[d % palette.len()],
            brackets::Bracket::Unmatched => unmatched,
        };
        TextDecoration::new(range.clone(), HighlightStyle { color: Some(color), ..Default::default() })
    });
    // Thousands in a long file, and most edits only move them.
    if !state.brackets.holds(brackets.clone(), cx) {
        state.brackets.set(brackets.collect(), cx);
    }

    if let Some(git) = &scan.git {
        let line_range = |lines: &Range<usize>| {
            let start = scan.line_starts.get(lines.start).copied().unwrap_or(*scan.line_starts.last().unwrap_or(&0));
            if lines.is_empty() {
                return start..start;
            }
            let last = lines.end - 1;
            let end = scan.line_starts.get(last).copied().unwrap_or(start);
            // Cover the last line's first byte so the mark lands on it.
            start..end + 1
        };
        state.git_rows = git.iter().map(|(lines, kind)| (line_range(lines), *kind)).collect();
        let marks: Vec<GutterDecoration> = state
            .git_rows
            .iter()
            .map(|(range, kind)| GutterDecoration::new(range.clone()).with_color(git_color(*kind)))
            .collect();
        state.git.set(marks, cx);
    } else {
        state.git_rows.clear();
        state.git.set(Vec::new(), cx);
    }
    rebuild_ruler(state, bookmarks_color, cx);
}

pub fn git_color(kind: git_lines::Change) -> Hsla {
    match kind {
        git_lines::Change::Added => gpui_kit::rgb(0x3FB950).into(),
        git_lines::Change::Modified => gpui_kit::rgb(0x4D9BF0).into(),
        git_lines::Change::Deleted => gpui_kit::rgb(0xF85149).into(),
    }
}

/// Scrollbar marks: git changes (left lane), TODOs and bookmarks (center).
pub fn rebuild_ruler(state: &mut BufferExt, bookmarks_color: Hsla, cx: &mut App) {
    let mut marks: Vec<OverviewRulerDecoration> = state
        .git_rows
        .iter()
        .map(|(r, kind)| OverviewRulerDecoration::new(r.clone()).with_lane(OverviewRulerLane::Left).with_color(git_color(*kind)))
        .collect();
    marks.extend(
        state
            .todo_rows
            .iter()
            .map(|(r, c)| OverviewRulerDecoration::new(r.clone()).with_lane(OverviewRulerLane::Center).with_color(*c)),
    );
    for r in state.bookmarks.get_ranges(cx) {
        marks.push(OverviewRulerDecoration::new(r).with_lane(OverviewRulerLane::Center).with_color(bookmarks_color));
    }
    state.ruler.set(marks, cx);
}

/// Error Lens notes from diagnostics: the most severe one per line.
pub fn error_lens(text: &Rope, diagnostics: &[lsp_types::Diagnostic], dark: bool) -> Vec<LineAnnotation> {
    use lsp_types::DiagnosticSeverity as S;
    let rank = |s: Option<S>| match s {
        Some(S::ERROR) => 0,
        Some(S::WARNING) => 1,
        Some(S::INFORMATION) => 2,
        _ => 3,
    };
    let mut best: std::collections::BTreeMap<u32, &lsp_types::Diagnostic> = Default::default();
    for d in diagnostics {
        let line = d.range.start.line;
        match best.get(&line) {
            Some(cur) if rank(cur.severity) <= rank(d.severity) => {}
            _ => {
                best.insert(line, d);
            }
        }
    }
    let lines = text.lines_len();
    best.into_iter()
        .filter(|(line, _)| (*line as usize) < lines)
        .map(|(line, d)| {
            let (hue, sat) = match rank(d.severity) {
                0 => (2., 0.85),
                1 => (40., 0.9),
                2 => (210., 0.8),
                _ => (150., 0.4),
            };
            let fg = hsla(hue / 360., sat, if dark { 0.68 } else { 0.38 }, 1.);
            let bg = hsla(hue / 360., sat, 0.5, if dark { 0.14 } else { 0.10 });
            let msg = d.message.lines().next().unwrap_or("").trim();
            let msg: String = if msg.chars().count() > 140 {
                msg.chars().take(139).chain(std::iter::once('…')).collect()
            } else {
                msg.to_string()
            };
            let offset = text.line_start_offset(line as usize);
            LineAnnotation::new(offset, msg, fg).with_background(bg)
        })
        .collect()
}

/// The completion provider every text editor gets: file paths inside strings
/// (Path Intellisense), and the language server for everything else.
pub struct Completions {
    pub lsp: Option<Rc<crate::lsp::Provider>>,
    pub file: PathBuf,
    pub root: Option<PathBuf>,
    pub paths: bool,
    /// Snippets for the file's language (the user's and QStar's).
    pub snippets: Rc<Vec<crate::snippets::Def>>,
    /// Whether (and how) Emmet abbreviations expand in this file.
    pub emmet: crate::snippets::Emmet,
    /// Ghost-text suggestions from the AI assistant, when they're on.
    pub inline: Option<Rc<crate::ai_inline::InlineSuggestions>>,
}

/// The server's items in its intended order, with snippets around them:
/// a snippet whose prefix is exactly the typed word first, others last.
fn merge(server: CompletionResponse, ours: Vec<CompletionItem>) -> CompletionResponse {
    let (incomplete, mut items) = match server {
        CompletionResponse::Array(items) => (false, items),
        CompletionResponse::List(list) => (list.is_incomplete, list.items),
    };
    if ours.is_empty() {
        return CompletionResponse::List(lsp_types::CompletionList { is_incomplete: incomplete, items });
    }
    items.sort_by(|a, b| {
        let ka = a.sort_text.as_deref().unwrap_or(&a.label);
        let kb = b.sort_text.as_deref().unwrap_or(&b.label);
        ka.cmp(kb)
    });
    let (first, last): (Vec<_>, Vec<_>) = ours.into_iter().partition(|i| i.sort_text.as_deref().is_some_and(|s| s.starts_with('!')));
    let mut out = first;
    out.extend(items);
    out.extend(last);
    // Snippets come back every keystroke, so ask again as the word grows.
    CompletionResponse::List(lsp_types::CompletionList { is_incomplete: true, items: out })
}

impl Completions {
    pub fn path_items(&self, rope: &Rope, offset: usize) -> Option<Vec<CompletionItem>> {
        if !self.paths {
            return None;
        }
        let row = rope.offset_to_point(offset).row;
        let line_start = rope.line_start_offset(row);
        let before = rope.slice(line_start..offset).to_string();
        let ctx = paths::context(&before, before.len(), &self.file, self.root.as_deref())?;
        let start = rope.offset_to_position(line_start + ctx.replace.start);
        let end = rope.offset_to_position(offset);
        let items = paths::entries(&ctx)
            .into_iter()
            .enumerate()
            .map(|(i, e)| CompletionItem {
                label: if e.is_dir { format!("{}/", e.name) } else { e.name.clone() },
                kind: Some(if e.is_dir { CompletionItemKind::FOLDER } else { CompletionItemKind::FILE }),
                sort_text: Some(format!("{i:04}")),
                filter_text: Some(e.name.clone()),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                    range: lsp_types::Range::new(start, end),
                    new_text: e.insert,
                })),
                ..Default::default()
            })
            .collect();
        Some(items)
    }
}

impl CompletionProvider for Completions {
    fn completions(
        &self,
        rope: &Rope,
        offset: usize,
        trigger: CompletionContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        if let Some(items) = self.path_items(rope, offset) {
            return Task::ready(Ok(CompletionResponse::Array(items)));
        }
        let ours = crate::snippets::completions(&self.snippets, self.emmet, rope, offset);
        match &self.lsp {
            Some(lsp) => {
                let task = lsp.completions(rope, offset, trigger, window, cx);
                cx.background_spawn(async move {
                    let server = task.await.unwrap_or(CompletionResponse::Array(Vec::new()));
                    Ok(merge(server, ours))
                })
            }
            None => Task::ready(Ok(merge(CompletionResponse::Array(Vec::new()), ours))),
        }
    }

    fn inline_completion(
        &self,
        rope: &Rope,
        offset: usize,
        trigger: lsp_types::InlineCompletionContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<lsp_types::InlineCompletionResponse>> {
        match &self.inline {
            Some(inline) => inline.suggest(rope, offset, trigger, window, cx),
            None => Task::ready(Ok(lsp_types::InlineCompletionResponse::Array(Vec::new()))),
        }
    }

    fn inline_completion_debounce(&self) -> std::time::Duration {
        std::time::Duration::from_millis(450)
    }

    fn is_completion_trigger(&self, offset: usize, new_text: &str, cx: &mut App) -> bool {
        if let Some(lsp) = &self.lsp
            && lsp.is_completion_trigger(offset, new_text, cx)
        {
            return true;
        }
        let last = new_text.chars().last();
        if (!self.snippets.is_empty() && last.is_some_and(|c| c.is_alphanumeric() || c == '_'))
            || (self.emmet != crate::snippets::Emmet::Off
                && last.is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '#' | '>' | '+' | '*' | '!' | ']' | '}' | '^' | ')')))
        {
            return true;
        }
        self.paths
            && new_text
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '~' | '-' | '_'))
    }
}

/// Attach (or refresh) the completion provider on an editor.
pub fn set_completions(editor: &Entity<EditorState>, provider: Completions, cx: &mut App) {
    let provider = Rc::new(provider);
    editor.update(cx, |e, cx: &mut Context<EditorState>| {
        e.lsp_mut().completion_provider = Some(provider);
        cx.notify();
    });
}


/// The whole-word uses of the identifier at `offset` (for highlighting
/// without a language server). Nothing when the cursor isn't on a word.
pub fn word_occurrences(text: &str, offset: usize) -> Vec<Range<usize>> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let start = text[..offset].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(offset, |(i, _)| i);
    let end = text[offset..].char_indices().find(|(_, c)| !is_word(*c)).map_or(text.len(), |(i, _)| offset + i);
    if start == end || text.len() > MAX_SCAN_BYTES {
        return Vec::new();
    }
    let word = &text[start..end];
    // Keywords and one-letter names would light up everywhere.
    if word.chars().count() < 2 || word.chars().all(|c| c.is_ascii_digit()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find(word) {
        let a = from + i;
        let b = a + word.len();
        let before_ok = text[..a].chars().next_back().is_none_or(|c| !is_word(c));
        let after_ok = text[b..].chars().next().is_none_or(|c| !is_word(c));
        if before_ok && after_ok {
            out.push(a..b);
            if out.len() > 2000 {
                break;
            }
        }
        from = b;
    }
    out
}

/// Keep hints on their lines after an edit that took the text from `before`
/// to `after` lines and left the cursor on line `cursor`, until the language
/// server answers for the new text. `start_empty`: the line the edit began on
/// is now empty, so what was on it moved down whole.
pub fn shift_hints(hints: &mut Vec<(u32, String)>, before: usize, after: usize, cursor: u32, start_empty: bool) {
    if after > before {
        let added = (after - before) as u32;
        let start = cursor.saturating_sub(added);
        for (line, _) in hints.iter_mut() {
            if *line > start || (*line == start && start_empty) {
                *line += added;
            }
        }
    } else if after < before {
        // The lines up to cursor + gone were joined to the cursor's: only the
        // last one's end is still the end of a line.
        let gone = (before - after) as u32;
        hints.retain_mut(|(line, _)| {
            if *line < cursor {
                return true;
            }
            if *line < cursor + gone {
                return false;
            }
            *line -= gone;
            true
        });
    }
}

/// Put the `new` hints of `rows` in place of the old ones there. Returns
/// whether that changed anything.
pub fn replace_hints(hints: &mut Vec<(u32, String)>, rows: &Range<u32>, mut new: Vec<(u32, String)>) -> bool {
    // Servers may answer for a little more than they were asked about.
    new.retain(|(line, _)| rows.contains(line));
    let from = hints.partition_point(|(line, _)| *line < rows.start);
    let to = hints.partition_point(|(line, _)| *line < rows.end);
    if hints[from..to] == new[..] {
        return false;
    }
    hints.splice(from..to, new);
    true
}

/// Inlay hints as end-of-line notes: the type hints (`total: i32`) of each
/// line, in order. Parameter-name hints are left out: away from their
/// arguments they'd only be noise.
pub fn inlay_hint_lines(text: &str, value: &serde_json::Value) -> Vec<(u32, String)> {
    let mut by_line: std::collections::BTreeMap<u32, Vec<(u32, String)>> = Default::default();
    // Where each line starts. A long file has thousands of hints: finding each
    // one's line from the top of the file held the window up for over 100 ms.
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    for hint in value.as_array().into_iter().flatten() {
        // 2 = parameter.
        if hint.get("kind").and_then(|k| k.as_u64()) == Some(2) {
            continue;
        }
        let label = match hint.get("label") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Array(parts)) => parts.iter().filter_map(|p| p.get("value").and_then(|v| v.as_str())).collect(),
            _ => continue,
        };
        let label = label.trim().to_string();
        if label.is_empty() || label.len() > 80 {
            continue;
        }
        let Ok(pos) = serde_json::from_value::<lsp_types::Position>(hint.get("position").cloned().unwrap_or_default()) else { continue };
        let offset = starts.get(pos.line as usize).map_or(text.len(), |&start| {
            start + crate::lsp::to_offset(&text[start..], lsp_types::Position::new(0, pos.character))
        });
        // The name the hint belongs to: the identifier right before it.
        let name: String = text[..offset]
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let shown = if label.starts_with(':') && !name.is_empty() {
            format!("{name}{label}")
        } else if label.starts_with(':') {
            label.trim_start_matches(':').trim().to_string()
        } else {
            label
        };
        by_line.entry(pos.line).or_default().push((pos.character, shown));
    }
    by_line
        .into_iter()
        .map(|(line, mut hints)| {
            hints.sort_by_key(|(c, _)| *c);
            (line, hints.into_iter().map(|(_, h)| h).collect::<Vec<_>>().join("  "))
        })
        .collect()
}

#[cfg(test)]
mod hint_tests {
    use super::*;
    use serde_json::json;

    #[core::prelude::v1::test]
    fn only_changed_gutters_need_line_offsets() {
        let mut ext = Extensions { git_gutter: true, ..Default::default() };
        let text = "é\nβ\n";
        assert!(scan(text, "text", &ext, None).line_starts.is_empty());
        assert!(scan(text, "text", &ext, Some(text)).line_starts.is_empty());
        assert_eq!(scan(text, "text", &ext, Some("é\nz\n")).line_starts, [0, 3, 6]);
        ext.git_gutter = false;
        assert!(scan(text, "text", &ext, Some("é\nz\n")).line_starts.is_empty());
    }

    #[core::prelude::v1::test]
    fn hints_stay_on_their_lines_through_edits() {
        let hints = |v: &[u32]| v.iter().map(|l| (*l, l.to_string())).collect::<Vec<_>>();
        let lines = |h: &[(u32, String)]| h.iter().map(|(l, t)| format!("{l}={t}")).collect::<Vec<_>>().join(" ");
        // Return at the end of line 3: its own hint stays, later ones move.
        let mut h = hints(&[1, 3, 4, 9]);
        shift_hints(&mut h, 20, 21, 4, false);
        assert_eq!(lines(&h), "1=1 3=3 5=4 10=9");
        // Return at the start of line 3: the line moves down with its hint.
        let mut h = hints(&[1, 3, 4]);
        shift_hints(&mut h, 20, 21, 4, true);
        assert_eq!(lines(&h), "1=1 4=3 5=4");
        // Backspace at the start of line 4 joins it to line 3.
        let mut h = hints(&[1, 3, 4, 9]);
        shift_hints(&mut h, 20, 19, 3, false);
        assert_eq!(lines(&h), "1=1 3=4 8=9");
        // Letters within a line move nothing.
        let mut h = hints(&[1, 3]);
        shift_hints(&mut h, 20, 20, 3, false);
        assert_eq!(lines(&h), "1=1 3=3");
    }

    #[core::prelude::v1::test]
    fn hints_of_a_part_replace_the_old_ones_there() {
        let hints = |v: &[(u32, &str)]| v.iter().map(|(l, t)| (*l, t.to_string())).collect::<Vec<_>>();
        let mut have = hints(&[(1, "a"), (5, "b"), (7, "c"), (9, "d")]);
        assert!(replace_hints(&mut have, &(5..9), hints(&[(4, "outside"), (6, "x"), (9, "outside")])));
        assert_eq!(have, hints(&[(1, "a"), (6, "x"), (9, "d")]));
        assert!(!replace_hints(&mut have, &(5..9), hints(&[(6, "x")])));
        assert!(replace_hints(&mut have, &(9..50), Vec::new()));
        assert_eq!(have, hints(&[(1, "a"), (6, "x")]));
        assert!(replace_hints(&mut have, &(50..60), hints(&[(55, "y")])));
        assert_eq!(have.last().unwrap().0, 55);
    }

    #[core::prelude::v1::test]
    fn type_hints_by_line() {
        let text = "let total = 1;\nlet (a, b) = f();\ng(x);\n";
        let hints = json!([
            {"position": {"line": 0, "character": 9}, "label": ": i32", "kind": 1},
            {"position": {"line": 1, "character": 9}, "label": [{"value": ": "}, {"value": "String"}], "kind": 1},
            {"position": {"line": 1, "character": 6}, "label": ": u8", "kind": 1},
            {"position": {"line": 2, "character": 2}, "label": "value:", "kind": 2},
        ]);
        assert_eq!(
            inlay_hint_lines(text, &hints),
            vec![(0, "total: i32".to_string()), (1, "a: u8  b: String".to_string())]
        );
    }

    #[core::prelude::v1::test]
    fn same_word_uses() {
        let text = "let count = 1;\ncount += counter;\n// count\n";
        let r = word_occurrences(text, 6);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|r| &text[r.clone()] == "count"));
        assert!(word_occurrences(text, 3).len() == 1); // "let" once
        assert!(word_occurrences("a = a + a", 0).is_empty()); // one letter
        assert!(word_occurrences("x  ", 2).is_empty());
    }
}
