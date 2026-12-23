//! Tests in the open file, and the command that runs one of them or all of
//! them: pytest or unittest, `cargo test`, `go test`, Vitest, Jest and
//! `node --test`. Plain text matching, so it works without a language
//! server; the runner's own output says what passed.

use std::path::{Path, PathBuf};

use regex::Regex;

use crate::runner::Shell;

#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    /// As the runner names it: `test_total`, `Cart::test_total` (pytest),
    /// `TestTotal`, `adds two numbers`.
    pub name: String,
    /// 1-based first line, and the last line of its body.
    pub line: u32,
    pub end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Python,
    Rust,
    Go,
    Js,
}

fn kind(language: &str, path: &Path) -> Option<Kind> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    Some(match (language, ext.as_str()) {
        ("python", _) | (_, "py") => Kind::Python,
        ("rust", _) | (_, "rs") => Kind::Rust,
        ("go", _) | (_, "go") => Kind::Go,
        (_, "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts") => Kind::Js,
        ("javascript" | "typescript" | "tsx", _) => Kind::Js,
        _ => return None,
    })
}

fn indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// Where a block that starts on 0-based line `at` ends (0-based), by
/// indentation, like the breadcrumbs: a closing `}` at its depth is its
/// last line.
fn block_end(lines: &[&str], at: usize) -> usize {
    let depth = indent(lines[at]);
    let mut end = at;
    for (k, line) in lines.iter().enumerate().skip(at + 1) {
        let body = line.trim_start();
        if body.is_empty() {
            continue;
        }
        if indent(line) > depth || body.starts_with(')') || body.starts_with(']') {
            end = k;
            continue;
        }
        if body.starts_with('}') {
            end = k;
        }
        break;
    }
    end
}

/// Whether QStar can find tests in this kind of file at all.
pub fn supported(language: &str, path: &Path) -> bool {
    kind(language, path).is_some()
}

/// The tests in a file, in order.
pub fn find(text: &str, language: &str, path: &Path) -> Vec<Test> {
    let Some(kind) = kind(language, path) else { return Vec::new() };
    let lines: Vec<&str> = text.lines().take(50_000).collect();
    // Breadcrumbs call this on edits and tab changes. Each pattern is
    // compiled on first use of its language and reused on later scans.
    macro_rules! re {
        ($pattern:literal) => {{
            static PATTERN: std::sync::LazyLock<Regex> =
                std::sync::LazyLock::new(|| Regex::new($pattern).unwrap());
            &*PATTERN
        }};
    }
    let mut out = Vec::new();
    match kind {
        Kind::Python => {
            let def = re!(r"^(\s*)(?:async\s+)?def\s+(test\w*)\s*\(");
            let class = re!(r"^(\s*)class\s+(\w+)");
            // The classes around each line, by indentation.
            let mut classes: Vec<(usize, String)> = Vec::new();
            for (i, line) in lines.iter().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let depth = indent(line);
                classes.retain(|(d, _)| *d < depth);
                if let Some(c) = class.captures(line) {
                    classes.push((depth, c[2].to_string()));
                    continue;
                }
                if let Some(c) = def.captures(line) {
                    // Methods only count in Test… classes (what pytest and
                    // unittest collect); functions only at the top.
                    let ok = match classes.last() {
                        Some((_, name)) => name.starts_with("Test") || text.contains("unittest"),
                        None => c[1].is_empty(),
                    };
                    if ok {
                        let mut name: Vec<String> = classes.iter().map(|(_, n)| n.clone()).collect();
                        name.push(c[2].to_string());
                        out.push(Test { name: name.join("::"), line: i as u32 + 1, end: block_end(&lines, i) as u32 + 1 });
                    }
                }
            }
        }
        Kind::Rust => {
            let attr = re!(r"^\s*#\[(?:[\w:]+::)?test\b");
            let func = re!(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)");
            let module = re!(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{");
            // Inline modules around each line: a test's name includes them
            // (`tests::adds`), as cargo names it.
            let mut mods: Vec<(usize, String)> = Vec::new();
            let mut pending = false;
            for (i, line) in lines.iter().enumerate() {
                mods.retain(|(end, _)| *end >= i);
                if let Some(c) = module.captures(line) {
                    mods.push((block_end(&lines, i), c[1].to_string()));
                    pending = false;
                } else if attr.is_match(line) {
                    pending = true;
                } else if pending {
                    if let Some(c) = func.captures(line) {
                        let mut name: Vec<String> = mods.iter().map(|(_, m)| m.clone()).collect();
                        name.push(c[1].to_string());
                        out.push(Test { name: name.join("::"), line: i as u32 + 1, end: block_end(&lines, i) as u32 + 1 });
                        pending = false;
                    } else if !line.trim_start().starts_with("#[") && !line.trim().is_empty() && !line.trim_start().starts_with("//") {
                        pending = false;
                    }
                }
            }
        }
        Kind::Go => {
            let func = re!(r"^func\s+(Test\w*|Benchmark\w+|Example\w*|Fuzz\w+)\s*\(");
            for (i, line) in lines.iter().enumerate() {
                if let Some(c) = func.captures(line) {
                    if c[1].starts_with("Test") {
                        out.push(Test { name: c[1].to_string(), line: i as u32 + 1, end: block_end(&lines, i) as u32 + 1 });
                    }
                }
            }
        }
        Kind::Js => {
            let call = re!(r#"^\s*(?:it|test|describe)(?:\.(?:only|skip|each\([^)]*\)))?\s*\(\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|`([^`$]*)`)"#);
            // Names inside describe blocks are joined by spaces, as Jest
            // and Vitest match `-t`.
            let mut groups: Vec<(usize, usize, String)> = Vec::new();
            for (i, line) in lines.iter().enumerate() {
                groups.retain(|(_, end, _)| *end >= i);
                if let Some(c) = call.captures(line) {
                    let name = c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str().to_string()).unwrap_or_default();
                    let end = block_end(&lines, i);
                    let mut full: Vec<String> = groups.iter().map(|(_, _, n)| n.clone()).collect();
                    full.push(name.clone());
                    out.push(Test { name: full.join(" "), line: i as u32 + 1, end: end as u32 + 1 });
                    if line.trim_start().starts_with("describe") {
                        groups.push((i, end, name));
                    }
                }
            }
        }
    }
    out
}

/// The innermost test around 1-based `line`.
pub fn at(tests: &[Test], line: u32) -> Option<&Test> {
    tests.iter().rev().find(|t| t.line <= line && line <= t.end)
}

fn regex_escape(s: &str) -> String {
    regex::escape(s)
}

/// The nearest folder at or above `from` (not above `stop`) holding one of
/// `names`.
fn nearest(from: &Path, stop: &Path, names: &[&str]) -> Option<PathBuf> {
    let mut dir = Some(from);
    while let Some(d) = dir {
        if names.iter().any(|n| d.join(n).exists()) {
            return Some(d.to_path_buf());
        }
        if d == stop {
            break;
        }
        dir = d.parent();
    }
    None
}

/// What to run: in which folder (a local one), and the command line.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub dir: PathBuf,
    pub command: String,
    /// "test_total", "6 tests in test_cart.py".
    pub label: String,
    /// The program it needs, if QStar should look for it first.
    pub tool: Option<&'static str>,
}

/// How to run `test` (or every test in the file) for the file at `path`,
/// in the project `root`. `shell` is the one that runs it; `here` says that's
/// on this computer, where the project's virtualenv is.
pub fn plan(path: &Path, root: &Path, text: &str, language: &str, test: Option<&Test>, shell: Shell, here: bool) -> Result<Plan, String> {
    let kind = kind(language, path).ok_or("QStar can't run tests in this kind of file yet")?;
    let tests = find(text, language, path);
    if tests.is_empty() {
        return Err("No tests in this file".into());
    }
    let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let label = match test {
        Some(t) => t.name.rsplit("::").next().unwrap_or(&t.name).to_string(),
        None => format!("{} test{} in {file}", tests.len(), if tests.len() == 1 { "" } else { "s" }),
    };
    let parent = path.parent().unwrap_or(root);
    let rel_to = |dir: &Path| path.strip_prefix(dir).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let words = |w: &[&str]| shell.words(&w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let venv = if here { crate::project::project_venv(path, Some(root)) } else { None };
    let venv = venv.map(|p| p.to_string_lossy().to_string());
    let python = venv.as_deref().unwrap_or(if shell == Shell::PowerShell { "python" } else { "python3" });
    let tool = match kind {
        Kind::Python => (venv.is_none()).then_some(crate::project::PYTHON),
        Kind::Rust => Some("cargo"),
        Kind::Go => Some("go"),
        Kind::Js => Some("node"),
    };
    let (dir, command) = match kind {
        Kind::Python => {
            let dir = nearest(parent, root, &["pyproject.toml", "pytest.ini", "setup.cfg", "tox.ini", "conftest.py", "setup.py"]).unwrap_or_else(|| root.to_path_buf());
            let rel = rel_to(&dir);
            let unittest_only = (text.contains("import unittest") || text.contains("from unittest"))
                && !text.contains("pytest")
                && crate::formatter::find_tool("pytest").is_none();
            let command = if unittest_only {
                let module = rel.trim_end_matches(".py").replace('/', ".");
                let id = match test {
                    Some(t) => format!("{module}.{}", t.name.replace("::", ".")),
                    None => module,
                };
                words(&[python, "-m", "unittest", "-v", &id])
            } else {
                let id = match test {
                    Some(t) => format!("{rel}::{}", t.name),
                    None => rel,
                };
                words(&[python, "-m", "pytest", "-q", &id])
            };
            (dir, command)
        }
        Kind::Rust => {
            let dir = nearest(parent, root, &["Cargo.toml"]).ok_or("No Cargo.toml above this file")?;
            let rel = rel_to(&dir);
            let command = match test {
                // Its name, matched exactly at the end of a module path.
                Some(t) => {
                    let module = rust_module(&rel);
                    let filter = if module.is_empty() { t.name.clone() } else { format!("{module}::{}", t.name) };
                    match rel.strip_prefix("tests/") {
                        Some(file) if !file.contains('/') => {
                            words(&["cargo", "test", "--test", file.trim_end_matches(".rs"), &t.name, "--", "--exact"])
                        }
                        // A binary's own tests are named without the crate.
                        _ => words(&["cargo", "test", &filter, "--", "--exact"]),
                    }
                }
                None => match rel.strip_prefix("tests/") {
                    Some(file) if !file.contains('/') => words(&["cargo", "test", "--test", file.trim_end_matches(".rs")]),
                    _ => {
                        let module = rust_module(&rel);
                        if module.is_empty() { words(&["cargo", "test"]) } else { words(&["cargo", "test", &format!("{module}::")]) }
                    }
                },
            };
            (dir, command)
        }
        Kind::Go => {
            let pattern = match test {
                Some(t) => format!("^{}$", regex_escape(&t.name)),
                None => format!("^({})$", tests.iter().map(|t| regex_escape(&t.name)).collect::<Vec<_>>().join("|")),
            };
            (parent.to_path_buf(), words(&["go", "test", "-v", "-run", &pattern, "."]))
        }
        Kind::Js => {
            let node_test = text.contains("node:test");
            let dir = if node_test { parent.to_path_buf() } else { nearest(parent, root, &["package.json"]).ok_or("No package.json above this file")? };
            let rel = rel_to(&dir);
            // A describe block runs every test inside it: their full names
            // start with its name and a space.
            let pattern = test.map(|t| {
                let group = tests.iter().any(|o| o.name.starts_with(&format!("{} ", t.name)));
                if group { format!("^{} ", regex_escape(&t.name)) } else { format!("^{}$", regex_escape(&t.name)) }
            });
            let command = if node_test {
                let file = rel_to(parent);
                match &pattern {
                    Some(p) => words(&["node", "--test", &format!("--test-name-pattern={p}"), &file]),
                    None => words(&["node", "--test", &file]),
                }
            } else {
                let package = std::fs::read_to_string(dir.join("package.json")).unwrap_or_default();
                let runner = if package.contains("\"vitest\"") {
                    "vitest"
                } else if package.contains("\"jest\"") {
                    "jest"
                } else {
                    return Err("No test runner in package.json (Vitest or Jest)".into());
                };
                let mut w = vec!["npx", runner];
                if runner == "vitest" {
                    w.push("run");
                }
                w.push(&rel);
                if let Some(p) = &pattern {
                    w.push("-t");
                    w.push(p);
                }
                words(&w)
            };
            (dir, command)
        }
    };
    Ok(Plan { dir, command, label, tool })
}

/// `src/store/cart.rs` → `store::cart`; `src/lib.rs`, `src/main.rs` → ``;
/// `src/store/mod.rs` → `store`. A binary's own file (`src/bin/tool.rs`,
/// `src/bin/tool/main.rs`) is its crate root, so → ``.
fn rust_module(rel: &str) -> String {
    let Some(inner) = rel.strip_prefix("src/") else { return String::new() };
    if let Some(bin) = inner.strip_prefix("bin/") {
        let parts: Vec<&str> = bin.trim_end_matches(".rs").split('/').collect();
        return match parts.as_slice() {
            [_] | [_, "main"] => String::new(),
            [_, rest @ ..] => rest.iter().filter(|p| **p != "mod").copied().collect::<Vec<_>>().join("::"),
            [] => String::new(),
        };
    }
    let inner = inner.trim_end_matches(".rs");
    let mut parts: Vec<&str> = inner.split('/').collect();
    if matches!(parts.last(), Some(&"mod")) {
        parts.pop();
    }
    if parts.len() == 1 && matches!(parts[0], "lib" | "main") {
        return String::new();
    }
    parts.join("::")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tests: &[Test]) -> Vec<&str> {
        tests.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn finds_tests() {
        let py = "import pytest\n\ndef helper():\n    pass\n\ndef test_total():\n    assert 1\n\nclass TestCart:\n    def test_add(self):\n        assert 1\n\n    def make(self):\n        pass\n\nclass Shop:\n    def test_not_collected(self):\n        pass\n";
        let t = find(py, "python", Path::new("test_cart.py"));
        assert_eq!(names(&t), vec!["test_total", "TestCart::test_add"]);
        assert_eq!(at(&t, 7).map(|t| t.name.as_str()), Some("test_total"));
        assert_eq!(at(&t, 11).map(|t| t.name.as_str()), Some("TestCart::test_add"));
        assert_eq!(at(&t, 14), None);

        let rs = "fn add() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert!(true);\n    }\n\n    #[tokio::test]\n    #[ignore]\n    async fn slow() {}\n}\n";
        let t = find(rs, "rust", Path::new("src/math.rs"));
        assert_eq!(names(&t), vec!["tests::adds", "tests::slow"]);
        assert_eq!(at(&t, 6).map(|t| t.name.as_str()), Some("tests::adds"));

        let go = "package cart\n\nfunc TestTotal(t *testing.T) {\n\tt.Log(1)\n}\n\nfunc BenchmarkX(b *testing.B) {}\n";
        assert_eq!(names(&find(go, "go", Path::new("cart_test.go"))), vec!["TestTotal"]);

        let js = "describe('cart', () => {\n  it(\"adds items\", () => {\n    expect(1).toBe(1);\n  });\n  test.skip(`totals`, () => {});\n});\ntest('alone', () => {});\n";
        let t = find(js, "javascript", Path::new("cart.test.js"));
        assert_eq!(names(&t), vec!["cart", "cart adds items", "cart totals", "alone"]);
        assert_eq!(at(&t, 3).map(|t| t.name.as_str()), Some("cart adds items"));
        assert_eq!(at(&t, 7).map(|t| t.name.as_str()), Some("alone"));
    }

    #[test]
    fn plans_commands() {
        let base = std::env::temp_dir().join(format!("qstar-testing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("app/tests")).unwrap();
        std::fs::create_dir_all(base.join("app/src/store")).unwrap();
        std::fs::create_dir_all(base.join("web/src")).unwrap();
        std::fs::write(base.join("app/Cargo.toml"), "").unwrap();
        std::fs::write(base.join("web/package.json"), r#"{"devDependencies":{"vitest":"1"}}"#).unwrap();
        std::fs::write(base.join("pyproject.toml"), "").unwrap();
        let sh = Shell::Posix;

        let rs = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n";
        let p = base.join("app/src/store/cart.rs");
        let t = find(rs, "rust", &p);
        let one = plan(&p, &base, rs, "rust", t.first(), sh, true).unwrap();
        assert_eq!((one.dir.clone(), one.command.as_str(), one.label.as_str()), (base.join("app"), "cargo test store::cart::tests::adds -- --exact", "adds"));
        assert_eq!(plan(&p, &base, rs, "rust", None, sh, true).unwrap().command, "cargo test store::cart::");
        let bin = base.join("app/src/bin/tool.rs");
        assert_eq!(plan(&bin, &base, rs, "rust", find(rs, "rust", &bin).first(), sh, true).unwrap().command, "cargo test tests::adds -- --exact");
        let it = base.join("app/tests/api.rs");
        let top = "#[test]\nfn adds() {}\n";
        let t = find(top, "rust", &it);
        assert_eq!(plan(&it, &base, top, "rust", t.first(), sh, true).unwrap().command, "cargo test --test api adds -- --exact");

        let py = "def test_total():\n    pass\n\nclass TestCart:\n    def test_add(self):\n        pass\n";
        let p = base.join("tests/test_cart.py");
        let t = find(py, "python", &p);
        let one = plan(&p, &base, py, "python", t.get(1), sh, true).unwrap();
        assert_eq!((one.dir.clone(), one.command.as_str(), one.label.as_str()), (base.clone(), "python3 -m pytest -q tests/test_cart.py::TestCart::test_add", "test_add"));
        assert_eq!(plan(&p, &base, py, "python", None, sh, true).unwrap().label, "2 tests in test_cart.py");

        let go = "func TestA(t *testing.T) {}\nfunc TestB(t *testing.T) {}\n";
        let p = base.join("pkg/a_test.go");
        assert_eq!(plan(&p, &base, go, "go", None, sh, true).unwrap().command, "go test -v -run '^(TestA|TestB)$' .");

        let js = "it('adds (2) items', () => {});\n";
        let p = base.join("web/src/cart.test.ts");
        let t = find(js, "typescript", &p);
        let one = plan(&p, &base, js, "typescript", t.first(), sh, true).unwrap();
        assert_eq!((one.dir.clone(), one.command.as_str()), (base.join("web"), r"npx vitest run src/cart.test.ts -t '^adds \(2\) items$'"));

        let js = "describe('cart', () => {\n  it('adds', () => {});\n});\n";
        let t = find(js, "typescript", &p);
        assert_eq!(plan(&p, &base, js, "typescript", t.first(), sh, true).unwrap().command, "npx vitest run src/cart.test.ts -t '^cart '");
        assert_eq!(plan(&p, &base, js, "typescript", t.get(1), sh, true).unwrap().command, "npx vitest run src/cart.test.ts -t '^cart adds$'");

        assert!(plan(&base.join("notes.txt"), &base, "", "text", None, sh, true).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
