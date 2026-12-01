//! EditorConfig support (https://editorconfig.org): indentation, trailing
//! whitespace and final newline settings from `.editorconfig` files.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Props {
    /// `Some(true)` for tabs, `Some(false)` for spaces.
    pub hard_tabs: Option<bool>,
    pub indent_size: Option<usize>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
}

struct Section {
    pattern: regex::Regex,
    props: Vec<(String, String)>,
}

struct File {
    root: bool,
    dir: PathBuf,
    sections: Vec<Section>,
}

fn parse(text: &str, dir: &Path) -> File {
    let mut file = File { root: false, dir: dir.to_path_buf(), sections: Vec::new() };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let glob = &line[1..line.len() - 1];
            if let Some(pattern) = glob_regex(glob) {
                file.sections.push(Section { pattern, props: Vec::new() });
            } else {
                // Keep section boundaries even when a pattern can't be compiled,
                // so its properties don't leak into the previous section.
                file.sections.push(Section { pattern: regex::Regex::new("$^").unwrap(), props: Vec::new() });
            }
            continue;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else { continue };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        match file.sections.last_mut() {
            Some(section) => section.props.push((key, value)),
            None if key == "root" => file.root = value == "true",
            None => {}
        }
    }
    file
}

/// Translate an EditorConfig glob to a regex over `/`-separated relative paths.
fn glob_regex(glob: &str) -> Option<regex::Regex> {
    let has_slash = glob.contains('/');
    let glob = glob.strip_prefix('/').unwrap_or(glob);
    let mut re = String::from(if has_slash { "^" } else { "^(?:.*/)?" });
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    let mut braces = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '*' if chars.get(i + 1) == Some(&'*') => {
                re.push_str(".*");
                i += 1;
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '[' => {
                let close = chars[i..].iter().position(|c| *c == ']').map(|p| i + p)?;
                let mut class: String = chars[i + 1..close].iter().collect();
                if let Some(rest) = class.strip_prefix('!') {
                    class = format!("^{rest}");
                }
                re.push('[');
                re.push_str(&class.replace('\\', "\\\\"));
                re.push(']');
                i = close;
            }
            '{' => {
                // {1..3} numeric ranges.
                if let Some(close) = chars[i..].iter().position(|c| *c == '}').map(|p| i + p) {
                    let inner: String = chars[i + 1..close].iter().collect();
                    if let Some((a, b)) = inner.split_once("..")
                        && let (Ok(a), Ok(b)) = (a.parse::<i64>(), b.parse::<i64>())
                    {
                        let alts: Vec<String> = (a.min(b)..=a.max(b)).take(1000).map(|n| n.to_string()).collect();
                        re.push_str(&format!("(?:{})", alts.join("|")));
                        i = close + 1;
                        continue;
                    }
                    if !inner.contains(',') {
                        re.push_str(&regex::escape(&format!("{{{inner}}}")));
                        i = close + 1;
                        continue;
                    }
                }
                braces += 1;
                re.push_str("(?:");
            }
            ',' if braces > 0 => re.push('|'),
            '}' if braces > 0 => {
                braces -= 1;
                re.push(')');
            }
            '\\' if i + 1 < chars.len() => {
                re.push_str(&regex::escape(&chars[i + 1].to_string()));
                i += 1;
            }
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    if braces > 0 {
        return None;
    }
    re.push('$');
    regex::Regex::new(&re).ok()
}

/// Resolve the properties for `path`, reading `.editorconfig` files from its
/// folder upwards until one says `root = true`.
pub fn resolve(path: &Path) -> Props {
    let mut files = Vec::new();
    let mut dir = path.parent();
    while let Some(d) = dir {
        if let Ok(text) = std::fs::read_to_string(d.join(".editorconfig")) {
            let file = parse(&text, d);
            let root = file.root;
            files.push(file);
            if root {
                break;
            }
        }
        dir = d.parent();
    }
    // Apply the outermost first so nearer files win; later sections win too.
    let mut merged: Vec<(String, String)> = Vec::new();
    for file in files.iter().rev() {
        let Ok(rel) = path.strip_prefix(&file.dir) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        for section in &file.sections {
            if section.pattern.is_match(&rel) {
                merged.extend(section.props.iter().cloned());
            }
        }
    }
    let get = |key: &str| merged.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let bool_of = |v: Option<&str>| match v {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    };
    let hard_tabs = match get("indent_style") {
        Some("tab") => Some(true),
        Some("space") => Some(false),
        _ => None,
    };
    let tab_width = get("tab_width").and_then(|v| v.parse::<usize>().ok());
    let indent_size = match get("indent_size") {
        Some("tab") => tab_width,
        Some(v) => v.parse::<usize>().ok().or(tab_width),
        None => tab_width,
    }
    .filter(|n| (1..=16).contains(n));
    Props {
        hard_tabs,
        indent_size,
        trim_trailing_whitespace: bool_of(get("trim_trailing_whitespace")),
        insert_final_newline: bool_of(get("insert_final_newline")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn globs() {
        let m = |g: &str, p: &str| glob_regex(g).unwrap().is_match(p);
        assert!(m("*", "a/b/c.rs"));
        assert!(m("*.py", "src/x.py"));
        assert!(!m("*.py", "src/x.pyc"));
        assert!(m("*.{js,ts}", "web/app.ts"));
        assert!(m("{package.json,.travis.yml}", "package.json"));
        assert!(m("lib/**.js", "lib/a/b.js"));
        assert!(!m("lib/**.js", "src/lib/a.js"));
        assert!(m("Makefile", "sub/Makefile"));
        assert!(m("file{1..3}.txt", "file2.txt"));
        assert!(!m("file{1..3}.txt", "file4.txt"));
        assert!(m("[!a]bc", "xbc"));
    }

    #[core::prelude::v1::test]
    fn resolves_nested_files_with_root() {
        let base = std::env::temp_dir().join(format!("qstar-ec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("proj/src")).unwrap();
        // An outer file that must be ignored because proj is root.
        std::fs::write(base.join(".editorconfig"), "[*]\nindent_size = 8\n").unwrap();
        std::fs::write(
            base.join("proj/.editorconfig"),
            "root = true\n\n[*]\nindent_style = space\nindent_size = 4\ntrim_trailing_whitespace = true\n\n[Makefile]\nindent_style = tab\n\n[*.md]\ntrim_trailing_whitespace = false\n",
        )
        .unwrap();
        std::fs::write(base.join("proj/src/.editorconfig"), "[*.js]\nindent_size = 2\ninsert_final_newline = true\n").unwrap();
        let js = resolve(&base.join("proj/src/app.js"));
        assert_eq!(js, Props { hard_tabs: Some(false), indent_size: Some(2), trim_trailing_whitespace: Some(true), insert_final_newline: Some(true) });
        let mk = resolve(&base.join("proj/Makefile"));
        assert_eq!(mk.hard_tabs, Some(true));
        assert_eq!(mk.indent_size, Some(4));
        assert_eq!(resolve(&base.join("proj/README.md")).trim_trailing_whitespace, Some(false));
        let _ = std::fs::remove_dir_all(&base);
    }
}
