//! Bracket pair colorization: every `()`, `[]` and `{}` outside comments and
//! strings gets a color by nesting depth; a bracket with no partner is flagged.

use std::ops::Range;

#[cfg(test)]
use super::lexer;
use super::lexer::{Cursor, Region};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bracket {
    /// Matched bracket at this nesting depth (0 = outermost).
    Depth(usize),
    /// Closing bracket with no opener, or an opener never closed.
    Unmatched,
}

/// Brackets in `text` with their colors. Skips comments and strings.
#[cfg(test)]
pub fn scan(text: &str, syn: &lexer::Syntax) -> Vec<(Range<usize>, Bracket)> {
    scan_in(text, &lexer::regions(text, syn))
}

/// The same, when the comments and strings are known.
pub fn scan_in(text: &str, regions: &[(Range<usize>, Region)]) -> Vec<(Range<usize>, Bracket)> {
    let mut cursor = Cursor::new(regions);
    let mut out: Vec<(Range<usize>, Bracket)> = Vec::new();
    // (byte offset, the closer it expects, index into `out`)
    let mut stack: Vec<(u8, usize)> = Vec::new();
    for (i, b) in text.bytes().enumerate() {
        let closer = match b {
            b'(' => b')',
            b'[' => b']',
            b'{' => b'}',
            b')' | b']' | b'}' => 0,
            _ => continue,
        };
        if cursor.at(i).is_some() {
            continue;
        }
        if closer != 0 {
            out.push((i..i + 1, Bracket::Depth(stack.len())));
            stack.push((closer, out.len() - 1));
        } else if let Some(pos) = stack.iter().rposition(|(c, _)| *c == b) {
            // Openers skipped over by this closer were never closed.
            for (_, ix) in stack.drain(pos + 1..) {
                out[ix].1 = Bracket::Unmatched;
            }
            let (_, _) = stack.pop().expect("found above");
            out.push((i..i + 1, Bracket::Depth(stack.len())));
        } else {
            out.push((i..i + 1, Bracket::Unmatched));
        }
    }
    for (_, ix) in stack {
        out[ix].1 = Bracket::Unmatched;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depths(text: &str, lang: &str) -> String {
        let syn = lexer::syntax_for(lang);
        scan(text, &syn)
            .into_iter()
            .map(|(r, k)| match k {
                Bracket::Depth(d) => format!("{}{}", &text[r], d),
                Bracket::Unmatched => format!("{}!", &text[r]),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[core::prelude::v1::test]
    fn nests_and_skips_strings_and_comments() {
        assert_eq!(
            depths("f(a[1], { b: \"(\" }) // )", "javascript"),
            "(0 [1 ]1 {1 }1 )0"
        );
    }

    #[core::prelude::v1::test]
    fn flags_unmatched_brackets() {
        assert_eq!(depths("(]", "rust"), "(! ]!");
        assert_eq!(depths("{ ( }", "rust"), "{0 (! }0");
        assert_eq!(depths(")", "rust"), ")!");
    }
}
