use std::ops::Range;

use anyhow::Result;
use gpui::{App, Context, HighlightStyle, SharedString, Task, Window};
use instant::Duration;
use lsp_types::{SemanticTokens, SemanticTokensLegend};
use ropey::Rope;

use crate::input::{EditorMode, HighlightStyleResolver, InputBaseState, Lsp, RopeExt};

/// How often a provider that fails is asked for the same part again, and how
/// long after the first failure. Each next one waits that much longer.
const REFUSALS: u32 = 5;
const ASK_AGAIN: Duration = Duration::from_millis(200);

/// A provider of semantic highlighting tokens, layered on top of the
/// built-in tree-sitter [`SyntaxHighlighter`](crate::highlighter::SyntaxHighlighter).
///
/// This is the editor counterpart of the LSP
/// `textDocument/semanticTokens/range` request (and Monaco Editor's
/// [`DocumentRangeSemanticTokensProvider`][monaco]). Like the other
/// providers on [`Lsp`](crate::input::Lsp) — `DocumentColorProvider`,
/// `HoverProvider`, … — it is installed on `InputBaseState::lsp`, fetched
/// asynchronously when the document changes, and its result is cached and
/// composed into the render pipeline. It does **not** replace the
/// tree-sitter highlighter.
///
/// # Token names and theming
///
/// Returned tokens are delta-encoded with a numeric `token_type` that
/// indexes [`legend`](Self::legend)`.token_types`. The editor resolves each
/// type *name* against the active
/// [`HighlightTheme`](crate::highlighter::HighlightTheme) at paint time —
/// the same vocabulary the tree-sitter path uses (`"keyword"`, `"comment"`,
/// `"string"`, …; `"keyword.modifier"` falls back to `"keyword"`). Because
/// the color is resolved from the name on every paint, theme switches
/// recolor semantic tokens with no provider cooperation. Token *modifiers*
/// are accepted but not currently mapped to styles.
///
/// [monaco]: https://microsoft.github.io/monaco-editor/
pub trait DocumentRangeSemanticTokensProvider {
    /// The legend naming the numeric `token_type` field of the tokens
    /// returned by [`semantic_tokens`](Self::semantic_tokens). Each entry in
    /// [`SemanticTokensLegend::token_types`] is resolved against the active
    /// [`HighlightTheme`](crate::highlighter::HighlightTheme).
    fn legend(&self) -> SemanticTokensLegend;

    /// Fetches semantic tokens for the specified byte range.
    ///
    /// textDocument/semanticTokens/range
    ///
    /// <https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_semanticTokens>
    fn semantic_tokens(
        &self,
        text: &Rope,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<SemanticTokens>>;

    /// QStar patch: whether the server can answer for part of a file. If not,
    /// the range asked for is always the whole text.
    fn answers_parts(&self) -> bool {
        true
    }
}

impl Lsp {
    /// Get semantic token styles that intersect with the visible byte range,
    /// resolving each cached token's type name against `theme`.
    ///
    /// Called on every paint. The cache holds byte ranges sorted by start, which
    /// follow edits (see [`Lsp::adjust_semantic_tokens_for_edit`]), so this
    /// binary-searches the window of tokens that can touch the viewport
    /// (`O(log N + visible)`) with no position conversion at all. Empty
    /// ranges, and type names the theme does not recognize, are skipped.
    ///
    /// Returns byte ranges and styles.
    pub(crate) fn semantic_tokens_for_range(
        &self,
        text: &Rope,
        visible_range: &Range<usize>,
        theme: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        if self.semantic_tokens.is_empty() {
            return Vec::new();
        }

        let _ = text;
        // Tokens don't overlap, so sorted by start they are sorted by end too.
        let hi = self
            .semantic_tokens
            .partition_point(|(range, _)| range.start < visible_range.end);
        let lo = self.semantic_tokens[..hi]
            .partition_point(|(range, _)| range.end <= visible_range.start);

        self.semantic_tokens[lo..hi]
            .iter()
            .filter_map(|(range, name)| {
                if range.is_empty() {
                    return None;
                }
                let style = theme.style(name.as_ref())?;
                Some((range.clone(), style))
            })
            .collect()
    }

    /// Move the cached tokens with an edit, so they stay on their text until
    /// the server's next answer replaces them. A token the edit covers
    /// shrinks to the edit; one that ends up empty is dropped.
    ///
    /// Letters typed against either end of a name join it, so a word keeps
    /// one color while it's typed (`tot` + `al` is colored as one name, not
    /// two colors) until the server says what the new word is. `text` is the
    /// text after the edit.
    pub(crate) fn adjust_semantic_tokens_for_edit(
        &mut self,
        edited_range: &Range<usize>,
        inserted_len: usize,
        text: &Rope,
    ) {
        let at = edited_range.start;
        // Tokens wholly before the edit don't move.
        let first = self
            .semantic_tokens
            .partition_point(|(range, _)| range.end < at);
        if first == self.semantic_tokens.len() {
            return;
        }
        let typed_word = edited_range.is_empty()
            && inserted_len > 0
            && inserted_len <= MAX_WORD_INSERT
            && is_word(&text.slice(at..at + inserted_len).to_string());
        let mut tail = self.semantic_tokens.split_off(first);
        let mut grew_at_end = false;
        tail.retain_mut(|(range, _)| {
            let before = range.clone();
            *range = crate::input::decorations::adjust_range(range, edited_range, inserted_len);
            if typed_word {
                if before.end == at && before.start < at && !grew_at_end {
                    // Typed right after the name: it grows over the letters.
                    if ends_with_word_char(text, before.start..at) {
                        range.end = at + inserted_len;
                        grew_at_end = true;
                    }
                } else if before.start == at && !grew_at_end {
                    // Typed right before the name: it grows back over them.
                    let moved = range.clone();
                    if starts_with_word_char(text, moved) {
                        range.start = at;
                    }
                }
            }
            range.start < range.end
        });
        self.semantic_tokens.append(&mut tail);
    }

    /// The text changed, or the server would answer differently now: ask for
    /// the colors again once typing pauses.
    pub(crate) fn update_semantic_tokens(
        &mut self,
        window: &mut Window,
        cx: &mut Context<InputBaseState<EditorMode>>,
    ) {
        if self.semantic_tokens_provider.is_none() {
            return;
        }
        self.token_parts.stale();
        self.ask_for_semantic_tokens(Duration::from_millis(100), window, cx);
    }

    /// Ask for the colors of what is on screen, then of what is around it,
    /// one part after another until nothing near is missing. An edit replaces
    /// the task, and with it drops an answer on its way.
    pub(crate) fn ask_for_semantic_tokens(
        &mut self,
        wait: Duration,
        window: &mut Window,
        cx: &mut Context<InputBaseState<EditorMode>>,
    ) {
        self.tokens_busy = true;
        self._semantic_tokens_task = cx.spawn_in(window, async move |state, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let mut refused = 0;
            // What to ask for is decided when asking: the view may have moved.
            while let Ok(Some((part, revision, text, legend, answer))) =
                state.update_in(cx, |state, window, cx| {
                    let part = state.next_token_part()?;
                    let provider = state.extras.lsp.semantic_tokens_provider.clone()?;
                    let text = state.text().clone();
                    state.extras.lsp.tokens_asked = Some(instant::Instant::now());
                    let answer = provider.semantic_tokens(&text, part.clone(), window, cx);
                    let revision = state.extras.lsp.token_parts.revision();
                    Some((part, revision, text, provider.legend(), answer))
                })
            {
                // Positions refer to the text the request was made for. A
                // whole file can have thousands of tokens, each looked up in
                // the text: off the main thread, so no keystroke waits for it.
                let tokens = match answer.await {
                    Ok(tokens) => Some(
                        cx.background_executor()
                            .spawn(async move { decode_semantic_tokens(&tokens, &legend, &text) })
                            .await,
                    ),
                    // Servers refuse while they load a project. The text is
                    // the same (an edit would have dropped this), so ask again.
                    Err(_) if refused < REFUSALS => {
                        refused += 1;
                        cx.background_executor().timer(ASK_AGAIN * refused).await;
                        continue;
                    }
                    Err(_) => None,
                };
                if tokens.is_some() {
                    refused = 0;
                }
                let shown = state.update(cx, |state, cx| {
                    if state.extras.lsp.token_parts.revision() == revision {
                        state.extras.lsp.token_parts.answered(&part);
                        if let Some(tokens) = tokens
                            && state.extras.lsp.set_semantic_tokens_in(&part, tokens)
                            && state.is_shown(&part)
                        {
                            cx.notify();
                        }
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let _ = state.update(cx, |state, _| state.extras.lsp.tokens_busy = false);
        });
    }

    /// Replace the tokens of `part`, which is made of whole lines. Returns
    /// whether that changed any.
    fn set_semantic_tokens_in(
        &mut self,
        part: &Range<usize>,
        mut tokens: Vec<(Range<usize>, SharedString)>,
    ) -> bool {
        // Servers may answer for a little more than they were asked about.
        tokens.retain_mut(|(range, _)| {
            range.end = range.end.min(part.end);
            range.start >= part.start && range.start < range.end
        });
        let from = self
            .semantic_tokens
            .partition_point(|(range, _)| range.start < part.start);
        let to = self
            .semantic_tokens
            .partition_point(|(range, _)| range.start < part.end);
        // A token that an edit stretched over a line break.
        let mut changed = false;
        if let Some((range, _)) = from.checked_sub(1).and_then(|ix| self.semantic_tokens.get_mut(ix))
            && range.end > part.start
        {
            range.end = part.start;
            changed = true;
        }
        if self.semantic_tokens[from..to] != tokens[..] {
            self.semantic_tokens.splice(from..to, tokens);
            changed = true;
        }
        changed
    }
}

/// Typing longer than this at once (a paste) doesn't join a name.
const MAX_WORD_INSERT: usize = 64;

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_word(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_word_char)
}

fn ends_with_word_char(text: &Rope, range: Range<usize>) -> bool {
    text.slice(range).to_string().chars().last().is_some_and(is_word_char)
}

fn starts_with_word_char(text: &Rope, range: Range<usize>) -> bool {
    range.start < range.end
        && text.slice(range).to_string().chars().next().is_some_and(is_word_char)
}

/// Decode the LSP delta-encoding of `tokens` into absolute
/// (position-range, type-name) pairs, sorted by start position.
///
/// The type name is looked up in `legend.token_types`; tokens whose
/// `token_type` index is out of bounds are skipped. Color resolution is
/// deferred to paint time so theme switches take effect without a refetch.
fn decode_semantic_tokens(
    tokens: &SemanticTokens,
    legend: &SemanticTokensLegend,
    text: &Rope,
) -> Vec<(Range<usize>, SharedString)> {
    // Resolve the legend names once; tokens then share them via cheap
    // ref-counted clones instead of allocating a String per token.
    let names: Vec<SharedString> = legend
        .token_types
        .iter()
        .map(|t| SharedString::from(t.as_str().to_owned()))
        .collect();

    let mut out = Vec::with_capacity(tokens.data.len());
    let mut line: u32 = 0;
    let mut character: u32 = 0;

    for token in &tokens.data {
        if token.delta_line > 0 {
            line += token.delta_line;
            character = token.delta_start;
        } else {
            character += token.delta_start;
        }

        let Some(name) = names.get(token.token_type as usize) else {
            continue;
        };

        if line as usize >= text.lines_len() {
            break;
        }
        // Columns count UTF-16 units, as everything the server sends does.
        let line_start = text.line_start_offset(line as usize);
        let line_text = text.slice_line(line as usize);
        let units = line_text.len_utf16();
        let column = |units_in: u32| line_start + line_text.utf16_to_byte_idx((units_in as usize).min(units));
        let start = column(character);
        let end = column(character.saturating_add(token.length));
        if start < end {
            out.push((start..end, name.clone()));
        }
    }

    out.sort_by_key(|(range, _)| range.start);
    // Overlapping tokens (which the protocol rules out) would break the
    // windowing's binary search: keep the first of any overlap.
    out.dedup_by(|next, prev| next.0.start < prev.0.end);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::hsla;
    use lsp_types::{SemanticToken, SemanticTokenType, SemanticTokensLegend};

    fn legend() -> SemanticTokensLegend {
        SemanticTokensLegend {
            token_types: vec![SemanticTokenType::KEYWORD, SemanticTokenType::COMMENT],
            token_modifiers: vec![],
        }
    }

    struct TestTheme;

    impl HighlightStyleResolver for TestTheme {
        fn style(&self, name: &str) -> Option<HighlightStyle> {
            (name == "keyword" || name == "comment").then_some(HighlightStyle {
                color: Some(hsla(0.5, 0.5, 0.5, 1.)),
                ..Default::default()
            })
        }
    }

    #[test]
    fn test_decode_semantic_tokens_delta() {
        // Two tokens: "keyword" at (0,0..4) and "comment" at (1,2..7).
        let tokens = SemanticTokens {
            result_id: None,
            data: vec![
                SemanticToken {
                    delta_line: 0,
                    delta_start: 0,
                    length: 4,
                    token_type: 0,
                    token_modifiers_bitset: 0,
                },
                SemanticToken {
                    delta_line: 1,
                    delta_start: 2,
                    length: 5,
                    token_type: 1,
                    token_modifiers_bitset: 0,
                },
            ],
        };

        let text = Rope::from("fn main\n  // note\n");
        let decoded = decode_semantic_tokens(&tokens, &legend(), &text);
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].0, 0..4);
        assert_eq!(decoded[0].1.as_ref(), "keyword");
        // Second token's line is relative to the first (0 + 1), character
        // resets because delta_line > 0: line 1 starts at byte 8.
        assert_eq!(decoded[1].0, 10..15);
        assert_eq!(decoded[1].1.as_ref(), "comment");
    }

    #[test]
    fn test_decode_skips_out_of_legend_index() {
        let tokens = SemanticTokens {
            result_id: None,
            data: vec![SemanticToken {
                delta_line: 0,
                delta_start: 0,
                length: 3,
                token_type: 99, // out of legend bounds
                token_modifiers_bitset: 0,
            }],
        };
        assert!(decode_semantic_tokens(&tokens, &legend(), &Rope::from("abc")).is_empty());
    }

    #[test]
    fn test_for_range_resolves_and_windows() {
        let text = Rope::from("SELECT * FROM users\n-- a comment line\n");
        let theme = TestTheme;

        let mut lsp = Lsp::default();
        // "SELECT" (line 0, 0..6) as keyword; comment on line 1.
        lsp.semantic_tokens = vec![
            (0..6, SharedString::from("keyword")),
            (20..37, SharedString::from("comment")),
        ];

        // Visible range covering only line 0 (bytes 0..19).
        let styles = lsp.semantic_tokens_for_range(&text, &(0..19), &theme);
        assert_eq!(
            styles.len(),
            1,
            "only the line-0 token should be windowed in"
        );
        assert_eq!(styles[0].0, 0..6, "keyword token maps to bytes 0..6");
        assert!(
            styles[0].1 != HighlightStyle::default(),
            "'keyword' should resolve to a non-default style on default-dark"
        );
    }

    #[test]
    fn test_for_range_binary_search_window() {
        // 100 lines of "foo bar\n" (8 bytes each), one keyword token per line
        // covering "foo" (cols 0..3).
        let text = Rope::from("foo bar\n".repeat(100).as_str());
        let theme = TestTheme;

        let mut lsp = Lsp::default();
        lsp.semantic_tokens = (0..100usize)
            .map(|line| (line * 8..line * 8 + 3, SharedString::from("keyword")))
            .collect();

        // Only line 50 visible ("foo" at bytes 400..403). The binary-search
        // window must return exactly that one token out of 100.
        let line_bytes = "foo bar\n".len();
        let start = 50 * line_bytes;
        let styles = lsp.semantic_tokens_for_range(&text, &(start..start + 3), &theme);
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].0, start..start + 3);

        // Empty viewport before all tokens windows nothing in.
        assert!(
            lsp.semantic_tokens_for_range(&text, &(0..0), &theme)
                .is_empty()
        );
    }

    #[test]
    fn test_tokens_follow_edits() {
        // Apply an edit to the text and the tokens, as the editor does.
        fn edit(lsp: &mut Lsp, text: &mut Rope, range: Range<usize>, new: &str) {
            text.remove(range.clone());
            text.insert(range.start, new);
            lsp.adjust_semantic_tokens_for_edit(&range, new.len(), text);
        }
        fn shown(lsp: &Lsp, text: &Rope) -> Vec<String> {
            lsp.semantic_tokens.iter().map(|t| text.slice(t.0.clone()).to_string()).collect()
        }
        let mut text = Rope::from("let total = count;\n");
        let mut lsp = Lsp::default();
        lsp.semantic_tokens = vec![
            (0..3, SharedString::from("keyword")),
            (4..9, SharedString::from("variable")),
            (12..17, SharedString::from("variable")),
        ];
        // Letters typed at a name's end join it; so do letters typed inside.
        edit(&mut lsp, &mut text, 17..17, "s");
        edit(&mut lsp, &mut text, 6..6, "T");
        assert_eq!(shown(&lsp, &text), ["let", "toTtal", "counts"]);
        // A space or punctuation doesn't, and the names after it move.
        edit(&mut lsp, &mut text, 10..10, " ");
        edit(&mut lsp, &mut text, 20..20, "(");
        assert_eq!(text.to_string(), "let toTtal  = counts(;\n");
        assert_eq!(shown(&lsp, &text), ["let", "toTtal", "counts"]);
        // Letters typed right before a name join it.
        edit(&mut lsp, &mut text, 4..4, "my_");
        assert_eq!(shown(&lsp, &text), ["let", "my_toTtal", "counts"]);
        // A paste is longer than typing and joins nothing.
        let paste = "x".repeat(MAX_WORD_INSERT + 1);
        let end = text.to_string().find("counts").unwrap() + 6;
        edit(&mut lsp, &mut text, end..end, &paste);
        assert_eq!(shown(&lsp, &text), ["let", "my_toTtal", "counts"]);
        // A new line moves everything after it.
        edit(&mut lsp, &mut text, 0..0, "\n");
        assert_eq!(shown(&lsp, &text), ["let", "my_toTtal", "counts"]);
        // Deleting a name's text drops it.
        let start = text.to_string().find("my_toTtal").unwrap();
        edit(&mut lsp, &mut text, start..start + 9, "");
        assert_eq!(shown(&lsp, &text), ["let", "counts"]);
    }

    #[gpui::test]
    fn test_composing_text_keeps_the_colors(cx: &mut gpui::TestAppContext) {
        use gpui::{AppContext as _, EntityInputHandler as _, px, size};
        cx.update(crate::init);
        let mut editor = None;
        let window = cx.open_window(size(px(400.), px(100.)), |window, cx| {
            editor = Some(cx.new(|cx| crate::input::EditorState::new(window, cx).default_value(" let total = 1;")));
            gpui::EmptyView
        });
        let editor = editor.unwrap();
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |state, cx| {
                    // Out of order, overlapping and past the end: sorted,
                    // and the overlap and the one past the end dropped.
                    state.carry_semantic_tokens(
                        vec![
                            (5..10, "variable".into()),
                            (1..4, "keyword".into()),
                            (3..5, "overlap".into()),
                            (100..200, "past the end".into()),
                        ],
                        cx,
                    );
                    assert_eq!(state.semantic_token_count(), 2);
                    // An input method composing 你 at the start, step by step
                    // (a space away from the first name: typed against a name,
                    // it would join it, as letters do).
                    state.set_cursor_to(0);
                    state.replace_and_mark_text_in_range(None, "n", None, window, cx);
                    assert_eq!(state.semantic_token_count(), 2);
                    state.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                    state.replace_and_mark_text_in_range(None, "你", None, window, cx);
                    state.unmark_text(window, cx);
                    let text = state.value().to_string();
                    assert_eq!(text, "你 let total = 1;");
                    let shown: Vec<String> = state
                        .semantic_tokens()
                        .iter()
                        .map(|(range, _)| text[range.clone()].to_string())
                        .collect();
                    assert_eq!(shown, ["let", "total"]);
                });
            })
            .unwrap();
    }

    #[test]
    fn test_typing_between_two_names_grows_only_the_first() {
        let mut text = Rope::from("ab");
        let mut lsp = Lsp::default();
        lsp.semantic_tokens = vec![(0..1, SharedString::from("a")), (1..2, SharedString::from("b"))];
        text.insert(1, "x");
        lsp.adjust_semantic_tokens_for_edit(&(1..1), 1, &text);
        let ranges: Vec<_> = lsp.semantic_tokens.iter().map(|t| t.0.clone()).collect();
        assert_eq!(ranges, vec![0..2, 2..3]);
    }

    #[test]
    fn test_replacing_the_tokens_of_a_part() {
        let token = |range: Range<usize>, name: &str| (range, SharedString::from(name.to_string()));
        let mut lsp = Lsp::default();
        lsp.semantic_tokens = vec![token(0..4, "a"), token(8..14, "b"), token(15..18, "c"), token(20..24, "d")];
        // Lines 10..20: the token before is cut where the part begins, the
        // one after stays, and what the server says beyond the part is left out.
        assert!(lsp.set_semantic_tokens_in(&(10..20), vec![token(5..7, "x"), token(12..13, "y"), token(18..22, "z"), token(21..23, "w")]));
        assert_eq!(lsp.semantic_tokens, [token(0..4, "a"), token(8..10, "b"), token(12..13, "y"), token(18..20, "z"), token(20..24, "d")]);
        assert!(!lsp.set_semantic_tokens_in(&(10..20), vec![token(12..13, "y"), token(18..20, "z")]), "nothing changed");
    }

    #[test]
    fn test_columns_count_utf16_units() {
        let token = |delta_start, length| SemanticToken { delta_line: 0, delta_start, length, token_type: 0, token_modifiers_bitset: 0 };
        // 🚀 is two UTF-16 units and four bytes.
        let tokens = SemanticTokens { result_id: None, data: vec![token(3, 3), token(4, 90)] };
        let decoded = decode_semantic_tokens(&tokens, &legend(), &Rope::from("🚀 let x\n"));
        assert_eq!(decoded[0].0, 5..8);
        assert_eq!(decoded[1].0, 9..10);
    }

    struct TestEditor(gpui::Entity<crate::input::EditorState>);

    impl gpui::Render for TestEditor {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement as _, Styled as _};
            gpui::div().size_full().child(crate::input::Editor::new(&self.0))
        }
    }

    /// Answers with one token per line asked about, and notes what was asked.
    struct TestServer(std::rc::Rc<std::cell::RefCell<Vec<Range<usize>>>>);

    impl DocumentRangeSemanticTokensProvider for TestServer {
        fn legend(&self) -> SemanticTokensLegend {
            legend()
        }

        fn semantic_tokens(&self, text: &Rope, range: Range<usize>, _: &mut Window, _: &mut App) -> Task<Result<SemanticTokens>> {
            let rows = text.offset_to_point(range.start).row..text.offset_to_point(range.end).row;
            self.0.borrow_mut().push(rows.clone());
            let data = rows
                .clone()
                .map(|row| SemanticToken {
                    delta_line: if row == rows.start { row as u32 } else { 1 },
                    delta_start: 0,
                    length: 4,
                    token_type: 0,
                    token_modifiers_bitset: 0,
                })
                .collect();
            Task::ready(Ok(SemanticTokens { result_id: None, data }))
        }
    }

    #[gpui::test]
    fn test_a_long_file_is_colored_where_it_is_looked_at(cx: &mut gpui::TestAppContext) {
        use gpui::{AppContext as _, px, size};
        cx.update(crate::init);
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let text = "line 6789\n".repeat(9000);
        let mut editor = None;
        let window = cx.open_window(size(px(400.), px(400.)), |window, cx| {
            let state = cx.new(|cx| crate::input::EditorState::new(window, cx).default_value(text));
            editor = Some(state.clone());
            TestEditor(state)
        });
        let editor = editor.unwrap();
        let settle = |cx: &mut gpui::TestAppContext| {
            for _ in 0..4 {
                cx.executor().advance_clock(Duration::from_millis(150));
                cx.run_until_parked();
            }
        };
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |state, cx| {
                    state.lsp_mut().semantic_tokens_provider = Some(std::rc::Rc::new(TestServer(asked.clone())));
                    state.refresh_lsp_decorations(window, cx);
                })
            })
            .unwrap();
        settle(cx);
        let first = asked.take();
        assert!(!first.is_empty() && first[0].start == 0 && first.iter().all(|r| r.end < 400), "{first:?}");
        let shown = |cx: &mut gpui::TestAppContext| {
            editor.read_with(cx, |state, _| {
                let rows = state.visible_row_range().unwrap();
                let bytes = rows.start * 10..rows.end.min(9000) * 10;
                (rows, state.semantic_tokens().iter().filter(|(r, _)| bytes.contains(&r.start)).count())
            })
        };
        let (rows, colored) = shown(cx);
        assert_eq!(colored, rows.len(), "every line on screen has its color");

        // A jump: the new place is colored, without a wait and without the rest.
        window
            .update(cx, |_, _, cx| editor.update(cx, |state, cx| state.set_scroll_y_f64(-100_000., cx)))
            .unwrap();
        cx.run_until_parked();
        let (rows, colored) = shown(cx);
        assert!(rows.start > 2000, "{rows:?}");
        assert_eq!(colored, rows.len());
        let jump = asked.take();
        assert!(jump[0].start <= rows.start && jump[0].end >= rows.end.min(9000), "{jump:?} {rows:?}");
        assert!(jump.iter().map(|r| r.len()).sum::<usize>() < 600, "{jump:?}");

        // Drawing again asks nothing.
        window.update(cx, |_, window, _| window.refresh()).unwrap();
        settle(cx);
        assert_eq!(asked.take(), Vec::<Range<usize>>::new());

        // An edit asks again for what is on screen, and keeps the rest.
        let count = editor.read_with(cx, |state, _| state.semantic_token_count());
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |state, cx| {
                    use gpui::EntityInputHandler as _;
                    state.set_selected_range(rows.start * 10 + 9..rows.start * 10 + 9, cx);
                    state.replace_text_in_range(None, "x", window, cx);
                })
            })
            .unwrap();
        settle(cx);
        let again = asked.take();
        assert!(!again.is_empty() && again.iter().map(|r| r.len()).sum::<usize>() < 300, "{again:?}");
        assert_eq!(editor.read_with(cx, |state, _| state.semantic_token_count()), count);
    }

    /// Like a server that is loading: refuses as many times as it says.
    struct BusyServer(TestServer, std::cell::Cell<usize>);

    impl DocumentRangeSemanticTokensProvider for BusyServer {
        fn legend(&self) -> SemanticTokensLegend {
            legend()
        }

        fn semantic_tokens(&self, text: &Rope, range: Range<usize>, window: &mut Window, cx: &mut App) -> Task<Result<SemanticTokens>> {
            let answer = self.0.semantic_tokens(text, range, window, cx);
            if self.1.get() == 0 {
                return answer;
            }
            self.1.set(self.1.get() - 1);
            Task::ready(Err(anyhow::anyhow!("content modified")))
        }
    }

    #[gpui::test]
    fn test_a_busy_server_is_asked_again_but_not_forever(cx: &mut gpui::TestAppContext) {
        use gpui::{AppContext as _, px, size};
        cx.update(crate::init);
        for (refusals, colored, most) in [(3, true, 6), (usize::MAX, false, 9)] {
            let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let mut editor = None;
            let window = cx.open_window(size(px(400.), px(400.)), |window, cx| {
                let state = cx.new(|cx| crate::input::EditorState::new(window, cx).default_value("line 6789\n".repeat(9000)));
                editor = Some(state.clone());
                TestEditor(state)
            });
            let editor = editor.unwrap();
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |state, cx| {
                        let server = BusyServer(TestServer(asked.clone()), std::cell::Cell::new(refusals));
                        state.lsp_mut().semantic_tokens_provider = Some(std::rc::Rc::new(server));
                        state.refresh_lsp_decorations(window, cx);
                    })
                })
                .unwrap();
            for _ in 0..100 {
                cx.executor().advance_clock(Duration::from_millis(100));
                cx.run_until_parked();
            }
            assert_eq!(editor.read_with(cx, |state, _| state.semantic_token_count() > 0), colored);
            let asked = asked.take();
            assert!(asked.len() > 3 && asked.len() <= most, "{asked:?}");
        }
    }

    #[test]
    fn test_only_word_characters_join() {
        assert!(is_word("abc_1é"));
        assert!(!is_word("a b"));
        assert!(!is_word("("));
        assert!(!is_word(""));
    }
}
