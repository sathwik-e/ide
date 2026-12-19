//! Snippets: built-in ones for common languages, the user's own (VS Code's
//! format, in QStar's `snippets` folder) and Emmet, offered as completions.
//!
//! User snippets live in `<config>/qstar/snippets/`:
//! - `<language>.json` (e.g. `rust.json`) for one language;
//! - any `*.code-snippets` file for every language, or only those its
//!   snippets name in `"scope": "rust,python"`.
//!
//! Each file maps a name to `{ "prefix": "fn" | ["fn", "func"], "body":
//! "text" | ["line", "line"], "description": "…" }`. Comments and trailing
//! commas are allowed, as in VS Code.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Rope, RopeExt as _};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, InsertTextFormat, MarkupContent, MarkupKind,
    TextEdit,
};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Def {
    pub name: String,
    pub prefixes: Vec<String>,
    pub body: String,
    pub description: String,
}

fn def(prefix: &str, name: &str, body: &str) -> Def {
    Def { name: name.into(), prefixes: vec![prefix.into()], body: body.into(), description: String::new() }
}

/// The snippets QStar ships for `language`.
pub fn builtin(language: &str) -> Vec<Def> {
    match language {
        "rust" => vec![
            def("fn", "Function", "fn ${1:name}(${2}) ${3:-> ${4:()} }{\n\t$0\n}"),
            def("pfn", "Public function", "pub fn ${1:name}(${2}) ${3:-> ${4:()} }{\n\t$0\n}"),
            def("main", "main function", "fn main() {\n\t$0\n}"),
            def("test", "Test function", "#[test]\nfn ${1:name}() {\n\t$0\n}"),
            def("tmod", "Test module", "#[cfg(test)]\nmod tests {\n\tuse super::*;\n\n\t#[test]\n\tfn ${1:name}() {\n\t\t$0\n\t}\n}"),
            def("struct", "Struct", "#[derive(Debug${1:, Clone})]\npub struct ${2:Name} {\n\t$0\n}"),
            def("enum", "Enum", "#[derive(Debug${1:, Clone, Copy, PartialEq})]\npub enum ${2:Name} {\n\t$0\n}"),
            def("impl", "impl block", "impl ${1:Type} {\n\t$0\n}"),
            def("implt", "Trait impl", "impl ${1:Trait} for ${2:Type} {\n\t$0\n}"),
            def("match", "match", "match ${1:value} {\n\t${2:pattern} => $3,\n\t_ => $0,\n}"),
            def("iflet", "if let", "if let ${1:Some(x)} = ${2:value} {\n\t$0\n}"),
            def("for", "for loop", "for ${1:item} in ${2:iter} {\n\t$0\n}"),
            def("derive", "derive", "#[derive(${1:Debug, Clone})]"),
        ],
        "python" => vec![
            def("def", "Function", "def ${1:name}(${2}):\n\t${0:pass}"),
            def("adef", "Async function", "async def ${1:name}(${2}):\n\t${0:pass}"),
            def("class", "Class", "class ${1:Name}:\n\tdef __init__(self${2}):\n\t\t${0:pass}"),
            def("init", "__init__", "def __init__(self${1}):\n\t${0:pass}"),
            def("ifmain", "if __name__ == \"__main__\"", "if __name__ == \"__main__\":\n\t${0:main()}"),
            def("for", "for loop", "for ${1:item} in ${2:items}:\n\t${0:pass}"),
            def("with", "with", "with ${1:open(path)} as ${2:f}:\n\t${0:pass}"),
            def("try", "try / except", "try:\n\t${1:pass}\nexcept ${2:Exception} as ${3:e}:\n\t${0:raise}"),
            def("test", "Test function", "def test_${1:name}():\n\t${0:assert True}"),
            def("dc", "Dataclass", "@dataclass\nclass ${1:Name}:\n\t${2:field}: ${3:int}$0"),
        ],
        "javascript" | "typescript" | "tsx" => {
            let mut v = vec![
                def("fn", "Function", "function ${1:name}(${2}) {\n\t$0\n}"),
                def("afn", "Arrow function", "const ${1:name} = (${2}) => {\n\t$0\n};"),
                def("log", "console.log", "console.log($1);$0"),
                def("imp", "import", "import { $2 } from \"$1\";$0"),
                def("for", "for loop", "for (let ${1:i} = 0; $1 < ${2:items}.length; $1++) {\n\t$0\n}"),
                def("forof", "for…of", "for (const ${1:item} of ${2:items}) {\n\t$0\n}"),
                def("try", "try / catch", "try {\n\t$1\n} catch (${2:err}) {\n\t$0\n}"),
                def("cls", "Class", "class ${1:Name} {\n\tconstructor($2) {\n\t\t$0\n\t}\n}"),
                def("desc", "describe", "describe(\"${1:thing}\", () => {\n\t$0\n});"),
                def("it", "it", "it(\"${1:does something}\", () => {\n\t$0\n});"),
                def("af", "async arrow function", "async (${1}) => {\n\t$0\n}"),
            ];
            if language != "javascript" {
                v.push(def("intf", "Interface", "interface ${1:Name} {\n\t$0\n}"));
                v.push(def("type", "Type alias", "type ${1:Name} = $0;"));
            }
            if language == "tsx" || language == "javascript" {
                v.push(def("comp", "React component", "export function ${1:Component}(${2:props}) {\n\treturn (\n\t\t<div>$0</div>\n\t);\n}"));
                v.push(def("us", "useState", "const [${1:value}, set${2:Value}] = useState(${3});$0"));
                v.push(def("ue", "useEffect", "useEffect(() => {\n\t$1\n}, [${2}]);$0"));
            }
            v
        }
        "go" => vec![
            def("func", "Function", "func ${1:name}(${2}) ${3:error }{\n\t$0\n}"),
            def("main", "main package", "package main\n\nfunc main() {\n\t$0\n}"),
            def("iferr", "if err != nil", "if err != nil {\n\treturn ${1:err}\n}$0"),
            def("for", "for loop", "for ${1:i} := 0; $1 < ${2:n}; $1++ {\n\t$0\n}"),
            def("forr", "for range", "for ${1:_}, ${2:v} := range ${3:items} {\n\t$0\n}"),
            def("struct", "Struct", "type ${1:Name} struct {\n\t$0\n}"),
            def("test", "Test function", "func Test${1:Name}(t *testing.T) {\n\t$0\n}"),
        ],
        "c" | "cpp" => {
            let mut v = vec![
                def("main", "main function", "int main(${1:int argc, char *argv[]}) {\n\t$0\n\treturn 0;\n}"),
                def("for", "for loop", "for (${1:int} ${2:i} = 0; $2 < ${3:n}; $2++) {\n\t$0\n}"),
                def("inc", "#include", "#include <${1:stdio.h}>$0"),
                def("struct", "struct", "struct ${1:Name} {\n\t$0\n};"),
                def("once", "#pragma once", "#pragma once\n$0"),
            ];
            if language == "cpp" {
                v.push(def("class", "class", "class ${1:Name} {\npublic:\n\t$1();\n\t$0\n};"));
                v.push(def("forr", "range for", "for (${1:const auto&} ${2:item} : ${3:items}) {\n\t$0\n}"));
            }
            v
        }
        "java" => vec![
            def("main", "main method", "public static void main(String[] args) {\n\t$0\n}"),
            def("sout", "System.out.println", "System.out.println($1);$0"),
            def("class", "Class", "public class ${1:Name} {\n\t$0\n}"),
            def("for", "for loop", "for (int ${1:i} = 0; $1 < ${2:n}; $1++) {\n\t$0\n}"),
        ],
        "bash" => vec![
            def("shebang", "#!/usr/bin/env bash", "#!/usr/bin/env bash\nset -euo pipefail\n\n$0"),
            def("if", "if", "if [[ ${1:condition} ]]; then\n\t$0\nfi"),
            def("for", "for loop", "for ${1:item} in ${2:items}; do\n\t$0\ndone"),
            def("func", "Function", "${1:name}() {\n\t$0\n}"),
        ],
        "markdown" => vec![
            def("link", "Link", "[${1:text}](${2:url})$0"),
            def("img", "Image", "![${1:alt}](${2:url})$0"),
            def("code", "Code block", "```${1:language}\n$0\n```"),
            def("table", "Table", "| ${1:Column} | ${2:Column} |\n| --- | --- |\n| $3 | $4 |$0"),
        ],
        _ => Vec::new(),
    }
}

/// Where the user's snippet files go.
pub fn user_dir() -> PathBuf {
    crate::settings::Settings::dir().join("snippets")
}

fn body_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(lines) => Some(lines.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("\n")),
        _ => None,
    }
}

/// Snippets in one file's JSON. With `language`, a snippet that names a
/// `scope` is kept only when the scope lists it.
pub fn parse_file(text: &str, language: Option<&str>) -> Vec<Def> {
    let cleaned = strip_trailing_commas(&crate::devcontainer::strip_jsonc(text));
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&cleaned) else { return Vec::new() };
    let mut out = Vec::new();
    for (name, v) in map {
        let Some(obj) = v.as_object() else { continue };
        if let (Some(lang), Some(scope)) = (language, obj.get("scope").and_then(|s| s.as_str())) {
            if !scope.split(',').any(|s| scope_matches(s.trim(), lang)) {
                continue;
            }
        }
        let prefixes: Vec<String> = match obj.get("prefix") {
            Some(Value::String(p)) => vec![p.clone()],
            Some(Value::Array(ps)) => ps.iter().filter_map(|p| p.as_str().map(String::from)).collect(),
            _ => continue,
        };
        let Some(body) = obj.get("body").and_then(body_text) else { continue };
        let description = obj.get("description").and_then(|d| d.as_str()).unwrap_or("").to_string();
        out.push(Def { name, prefixes, body, description });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// VS Code's language ids, so its snippet files keep working.
fn scope_matches(scope: &str, language: &str) -> bool {
    scope == language
        || matches!(
            (scope, language),
            ("typescriptreact", "tsx") | ("javascriptreact", "javascript") | ("shellscript", "bash") | ("c++", "cpp")
        )
}

pub fn strip_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut in_str = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            out.push(c);
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// The user's snippets for `language`, from `dir`.
pub fn user_in(dir: &Path, language: &str) -> Vec<Def> {
    let mut out = Vec::new();
    if let Ok(text) = std::fs::read_to_string(dir.join(format!("{language}.json"))) {
        out.extend(parse_file(&text, None));
    }
    let mut globals: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "code-snippets"))
        .collect();
    globals.sort();
    for path in globals {
        if let Ok(text) = std::fs::read_to_string(&path) {
            out.extend(parse_file(&text, Some(language)));
        }
    }
    out
}

/// Every snippet for `language`: the user's first, then QStar's.
pub fn for_language(language: &str) -> Vec<Def> {
    let mut out = user_in(&user_dir(), language);
    out.extend(builtin(language));
    out
}

/// Languages where HTML abbreviations expand (`jsx` for React files).
pub fn emmet_html(language: &str, path: &Path) -> Option<bool> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match language {
        "html" | "xml" | "svelte" | "vue" | "astro" | "php" | "ejs" | "erb" | "handlebars" | "hbs" => Some(false),
        "tsx" => Some(true),
        "javascript" if ext == "jsx" => Some(true),
        _ => None,
    }
}

pub fn emmet_css(language: &str) -> bool {
    matches!(language, "css" | "scss" | "less" | "sass" | "stylus")
}

fn word_start(line: &str) -> usize {
    line.char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '-' | '!' | '#' | '.' | ':' | '@'))
        .last()
        .map(|(i, _)| i)
        .unwrap_or(line.len())
}

fn item(label: String, detail: String, body: String, doc: String, range: lsp_types::Range, sort: String) -> CompletionItem {
    CompletionItem {
        label: label.clone(),
        kind: Some(CompletionItemKind::SNIPPET),
        detail: Some(detail),
        documentation: Some(Documentation::MarkupContent(MarkupContent {
            kind: MarkupKind::Markdown,
            value: format!("```\n{doc}\n```"),
        })),
        filter_text: Some(label),
        sort_text: Some(sort),
        insert_text_format: Some(InsertTextFormat::SNIPPET),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text: body })),
        ..Default::default()
    }
}

/// Completions for the word before `offset`: snippets whose prefix starts
/// with it, then an Emmet expansion if the text there is an abbreviation.
pub fn completions(defs: &[Def], emmet: Emmet, rope: &Rope, offset: usize) -> Vec<CompletionItem> {
    let row = rope.offset_to_point(offset).row;
    let line_start = rope.line_start_offset(row);
    let before = rope.slice(line_start..offset).to_string();
    let mut out = Vec::new();
    let end = rope.offset_to_position(offset);

    let ws = word_start(&before);
    let word = &before[ws..];
    // Snippet prefixes are words; `.`/`#` belong to Emmet.
    let word = word.rsplit(['.', '#', ':', '@']).next().unwrap_or(word);
    let wstart = before.len() - word.len();
    if !word.is_empty() {
        let range = lsp_types::Range::new(rope.offset_to_position(line_start + wstart), end);
        let lower = word.to_lowercase();
        for d in defs {
            for p in &d.prefixes {
                if p.to_lowercase().starts_with(&lower) {
                    let preview = gpui_kit::component::input::Snippet::parse(&d.body, &|_| None).text;
                    let detail = if d.description.is_empty() { d.name.clone() } else { format!("{} — {}", d.name, d.description) };
                    // An exact prefix comes first; others after the server's.
                    let sort = if p.eq_ignore_ascii_case(word) { format!("!{p}") } else { format!("~{p}") };
                    out.push(item(p.clone(), detail, d.body.clone(), preview, range, sort));
                }
            }
        }
    }

    let expansion = match emmet {
        Emmet::Html { jsx } => crate::emmet::abbreviation_start(&before)
            .and_then(|s| crate::emmet::expand_html(&before[s..], jsx).map(|e| (s, e))),
        Emmet::Css => {
            let s = word_start(&before);
            let abbr = &before[s..];
            // Only at the start of a declaration: not inside a value.
            let lead = before[..s].trim_end();
            let at_start = lead.is_empty() || lead.ends_with(['{', ';']);
            (at_start && !abbr.is_empty()).then(|| crate::emmet::expand_css(abbr).map(|e| (s, e))).flatten()
        }
        Emmet::Off => None,
    };
    if let Some((s, body)) = expansion {
        let abbr = before[s..].to_string();
        let range = lsp_types::Range::new(rope.offset_to_position(line_start + s), end);
        let preview = gpui_kit::component::input::Snippet::parse(&body, &|_| None).text;
        let mut it = item(abbr.clone(), "Emmet Abbreviation".into(), body, preview, range, format!("!{abbr}"));
        it.filter_text = Some(abbr);
        out.insert(0, it);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Emmet {
    Off,
    Html { jsx: bool },
    Css,
}

impl Emmet {
    pub fn for_file(language: &str, path: &Path) -> Emmet {
        if let Some(jsx) = emmet_html(language, path) {
            Emmet::Html { jsx }
        } else if emmet_css(language) {
            Emmet::Css
        } else {
            Emmet::Off
        }
    }
}

/// The snippet variables QStar answers for a file.
pub fn variable(name: &str, path: Option<&Path>, root: Option<&Path>) -> Option<String> {
    let file = path.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
    let now = chrono_like_now();
    Some(match name {
        "TM_FILENAME" => file?,
        "TM_FILENAME_BASE" => path?.file_stem()?.to_string_lossy().to_string(),
        "TM_DIRECTORY" => path?.parent()?.to_string_lossy().to_string(),
        "TM_FILEPATH" => path?.to_string_lossy().to_string(),
        "RELATIVE_FILEPATH" => path?.strip_prefix(root?).ok()?.to_string_lossy().to_string(),
        "WORKSPACE_NAME" => root?.file_name()?.to_string_lossy().to_string(),
        "WORKSPACE_FOLDER" => root?.to_string_lossy().to_string(),
        "CURRENT_YEAR" => format!("{:04}", now.0),
        "CURRENT_YEAR_SHORT" => format!("{:02}", now.0 % 100),
        "CURRENT_MONTH" => format!("{:02}", now.1),
        "CURRENT_DATE" => format!("{:02}", now.2),
        "CURRENT_HOUR" => format!("{:02}", now.3),
        "CURRENT_MINUTE" => format!("{:02}", now.4),
        "CURRENT_SECOND" => format!("{:02}", now.5),
        "CURRENT_SECONDS_UNIX" => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs()
            .to_string(),
        "UUID" => {
            let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
            let x = n ^ ((std::process::id() as u128) << 64);
            let h = format!("{x:032x}");
            format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
        }
        _ => return None,
    })
}

/// UTC (year, month, day, hour, minute, second) without a date crate.
fn chrono_like_now() -> (i64, u32, u32, u32, u32, u32) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    civil(secs)
}

fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d, (rem / 3600) as u32, (rem % 3600 / 60) as u32, (rem % 60) as u32)
}

/// A starter file for `language`, written when the user first configures
/// snippets for it.
pub fn starter(language: &str) -> String {
    format!(
        "{{\n\t// Your {language} snippets. Each one: a name, the prefix you type, and the body.\n\t// $1, $2… are places Tab moves between; ${{1:text}} gives one a default; $0 is where the cursor ends.\n\t// Example:\n\t// \"Print\": {{\n\t// \t\"prefix\": \"pr\",\n\t// \t\"body\": [\"print($1)\", \"$0\"],\n\t// \t\"description\": \"Print something\"\n\t// }}\n}}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reads_vscode_snippet_files() {
        let text = r#"{
            // a comment
            "Print": { "prefix": ["pr", "print"], "body": ["print($1)", "$0"], "description": "Print it", },
            "Rusty": { "scope": "rust", "prefix": "rr", "body": "x" },
            "Bad": { "body": "no prefix" },
        }"#;
        let all = parse_file(text, None);
        assert_eq!(all.len(), 2);
        let py = parse_file(text, Some("python"));
        assert_eq!(py.len(), 1);
        assert_eq!(py[0].prefixes, vec!["pr", "print"]);
        assert_eq!(py[0].body, "print($1)\n$0");
        assert_eq!(parse_file(text, Some("rust")).len(), 2);
        assert!(parse_file("not json", None).is_empty());
    }

    #[core::prelude::v1::test]
    fn user_snippets_from_a_folder() {
        let dir = std::env::temp_dir().join(format!("qstar-snip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("python.json"), r#"{"A": {"prefix": "aa", "body": "a"}}"#).unwrap();
        std::fs::write(dir.join("all.code-snippets"), r#"{"B": {"prefix": "bb", "body": "b"}, "C": {"scope": "go", "prefix": "cc", "body": "c"}}"#).unwrap();
        let names: Vec<String> = user_in(&dir, "python").into_iter().map(|d| d.name).collect();
        assert_eq!(names, vec!["A", "B"]);
        let names: Vec<String> = user_in(&dir, "go").into_iter().map(|d| d.name).collect();
        assert_eq!(names, vec!["B", "C"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[core::prelude::v1::test]
    fn builtins_parse() {
        for lang in ["rust", "python", "javascript", "typescript", "tsx", "go", "c", "cpp", "java", "bash", "markdown"] {
            for d in builtin(lang) {
                let s = gpui_kit::component::input::Snippet::parse(&d.body, &|_| None);
                assert!(!s.text.contains("${"), "{lang} {}: {}", d.name, s.text);
            }
        }
    }

    #[core::prelude::v1::test]
    fn offers_matching_snippets_and_emmet() {
        let rope = Rope::from("x\n  fo");
        let items = completions(&builtin("rust"), Emmet::Off, &rope, rope.len());
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, vec!["for"]);
        let Some(CompletionTextEdit::Edit(edit)) = &items[0].text_edit else { panic!() };
        assert_eq!(edit.range.start, lsp_types::Position::new(1, 2));

        let rope = Rope::from("<body>ul>li*2");
        let items = completions(&[], Emmet::Html { jsx: false }, &rope, rope.len());
        assert_eq!(items[0].label, "ul>li*2");
        assert_eq!(items[0].detail.as_deref(), Some("Emmet Abbreviation"));

        let rope = Rope::from("a { m10");
        let items = completions(&[], Emmet::Css, &rope, rope.len());
        assert_eq!(items[0].label, "m10");
        let rope = Rope::from("a { color: m10");
        assert!(completions(&[], Emmet::Css, &rope, rope.len()).is_empty());
    }

    fn p(src: &str) -> gpui_kit::component::input::Snippet {
        gpui_kit::component::input::Snippet::parse(src, &|name| (name == "TM_FILENAME").then(|| "a.rs".to_string()))
    }

    #[core::prelude::v1::test]
    fn snippet_syntax() {
        let s = p("hello");
        assert_eq!((s.text.as_str(), s.stops.clone()), ("hello", vec![vec![5..5]]));
        let s = p("fn ${1:name}(${2}) {\n\t$0\n}");
        assert_eq!(s.text, "fn name() {\n\t\n}");
        assert_eq!(s.stops, vec![vec![3..7], vec![8..8], vec![13..13]]);
        let s = p("${1:i} = 0; $1 < n; $1++");
        assert_eq!(s.text, "i = 0; i < n; i++");
        assert_eq!(s.stops[0], vec![0..1, 7..8, 14..15]);
        let s = p("${1:outer ${2:inner}} ${3|a,b|} $TM_FILENAME ${UNKNOWN:dflt} \\$5 \\} $ cost");
        assert_eq!(s.text, "outer inner a a.rs dflt $5 } $ cost");
        assert_eq!(s.stops[0], vec![0..11]);
        assert_eq!(s.stops[1], vec![6..11]);
        assert_eq!(s.stops[2], vec![12..13]);
        assert_eq!(p("${1:abc").text, "${1:abc");
        assert_eq!(p("${TM_FILENAME/(.*)\\..+$/$1/}!").text, "a.rs!");
        let s = p("if x {\n\t$1\n}$0").indented("    ", "  ");
        assert_eq!(s.text, "if x {\n      \n    }");
        assert_eq!(s.stops[0], vec![13..13]);
        assert_eq!(s.stops[1], vec![19..19]);
    }

    #[core::prelude::v1::test]
    fn dates_without_a_date_crate() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(civil(1_798_675_200 + 3_661), (2026, 12, 31, 1, 1, 1));
        assert_eq!(variable("TM_FILENAME_BASE", Some(Path::new("/a/b.rs")), None).as_deref(), Some("b"));
        assert_eq!(variable("RELATIVE_FILEPATH", Some(Path::new("/a/b/c.rs")), Some(Path::new("/a"))).as_deref(), Some("b/c.rs"));
    }
}
