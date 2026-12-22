//! Auto Rename Tag and Auto Close Tag for HTML, XML, JSX/TSX, Vue, Svelte…
//!
//! Everything here is a pure function over text, so the editor glue only has
//! to feed in "text before", "text after" and the cursor.

use std::ops::Range;

/// Languages (or extensions) whose files contain markup tags.
pub fn is_markup(lang: &str, ext: &str) -> bool {
    matches!(lang, "html" | "xml" | "svg" | "svelte" | "vue" | "astro" | "php" | "ejs" | "erb" | "markdown")
        || matches!(ext, "jsx" | "tsx" | "xhtml" | "xaml" | "plist" | "htm" | "vue" | "svelte")
}

/// Typing `</` completes the closing tag only in document-style markup, not
/// in JSX, where people expect to type it themselves.
pub fn completes_closing_slash(lang: &str, ext: &str) -> bool {
    is_markup(lang, ext) && !matches!(ext, "jsx" | "tsx") && lang != "markdown"
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track",
    "wbr", "!doctype",
];

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.' | b'$') || b >= 0x80
}

pub fn is_name(s: &str) -> bool {
    s.bytes().all(is_name_byte)
}

#[derive(Clone, Debug, PartialEq)]
struct Token {
    name: Range<usize>,
    closing: bool,
    self_closing: bool,
}

/// Find the end of the tag that starts at `lt` (`<`), skipping quoted
/// attribute values and `{…}` expressions. Returns the index of `>`.
fn tag_end(bytes: &[u8], lt: usize) -> Option<usize> {
    let mut i = lt + 1;
    let mut quote: Option<u8> = None;
    let mut braces = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None => match b {
                b'"' | b'\'' | b'`' => quote = Some(b),
                b'{' => braces += 1,
                b'}' => braces = braces.saturating_sub(1),
                b'>' if braces == 0 => return Some(i),
                b'<' if braces == 0 => return None,
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// All tags in `text`, skipping comments.
fn tokenize(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            i = text[i + 4..].find("-->").map(|p| i + 4 + p + 3).unwrap_or(bytes.len());
            continue;
        }
        let closing = bytes.get(i + 1) == Some(&b'/');
        let start = i + 1 + closing as usize;
        let len = bytes[start..].iter().take_while(|b| is_name_byte(**b)).count();
        // `a < b`, `<=`, `<<`: not a tag. Names start with a letter.
        if len == 0 || !bytes[start].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let name = start..start + len;
        let end = tag_end(bytes, i);
        let self_closing = end.is_some_and(|e| e > 0 && bytes[e - 1] == b'/')
            || (!closing && VOID.contains(&text[name.clone()].to_ascii_lowercase().as_str()));
        out.push(Token { name, closing, self_closing });
        i = end.map(|e| e + 1).unwrap_or(start + len);
    }
    out
}

/// The tag name at `offset` (inside it or touching either end), and whether
/// it belongs to a closing tag.
fn name_at(text: &str, offset: usize) -> Option<(Range<usize>, bool)> {
    let bytes = text.as_bytes();
    if offset > bytes.len() {
        return None;
    }
    let mut start = offset;
    while start > 0 && is_name_byte(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = offset;
    while end < bytes.len() && is_name_byte(bytes[end]) {
        end += 1;
    }
    match (start.checked_sub(1).map(|i| bytes[i]), start.checked_sub(2).map(|i| bytes[i])) {
        (Some(b'<'), _) => Some((start..end, false)),
        (Some(b'/'), Some(b'<')) => Some((start..end, true)),
        _ => None,
    }
}

/// The name range of the tag that pairs with the tag whose name is at `name`.
fn partner(text: &str, name: &Range<usize>, closing: bool) -> Option<Range<usize>> {
    if name.is_empty() {
        return None;
    }
    let tokens = tokenize(text);
    let me = tokens.iter().position(|t| t.name == *name)?;
    if tokens[me].self_closing {
        return None;
    }
    let target = &text[name.clone()];
    let same = |t: &Token| &text[t.name.clone()] == target;
    let mut depth = 0usize;
    if closing {
        for t in tokens[..me].iter().rev().filter(|t| same(t) && !t.self_closing) {
            if t.closing {
                depth += 1;
            } else if depth == 0 {
                return Some(t.name.clone());
            } else {
                depth -= 1;
            }
        }
    } else {
        for t in tokens[me + 1..].iter().filter(|t| same(t) && !t.self_closing) {
            if !t.closing {
                depth += 1;
            } else if depth == 0 {
                return Some(t.name.clone());
            } else {
                depth -= 1;
            }
        }
    }
    None
}

/// The tag pair being renamed: the side the user is typing in and its partner.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub edited: Range<usize>,
    pub partner: Range<usize>,
}

/// The single edit that turned `old` into `new`: (start, old end, new end).
/// `cursor` (in `new`) disambiguates repeated characters.
pub fn diff(old: &str, new: &str, cursor: usize) -> (usize, usize, usize) {
    let (o, n) = (old.as_bytes(), new.as_bytes());
    if n.len() > o.len() {
        let added = n.len() - o.len();
        if let Some(start) = cursor.checked_sub(added)
            && cursor <= n.len()
            && o[..start] == n[..start]
            && o[start..] == n[cursor..]
        {
            return (start, start, cursor);
        }
    } else if o.len() > n.len() {
        let removed = o.len() - n.len();
        if cursor <= n.len() && o.get(..cursor) == Some(&n[..cursor]) && o.get(cursor + removed..) == Some(&n[cursor..]) {
            return (cursor, cursor + removed, cursor);
        }
    }
    let mut start = o.iter().zip(n).take_while(|(a, b)| a == b).count();
    let max_suffix = o.len().min(n.len()) - start;
    let mut suffix = o.iter().rev().zip(n.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
    while start > 0 && !(new.is_char_boundary(start) && old.is_char_boundary(start)) {
        start -= 1;
    }
    // A shared trailing byte can be the tail of two different characters
    // (`é` and `©` both end in 0xA9); keep the ends on char boundaries.
    while suffix > 0 && !(new.is_char_boundary(n.len() - suffix) && old.is_char_boundary(o.len() - suffix)) {
        suffix -= 1;
    }
    (start, o.len() - suffix, n.len() - suffix)
}

fn shift(r: &Range<usize>, at: usize, delta: isize) -> Range<usize> {
    let s = |x: usize| if x >= at { (x as isize + delta) as usize } else { x };
    s(r.start)..s(r.end)
}

/// Auto Rename Tag. Given the text before and after one user edit, returns
/// the edit (range in `new`, replacement) that mirrors a tag-name change onto
/// the partner tag. `pair` carries the pair across keystrokes so a name can be
/// deleted completely and retyped; it is updated to coordinates in the text
/// after the returned edit is applied.
pub fn mirror(old: &str, new: &str, cursor: usize, pair: &mut Option<Pair>) -> Option<(Range<usize>, String)> {
    let (start, old_end, new_end) = diff(old, new, cursor);
    let inserted = &new[start..new_end];
    let within = |r: &Range<usize>| start >= r.start && old_end <= r.end;
    let current = match pair.take() {
        Some(p) if within(&p.edited) => Some(p),
        Some(p) if within(&p.partner) => Some(Pair { edited: p.partner, partner: p.edited }),
        _ => None,
    };
    let current = match current {
        Some(p) => p,
        None => {
            let (name, closing) = name_at(old, start)?;
            if old_end > name.end {
                return None;
            }
            Pair { partner: partner(old, &name, closing)?, edited: name }
        }
    };
    if !is_name(inserted) {
        return None;
    }
    let delta = new_end as isize - old_end as isize;
    let edited = current.edited.start..(current.edited.end as isize + delta) as usize;
    let partner_now = shift(&current.partner, old_end, delta);
    let name = new.get(edited.clone())?.to_string();
    if new.get(partner_now.clone())? == name {
        *pair = Some(Pair { edited, partner: partner_now });
        return None;
    }
    let d2 = name.len() as isize - partner_now.len() as isize;
    let edited_after = if edited.start >= partner_now.end { shift(&edited, edited.start, d2) } else { edited };
    *pair = Some(Pair { edited: edited_after, partner: partner_now.start..partner_now.start + name.len() });
    Some((partner_now, name))
}

/// Auto Close Tag. If the user just typed `>` (ending at `cursor`) to finish
/// an opening tag, returns the closing tag to insert at the cursor.
pub fn close_after_gt(text: &str, cursor: usize, jsx: bool) -> Option<String> {
    let bytes = text.as_bytes();
    if cursor == 0 || bytes.get(cursor - 1) != Some(&b'>') {
        return None;
    }
    let gt = cursor - 1;
    if gt > 0 && matches!(bytes[gt - 1], b'/' | b'-' | b'=' | b'?' | b'%') {
        return None;
    }
    // Find the `<` this `>` closes, scanning back over a bounded window.
    let floor = gt.saturating_sub(4000);
    let lt = (floor..gt).rev().find(|&i| bytes[i] == b'<' && tag_end(bytes, i) == Some(gt))?;
    // `a<b>` in code is a generic, not a tag.
    if lt > 0 && (bytes[lt - 1].is_ascii_alphanumeric() || matches!(bytes[lt - 1], b'_' | b'$' | b'.' | b')' | b']')) {
        return None;
    }
    let name_len = bytes[lt + 1..gt].iter().take_while(|b| is_name_byte(**b)).count();
    if name_len == 0 {
        // `<>` fragment in JSX.
        return (jsx && gt == lt + 1 && !text[cursor..].starts_with("</>")).then(|| "</>".to_string());
    }
    if !bytes[lt + 1].is_ascii_alphabetic() {
        return None;
    }
    let name = &text[lt + 1..lt + 1 + name_len];
    if !jsx && VOID.contains(&name.to_ascii_lowercase().as_str()) {
        return None;
    }
    let closing = format!("</{name}>");
    // Already closed right after the cursor (e.g. retyping `>`).
    if text[cursor..].starts_with(&closing) {
        return None;
    }
    // Already closed further down: the user is re-finishing an existing
    // tag, not starting a new element.
    if partner(text, &(lt + 1..lt + 1 + name_len), false).is_some() {
        return None;
    }
    Some(closing)
}

/// Typing `</` completes the innermost open tag's name: returns `name>`.
pub fn close_after_slash(text: &str, cursor: usize) -> Option<String> {
    // `get` rather than indexing: the byte before `/` may be inside a
    // multi-byte character (`café/`).
    if cursor < 2 || text.get(cursor - 2..cursor) != Some("</") {
        return None;
    }
    let before = &text[..cursor - 2];
    let after = &text[cursor..];
    let mut stack: Vec<&str> = Vec::new();
    for t in tokenize(before) {
        if t.self_closing {
            continue;
        }
        let name = &before[t.name.clone()];
        if t.closing {
            if let Some(pos) = stack.iter().rposition(|n| *n == name) {
                stack.truncate(pos);
            }
        } else {
            stack.push(name);
        }
    }
    let name = stack.pop()?;
    // The next tag after the cursor already closes this element: the user is
    // typing a duplicate, so add nothing rather than close something else.
    if let Some(next) = tokenize(after).first()
        && next.closing
        && &after[next.name.clone()] == name
    {
        return None;
    }
    // Don't duplicate a name that's already there.
    if text[cursor..].starts_with(name) {
        return None;
    }
    Some(format!("{name}>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_text_does_not_panic() {
        // `/` typed right after a multi-byte character.
        let t = "<p>café/";
        assert_eq!(close_after_slash(t, t.len()), None);
        // `é` → `©` share their last byte; the diff must stay on boundaries.
        let (old, new) = ("<p>xé</p>", "<p>x©</p>");
        let (s, oe, ne) = diff(old, new, 6);
        assert!(old.is_char_boundary(s) && old.is_char_boundary(oe) && new.is_char_boundary(ne));
        assert_eq!(mirror(old, new, 6, &mut None), None);
    }

    /// Simulate typing: apply the user's edit, then the mirrored edit.
    fn type_at(text: &str, at: usize, del: usize, ins: &str, pair: &mut Option<Pair>) -> (String, usize) {
        let mut new = text.to_string();
        new.replace_range(at..at + del, ins);
        let mut cursor = at + ins.len();
        if let Some((range, name)) = mirror(text, &new, cursor, pair) {
            if range.start < cursor {
                cursor = (cursor as isize + name.len() as isize - range.len() as isize) as usize;
            }
            new.replace_range(range, &name);
        }
        (new, cursor)
    }

    #[core::prelude::v1::test]
    fn renames_closing_tag_while_typing_in_opening() {
        let mut pair = None;
        let (t, c) = type_at("<div class=\"a\">hi</div>", 4, 0, "v", &mut pair);
        assert_eq!(t, "<divv class=\"a\">hi</divv>");
        assert_eq!(c, 5);
    }

    #[core::prelude::v1::test]
    fn renames_opening_tag_while_typing_in_closing() {
        let mut pair = None;
        let (t, c) = type_at("<p>x</p>", 7, 0, "re", &mut pair);
        assert_eq!(t, "<pre>x</pre>");
        assert_eq!(c, 11);
    }

    #[core::prelude::v1::test]
    fn delete_whole_name_then_retype() {
        let mut pair = None;
        let mut text = "<ul><li>a</li></ul>".to_string();
        // Select "li" in the opening tag and delete it, then type "div".
        let (t, c) = type_at(&text, 5, 2, "", &mut pair);
        assert_eq!(t, "<ul><>a</></ul>");
        text = t;
        let (t, c2) = type_at(&text, c, 0, "d", &mut pair);
        text = t;
        let (t, c3) = type_at(&text, c2, 0, "iv", &mut pair);
        assert_eq!(t, "<ul><div>a</div></ul>");
        assert_eq!(c3, 8);
        let _ = text;
    }

    #[core::prelude::v1::test]
    fn picks_the_right_partner_when_nested() {
        let mut pair = None;
        let src = "<div><div>in</div></div>";
        let (t, _) = type_at(src, 1, 3, "section", &mut pair);
        assert_eq!(t, "<section><div>in</div></section>");
        let mut pair = None;
        let (t, _) = type_at(src, 6, 3, "span", &mut pair);
        assert_eq!(t, "<div><span>in</span></div>");
    }

    #[core::prelude::v1::test]
    fn ignores_self_closing_void_and_non_name_edits() {
        let mut pair = None;
        assert_eq!(type_at("<br>text", 3, 0, "x", &mut pair).0, "<brx>text");
        let mut pair = None;
        assert_eq!(type_at("<Foo />", 4, 0, "o", &mut pair).0, "<Fooo />");
        let mut pair = None;
        // Typing a space after the name starts attributes; nothing to mirror.
        assert_eq!(type_at("<a></a>", 2, 0, " ", &mut pair).0, "<a ></a>");
        let mut pair = None;
        // Edits in text content leave tags alone.
        assert_eq!(type_at("<a>b</a>", 4, 0, "c", &mut pair).0, "<a>bc</a>");
    }

    #[core::prelude::v1::test]
    fn jsx_attributes_with_arrows_and_braces() {
        let mut pair = None;
        let src = "<Button onClick={() => go(a > b)}>Go</Button>";
        let (t, _) = type_at(src, 7, 0, "X", &mut pair);
        assert_eq!(t, "<ButtonX onClick={() => go(a > b)}>Go</ButtonX>");
    }

    #[core::prelude::v1::test]
    fn comments_are_skipped() {
        let mut pair = None;
        let (t, _) = type_at("<b><!-- </b> --></b>", 2, 0, "i", &mut pair);
        assert_eq!(t, "<bi><!-- </b> --></bi>");
    }

    #[core::prelude::v1::test]
    fn diff_uses_the_cursor_for_repeated_letters() {
        assert_eq!(diff("<dd>", "<ddd>", 2), (1, 1, 2));
        assert_eq!(diff("<dd>", "<ddd>", 4), (3, 3, 4));
        assert_eq!(diff("abc", "ac", 1), (1, 2, 1));
    }

    #[core::prelude::v1::test]
    fn closes_tags_on_gt() {
        assert_eq!(close_after_gt("<div class=\"x\">", 15, false).as_deref(), Some("</div>"));
        assert_eq!(close_after_gt("<br>", 4, false), None);
        assert_eq!(close_after_gt("<img src=a/>", 12, false), None);
        assert_eq!(close_after_gt("<Foo bar={a > b}>", 17, true).as_deref(), Some("</Foo>"));
        assert_eq!(close_after_gt("useState<string>", 16, true), None);
        assert_eq!(close_after_gt("x => y", 4, true), None);
        assert_eq!(close_after_gt("<>", 2, true).as_deref(), Some("</>"));
        assert_eq!(close_after_gt("<>", 2, false), None);
        assert_eq!(close_after_gt("<p></p>", 3, false), None);
        // Re-typing the `>` of a tag that is already closed further down.
        assert_eq!(close_after_gt("<div class=\"a\">\n  <p>hi</p>\n</div>", 15, false), None);
        // A new element in front of an existing pair still gets closed.
        assert_eq!(close_after_gt("<li><li>b</li>", 4, false).as_deref(), Some("</li>"));
    }

    #[core::prelude::v1::test]
    fn completes_closing_tag_on_slash() {
        assert_eq!(close_after_slash("<ul><li>a</li><li>b</", 21).as_deref(), Some("li>"));
        assert_eq!(close_after_slash("<div><br><p>x</p></", 19).as_deref(), Some("div>"));
        assert_eq!(close_after_slash("text </", 7), None);
        // Typing `</` in front of the auto-inserted closer doesn't duplicate it…
        assert_eq!(close_after_slash("<b>x</</b>", 6), None);
        // …but still closes the inner element when only the outer one is closed.
        assert_eq!(close_after_slash("<div><b>x</</div>", 11).as_deref(), Some("b>"));
    }
}
