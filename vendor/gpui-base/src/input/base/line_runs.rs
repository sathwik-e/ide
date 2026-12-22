//! AccessKit text runs with byte offsets. Unchanged lines share their
//! immutable payloads across frames. CR and continuation runs keep the
//! general layout path.
use gpui::accesskit::{Node, Role};
use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Default, Debug, PartialEq)]
pub(super) struct Lines {
    offsets: Vec<u32>,
    nodes: Vec<Node>,
}

impl Lines {
    pub(super) fn build(text: &str, previous: Option<(&str, &Self)>) -> Option<Self> {
        if text.len() > u32::MAX as usize || text.as_bytes().contains(&b'\r') {
            return None;
        }
        let mut out = Self::default();
        let mut start = 0;
        for (row, line) in text.split_inclusive('\n').enumerate() {
            out.offsets.push(start as u32);
            // LF is always a grapheme boundary and resets the word-start rule.
            // Compare actual bytes, including the line break, before reuse.
            if let Some((prior, index)) = previous
                && row < index.len()
                && index.line(prior, row) == line
            {
                out.nodes.push(index.nodes[row].clone());
            } else {
                let mut lengths = [0u8; 255];
                let mut words = [0u8; 255];
                let mut word_count = 0;
                let mut space = true;
                let mut byte = 0;
                let mut count = 0;
                while byte < line.len() {
                    if count == u8::MAX {
                        return None;
                    }
                    let tail = &line[byte..];
                    let bytes = tail.as_bytes();
                    // Two adjacent ASCII scalars (excluding CRLF) always
                    // separate. Leave the scalar before a combining mark
                    // to Unicode segmentation as part of the same cluster.
                    let (n, blank) = if bytes[0].is_ascii() && bytes.get(1).is_none_or(u8::is_ascii)
                    {
                        (1, (bytes[0] as char).is_whitespace())
                    } else {
                        let cluster = tail.graphemes(true).next()?;
                        (
                            u8::try_from(cluster.len()).ok()?,
                            cluster.chars().all(char::is_whitespace),
                        )
                    };
                    if space && !blank && start + byte > 0 {
                        words[word_count] = count;
                        word_count += 1;
                    }
                    space = blank;
                    lengths[usize::from(count)] = n;
                    count += 1;
                    byte += usize::from(n);
                }
                out.push(line, &lengths[..usize::from(count)], &words[..word_count]);
            }
            start += line.len();
        }
        if text.is_empty() || text.ends_with('\n') {
            out.offsets.push(start as u32);
            out.push("", &[], &[]);
        }
        Some(out)
    }

    fn push(&mut self, text: &str, lengths: &[u8], words: &[u8]) {
        let mut node = Node::new(Role::TextRun);
        node.set_value(text);
        node.set_character_lengths(lengths);
        node.set_word_starts(words);
        self.nodes.push(node);
    }
    pub(super) fn len(&self) -> usize {
        self.nodes.len()
    }
    pub(super) fn node(&self, row: usize) -> &Node {
        &self.nodes[row]
    }
    fn line<'a>(&self, text: &'a str, row: usize) -> &'a str {
        let end = self
            .offsets
            .get(row + 1)
            .map_or(text.len(), |i| *i as usize);
        &text[self.offsets[row] as usize..end]
    }
    fn lengths(&self, row: usize) -> &[u8] {
        self.nodes[row].character_lengths()
    }
    #[cfg(test)]
    fn words(&self, row: usize) -> &[u8] {
        self.nodes[row].word_starts()
    }
    pub(super) fn position(&self, byte: usize) -> (usize, usize) {
        let row = self.offsets[..self.len()].partition_point(|p| *p as usize <= byte) - 1;
        let mut cursor = self.offsets[row] as usize;
        let count = self
            .lengths(row)
            .iter()
            .take_while(|&&n| {
                let before = cursor < byte;
                cursor += usize::from(n);
                before
            })
            .count();
        (row, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_metadata_and_all_caret_positions_match_unicode() {
        for text in [
            "",
            "abc",
            "a\n",
            "\n\n",
            "a\u{301} b\n🇮🇳🇬🇧 🏎️\n\tカフェ\n",
            "👩‍🚀 a\u{b}b\nक्षि\n",
            "a\n\u{301}\nend",
        ] {
            let index = Lines::build(text, None).unwrap();
            let mut reconstructed = String::new();
            for row in 0..index.len() {
                let s = index.line(text, row);
                assert_eq!(index.node(row).value(), Some(s));
                assert_eq!(index.node(row).role(), Role::TextRun);
                let mut words = Vec::new();
                let mut blank = true;
                let mut sizes = Vec::new();
                for (i, g) in s.graphemes(true).enumerate() {
                    let space = g.chars().all(char::is_whitespace);
                    if blank && !space && (row != 0 || i != 0) {
                        words.push(i as u8);
                    }
                    sizes.push(g.len() as u8);
                    blank = space;
                }
                assert_eq!(index.lengths(row), sizes);
                assert_eq!(index.words(row), words);
                reconstructed.push_str(s);
            }
            assert_eq!(reconstructed, text);
            for off in 0..=text.len() {
                let (row, col) = index.position(off);
                let start = index.offsets[row] as usize;
                assert_eq!(
                    row,
                    text.as_bytes()[..off]
                        .iter()
                        .filter(|&&c| c == b'\n')
                        .count()
                );
                assert_eq!(
                    col,
                    index
                        .line(text, row)
                        .grapheme_indices(true)
                        .take_while(|(n, _)| start + n < off)
                        .count()
                );
            }
        }
    }

    #[test]
    fn only_unchanged_rows_share_payloads() {
        let before = "abc\n👩‍🚀\nlast";
        let after = "xyz\n👩‍🚀\nlast";
        let a = Lines::build(before, None).unwrap();
        let b = Lines::build(after, Some((before, &a))).unwrap();
        assert_eq!(b.node(0).value(), Some("xyz\n"));
        assert_eq!(a.node(0).value(), Some("abc\n"));
        assert_eq!(b, Lines::build(after, None).unwrap());
        assert_eq!(a.node(1).value().unwrap(), b.node(1).value().unwrap());
    }

    #[test]
    fn changed_rows_never_reuse_invalid_offsets() {
        let original = "abc\n👩‍🚀\nfoo\n";
        let before = Lines::build(original, None).unwrap();
        for s in [
            "longer\n👩‍🚀\nfoo\n",
            "\nabc\n👩‍🚀\nfoo\n",
            "abc\nfoo",
            "abc\n",
            "",
            original,
        ] {
            assert_eq!(
                Lines::build(s, Some((original, &before))),
                Lines::build(s, None)
            );
        }
        assert!(Lines::build("a\r\nb", None).is_none());
        assert!(Lines::build(&"a".repeat(255), None).is_some());
        assert!(Lines::build(&"a".repeat(256), None).is_none());
        assert!(Lines::build(&format!("a{}", "\u{301}".repeat(128)), None).is_none());
    }
}
