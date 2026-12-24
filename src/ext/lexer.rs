//! A small, fast scanner that finds comments and strings. It doesn't parse a
//! language; it knows each family's comment markers and quote rules well
//! enough to keep bracket colors and TODO highlights out of the wrong places.
//! Any mistake it makes is confined to one line for single-line strings.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Comment,
    String,
}

#[derive(Clone, Debug, Default)]
pub struct Syntax {
    pub line_comments: &'static [&'static str],
    pub block_comments: &'static [(&'static str, &'static str)],
    /// Quote characters that start a string.
    pub quotes: &'static [char],
    /// Quotes whose strings may span lines.
    pub multiline_quotes: &'static [char],
    /// `"""` / `'''` strings (Python, Swift, Kotlin, Scala…).
    pub triple_quotes: bool,
    /// `'a` lifetimes and labels (Rust) are not strings.
    pub lifetimes: bool,
    /// `r"…"`, `r#"…"#` raw strings (Rust).
    pub raw_strings: bool,
    /// `#` only starts a comment at the start of a word (shells).
    pub hash_needs_word_start: bool,
    /// Prose, markup and data with no comment syntax.
    pub prose: bool,
}

/// Comment and string rules for a language name from `icons::language_for`.
pub fn syntax_for(lang: &str) -> Syntax {
    const C_LINE: &[&str] = &["//"];
    const C_BLOCK: &[(&str, &str)] = &[("/*", "*/")];
    const HASH: &[&str] = &["#"];
    let c_like = |quotes: &'static [char], multi: &'static [char]| Syntax {
        line_comments: C_LINE,
        block_comments: C_BLOCK,
        quotes,
        multiline_quotes: multi,
        ..Default::default()
    };
    match lang {
        "rust" => Syntax {
            lifetimes: true,
            raw_strings: true,
            ..c_like(&['"', '\''], &['"'])
        },
        "javascript" | "typescript" | "tsx" | "jsx" | "mjs" | "cjs" | "svelte" | "vue" | "astro" => {
            c_like(&['"', '\'', '`'], &['`'])
        }
        "go" => c_like(&['"', '\'', '`'], &['`']),
        "c" | "cpp" | "java" | "csharp" | "proto" | "glsl" | "hlsl" | "wgsl" | "zig" | "v" | "d" => {
            c_like(&['"', '\''], &[])
        }
        "kotlin" | "swift" | "scala" | "dart" | "groovy" | "gradle" => Syntax {
            triple_quotes: true,
            ..c_like(&['"', '\''], &[])
        },
        "php" => Syntax {
            line_comments: &["//", "#"],
            ..c_like(&['"', '\''], &['"', '\''])
        },
        "css" | "scss" | "less" | "sass" | "styl" => Syntax {
            line_comments: if lang == "css" { &[] } else { C_LINE },
            ..c_like(&['"', '\''], &[])
        },
        "python" => Syntax {
            line_comments: HASH,
            quotes: &['"', '\''],
            triple_quotes: true,
            ..Default::default()
        },
        "ruby" | "perl" | "pl" | "r" | "elixir" | "nim" | "cr" | "jl" | "julia" | "coffee" => Syntax {
            line_comments: HASH,
            quotes: &['"', '\''],
            multiline_quotes: &['"', '\''],
            ..Default::default()
        },
        "bash" | "fish" | "make" | "dockerfile" | "cmake" | "ps1" | "nix" | "conf" | "ini" | "env"
        | "gitignore" => Syntax {
            line_comments: HASH,
            quotes: &['"', '\''],
            multiline_quotes: &['"', '\''],
            hash_needs_word_start: true,
            ..Default::default()
        },
        "yaml" | "toml" => Syntax {
            line_comments: HASH,
            quotes: &['"', '\''],
            hash_needs_word_start: true,
            ..Default::default()
        },
        "sql" => Syntax {
            line_comments: &["--"],
            block_comments: C_BLOCK,
            quotes: &['\'', '"'],
            multiline_quotes: &['\''],
            ..Default::default()
        },
        "lua" => Syntax {
            line_comments: &["--"],
            block_comments: &[("--[[", "]]")],
            quotes: &['"', '\''],
            ..Default::default()
        },
        "hs" | "haskell" | "elm" | "purs" => Syntax {
            line_comments: &["--"],
            block_comments: &[("{-", "-}")],
            quotes: &['"'],
            ..Default::default()
        },
        "clj" | "cljs" | "edn" | "lisp" | "el" | "scm" | "rkt" => Syntax {
            line_comments: &[";"],
            quotes: &['"'],
            multiline_quotes: &['"'],
            ..Default::default()
        },
        "erl" | "tex" | "latex" => Syntax {
            line_comments: &["%"],
            quotes: if lang == "erl" { &['"'] } else { &[] },
            ..Default::default()
        },
        "html" | "xml" | "svg" | "xhtml" | "ejs" | "erb" | "vue-html" => Syntax {
            block_comments: &[("<!--", "-->")],
            ..Default::default()
        },
        "json" => Syntax {
            line_comments: C_LINE,
            block_comments: C_BLOCK,
            quotes: &['"'],
            ..Default::default()
        },
        "markdown" | "text" | "txt" | "log" | "csv" | "tsv" | "rst" => Syntax {
            block_comments: &[("<!--", "-->")],
            prose: true,
            ..Default::default()
        },
        _ => Syntax {
            prose: true,
            ..Default::default()
        },
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// The bytes a comment or string can start with. Most of a file is none of them.
fn starts(syn: &Syntax) -> [bool; 256] {
    let mut starts = [false; 256];
    let markers = syn.block_comments.iter().map(|(open, _)| open).chain(syn.line_comments);
    for first in markers.filter_map(|marker| marker.as_bytes().first()) {
        starts[*first as usize] = true;
    }
    for quote in syn.quotes.iter().filter(|quote| quote.is_ascii()) {
        starts[*quote as usize] = true;
    }
    starts[b'r' as usize] |= syn.raw_strings;
    starts
}

/// Comment and string spans in `text`, in order and non-overlapping.
pub fn regions(text: &str, syn: &Syntax) -> Vec<(Range<usize>, Region)> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let starts = starts(syn);
    let mut out = Vec::new();
    let mut i = 0;
    'scan: while i < n {
        let b = bytes[i];
        if !starts[b as usize] {
            i += 1;
            continue;
        }
        // Block comments first: `--[[` must win over `--`.
        for (open, close) in syn.block_comments {
            if bytes[i..].starts_with(open.as_bytes()) {
                let start = i;
                let end = text[i + open.len()..]
                    .find(close)
                    .map(|p| i + open.len() + p + close.len())
                    .unwrap_or(n);
                out.push((start..end, Region::Comment));
                i = end;
                continue 'scan;
            }
        }
        for marker in syn.line_comments {
            if bytes[i..].starts_with(marker.as_bytes()) {
                if *marker == "#" && syn.hash_needs_word_start && i > 0 && !bytes[i - 1].is_ascii_whitespace() {
                    break;
                }
                let end = text[i..].find('\n').map(|p| i + p).unwrap_or(n);
                out.push((i..end, Region::Comment));
                i = end;
                continue 'scan;
            }
        }
        if syn.raw_strings && b == b'r' && (i == 0 || !is_word(bytes[i - 1])) {
            let mut j = i + 1;
            while j < n && bytes[j] == b'#' {
                j += 1;
            }
            if j < n && bytes[j] == b'"' {
                let hashes = j - i - 1;
                let close = format!("\"{}", "#".repeat(hashes));
                let end = text[j + 1..]
                    .find(&close)
                    .map(|p| j + 1 + p + close.len())
                    .unwrap_or(n);
                out.push((i..end, Region::String));
                i = end;
                continue;
            }
        }
        let c = b as char;
        if b < 0x80 && syn.quotes.contains(&c) {
            if syn.triple_quotes && (c == '"' || c == '\'') && bytes[i..].starts_with(&[b, b, b]) {
                let close = &text[i..i + 3];
                let end = text[i + 3..].find(close).map(|p| i + 3 + p + 3).unwrap_or(n);
                out.push((i..end, Region::String));
                i = end;
                continue;
            }
            if c == '\'' && syn.lifetimes && !is_char_literal(bytes, i) {
                i += 1;
                continue;
            }
            let multiline = syn.multiline_quotes.contains(&c);
            let mut j = i + 1;
            let mut end = n;
            while j < n {
                match bytes[j] {
                    b'\\' => j += 2,
                    b'\n' if !multiline => {
                        end = j;
                        break;
                    }
                    x if x == b => {
                        end = j + 1;
                        break;
                    }
                    _ => j += 1,
                }
            }
            let end = end.min(n);
            out.push((i..end, Region::String));
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// `'x'`, `'\n'`, `'\u{1F600}'` or a multi-byte char, as opposed to a lifetime.
fn is_char_literal(bytes: &[u8], i: usize) -> bool {
    let rest = &bytes[i + 1..];
    if rest.first() == Some(&b'\\') {
        return rest.iter().take(12).skip(1).any(|b| *b == b'\'');
    }
    // One char (possibly multi-byte UTF-8) followed by a quote.
    let len = match rest.first() {
        Some(b) if *b < 0x80 => 1,
        Some(b) if *b >= 0xF0 => 4,
        Some(b) if *b >= 0xE0 => 3,
        Some(_) => 2,
        None => return false,
    };
    rest.get(len) == Some(&b'\'')
}

/// Walks the regions alongside offsets, answering "what is at this byte?"
/// for increasing offsets in O(1) amortized.
pub struct Cursor<'a> {
    regions: &'a [(Range<usize>, Region)],
    ix: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(regions: &'a [(Range<usize>, Region)]) -> Self {
        Self { regions, ix: 0 }
    }

    /// The region containing `offset`. Offsets must not decrease.
    pub fn at(&mut self, offset: usize) -> Option<Region> {
        while self.ix < self.regions.len() && self.regions[self.ix].0.end <= offset {
            self.ix += 1;
        }
        self.regions
            .get(self.ix)
            .filter(|(r, _)| r.start <= offset)
            .map(|(_, kind)| *kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, lang: &str) -> Vec<(&'static str, String)> {
        regions(text, &syntax_for(lang))
            .into_iter()
            .map(|(r, k)| (if k == Region::Comment { "c" } else { "s" }, text[r].to_string()))
            .collect()
    }

    #[core::prelude::v1::test]
    fn rust_comments_strings_lifetimes_and_raw_strings() {
        let src = "fn f<'a>(x: &'a str) -> char { let s = \"a(b\"; // done (\n '(' } /* x { */ r#\"q\"(\"#";
        let k = kinds(src, "rust");
        assert_eq!(
            k,
            vec![
                ("s", "\"a(b\"".into()),
                ("c", "// done (".into()),
                ("s", "'('".into()),
                ("c", "/* x { */".into()),
                ("s", "r#\"q\"(\"#".into()),
            ]
        );
    }

    /// Without the table of first bytes: one that is wrong hides a comment.
    #[core::prelude::v1::test]
    fn every_comment_and_string_of_every_language_is_found() {
        let langs = [
            "rust", "javascript", "go", "c", "kotlin", "php", "css", "scss", "python", "ruby", "bash", "yaml", "sql",
            "lua", "haskell", "clj", "erl", "tex", "html", "json", "markdown", "other",
        ];
        for lang in langs {
            let syn = syntax_for(lang);
            for (open, close) in syn.block_comments {
                let text = format!("a é {open} x {close} b");
                assert_eq!(kinds(&text, lang), vec![("c", format!("{open} x {close}"))], "{lang}");
            }
            for marker in syn.line_comments {
                assert_eq!(kinds(&format!("a é {marker} x\nb"), lang), vec![("c", format!("{marker} x"))], "{lang}");
            }
            for quote in syn.quotes {
                assert_eq!(kinds(&format!("a é {quote}x{quote} b"), lang), vec![("s", format!("{quote}x{quote}"))], "{lang}");
            }
        }
        assert_eq!(kinds("for r in r\"a\\\" br#\"b", "rust")[0], ("s", "r\"a\\\"".into()));
    }

    #[core::prelude::v1::test]
    fn python_triple_quotes_and_hash() {
        let k = kinds("x = '''a\n(b'''  # c(\ny = \"#\"", "python");
        assert_eq!(k, vec![("s", "'''a\n(b'''".into()), ("c", "# c(".into()), ("s", "\"#\"".into())]);
    }

    #[core::prelude::v1::test]
    fn shell_hash_inside_words_is_not_a_comment() {
        let k = kinds("echo ${#arr[@]} # real\n", "bash");
        assert_eq!(k, vec![("c", "# real".into())]);
    }

    #[core::prelude::v1::test]
    fn unterminated_single_line_string_stops_at_newline() {
        let k = kinds("a = \"oops\nb = (1)", "javascript");
        assert_eq!(k, vec![("s", "\"oops".into())]);
    }

    #[core::prelude::v1::test]
    fn apostrophes_in_words_are_not_strings() {
        let k = kinds("# it's fine\nprint(\"don't\")", "python");
        assert_eq!(k, vec![("c", "# it's fine".into()), ("s", "\"don't\"".into())]);
    }
}
