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
use gpui_kit::{App, Context, Entity, FontWeight, HighlightStyle, Hsla, Task, Window, hsla};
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
    if ext.todo_highlight {
        out.todos = todos::scan(text, lang);
    }
    if ext.bracket_colors && small && !matches!(lang, "markdown" | "text" | "csv" | "log") {
        out.brackets = brackets::scan(text, &lexer::syntax_for(lang));
    }
    if ext.git_gutter
        && let Some(head) = head
    {
        out.git = Some(git_lines::changed_lines(head, text));
    }
    out.line_starts = std::iter::once(0)
        .chain(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1))
        .collect();
    out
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
    let brackets: Vec<TextDecoration> = scan
        .brackets
        .iter()
        .map(|(range, kind)| {
            let color = match kind {
                brackets::Bracket::Depth(d) => palette[d % palette.len()],
                brackets::Bracket::Unmatched => unmatched,
            };
            TextDecoration::new(range.clone(), HighlightStyle { color: Some(color), ..Default::default() })
        })
        .collect();
    state.brackets.set(brackets, cx);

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
        match &self.lsp {
            Some(lsp) => lsp.completions(rope, offset, trigger, window, cx),
            None => Task::ready(Ok(CompletionResponse::Array(Vec::new()))),
        }
    }

    fn is_completion_trigger(&self, offset: usize, new_text: &str, cx: &mut App) -> bool {
        if let Some(lsp) = &self.lsp
            && lsp.is_completion_trigger(offset, new_text, cx)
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
