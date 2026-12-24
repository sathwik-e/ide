//! TODO highlighting and the project-wide TODO list. Tags count only inside
//! comments (or anywhere in prose files such as Markdown and plain text).

use std::{ops::Range, path::{Path, PathBuf}};

use super::lexer::{self, Region, Syntax};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tag {
    Todo,
    Fixme,
    Bug,
    Hack,
    Note,
}

impl Tag {
    pub fn label(self) -> &'static str {
        match self {
            Tag::Todo => "TODO",
            Tag::Fixme => "FIXME",
            Tag::Bug => "BUG",
            Tag::Hack => "HACK",
            Tag::Note => "NOTE",
        }
    }

    /// Hue in degrees for the tag's color.
    pub fn hue(self) -> f32 {
        match self {
            Tag::Todo => 38.,
            Tag::Fixme | Tag::Bug => 2.,
            Tag::Hack => 280.,
            Tag::Note => 205.,
        }
    }
}

const TAGS: &[(&str, Tag)] = &[
    ("TODO", Tag::Todo),
    ("FIXME", Tag::Fixme),
    ("FIX", Tag::Fixme),
    ("BUG", Tag::Bug),
    ("XXX", Tag::Fixme),
    ("HACK", Tag::Hack),
    ("NOTE", Tag::Note),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub tag: Tag,
    /// The keyword itself.
    pub keyword: Range<usize>,
    /// The note after the keyword to the end of the comment line (may be empty).
    pub rest: Range<usize>,
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Find tags in `text` for language `lang`.
pub fn scan(text: &str, lang: &str) -> Vec<Hit> {
    let syn = lexer::syntax_for(lang);
    let regions = if syn.prose { Vec::new() } else { lexer::regions(text, &syn) };
    scan_in(text, &syn, &regions)
}

/// The same, when the comments and strings are known. Prose needs none.
pub fn scan_in(text: &str, syn: &Syntax, regions: &[(Range<usize>, Region)]) -> Vec<Hit> {
    let spans: Vec<Range<usize>> = if syn.prose {
        vec![0..text.len()]
    } else {
        regions.iter().filter(|(_, k)| *k == Region::Comment).map(|(r, _)| r.clone()).collect()
    };
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    for span in spans {
        let mut i = span.start;
        while i < span.end {
            let b = bytes[i];
            if !(b'A'..=b'Z').contains(&b) || (i > 0 && is_word(bytes[i - 1])) {
                i += 1;
                continue;
            }
            let Some((word, tag)) = TAGS.iter().find(|(w, _)| bytes[i..span.end].starts_with(w.as_bytes())) else {
                i += 1;
                continue;
            };
            let end = i + word.len();
            // A whole word, followed by ':', '(', whitespace or the end.
            let next = bytes.get(end).copied();
            let boundary = end >= span.end
                || matches!(next, Some(b':' | b'(' | b' ' | b'\t' | b'\n' | b'\r' | b'!' | b'-' | b'.'));
            if !boundary {
                i = end;
                continue;
            }
            // FIX and XXX are noisy in prose; only accept them followed by ':'.
            if matches!(*word, "FIX" | "XXX") && next != Some(b':') {
                i = end;
                continue;
            }
            let line_end = text[end..span.end].find('\n').map(|p| end + p).unwrap_or(span.end);
            // Stop before a block comment's closer on the same line.
            let line_end = text[end..line_end]
                .find("*/")
                .or_else(|| text[end..line_end].find("-->"))
                .map(|p| end + p)
                .unwrap_or(line_end);
            out.push(Hit { tag: *tag, keyword: i..end, rest: end..line_end });
            i = line_end.max(end);
        }
    }
    out
}

/// One TODO in a project, for the TODOs panel.
#[derive(Clone, Debug)]
pub struct ProjectTodo {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub tag: Tag,
    pub text: String,
}

pub const MAX_PROJECT_TODOS: usize = 5000;

/// Walk a project (respecting .gitignore) and collect its TODOs.
pub fn scan_project(root: &Path, cancelled: impl Fn() -> bool) -> Vec<ProjectTodo> {
    let mut out = Vec::new();
    for entry in ignore::WalkBuilder::new(root).hidden(true).build().flatten() {
        if cancelled() || out.len() >= MAX_PROJECT_TODOS {
            break;
        }
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        if entry.metadata().map(|m| m.len() > 1_000_000).unwrap_or(true) {
            continue;
        }
        let lang = crate::icons::language_for(path);
        // Lock files and minified bundles are never worth listing.
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".lock") || name.ends_with(".min.js") || name.ends_with(".map") || name == "package-lock.json" {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else { continue };
        if bytes.iter().take(8000).any(|b| *b == 0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else { continue };
        let hits = scan(&text, &lang);
        if hits.is_empty() {
            continue;
        }
        let mut line = 0u32;
        let mut line_start = 0usize;
        let mut walked = 0usize;
        for hit in hits {
            for (i, b) in text.as_bytes()[walked..hit.keyword.start].iter().enumerate() {
                if *b == b'\n' {
                    line += 1;
                    line_start = walked + i + 1;
                }
            }
            walked = hit.keyword.start;
            let note = text[hit.rest.clone()]
                .trim_start_matches([':', '(', ')', '-', '!', '.', ' ', '\t'])
                .trim()
                .chars()
                .take(200)
                .collect::<String>();
            out.push(ProjectTodo {
                path: path.to_path_buf(),
                line: line + 1,
                column: (text[line_start..hit.keyword.start].chars().count() + 1) as u32,
                tag: hit.tag,
                text: note,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(text: &str, lang: &str) -> Vec<(String, String)> {
        scan(text, lang)
            .into_iter()
            .map(|h| (text[h.keyword].to_string(), text[h.rest].to_string()))
            .collect()
    }

    #[core::prelude::v1::test]
    fn finds_tags_only_in_comments() {
        let src = "let TODO = 1; // TODO: wire this up\nlet s = \"FIXME not here\"; /* FIXME(me) later */";
        assert_eq!(
            tags(src, "rust"),
            vec![
                ("TODO".into(), ": wire this up".into()),
                ("FIXME".into(), "(me) later ".into()),
            ]
        );
    }

    #[core::prelude::v1::test]
    fn needs_whole_words() {
        assert!(tags("# TODOS and NOTEBOOK and MYTODO", "python").is_empty());
        assert_eq!(tags("# NOTE", "python"), vec![("NOTE".into(), "".into())]);
    }

    #[core::prelude::v1::test]
    fn prose_files_match_anywhere_but_fix_needs_colon() {
        assert_eq!(tags("- TODO buy milk\nFIX the car", "markdown"), vec![("TODO".into(), " buy milk".into())]);
    }

    #[core::prelude::v1::test]
    fn project_scan_reports_lines_and_columns() {
        let dir = std::env::temp_dir().join(format!("qstar-todo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.py"), "x = 1\n    # TODO: first\n# HACK second\n").unwrap();
        assert!(scan_project(&dir, || true).is_empty());
        let todos = scan_project(&dir, || false);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(todos.len(), 2);
        assert_eq!((todos[0].line, todos[0].column, todos[0].text.as_str()), (2, 7, "first"));
        assert_eq!((todos[1].tag, todos[1].text.as_str()), (Tag::Hack, "second"));
    }
}
