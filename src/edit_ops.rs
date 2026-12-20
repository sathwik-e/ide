//! Text operations behind editor commands (join lines, transpose, block
//! comments, brackets, smart selection, occurrences, indentation). Pure
//! functions on the text, so each one is tested on its own; the commands
//! apply what they return as one undoable edit.

use std::ops::Range;

/// One edit and the selection to leave afterwards.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub select: Range<usize>,
}

fn line_start(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[offset..].find('\n').map_or(text.len(), |i| offset + i)
}

/// Join the selected lines (or this line and the next) with single spaces,
/// as VS Code's Join Lines does.
pub fn join_lines(text: &str, sel: Range<usize>) -> Option<Edit> {
    let start = line_start(text, sel.start);
    let mut end = line_end(text, sel.end);
    let first_end = line_end(text, sel.start);
    if end == first_end {
        // One line: take in the next one.
        if end >= text.len() {
            return None;
        }
        end = line_end(text, end + 1);
    }
    // The last line's \r stays (it ends the joined line).
    if text[..end].ends_with('\r') {
        end -= 1;
    }
    let span = &text[start..end];
    let mut out = String::new();
    let mut caret = sel.start;
    for (i, line) in span.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if i == 0 {
            out.push_str(line.trim_end());
            continue;
        }
        let rest = line.trim_start();
        if i == 1 {
            caret = start + out.len();
        }
        if !rest.is_empty() {
            if !out.is_empty() && !out.ends_with(' ') && !rest.starts_with([')', ']', '}', ',', ';', '.']) {
                out.push(' ');
            }
            out.push_str(rest);
        }
    }
    Some(Edit { range: start..end, text: out, select: caret..caret })
}

/// Swap the characters around the caret (at a line's end, the two before
/// it), moving the caret past them.
pub fn transpose(text: &str, caret: usize) -> Option<Edit> {
    let ls = line_start(text, caret);
    let le = line_end(text, caret);
    let le = if text[..le].ends_with('\r') { le - 1 } else { le };
    let line = &text[ls..le];
    let at = caret.min(le) - ls;
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let idx = chars.iter().position(|(i, _)| *i >= at).unwrap_or(chars.len());
    let (a, b) = if idx >= chars.len() {
        if chars.len() < 2 {
            return None;
        }
        (chars.len() - 2, chars.len() - 1)
    } else if idx == 0 {
        return None;
    } else {
        (idx - 1, idx)
    };
    let start = ls + chars[a].0;
    let end = ls + chars[b].0 + chars[b].1.len_utf8();
    let swapped: String = [chars[b].1, chars[a].1].iter().collect();
    Some(Edit { range: start..end, text: swapped, select: end..end })
}

/// The block-comment pair for a language, if it has one.
pub fn block_tokens(language: &str) -> Option<(&'static str, &'static str)> {
    Some(match language {
        "html" | "xml" | "markdown" | "svelte" | "astro" | "vue" | "svg" => ("<!--", "-->"),
        "lua" => ("--[[", "]]"),
        "python" | "bash" | "yaml" | "toml" | "ruby" | "sql" | "text" | "json" => return None,
        _ => ("/*", "*/"),
    })
}

/// Wrap the selection in a block comment, or unwrap it if it already is.
/// With no selection, the line's text is wrapped.
pub fn toggle_block_comment(text: &str, sel: Range<usize>, language: &str) -> Option<Edit> {
    let (open, close) = block_tokens(language)?;
    let sel = if sel.is_empty() {
        let ls = line_start(text, sel.start);
        let le = line_end(text, sel.start);
        let line = &text[ls..le];
        let lead = line.len() - line.trim_start().len();
        let trail = line.len() - line.trim_end().len();
        ls + lead..le - trail
    } else {
        sel
    };
    let inner = &text[sel.clone()];
    // Already a comment (the tokens may sit just outside the selection).
    let before = text[..sel.start].trim_end_matches([' ', '\t']);
    let after = text[sel.end..].trim_start_matches([' ', '\t']);
    if before.ends_with(open) && after.starts_with(close) {
        let start = before.len() - open.len();
        let end = text.len() - after.len() + close.len();
        let body = text[start + open.len()..end - close.len()].trim().to_string();
        let s = start;
        return Some(Edit { range: start..end, select: s..s + body.len(), text: body });
    }
    let trimmed = inner.trim();
    if trimmed.starts_with(open) && trimmed.ends_with(close) && trimmed.len() >= open.len() + close.len() {
        let body = trimmed[open.len()..trimmed.len() - close.len()].trim().to_string();
        let s = sel.start;
        return Some(Edit { range: sel.clone(), select: s..s + body.len(), text: body });
    }
    let wrapped = format!("{open} {inner} {close}");
    let s = sel.start;
    Some(Edit { range: sel, select: s..s + wrapped.len(), text: wrapped })
}

/// The bracket matching the one at (or just before) `caret`.
pub fn matching_bracket(text: &str, caret: usize) -> Option<usize> {
    const PAIRS: [(u8, u8); 3] = [(b'(', b')'), (b'[', b']'), (b'{', b'}')];
    let bytes = text.as_bytes();
    let at = |i: usize| bytes.get(i).copied();
    let pick = [Some(caret), caret.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|i| at(*i).is_some_and(|b| PAIRS.iter().any(|(o, c)| b == *o || b == *c)))?;
    let b = bytes[pick];
    if let Some((open, close)) = PAIRS.iter().find(|(o, _)| *o == b) {
        let mut depth = 0;
        for (i, c) in bytes.iter().enumerate().skip(pick) {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
    } else if let Some((open, close)) = PAIRS.iter().find(|(_, c)| *c == b) {
        let mut depth = 0;
        for i in (0..=pick).rev() {
            if bytes[i] == *close {
                depth += 1;
            } else if bytes[i] == *open {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
        }
    }
    None
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word at `offset`, if any.
pub fn word_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let offset = offset.min(text.len());
    let start = text[..offset].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(offset, |(i, _)| i);
    let end = text[offset..].char_indices().find(|(_, c)| !is_word(*c)).map_or(text.len(), |(i, _)| offset + i);
    (start < end).then_some(start..end)
}

/// The next larger selection around `sel`: the word, a string's contents,
/// the string, a bracket's contents, the brackets, the line, the file.
pub fn expand_selection(text: &str, sel: Range<usize>) -> Range<usize> {
    let mut candidates: Vec<Range<usize>> = Vec::new();
    if let Some(w) = word_at(text, sel.start) {
        candidates.push(w);
    }
    // Enclosing brackets and quotes, innermost first.
    let bytes = text.as_bytes();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut quote: Option<(u8, usize)> = None;
    let mut pairs: Vec<Range<usize>> = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        if let Some((q, s)) = quote {
            if b == q && bytes.get(i.wrapping_sub(1)) != Some(&b'\\') {
                pairs.push(s..i + 1);
                quote = None;
            } else if b == b'\n' {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some((b, i)),
            b'(' | b'[' | b'{' => stack.push((b, i)),
            b')' | b']' | b'}' => {
                let open = match b {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                if let Some(pos) = stack.iter().rposition(|(o, _)| *o == open) {
                    let (_, s) = stack[pos];
                    stack.truncate(pos);
                    pairs.push(s..i + 1);
                }
            }
            _ => {}
        }
    }
    for p in pairs.iter().filter(|p| p.start <= sel.start && sel.end <= p.end) {
        candidates.push(p.start + 1..p.end - 1);
        candidates.push(p.clone());
    }
    let ls = line_start(text, sel.start);
    let le = line_end(text, sel.end);
    let line = &text[ls..le];
    let lead = line.len() - line.trim_start().len();
    candidates.push(ls + lead..le);
    candidates.push(ls..le);
    candidates.push(0..text.len());
    candidates
        .into_iter()
        .filter(|c| c.start <= sel.start && sel.end <= c.end && c.len() > sel.len())
        .min_by_key(|c| c.len())
        .unwrap_or(sel)
}

/// Every place the selected text (or the word at the caret, as a whole
/// word) appears, in order.
pub fn all_occurrences(text: &str, sel: Range<usize>) -> Vec<Range<usize>> {
    let (needle, whole_word) = if sel.is_empty() {
        match word_at(text, sel.start) {
            Some(w) => (&text[w], true),
            None => return Vec::new(),
        }
    } else {
        (&text[sel], false)
    };
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find(needle) {
        let start = from + i;
        let end = start + needle.len();
        let bounded = !whole_word
            || (!text[..start].chars().next_back().is_some_and(is_word) && !text[end..].chars().next().is_some_and(is_word));
        if bounded {
            out.push(start..end);
        }
        from = end;
    }
    out
}

/// A caret at the end of every line the selection touches.
pub fn line_ends(text: &str, sel: Range<usize>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = line_start(text, sel.start);
    loop {
        let end = line_end(text, at);
        let end = if text[..end].ends_with('\r') { end - 1 } else { end };
        out.push(end);
        let next = line_end(text, at) + 1;
        if next > text.len() || next > sel.end.max(sel.start) || (next == sel.end && sel.end > sel.start) {
            break;
        }
        at = next;
    }
    out
}

/// Leading indentation rewritten as spaces (`to_tabs` false) or tabs.
pub fn convert_indentation(text: &str, tab_size: usize, to_tabs: bool) -> String {
    let tab_size = tab_size.max(1);
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
        let (indent, rest) = line.split_at(indent_len);
        let width: usize = indent.chars().fold(0, |w, c| if c == '\t' { (w / tab_size + 1) * tab_size } else { w + 1 });
        if to_tabs {
            out.push_str(&"\t".repeat(width / tab_size));
            out.push_str(&" ".repeat(width % tab_size));
        } else {
            out.push_str(&" ".repeat(width));
        }
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, e: &Edit) -> String {
        format!("{}{}{}", &text[..e.range.start], e.text, &text[e.range.end..])
    }

    #[test]
    fn joins_lines() {
        let t = "let a = [\n    1,\n    2\n];\nnext";
        let e = join_lines(t, 0..0).unwrap();
        assert_eq!(apply(t, &e), "let a = [ 1,\n    2\n];\nnext");
        let e = join_lines(t, 0..t.find("];").unwrap()).unwrap();
        assert_eq!(apply(t, &e), "let a = [ 1, 2];\nnext");
        assert!(join_lines("last", 0..0).is_none());
        // CRLF lines join without leaving a \r behind.
        let e = join_lines("a\r\nb\r\n", 0..0).unwrap();
        assert_eq!(apply("a\r\nb\r\n", &e), "a b\r\n");
    }

    #[test]
    fn transposes() {
        let e = transpose("abcd", 2).unwrap();
        assert_eq!((apply("abcd", &e).as_str(), e.select), ("acbd", 3..3));
        let e = transpose("ab\n", 2).unwrap();
        assert_eq!(apply("ab\n", &e), "ba\n");
        assert!(transpose("a", 0).is_none());
        let e = transpose("é😀", "é".len()).unwrap();
        assert_eq!(apply("é😀", &e), "😀é");
    }

    #[test]
    fn block_comments_toggle() {
        let t = "let x = 1;";
        let e = toggle_block_comment(t, 8..9, "rust").unwrap();
        let wrapped = apply(t, &e);
        assert_eq!(wrapped, "let x = /* 1 */;");
        // Selecting the commented text (or the inside) unwraps it.
        let e = toggle_block_comment(&wrapped, e.select.clone(), "rust").unwrap();
        assert_eq!(apply(&wrapped, &e), t);
        let w = "let x = /* 1 */;";
        let e = toggle_block_comment(w, 11..12, "rust").unwrap();
        assert_eq!(apply(w, &e), t);
        let e = toggle_block_comment("  <p>hi</p>\n", 3..3, "html").unwrap();
        assert_eq!(apply("  <p>hi</p>\n", &e), "  <!-- <p>hi</p> -->\n");
        assert!(toggle_block_comment("x = 1", 0..0, "python").is_none());
    }

    #[test]
    fn finds_matching_brackets() {
        let t = "f(a, [b, c], {d})";
        assert_eq!(matching_bracket(t, 1), Some(16));
        assert_eq!(matching_bracket(t, 17), Some(1));
        assert_eq!(matching_bracket(t, 5), Some(10));
        assert_eq!(matching_bracket(t, 3), None);
    }

    #[test]
    fn expands_selection_step_by_step() {
        let t = "call(\"hello world\", x)\nnext";
        let at = t.find("world").unwrap() + 2;
        let s1 = expand_selection(t, at..at);
        assert_eq!(&t[s1.clone()], "world");
        let s2 = expand_selection(t, s1);
        assert_eq!(&t[s2.clone()], "hello world");
        let s3 = expand_selection(t, s2);
        assert_eq!(&t[s3.clone()], "\"hello world\"");
        let s4 = expand_selection(t, s3);
        assert_eq!(&t[s4.clone()], "\"hello world\", x");
        let s5 = expand_selection(t, s4);
        assert_eq!(&t[s5.clone()], "(\"hello world\", x)");
        let s6 = expand_selection(t, s5);
        assert_eq!(&t[s6.clone()], "call(\"hello world\", x)");
        assert_eq!(expand_selection(t, s6), 0..t.len());
    }

    #[test]
    fn finds_all_occurrences() {
        let t = "foo food foo_bar foo";
        let all = all_occurrences(t, 1..1);
        assert_eq!(all, vec![0..3, 17..20], "whole words only for the word at the caret");
        let all = all_occurrences(t, 0..3);
        assert_eq!(all.len(), 4, "a selection matches anywhere");
    }

    #[test]
    fn carets_at_line_ends() {
        let t = "ab\ncde\r\nf";
        assert_eq!(line_ends(t, 0..t.len()), vec![2, 6, 9]);
        assert_eq!(line_ends(t, 4..4), vec![6]);
    }

    #[test]
    fn converts_indentation() {
        assert_eq!(convert_indentation("\tx\n\t\ty\n  z", 4, false), "    x\n        y\n  z");
        assert_eq!(convert_indentation("    x\n      y\n", 4, true), "\tx\n\t  y\n");
    }
}
