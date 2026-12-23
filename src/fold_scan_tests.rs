//! The scan for lines that fold runs on every keystroke, so it goes straight to
//! the edited ones. It has to find exactly what looking at every node finds.

#[path = "../vendor/gpui-component/src/highlighter/fold_scan.rs"]
mod fold_scan;

use fold_scan::fold_lines;
use gpui_kit::component::{Rope, highlighter::SyntaxHighlighter};
use std::ops::Range;

/// Every node, skipping what lies outside `bytes`.
fn plain(tree: &tree_sitter::Tree, bytes: &Range<usize>) -> Vec<(usize, usize)> {
    fn collect(node: tree_sitter::Node, bytes: &Range<usize>, lines: &mut Vec<(usize, usize)>) {
        if node.end_byte() <= bytes.start || node.start_byte() >= bytes.end {
            return;
        }
        let (start, end) = (node.start_position().row, node.end_position().row);
        if end.saturating_sub(start) < 2 {
            return;
        }
        lines.push((start, end));
        for child in node.named_children(&mut node.walk()) {
            collect(child, bytes, lines);
        }
    }
    let mut lines = Vec::new();
    let root = tree.root_node();
    for child in root.named_children(&mut root.walk()) {
        collect(child, bytes, &mut lines);
    }
    lines.sort_by_key(|(start, _)| *start);
    lines.dedup_by_key(|(start, _)| *start);
    lines
}

#[core::prelude::v1::test]
fn seeking_finds_what_a_plain_scan_finds() {
    let python = "import os\n\nclass A:\n    def f(self):\n        if self:\n            return [\n                1,\n                2,\n            ]\n\n    def g(self):\n        pass\n        pass\n\n\nfor i in range(3):\n    print(i)\n    print(i)\n";
    let broken = "fn a() {\n    let x = (1,\n    2\n\nfn b( {\n\n}\n";
    for (language, text, folds) in [
        ("rust", include_str!("ext/mod.rs"), 100),
        ("rust", broken, 0),
        ("python", python, 4),
    ] {
        let mut highlighter = SyntaxHighlighter::new(language);
        highlighter.update(None, &Rope::from_str(text), None);
        let tree = highlighter.tree().unwrap_or_else(|| panic!("no {language} tree for {} bytes", text.len()));
        let whole = fold_lines(tree, 0..usize::MAX);
        assert!(whole.len() >= folds, "{language}: {} folds", whole.len());
        assert_eq!(whole, plain(tree, &(0..usize::MAX)), "{language}");
        let step = (text.len() / 3000).max(1);
        for start in (0..text.len() + 20).step_by(step) {
            for len in [0, 1, 40, 3000] {
                let range = start..start + len;
                assert_eq!(fold_lines(tree, range.clone()), plain(tree, &range), "{language} {range:?}");
            }
        }
    }
}

/// The highlighter remembers what recent lines looked like. One that was asked
/// before every edit has to say the same as one asked only at the end.
#[core::prelude::v1::test]
fn remembered_colors_follow_every_edit() {
    use gpui_kit::component::highlighter::HighlightTheme;
    use tree_sitter::{InputEdit, Point};
    let theme = HighlightTheme::default_dark();
    let mut text = include_str!("fold_scan_tests.rs").to_string();
    let (mut asked, mut quiet) = (SyntaxHighlighter::new("rust"), SyntaxHighlighter::new("rust"));
    for h in [&mut asked, &mut quiet] {
        h.update(None, &Rope::from_str(&text), None);
    }
    let point = |text: &str, at: usize| Point::new(text[..at].matches('\n').count(), at - text[..at].rfind('\n').map_or(0, |i| i + 1));
    let mut seen = Vec::new();
    // With a new parse, and with the tree only moved along (large files).
    for (step, (old, new)) in [("fn plain", "/* fn plain"), ("let mut lines", "\"let mut lines"), ("collect", "x"), ("struct", "enum"), ("use std", "use  std")].into_iter().enumerate() {
        for range in [0..400, 300..900, 0..text.len(), 300..900] {
            asked.styles(&range, theme.as_ref());
        }
        let at = text.find(old).unwrap_or(10);
        let old = if text[at..].starts_with(old) { old } else { "" };
        let mut after = text.clone();
        after.replace_range(at..at + old.len(), new);
        let edit = InputEdit {
            start_byte: at,
            old_end_byte: at + old.len(),
            new_end_byte: at + new.len(),
            start_position: point(&text, at),
            old_end_position: point(&text, at + old.len()),
            new_end_position: point(&after, at + new.len()),
        };
        let rope = Rope::from_str(&after);
        for h in [&mut asked, &mut quiet] {
            if step % 2 == 0 {
                h.update(Some(edit), &rope, None);
            } else {
                h.edit_tree(Some(edit), &rope);
            }
        }
        text = after;
        assert_eq!(asked.styles(&(300..900), theme.as_ref()), quiet.styles(&(300..900), theme.as_ref()), "after edit {step}");
        let whole = asked.styles(&(0..text.len()), theme.as_ref());
        assert_eq!(whole, quiet.styles(&(0..text.len()), theme.as_ref()), "after edit {step}");
        seen.push(whole);
        // The next edit must not find the quiet one's answers from here.
        quiet = SyntaxHighlighter::new("rust");
        quiet.update(None, &rope, None);
        asked.edit_tree(None, &rope);
        asked.update(None, &Rope::from_str("\n"), None);
        asked.update(None, &rope, None);
    }
    seen.dedup();
    assert!(seen.len() > 2, "the edits do change colors");
}
