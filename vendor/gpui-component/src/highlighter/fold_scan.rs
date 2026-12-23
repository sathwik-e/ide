//! The lines that fold, from a syntax tree. Needs nothing but tree-sitter, so
//! QStar's own tests can check it (`src/fold_scan_tests.rs`).

use std::ops::Range;

/// The first and last lines of the nodes that fold and touch `bytes`, one per
/// first line. Goes straight to the first of them: a long file has thousands
/// of top-level items, and this runs on every keystroke.
pub fn fold_lines(tree: &tree_sitter::Tree, bytes: Range<usize>) -> Vec<(usize, usize)> {
    fn collect(cursor: &mut tree_sitter::TreeCursor, bytes: &Range<usize>, lines: &mut Vec<(usize, usize)>) {
        if cursor.goto_first_child_for_byte(bytes.start).is_none() {
            return;
        }
        loop {
            let node = cursor.node();
            if node.start_byte() >= bytes.end {
                break;
            }
            if node.is_named() && node.end_byte() > bytes.start {
                let start = node.start_position().row;
                let end = node.end_position().row;
                if end.saturating_sub(start) >= 2 {
                    lines.push((start, end));
                    collect(cursor, bytes, lines);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        cursor.goto_parent();
    }

    let mut lines = Vec::new();
    collect(&mut tree.walk(), &bytes, &mut lines);
    lines.sort_by_key(|(start, _)| *start);
    lines.dedup_by_key(|(start, _)| *start);
    lines
}
