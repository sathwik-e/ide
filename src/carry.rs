//! Moving byte ranges from a text onto a rewritten version of it.
//!
//! Formatting or reloading a file replaces its whole text. Ranges painted on
//! the old text (semantic colors) would be lost until the language server
//! answers again, and the colors would flash off and back on. This carries
//! each range over to where the same characters are in the new text:
//!
//! - the characters other than whitespace are matched from the start and
//!   from the end of the text, as far as they agree. Re-indenting,
//!   re-wrapping and re-spacing (most of what a formatter does) change only
//!   whitespace, so for a format every range is carried this way;
//! - between the two, lines the rewrite didn't touch keep their ranges, and
//!   in a block of changed lines the same matching from the block's start
//!   and end carries what it can;
//! - a range over text that really changed is dropped. The server's next
//!   answer colors it.

use std::ops::Range;

/// `ranges` (sorted by start, not overlapping) on `old`, moved onto `new`.
/// Ranges that can't be placed with certainty are left out.
///
/// First, one pass from each end matches the characters other than
/// whitespace for as long as they agree. A formatter changes only
/// whitespace, so for a format this places every range with no diff at all,
/// in time linear in the text. What's left between the two (text that
/// really changed) goes through a line diff.
pub fn carry_ranges<T: Clone>(old: &str, new: &str, ranges: &[(Range<usize>, T)]) -> Vec<(Range<usize>, T)> {
    let ranges: Vec<&(Range<usize>, T)> = ranges
        .iter()
        .filter(|(r, _)| r.start < r.end && r.end <= old.len())
        .collect();
    if ranges.is_empty() {
        return Vec::new();
    }
    if old == new {
        return ranges.into_iter().cloned().collect();
    }
    let spans: Vec<Range<usize>> = ranges.iter().map(|(r, _)| r.clone()).collect();
    let mut placed: Vec<Option<Range<usize>>> = vec![None; spans.len()];
    let (o, n) = (old.as_bytes(), new.as_bytes());

    // From the start: `head` is where each side's first difference is.
    let head = {
        let (mut i, mut j) = (0, 0);
        let mut starts: Vec<Option<usize>> = vec![None; spans.len()];
        let (mut s, mut e) = (0, 0);
        loop {
            while i < o.len() && o[i].is_ascii_whitespace() {
                i += 1;
            }
            while j < n.len() && n[j].is_ascii_whitespace() {
                j += 1;
            }
            if i == o.len() || j == n.len() || o[i] != n[j] {
                break;
            }
            while s < spans.len() && spans[s].start < i {
                s += 1;
            }
            if s < spans.len() && spans[s].start == i {
                starts[s] = Some(j);
                s += 1;
            }
            while e < spans.len() && spans[e].end - 1 < i {
                e += 1;
            }
            if e < spans.len() && spans[e].end - 1 == i {
                placed[e] = starts[e].map(|start| start..j + 1);
                e += 1;
            }
            i += 1;
            j += 1;
        }
        (i, j)
    };

    // From the end, not back past the head: `tail` is where each side's
    // matching end part starts.
    let tail = {
        let (mut i, mut j) = (o.len(), n.len());
        let mut ends: Vec<Option<usize>> = vec![None; spans.len()];
        let (mut s, mut e) = (spans.len(), spans.len());
        loop {
            while i > head.0 && o[i - 1].is_ascii_whitespace() {
                i -= 1;
            }
            while j > head.1 && n[j - 1].is_ascii_whitespace() {
                j -= 1;
            }
            if i == head.0 || j == head.1 || o[i - 1] != n[j - 1] {
                break;
            }
            let (p, q) = (i - 1, j - 1);
            while e > 0 && spans[e - 1].end - 1 > p {
                e -= 1;
            }
            if e > 0 && spans[e - 1].end - 1 == p {
                ends[e - 1] = Some(q);
                e -= 1;
            }
            while s > 0 && spans[s - 1].start > p {
                s -= 1;
            }
            if s > 0 && spans[s - 1].start == p {
                if placed[s - 1].is_none() {
                    placed[s - 1] = ends[s - 1].map(|end| q..end + 1);
                }
                s -= 1;
            }
            i -= 1;
            j -= 1;
        }
        (i, j)
    };

    // The middle, in whole lines, through a line diff.
    let old_mid = line_start(o, head.0)..line_end(o, tail.0).max(line_start(o, head.0));
    let new_mid = line_start(n, head.1)..line_end(n, tail.1).max(line_start(n, head.1));
    let pending: Vec<usize> = (0..spans.len())
        .filter(|&k| placed[k].is_none() && spans[k].start >= old_mid.start && spans[k].end <= old_mid.end)
        .collect();
    if !pending.is_empty() {
        carry_by_lines(old, new, old_mid, new_mid, &spans, &pending, &mut placed);
    }

    ranges
        .into_iter()
        .zip(placed)
        .filter_map(|((_, value), moved)| {
            let moved = moved?;
            (moved.start < moved.end && new.is_char_boundary(moved.start) && new.is_char_boundary(moved.end))
                .then(|| (moved, value.clone()))
        })
        .collect()
}

/// Start of the line `at` is on.
fn line_start(text: &[u8], at: usize) -> usize {
    text[..at].iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1)
}

/// End (past its newline) of the line the byte before `at` is on; `at` when
/// it's already a line start.
fn line_end(text: &[u8], at: usize) -> usize {
    if at == 0 || text[at - 1] == b'\n' {
        return at;
    }
    text[at..].iter().position(|&b| b == b'\n').map_or(text.len(), |p| at + p + 1)
}

/// Places `pending` spans (all inside `old_mid`) through a line diff of
/// `old_mid` against `new_mid`.
fn carry_by_lines(
    old: &str,
    new: &str,
    old_mid: Range<usize>,
    new_mid: Range<usize>,
    spans: &[Range<usize>],
    pending: &[usize],
    placed: &mut [Option<Range<usize>>],
) {
    let blocks = line_blocks(old, new, old_mid, new_mid);
    let mut b = 0;
    let mut matched: Option<(usize, Option<Matched>)> = None;
    for &k in pending {
        let range = &spans[k];
        while b < blocks.len() && blocks[b].old.end <= range.start {
            b += 1;
        }
        let Some(block) = blocks.get(b) else { break };
        // A range that runs past its block crosses a change: drop it.
        if range.end > block.old.end || range.start < block.old.start {
            continue;
        }
        placed[k] = if block.equal {
            Some(range.start - block.old.start + block.new.start..range.end - block.old.start + block.new.start)
        } else {
            if matched.as_ref().is_none_or(|(at, _)| *at != b) {
                matched = Some((b, Matched::new(old, new, block)));
            }
            matched.as_ref().and_then(|(_, m)| m.as_ref()).and_then(|m| m.map(range))
        };
    }
}

struct Block {
    equal: bool,
    old: Range<usize>,
    new: Range<usize>,
}

/// Each line's byte range in `text[span]`, with its newline.
fn lines_in(text: &str, span: Range<usize>) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut at = span.start;
    for line in text[span.clone()].split_inclusive('\n') {
        lines.push(at..at + line.len());
        at += line.len();
    }
    lines
}

/// A line diff of `old[old_span]` against `new[new_span]` as blocks of byte
/// ranges, unchanged or changed, in order and covering both spans.
///
/// Lines that occur exactly once on each side pair up; of those pairs, the
/// longest run that keeps both sides in order anchors the diff, and each
/// anchor grows over the equal lines around it (a `}` or a blank line next to
/// it). Everything between anchors is a changed block. This is the patience
/// diff without its recursion: O(n log n), so a rewrite of every other line
/// of a long file still takes milliseconds, and it never pairs lines that
/// merely look alike.
fn line_blocks(old: &str, new: &str, old_span: Range<usize>, new_span: Range<usize>) -> Vec<Block> {
    let (ol, nl) = (lines_in(old, old_span.clone()), lines_in(new, new_span.clone()));
    let mut seen: std::collections::HashMap<&str, (u32, u32, usize, usize)> = std::collections::HashMap::new();
    for (k, r) in ol.iter().enumerate() {
        let e = seen.entry(&old[r.clone()]).or_default();
        e.0 += 1;
        e.2 = k;
    }
    for (k, r) in nl.iter().enumerate() {
        if let Some(e) = seen.get_mut(&new[r.clone()]) {
            e.1 += 1;
            e.3 = k;
        }
    }
    let mut pairs: Vec<(usize, usize)> =
        seen.values().filter(|e| e.0 == 1 && e.1 == 1).map(|e| (e.2, e.3)).collect();
    pairs.sort_unstable();
    let anchors = longest_increasing(&pairs);

    let old_at = |k: usize| ol.get(k).map_or(old_span.end, |r| r.start);
    let new_at = |k: usize| nl.get(k).map_or(new_span.end, |r| r.start);
    let same = |x: usize, y: usize| old[ol[x].clone()] == new[nl[y].clone()];
    let mut blocks = Vec::new();
    let mut push = |equal: bool, o: Range<usize>, n: Range<usize>| {
        if o.start < o.end || n.start < n.end {
            blocks.push(Block { equal, old: old_at(o.start)..old_at(o.end), new: new_at(n.start)..new_at(n.end) });
        }
    };
    let (mut x0, mut y0) = (0, 0);
    let mut anchors = anchors.into_iter().peekable();
    loop {
        // The next equal run: grown from an anchor, or from the end.
        let run = match anchors.next() {
            Some((a, b)) if a < x0 || b < y0 => continue,
            Some((a, b)) => {
                let (mut x, mut y) = (a, b);
                while x > x0 && y > y0 && same(x - 1, y - 1) {
                    x -= 1;
                    y -= 1;
                }
                let (mut x2, mut y2) = (a + 1, b + 1);
                while x2 < ol.len() && y2 < nl.len() && same(x2, y2) {
                    x2 += 1;
                    y2 += 1;
                }
                Some((x..x2, y..y2))
            }
            None => {
                // Equal lines at the very end, before which nothing anchored.
                let (mut x, mut y) = (ol.len(), nl.len());
                while x > x0 && y > y0 && same(x - 1, y - 1) {
                    x -= 1;
                    y -= 1;
                }
                push(false, x0..x, y0..y);
                push(true, x..ol.len(), y..nl.len());
                None
            }
        };
        let Some((xs, ys)) = run else { break };
        push(false, x0..xs.start, y0..ys.start);
        push(true, xs.clone(), ys.clone());
        (x0, y0) = (xs.end, ys.end);
    }
    blocks
}

/// The longest subsequence of `pairs` (sorted by their first value) whose
/// second values increase too.
fn longest_increasing(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    // tails[len] is the index of the pair ending the best run of len + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; pairs.len()];
    for (k, &(_, b)) in pairs.iter().enumerate() {
        let at = tails.partition_point(|&t| pairs[t].1 < b);
        prev[k] = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(k);
        } else {
            tails[at] = k;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(k) = at {
        out.push(pairs[k]);
        at = prev[k];
    }
    out.reverse();
    out
}

/// A changed block's characters other than whitespace: their byte offsets
/// on both sides, and how many agree from the block's start (`head`) and
/// from its end (`tail`).
struct Matched {
    old: Vec<usize>,
    new: Vec<usize>,
    head: usize,
    tail: usize,
}

impl Matched {
    fn new(old: &str, new: &str, block: &Block) -> Option<Self> {
        let solid = |text: &str, span: &Range<usize>| -> Vec<usize> {
            text.as_bytes()[span.clone()]
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.is_ascii_whitespace())
                .map(|(i, _)| span.start + i)
                .collect()
        };
        let (o, n) = (solid(old, &block.old), solid(new, &block.new));
        let same = |a: &usize, b: &usize| old.as_bytes()[*a] == new.as_bytes()[*b];
        let head = o.iter().zip(&n).take_while(|(a, b)| same(a, b)).count();
        let room = o.len().min(n.len()) - head;
        let tail = o.iter().rev().zip(n.iter().rev()).take(room).take_while(|(a, b)| same(a, b)).count();
        (head + tail > 0).then_some(Self { old: o, new: n, head, tail })
    }

    /// The range over the same characters in the new text. Both ends must
    /// be on a character other than whitespace (the range's first and last
    /// bytes), and both in the part that agrees from the start or both in
    /// the part that agrees from the end.
    fn map(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let first = self.old.binary_search(&range.start).ok()?;
        let last = self.old.binary_search(&(range.end - 1)).ok()?;
        let place = |k: usize| -> Option<(bool, usize)> {
            if k < self.head {
                Some((true, self.new[k]))
            } else if k >= self.old.len() - self.tail {
                Some((false, self.new[k + self.new.len() - self.old.len()]))
            } else {
                None
            }
        };
        let (from_start, start) = place(first)?;
        let (same_side, end) = place(last)?;
        (from_start == same_side).then_some(start..end + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each carried range covers in `new`.
    fn carried<'a>(old: &str, new: &'a str, words: &[&str]) -> Vec<&'a str> {
        let mut ranges = Vec::new();
        let mut from = 0;
        for w in words {
            let at = old[from..].find(w).unwrap() + from;
            ranges.push((at..at + w.len(), ()));
            from = at + w.len();
        }
        carry_ranges(old, new, &ranges).into_iter().map(|(r, _)| &new[r]).collect()
    }

    #[test]
    fn unchanged_lines_keep_their_ranges_moved() {
        let old = "fn a() {}\nlet x = 1;\nlet y = 2;\n";
        let new = "use std::io;\n\nfn a() {}\nlet x = 1;\nlet y = 2;\n";
        assert_eq!(carried(old, new, &["a", "x", "y"]), ["a", "x", "y"]);
    }

    #[test]
    fn reformatted_lines_keep_their_ranges() {
        let old = "fn main(){\nlet total=count+1;\n    call(a,b);\n}\n";
        let new = "fn main() {\n    let total = count + 1;\n    call(\n        a,\n        b,\n    );\n}\n";
        // Re-spaced, re-indented and re-wrapped: carried. The comma the
        // call gained is the one real change, and nothing colored is on it.
        let got = carried(old, new, &["main", "let", "total", "count", "call", "a", "b"]);
        assert_eq!(got, ["main", "let", "total", "count", "call", "a", "b"]);
        let old = "fn main(){\nlet total=count+1;\n    call(a,b);\n}\n";
        let new = "fn main() {\n    let total = count + 1;\n    call(a, b);\n}\n";
        let got = carried(old, new, &["main", "let", "total", "count", "call", "a", "b"]);
        assert_eq!(got, ["main", "let", "total", "count", "call", "a", "b"]);
    }

    #[test]
    fn a_change_in_the_middle_of_a_block_keeps_both_sides() {
        let old = "let a=1;\nlet b=old_name(2);\nlet c=3;\n";
        let new = "let a = 1;\nlet b = new_name(2);\nlet c = 3;\n";
        let got = carried(old, new, &["a", "b", "old_name", "c"]);
        assert_eq!(got, ["a", "b", "c"]);
    }

    #[test]
    fn changed_lines_drop_their_ranges() {
        let old = "let a = 1;\nlet b = 2;\nlet c = 3;\n";
        let new = "let a = 1;\nlet renamed = 2;\nlet c = 3;\n";
        assert_eq!(carried(old, new, &["a", "b", "c"]), ["a", "c"]);
    }

    #[test]
    fn multibyte_text_stays_on_character_boundaries() {
        let old = "let é = \"ñ\";\nlet z = 1;\n";
        let new = "let é  =  \"ñ\";\n\nlet z = 1;\n";
        assert_eq!(carried(old, new, &["é", "\"ñ\"", "z"]), ["é", "\"ñ\"", "z"]);
    }

    #[test]
    fn repeated_lines_and_lines_added_at_the_end() {
        // Only `}` and blank lines repeat: they pair up next to the unique
        // lines around them.
        let old = "fn a() {\n}\n\nfn b() {\n}\n";
        let new = "fn a() {\n}\n\nfn b() {\n}\n\nfn c() {\n}\n";
        assert_eq!(carried(old, new, &["a", "}", "b", "}"]), ["a", "}", "b", "}"]);
        // Nothing unique on either side: nothing anchors, and the matching
        // from both ends still carries the unchanged start and end.
        let old = "}\n}\n}\n";
        let new = "}\n}\n}\n}\n";
        assert_eq!(carried(old, new, &["}", "}", "}"]).len(), 3);
    }

    #[test]
    fn lines_removed_and_moved() {
        let old = "use a;\nuse b;\nfn one() {}\nfn two() {}\n";
        let new = "use b;\nfn two() {}\nfn one() {}\n";
        // `one` and `two` swapped: one of them keeps its color (whichever
        // the diff keeps in order), never both on the wrong text.
        let got = carried(old, new, &["a", "b", "one", "two"]);
        assert!(got.contains(&"b"));
        assert!(!got.contains(&"a"));
        assert!(got.len() == 2 || got.len() == 3, "{got:?}");
    }

    #[test]
    fn same_text_and_no_ranges() {
        let text = "a b c\n";
        assert_eq!(carried(text, text, &["b"]), ["b"]);
        assert!(carry_ranges::<()>("a", "b", &[]).is_empty());
    }

    #[test]
    fn a_range_across_a_change_is_dropped() {
        // A block comment whose first line stays and second changes.
        let old = "/* one\n   two */\nfn f() {}\n";
        let new = "/* one\n   three */\nfn f() {}\n";
        let ranges = vec![(0..16, "comment"), (20..21, "function")];
        let got: Vec<_> = carry_ranges(old, new, &ranges).into_iter().map(|(r, v)| (&new[r], v)).collect();
        assert_eq!(got, [("f", "function")]);
    }
}


#[cfg(test)]
mod large_tests {
    /// A 12,000-line file, every name in it colored, through a reformat of
    /// every line, a rewrite of every other line, and single edits.
    #[test]
    fn a_long_file() {
        let mut old = String::new();
        for i in 0..12000 {
            old.push_str(&format!("fn f{i}(a: u32)->u32{{ let total=a+{i}; total }}\n"));
        }
        let mut names = Vec::new();
        let b = old.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i].is_ascii_alphabetic() {
                let s = i;
                while i < b.len() && b[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                names.push((s..i, ()));
            } else {
                i += 1;
            }
        }
        assert_eq!(names.len(), 108000);
        let reformatted: String = old.lines().map(|l| format!("    {}\n", l.replace("->", " -> ").replace('=', " = "))).collect();
        let half: String = old
            .lines()
            .enumerate()
            .map(|(k, l)| if k % 2 == 0 { format!("// changed {k}\n") } else { format!("{l}\n") })
            .collect();
        let renamed = old.replacen("total=a+5000", "sum=a+5000", 1);
        let reformatted_renamed = reformatted.replacen("let total = a+6000;", "let renamed = a+6000;", 1);
        for (new, want) in [(&reformatted, 108000), (&half, 54000), (&renamed, 107999), (&reformatted_renamed, 107999)] {
            let carried = super::carry_ranges(&old, new, &names);
            assert_eq!(carried.len(), want);
            // Each carried name is the same word in the new text.
            let mut from = 0;
            for (r, _) in &carried {
                assert!(r.start >= from);
                from = r.end;
                let word = &new[r.clone()];
                assert!(word.bytes().all(|c| c.is_ascii_alphanumeric()), "{word:?}");
            }
        }
    }
}
