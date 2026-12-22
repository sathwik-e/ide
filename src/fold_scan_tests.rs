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
