//! Find and replace across files: one matcher and one way of reading files,
//! shared by the search list and Replace All, so what's counted is what's
//! replaced. Files are read in their own encoding and written back in it.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use regex::{Regex, RegexBuilder};

use crate::textfile::Encoding;

/// Bigger files are left out of search and replace.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// The pattern as a regex. An empty pattern or a bad regex is an error with
/// a message to show.
pub fn matcher(pattern: &str, options: &Options) -> Result<Regex, String> {
    if pattern.is_empty() {
        return Err(String::new());
    }
    let mut source = if options.regex { pattern.to_string() } else { regex::escape(pattern) };
    if options.whole_word {
        source = format!(r"\b(?:{source})\b");
    }
    RegexBuilder::new(&source)
        .case_insensitive(!options.match_case)
        .multi_line(true)
        .size_limit(10 * 1024 * 1024)
        .build()
        .map_err(|e| match e {
            regex::Error::Syntax(s) => s.lines().last().unwrap_or("invalid regex").trim().to_string(),
            other => other.to_string(),
        })
}

/// One line with matches, as the results list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct LineHit {
    /// 1-based.
    pub line: u32,
    /// The line without its indentation, cut to a readable length.
    pub preview: String,
    /// Where the matches are in `preview`.
    pub ranges: Vec<Range<usize>>,
}

const PREVIEW_BYTES: usize = 200;

/// The lines of `text` that match, at most `limit` matches in all. Empty
/// matches (like `^`) don't count.
pub fn line_hits(text: &str, re: &Regex, limit: usize) -> (Vec<LineHit>, usize) {
    let mut hits: Vec<LineHit> = Vec::new();
    let mut count = 0;
    let mut line_no = 0u32;
    let mut line_start = 0usize;
    let mut scanned = 0usize;
    for m in re.find_iter(text) {
        if m.start() == m.end() {
            continue;
        }
        if count >= limit {
            break;
        }
        // Advance the line counter to the match's line.
        line_no += text[scanned..m.start()].matches('\n').count() as u32;
        if let Some(nl) = text[..m.start()].rfind('\n') {
            line_start = nl + 1;
        }
        scanned = m.start();
        count += 1;
        let line_end = text[line_start..].find('\n').map_or(text.len(), |i| line_start + i);
        let line = text[line_start..line_end].trim_end_matches('\r');
        let indent = line.len() - line.trim_start().len();
        let mut end = line.len().min(indent + PREVIEW_BYTES);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        let preview_start = line_start + indent;
        // A match that runs past the line (a multi-line regex) is cut there.
        let range = (m.start().max(preview_start) - preview_start)..(m.end().min(line_start + end).max(preview_start) - preview_start);
        match hits.last_mut() {
            Some(last) if last.line == line_no + 1 => {
                if !range.is_empty() {
                    last.ranges.push(range);
                }
            }
            _ => hits.push(LineHit {
                line: line_no + 1,
                preview: line[indent..end].to_string(),
                ranges: if range.is_empty() { Vec::new() } else { vec![range] },
            }),
        }
    }
    (hits, count)
}

/// The edits that replace every match in `text`. In regex mode `$1` and
/// `${name}` bring in what a group matched; otherwise the replacement is
/// put in exactly as typed.
pub fn replacements(text: &str, re: &Regex, replacement: &str, regex_mode: bool) -> Vec<(Range<usize>, String)> {
    let mut edits = Vec::new();
    for caps in re.captures_iter(text) {
        let m = caps.get(0).expect("group 0 is the whole match");
        if m.start() == m.end() {
            continue;
        }
        let new = if regex_mode {
            let mut out = String::new();
            caps.expand(replacement, &mut out);
            out
        } else {
            replacement.to_string()
        };
        edits.push((m.range(), new));
    }
    edits
}

/// `text` with `edits` (sorted, not overlapping) applied.
pub fn apply(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new) in edits {
        out.push_str(&text[at..range.start]);
        out.push_str(new);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// A file's text in its own encoding; None for big or binary files.
pub fn read_text(path: &Path) -> Option<(String, Encoding)> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    crate::textfile::decode(&std::fs::read(path).ok()?)
}

/// "files to include" / "files to exclude": comma-separated globs. One
/// without a slash matches anywhere (`*.rs`, `target`); a folder's name
/// matches everything in it.
pub struct Globs(Option<globset::GlobSet>);

impl Globs {
    pub fn parse(list: &str) -> Result<Self, String> {
        let mut set = globset::GlobSetBuilder::new();
        let mut any = false;
        for raw in list.split(',').map(str::trim).filter(|g| !g.is_empty()) {
            let glob = raw.trim_start_matches("./").trim_end_matches('/');
            let base = if glob.contains('/') { glob.to_string() } else { format!("**/{glob}") };
            for pattern in [base.clone(), format!("{base}/**")] {
                let g = globset::GlobBuilder::new(&pattern).literal_separator(false).build().map_err(|e| format!("{raw}: {}", e.kind()))?;
                set.add(g);
            }
            any = true;
        }
        Ok(Self(if any { Some(set.build().map_err(|e| e.to_string())?) } else { None }))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Does `rel` (a path shown relative to the workspace, with `/`) match?
    pub fn matches(&self, rel: &str) -> bool {
        self.0.as_ref().is_some_and(|set| set.is_match(rel) || set.is_match(format!("/{rel}")))
    }
}

/// How a file is shown: relative to the root, or "folder/…" for a file in
/// an added folder.
pub fn display_rel(path: &Path, root: &Path, extra: &[PathBuf]) -> String {
    let rel = match extra.iter().filter(|f| path.starts_with(f)).max_by_key(|f| f.as_os_str().len()) {
        Some(f) if !f.starts_with(root) || f.as_os_str().len() > root.as_os_str().len() => {
            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            format!("{name}/{}", path.strip_prefix(f).unwrap_or(path).to_string_lossy())
        }
        _ => path.strip_prefix(root).unwrap_or(path).to_string_lossy().to_string(),
    };
    rel.replace('\\', "/")
}

/// Every file search and replace look at: the root and added folders,
/// minus what .gitignore leaves out, .git itself, and the include/exclude
/// globs. Pairs of (path, shown name).
pub fn files(root: &Path, extra: &[PathBuf], include: &Globs, exclude: &Globs) -> Vec<(PathBuf, String)> {
    let mut walk = ignore::WalkBuilder::new(root);
    for f in extra {
        walk.add(f);
    }
    let mut out = Vec::new();
    for entry in walk.hidden(false).build().flatten() {
        let path = entry.path();
        if !entry.file_type().is_some_and(|t| t.is_file()) || path.components().any(|c| c.as_os_str() == ".git") {
            continue;
        }
        let rel = display_rel(path, root, extra);
        if (!include.is_empty() && !include.matches(&rel)) || exclude.matches(&rel) {
            continue;
        }
        out.push((path.to_path_buf(), rel));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(match_case: bool, whole_word: bool, regex: bool) -> Options {
        Options { match_case, whole_word, regex }
    }

    #[test]
    fn options_change_what_matches() {
        let text = "Foo foo food\n";
        let count = |o: Options, p: &str| line_hits(text, &matcher(p, &o).unwrap(), 100).1;
        assert_eq!(count(opts(false, false, false), "foo"), 3);
        assert_eq!(count(opts(true, false, false), "foo"), 2);
        assert_eq!(count(opts(false, true, false), "foo"), 2);
        assert_eq!(count(opts(true, true, false), "Foo"), 1);
        assert_eq!(count(opts(false, false, true), "fo+d"), 1);
        assert_eq!(count(opts(false, false, false), "fo+d"), 0, "not a regex unless asked");
        assert!(matcher("(", &opts(false, false, true)).is_err());
        assert!(matcher("", &Options::default()).is_err());
    }

    #[test]
    fn hits_carry_lines_and_ranges() {
        let text = "a\n    let x = x + 1;\r\nnone\nx";
        let (hits, n) = line_hits(text, &matcher("x", &opts(true, true, false)).unwrap(), 100);
        assert_eq!(n, 3);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].line, 2);
        assert_eq!(hits[0].preview, "let x = x + 1;");
        assert_eq!(hits[0].ranges, vec![4..5, 8..9]);
        assert_eq!(hits[1].line, 4);
        let (_, capped) = line_hits(text, &matcher("x", &Options::default()).unwrap(), 2);
        assert_eq!(capped, 2);
        let (empty, n) = line_hits("abc", &matcher("^", &opts(false, false, true)).unwrap(), 10);
        assert!(empty.is_empty() && n == 0, "empty matches don't count");
    }

    #[test]
    fn replaces_literally_unless_regex() {
        let re = matcher("name", &Options::default()).unwrap();
        let edits = replacements("name Name", &re, "$1 cost", false);
        assert_eq!(apply("name Name", &edits), "$1 cost $1 cost");
        let re = matcher(r"(\w+)@(\w+)", &opts(false, false, true)).unwrap();
        let edits = replacements("me@home you@work", &re, "$2:$1", true);
        assert_eq!(apply("me@home you@work", &edits), "home:me work:you");
        let re = matcher("x*", &opts(false, false, true)).unwrap();
        assert_eq!(apply("axxb", &replacements("axxb", &re, "-", true)), "a-b", "empty matches are skipped");
        let re = matcher("a", &Options::default()).unwrap();
        assert_eq!(apply("a\r\nb a\r\n", &replacements("a\r\nb a\r\n", &re, "é", false)), "é\r\nb é\r\n", "CRLF stays");
    }

    #[test]
    fn many_matches_all_replaced() {
        let text = "x ".repeat(5000);
        let re = matcher("x", &Options::default()).unwrap();
        let edits = replacements(&text, &re, "y", false);
        assert_eq!(edits.len(), 5000);
        assert!(!apply(&text, &edits).contains('x'));
    }

    #[test]
    fn globs() {
        let g = Globs::parse("*.rs, docs").unwrap();
        assert!(g.matches("src/main.rs"));
        assert!(g.matches("main.rs"));
        assert!(g.matches("docs/guide.md"));
        assert!(g.matches("a/docs/x.txt"));
        assert!(!g.matches("src/main.py"));
        let g = Globs::parse("src/**/*.py").unwrap();
        assert!(g.matches("src/a/b.py") && !g.matches("lib/b.py"));
        assert!(Globs::parse("  ").unwrap().is_empty());
        assert!(Globs::parse("[").is_err());
    }
}
