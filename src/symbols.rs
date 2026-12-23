//! Lightweight symbol outline for "Go to Symbol" (`@` in the palette).
//! Works without a language server, so it's instant for every file.

use std::sync::OnceLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    /// 1-based line.
    pub line: u32,
}

fn patterns(language: &str) -> &'static [(Regex, &'static str)] {
    static RUST: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static PY: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static JS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static GO: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static C: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static SWIFT: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static JAVA: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static RUBY: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static MD: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static CSS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    static GENERIC: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let r = |p: &str| Regex::new(p).unwrap();
    match language {
        "rust" => RUST.get_or_init(|| vec![
            (r(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:const\s+)?(?:unsafe\s+)?fn\s+(\w+)"), "fn"),
            (r(r"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+(\w+)"), "struct"),
            (r(r"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+(\w+)"), "enum"),
            (r(r"^\s*(?:pub(?:\([^)]*\))?\s+)?trait\s+(\w+)"), "trait"),
            (r(r"^\s*impl(?:<[^>]*>)?\s+(?:[\w:<>, ]+\s+for\s+)?([\w:]+)"), "impl"),
            (r(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:mod|type|const|static)\s+(\w+)"), "item"),
            (r(r"^\s*macro_rules!\s+(\w+)"), "macro"),
        ]),
        "python" => PY.get_or_init(|| vec![
            (r(r"^\s*(?:async\s+)?def\s+(\w+)"), "def"),
            (r(r"^\s*class\s+(\w+)"), "class"),
        ]),
        "javascript" | "typescript" | "tsx" | "svelte" | "vue" | "astro" => JS.get_or_init(|| vec![
            (r(r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\*?\s+(\w+)"), "function"),
            (r(r"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+(\w+)"), "class"),
            (r(r"^\s*(?:export\s+)?(?:interface|type|enum)\s+(\w+)"), "type"),
            (r(r"^\s*(?:export\s+)?(?:const|let|var)\s+(\w+)\s*=\s*(?:async\s*)?(?:\([^)]*\)|\w+)\s*=>"), "function"),
            (r(r"^\s+(?:public\s+|private\s+|protected\s+|static\s+|async\s+)*(\w+)\s*\([^)]*\)\s*(?::\s*[\w<>\[\]| ]+)?\s*\{"), "method"),
        ]),
        "go" => GO.get_or_init(|| vec![
            (r(r"^func\s+(?:\([^)]*\)\s*)?(\w+)"), "func"),
            (r(r"^type\s+(\w+)"), "type"),
        ]),
        "c" | "cpp" | "csharp" | "objectivec" => C.get_or_init(|| vec![
            (r(r"^\s*(?:class|struct|enum|union|namespace)\s+(\w+)"), "type"),
            (r(r"^[A-Za-z_][\w\s\*&:<>,]*?\b(\w+)\s*\([^;]*\)\s*(?:const\s*)?\{?\s*$"), "fn"),
        ]),
        "swift" | "kotlin" | "kts" | "scala" | "dart" => SWIFT.get_or_init(|| vec![
            (r(r"^\s*(?:@\w+\s+)*(?:public\s+|private\s+|internal\s+|open\s+|static\s+|override\s+|final\s+|suspend\s+)*(?:func|fun|def)\s+(\w+)"), "func"),
            (r(r"^\s*(?:public\s+|private\s+|open\s+|final\s+|data\s+|sealed\s+|abstract\s+)*(?:class|struct|enum|protocol|interface|object|extension|trait)\s+(\w+)"), "type"),
        ]),
        "java" | "php" => JAVA.get_or_init(|| vec![
            (r(r"^\s*(?:public\s+|private\s+|protected\s+|abstract\s+|final\s+)*(?:class|interface|enum|record|trait)\s+(\w+)"), "type"),
            (r(r"^\s*(?:public\s+|private\s+|protected\s+|static\s+|final\s+|abstract\s+|synchronized\s+)*(?:function\s+)?[\w<>\[\],\s]*?\b(\w+)\s*\([^;]*\)\s*(?:throws [\w, ]+)?\s*\{"), "method"),
        ]),
        "ruby" | "elixir" | "lua" => RUBY.get_or_init(|| vec![
            (r(r"^\s*(?:def|defp|function|local\s+function)\s+([\w.:?!]+)"), "def"),
            (r(r"^\s*(?:class|module|defmodule)\s+([\w:.]+)"), "class"),
        ]),
        "markdown" => MD.get_or_init(|| vec![(r(r"^(#{1,6}\s+.+)$"), "heading")]),
        "css" | "scss" | "less" => CSS.get_or_init(|| vec![(r(r"^([^\s{@][^{]*?)\s*\{"), "rule")]),
        _ => GENERIC.get_or_init(|| vec![
            (r(r"^\s*(?:export\s+)?(?:pub\s+)?(?:async\s+)?(?:fn|func|function|def|fun|sub|proc)\s+(\w+)"), "fn"),
            (r(r"^\s*(?:export\s+)?(?:pub\s+)?(?:class|struct|enum|interface|trait|module|type)\s+(\w+)"), "type"),
        ]),
    }
}

const KEYWORDS: &[&str] = &["if", "for", "while", "switch", "catch", "return", "else", "match", "new", "sizeof"];

pub fn extract(text: &str, language: &str) -> Vec<Symbol> {
    let pats = patterns(language);
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate().take(20_000) {
        if line.len() > 400 {
            continue;
        }
        for (re, kind) in pats {
            if let Some(m) = re.captures(line).and_then(|c| c.get(1)) {
                let name = m.as_str().trim().to_string();
                if !KEYWORDS.contains(&name.as_str()) {
                    out.push(Symbol { name, kind, line: i as u32 + 1 });
                }
                break;
            }
        }
    }
    out
}

/// Where each symbol ends (1-based, inclusive), judged by indentation: a
/// symbol runs until the next non-blank line indented no deeper than its
/// own first line. A closing `}` at that depth is the symbol's last line;
/// a `)` or `]` there still belongs to a multi-line signature. Markdown
/// headings run until the next heading of the same or a higher level.
pub fn ends(text: &str, symbols: &[Symbol]) -> Vec<u32> {
    if symbols.is_empty() { return Vec::new(); }
    let lines: Vec<&str> = text.lines().take(20_000).collect();
    let indent = |l: &str| l.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
    let last = lines.len() as u32;
    symbols
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if s.kind == "heading" {
                let level = s.name.chars().take_while(|c| *c == '#').count();
                return symbols[i + 1..]
                    .iter()
                    .find(|n| n.name.chars().take_while(|c| *c == '#').count() <= level)
                    .map_or(last, |n| n.line - 1);
            }
            let Some(first) = lines.get(s.line as usize - 1) else { return s.line };
            let depth = indent(first);
            let mut end = s.line;
            for (k, line) in lines.iter().enumerate().skip(s.line as usize) {
                let body = line.trim_start();
                if body.is_empty() {
                    continue;
                }
                if indent(line) > depth || body.starts_with(')') || body.starts_with(']') {
                    end = k as u32 + 1;
                    continue;
                }
                if body.starts_with('}') {
                    end = k as u32 + 1;
                }
                break;
            }
            end
        })
        .collect()
}

/// The symbols around 1-based `line`, outermost first.
pub fn path_at<'a>(symbols: &'a [Symbol], ends: &[u32], line: u32) -> Vec<&'a Symbol> {
    symbols.iter().zip(ends).filter(|(s, end)| s.line <= line && line <= **end).map(|(s, _)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_paths_follow_indentation() {
        let py = "import os\n\nclass Cart:\n    def total(self,\n              items):\n        return 1\n\n    def add(self):\n        pass\n\nprint(1)\n";
        let syms = extract(py, "python");
        let e = ends(py, &syms);
        let at = |line: u32| path_at(&syms, &e, line).iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
        assert_eq!(at(1), Vec::<&str>::new());
        assert_eq!(at(3), vec!["Cart"]);
        assert_eq!(at(6), vec!["Cart", "total"]);
        assert_eq!(at(7), vec!["Cart"]);
        assert_eq!(at(9), vec!["Cart", "add"]);
        assert_eq!(at(11), Vec::<&str>::new());

        let rs = "impl App {\n    pub fn run(\n        &self,\n    ) {\n        go();\n    }\n}\nfn main() {}\n";
        let syms = extract(rs, "rust");
        let e = ends(rs, &syms);
        let at = |line: u32| path_at(&syms, &e, line).iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
        assert_eq!(at(5), vec!["App", "run"]);
        assert_eq!(at(6), vec!["App", "run"]);
        assert_eq!(at(7), vec!["App"]);
        assert_eq!(at(8), vec!["main"]);

        let md = "# Guide\nintro\n## Install\nsteps\n## Use\nmore\n# Other\n";
        let syms = extract(md, "markdown");
        let e = ends(md, &syms);
        let at = |line: u32| path_at(&syms, &e, line).iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
        assert_eq!(at(4), vec!["# Guide", "## Install"]);
        assert_eq!(at(6), vec!["# Guide", "## Use"]);
        assert_eq!(at(7), vec!["# Other"]);
    }

    #[test]
    fn finds_symbols() {
        let rs = "pub struct App;\nimpl App {\n    pub async fn run(&self) {}\n}\nfn main() {}\n";
        let names: Vec<_> = extract(rs, "rust").into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["App", "App", "run", "main"]);
        let py = "class A:\n    def go(self):\n        if x:\n            pass\n";
        let names: Vec<_> = extract(py, "python").into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["A", "go"]);
        let ts = "export const add = (a, b) => a + b;\nexport interface P {}\nfunction f() {}\n";
        let names: Vec<_> = extract(ts, "typescript").into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["add", "P", "f"]);
    }
}
