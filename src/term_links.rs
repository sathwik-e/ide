//! Links in terminal output: web addresses, and file paths with an optional
//! line and column (`src/main.rs:12:5`, `Main.cs(12,5)`, Python's
//! `File "app.py", line 12`). ⌘-click (Ctrl+click elsewhere) opens them.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Url(String),
    File { path: String, line: Option<u32>, col: Option<u32> },
}

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\b(?:https?|ftp|file)://[^\s<>"'`]+"#).unwrap());
static PY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"File "([^"]+)", line (\d+)"#).unwrap());
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:[A-Za-z]:[\\/]|~[\\/]|\.{1,2}[\\/]|[\\/])?(?:[\w.@+-]+[\\/])*[\w@+-][\w.@+-]*\.[A-Za-z][A-Za-z0-9]*(?::(\d+)(?::(\d+))?|\((\d+)(?:,\s*(\d+))?\))?",
    )
    .unwrap()
});

/// Trailing characters that end a sentence rather than an address.
fn trim_url(url: &str) -> &str {
    let mut end = url.len();
    loop {
        let s = &url[..end];
        let Some(last) = s.chars().last() else { break };
        let unbalanced = |open: char, close: char| last == close && s.matches(open).count() < s.matches(close).count();
        if ".,;:!?'\"".contains(last) || unbalanced('(', ')') || unbalanced('[', ']') || unbalanced('{', '}') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    &url[..end]
}

/// Every link in `line`, as byte ranges, in order. A path only counts as a
/// link where `exists` says the file is there.
pub fn links(line: &str, exists: impl Fn(&str) -> bool) -> Vec<(Range<usize>, Link)> {
    let mut found: Vec<(Range<usize>, Link)> = Vec::new();
    let taken = |found: &[(Range<usize>, Link)], r: &Range<usize>| found.iter().any(|(f, _)| f.start < r.end && r.start < f.end);
    for m in URL.find_iter(line) {
        let url = trim_url(m.as_str());
        found.push((m.start()..m.start() + url.len(), Link::Url(url.to_string())));
    }
    for c in PY.captures_iter(line) {
        let (all, path) = (c.get(0).unwrap(), c.get(1).unwrap());
        if !taken(&found, &all.range()) && exists(path.as_str()) {
            let line = c.get(2).and_then(|l| l.as_str().parse().ok());
            found.push((all.range(), Link::File { path: path.as_str().to_string(), line, col: None }));
        }
    }
    for c in PATH.captures_iter(line) {
        let all = c.get(0).unwrap();
        if taken(&found, &all.range()) {
            continue;
        }
        let num = |i: usize| c.get(i).and_then(|n| n.as_str().parse::<u32>().ok());
        let (line_no, col) = (num(1).or(num(3)), num(2).or(num(4)));
        let path_end = [1, 3].iter().filter_map(|&i| c.get(i)).map(|g| g.start() - 1).next().unwrap_or(all.end());
        let path = &line[all.start()..path_end];
        if exists(path) {
            found.push((all.range(), Link::File { path: path.to_string(), line: line_no, col }));
        }
    }
    found.sort_by_key(|(r, _)| r.start);
    found
}

/// Where `path`, as printed in a terminal whose shell is in `cwd`, is.
pub fn resolve(path: &str, cwd: &Path) -> Option<PathBuf> {
    let p = if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        dirs::home_dir()?.join(rest)
    } else {
        let p = Path::new(path);
        if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
    };
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(line: &str) -> Vec<(String, Link)> {
        links(line, |p| !p.contains("missing")).into_iter().map(|(r, l)| (line[r].to_string(), l)).collect()
    }

    #[test]
    fn web_addresses_end_where_the_sentence_does() {
        assert_eq!(all("see https://example.com/a?b=1."), vec![("https://example.com/a?b=1".into(), Link::Url("https://example.com/a?b=1".into()))]);
        assert_eq!(all("(https://en.wikipedia.org/wiki/Rust_(language))")[0].0, "https://en.wikipedia.org/wiki/Rust_(language)");
        assert_eq!(all("Local: http://localhost:5173/")[0].1, Link::Url("http://localhost:5173/".into()));
    }

    #[test]
    fn paths_with_lines_and_columns() {
        let f = |path: &str, line, col| Link::File { path: path.into(), line, col };
        assert_eq!(all("  --> src/main.rs:12:5"), vec![("src/main.rs:12:5".into(), f("src/main.rs", Some(12), Some(5)))]);
        assert_eq!(all("Program.cs(7,13): error CS1002"), vec![("Program.cs(7,13)".into(), f("Program.cs", Some(7), Some(13)))]);
        assert_eq!(all(r#"  File "/tmp/app.py", line 3, in <module>"#)[0].1, f("/tmp/app.py", Some(3), None));
        assert_eq!(all("edit ./notes.md now")[0].1, f("./notes.md", None, None));
        assert_eq!(all(r"C:\code\app.ts:4")[0].1, f(r"C:\code\app.ts", Some(4), None));
    }

    #[test]
    fn not_links() {
        assert!(all("version 0.9.5 built in 1.2s").is_empty());
        assert!(all("missing.rs:3").is_empty(), "a file that isn't there isn't a link");
        assert!(all("plain words only").is_empty());
    }
}
