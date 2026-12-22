use std::ops::Range;

use anyhow::Result;
use gpui::{App, Context, HighlightStyle, SharedString, Task, Window};
use instant::Duration;
use lsp_types::{Position, SemanticTokens, SemanticTokensLegend};
use ropey::Rope;

use crate::input::{EditorMode, HighlightStyleResolver, InputBaseState, Lsp, RopeExt};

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

    pub(crate) fn update_semantic_tokens(
        &mut self,
        text: &Rope,
        window: &mut Window,
        cx: &mut Context<InputBaseState<EditorMode>>,
    ) {
        let Some(provider) = self.semantic_tokens_provider.as_ref() else {
            return;
        };

        let provider = provider.clone();
        let legend = provider.legend();
        let text = text.clone();
        // Fetch the whole document; results are cached and filtered to the
        // viewport at paint time (mirrors `update_document_colors`), so a
        // scroll never needs a refetch.
        let range = 0..text.len();
        let input_state = cx.entity();

        // debounce timer 100ms
        self._semantic_tokens_task = cx.spawn_in(window, async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;

            let task_result = cx
                .update(|window, cx| provider.semantic_tokens(&text, range, window, cx))
                .ok();

            if let Some(task) = task_result {
                if let Ok(tokens) = task.await {
                    // Positions refer to the text the request was made for. A
                    // long file has 100,000 tokens, each looked up in the text:
                    // off the main thread, so no keystroke waits for it. An edit
                    // meanwhile drops this task, and with it the answer.
                    let decoded = cx
                        .background_executor()
                        .spawn(async move { decode_semantic_tokens(&tokens, &legend, &text) })
                        .await;
                    let _ = input_state.update(cx, |input_state, cx| {
                        if decoded != input_state.extras.lsp.semantic_tokens {
                            input_state.extras.lsp.semantic_tokens = decoded;
                            cx.notify();
                        }
                    });
                }
            }
        });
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

        let start = text.position_to_offset(&Position::new(line, character));
        let end = text.position_to_offset(&Position::new(line, character + token.length));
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
    fn test_only_word_characters_join() {
        assert!(is_word("abc_1é"));
        assert!(!is_word("a b"));
        assert!(!is_word("("));
        assert!(!is_word(""));
    }
}
