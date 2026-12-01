//! Text power tools: sort/unique/reverse lines and case conversions.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOp {
    SortAsc,
    SortDesc,
    Reverse,
    Unique,
}

/// Apply a line operation to a block of whole lines (a trailing newline,
/// if present, is kept).
pub fn lines(text: &str, op: LineOp) -> String {
    let (body, tail) = match text.strip_suffix('\n') {
        Some(b) => (b, "\n"),
        None => (text, ""),
    };
    let mut v: Vec<&str> = body.split('\n').collect();
    match op {
        LineOp::SortAsc => v.sort_by(|a, b| natural_cmp(a, b)),
        LineOp::SortDesc => v.sort_by(|a, b| natural_cmp(b, a)),
        LineOp::Reverse => v.reverse(),
        LineOp::Unique => {
            let mut seen = std::collections::HashSet::new();
            v.retain(|l| seen.insert(*l));
        }
    }
    v.join("\n") + tail
}

/// Case-insensitive comparison where digit runs compare by value
/// ("file2" < "file10").
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n1 = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n1.push(c);
                    x.next();
                }
                let mut n2 = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    n2.push(d);
                    y.next();
                }
                let (t1, t2) = (n1.trim_start_matches('0'), n2.trim_start_matches('0'));
                let ord = t1.len().cmp(&t2.len()).then_with(|| t1.cmp(t2));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(c), Some(d)) => {
                let ord = c.to_lowercase().cmp(d.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                x.next();
                y.next();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Upper,
    Lower,
    Title,
    Camel,
    Pascal,
    Snake,
    Kebab,
    Constant,
}

/// Split an identifier or phrase into words: `fooBar_baz-qux HTTPServer`
/// → foo, Bar, baz, qux, HTTP, Server.
fn words(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    for i in 0..chars.len() {
        let c = chars[i];
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if !cur.is_empty() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            let boundary = ((prev.is_lowercase() || prev.is_ascii_digit()) && c.is_uppercase())
                || (prev.is_uppercase() && c.is_uppercase() && next_lower);
            if boundary {
                out.push(std::mem::take(&mut cur));
            }
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

pub fn convert(s: &str, case: Case) -> String {
    match case {
        Case::Upper => return s.to_uppercase(),
        Case::Lower => return s.to_lowercase(),
        Case::Title => {
            // Keep the original spacing; capitalize each word.
            let mut out = String::with_capacity(s.len());
            let mut start = true;
            for c in s.chars() {
                if c.is_alphanumeric() {
                    if start {
                        out.extend(c.to_uppercase());
                    } else {
                        out.extend(c.to_lowercase());
                    }
                    start = false;
                } else {
                    out.push(c);
                    start = c.is_whitespace() || c == '-' || c == '_';
                }
            }
            return out;
        }
        _ => {}
    }
    // Identifier styles work per line so a multi-line selection converts
    // each line on its own.
    s.split('\n')
        .map(|line| {
            let lead: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            let w = words(line);
            let body = match case {
                Case::Camel => w
                    .iter()
                    .enumerate()
                    .map(|(i, w)| if i == 0 { w.to_lowercase() } else { capitalize(w) })
                    .collect::<String>(),
                Case::Pascal => w.iter().map(|w| capitalize(w)).collect(),
                Case::Snake => w.iter().map(|w| w.to_lowercase()).collect::<Vec<_>>().join("_"),
                Case::Kebab => w.iter().map(|w| w.to_lowercase()).collect::<Vec<_>>().join("-"),
                Case::Constant => w.iter().map(|w| w.to_uppercase()).collect::<Vec<_>>().join("_"),
                _ => unreachable!(),
            };
            if w.is_empty() { line.to_string() } else { lead + &body }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn line_ops() {
        assert_eq!(lines("b\na10\na2\n", LineOp::SortAsc), "a2\na10\nb\n");
        assert_eq!(lines("b\na10\na2", LineOp::SortDesc), "b\na10\na2");
        assert_eq!(lines("1\n2\n3", LineOp::Reverse), "3\n2\n1");
        assert_eq!(lines("x\ny\nx\nz\ny\n", LineOp::Unique), "x\ny\nz\n");
        assert_eq!(lines("B\na\nC", LineOp::SortAsc), "a\nB\nC");
    }

    #[core::prelude::v1::test]
    fn cases() {
        let s = "parseHTTPResponse_code";
        assert_eq!(convert(s, Case::Snake), "parse_http_response_code");
        assert_eq!(convert(s, Case::Kebab), "parse-http-response-code");
        assert_eq!(convert(s, Case::Constant), "PARSE_HTTP_RESPONSE_CODE");
        assert_eq!(convert("user id value", Case::Camel), "userIdValue");
        assert_eq!(convert("user-id-value", Case::Pascal), "UserIdValue");
        assert_eq!(convert("hello big world", Case::Title), "Hello Big World");
        assert_eq!(convert("  fooBar\n  bazQux", Case::Snake), "  foo_bar\n  baz_qux");
        assert_eq!(convert("Öl straße", Case::Upper), "ÖL STRASSE");
        assert_eq!(convert("v2Api", Case::Snake), "v2_api");
    }
}
