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
    pub(crate) fn adjust_semantic_tokens_for_edit(
        &mut self,
        edited_range: &Range<usize>,
        inserted_len: usize,
    ) {
        // Tokens wholly before the edit don't move.
        let first = self
            .semantic_tokens
            .partition_point(|(range, _)| range.end < edited_range.start);
        if first == self.semantic_tokens.len() {
            return;
        }
        let mut tail = self.semantic_tokens.split_off(first);
        tail.retain_mut(|(range, _)| {
            *range = crate::input::decorations::adjust_range(range, edited_range, inserted_len);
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
                    // Positions refer to the text the request was made for.
                    let decoded = decode_semantic_tokens(&tokens, &legend, &text);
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
        let mut lsp = Lsp::default();
        lsp.semantic_tokens = vec![
            (0..3, SharedString::from("keyword")),
            (8..11, SharedString::from("keyword")),
            (16..19, SharedString::from("keyword")),
        ];
        // A new line typed at the end of the first line moves the rest.
        lsp.adjust_semantic_tokens_for_edit(&(7..7), 5);
        let ranges: Vec<_> = lsp.semantic_tokens.iter().map(|t| t.0.clone()).collect();
        assert_eq!(ranges, vec![0..3, 13..16, 21..24]);
        // Typing at a token's end leaves it alone; inside it, it grows.
        lsp.adjust_semantic_tokens_for_edit(&(3..3), 1);
        lsp.adjust_semantic_tokens_for_edit(&(15..15), 2);
        let ranges: Vec<_> = lsp.semantic_tokens.iter().map(|t| t.0.clone()).collect();
        assert_eq!(ranges, vec![0..3, 14..19, 24..27]);
        // Deleting a token's text drops it.
        lsp.adjust_semantic_tokens_for_edit(&(14..19), 0);
        let ranges: Vec<_> = lsp.semantic_tokens.iter().map(|t| t.0.clone()).collect();
        assert_eq!(ranges, vec![0..3, 19..22]);
    }
}
