//! Path Intellisense: completes file and folder names inside strings that
//! start like a path (`./`, `../`, `~/`, `/`), relative to the file.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

/// A path being typed: where its last segment starts (byte offset in the
/// line), the directory to list, and the partial name typed so far.
#[derive(Debug, PartialEq)]
pub struct PathContext {
    pub dir: PathBuf,
    pub partial: String,
    /// Byte range of `partial` within the line.
    pub replace: Range<usize>,
    /// `import x from "./a"` — completions drop JS/TS extensions.
    pub is_import: bool,
}

/// Find a path being typed at `col` (byte offset) in `line`.
pub fn context(line: &str, col: usize, file: &Path, root: Option<&Path>) -> Option<PathContext> {
    let before = line.get(..col)?;
    // The string the cursor is in: back to the nearest opening quote.
    let quote_at = before.rfind(['"', '\'', '`'])?;
    let quote = before.as_bytes()[quote_at];
    // An even number of that quote before it means we're inside a string.
    if before[..quote_at].bytes().filter(|b| *b == quote).count() % 2 == 1 {
        return None;
    }
    let typed = &before[quote_at + 1..];
    if typed.contains(['\n', '\r']) {
        return None;
    }
    let base_dir = file.parent()?;
    let (anchor, rest): (PathBuf, &str) = if let Some(rest) = typed.strip_prefix("~/") {
        (dirs::home_dir()?, rest)
    } else if typed.starts_with("./") || typed.starts_with("../") {
        (base_dir.to_path_buf(), typed)
    } else if let Some(rest) = typed.strip_prefix('/') {
        // Web files mean the site root; elsewhere it's the filesystem root.
        let web = matches!(
            file.extension().and_then(|e| e.to_str()).unwrap_or(""),
            "html" | "htm" | "css" | "scss" | "less" | "js" | "jsx" | "ts" | "tsx" | "vue" | "svelte" | "astro" | "md"
        );
        match (web, root) {
            (true, Some(root)) => (root.to_path_buf(), rest),
            _ => (PathBuf::from("/"), rest),
        }
    } else {
        return None;
    };
    let (dir_part, partial) = match rest.rfind('/') {
        Some(slash) => (&rest[..slash + 1], &rest[slash + 1..]),
        None => ("", rest),
    };
    let dir = anchor.join(dir_part);
    let replace_start = col - partial.len();
    let trimmed = line.trim_start();
    let is_import = trimmed.starts_with("import ")
        || trimmed.starts_with("export ")
        || line.contains("require(")
        || line.contains("import(")
        || trimmed.starts_with("from ");
    Some(PathContext { dir, partial: partial.to_string(), replace: replace_start..col, is_import })
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    /// What to insert (dirs get a trailing `/`; imports drop `.js`/`.ts`).
    pub insert: String,
}

/// Entries of `ctx.dir` matching the partial name (case-insensitive prefix).
/// Dotfiles only show once the partial starts with `.`; folders come first.
pub fn entries(ctx: &PathContext) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(&ctx.dir) else { return Vec::new() };
    let partial = ctx.partial.to_lowercase();
    let mut out: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && !partial.starts_with('.') {
                return None;
            }
            if !name.to_lowercase().starts_with(&partial) || name == ".DS_Store" {
                return None;
            }
            let is_dir = e.file_type().ok()?.is_dir()
                || (e.file_type().ok()?.is_symlink() && e.path().is_dir());
            let insert = if is_dir {
                format!("{name}/")
            } else if ctx.is_import {
                strip_import_ext(&name).to_string()
            } else {
                name.clone()
            };
            Some(Entry { name, is_dir, insert })
        })
        .collect();
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out.truncate(200);
    out
}

fn strip_import_ext(name: &str) -> &str {
    for ext in [".js", ".ts", ".jsx", ".tsx", ".mjs", ".mts"] {
        if let Some(stem) = name.strip_suffix(ext)
            && !stem.ends_with(".d")
        {
            return stem;
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qstar-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/components")).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("src/main.ts"), "").unwrap();
        std::fs::write(dir.join("src/Mailer.tsx"), "").unwrap();
        std::fs::write(dir.join("src/.env"), "").unwrap();
        std::fs::write(dir.join("assets/logo.png"), "").unwrap();
        dir
    }

    #[core::prelude::v1::test]
    fn completes_relative_paths() {
        let dir = tmp();
        let file = dir.join("src/index.ts");
        let line = "import { x } from './ma";
        let ctx = context(line, line.len(), &file, Some(&dir)).unwrap();
        assert_eq!(ctx.partial, "ma");
        assert_eq!(&line[ctx.replace.clone()], "ma");
        let names: Vec<String> = entries(&ctx).into_iter().map(|e| e.insert).collect();
        assert_eq!(names, vec!["Mailer", "main"]);

        let line = "<img src=\"../assets/";
        let ctx = context(line, line.len(), &dir.join("src/page.html"), Some(&dir)).unwrap();
        let e = entries(&ctx);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].insert, "logo.png");

        // Folders first with a slash; dotfiles hidden until asked for.
        let line = "x = \"./";
        let ctx = context(line, line.len(), &dir.join("src/a.py"), None).unwrap();
        let names: Vec<String> = entries(&ctx).into_iter().map(|e| e.insert).collect();
        assert_eq!(names, vec!["components/", "Mailer.tsx", "main.ts"]);
        let line = "x = \"./.e";
        let ctx = context(line, line.len(), &dir.join("src/a.py"), None).unwrap();
        assert_eq!(entries(&ctx)[0].name, ".env");

        // Site-root paths in web files.
        let line = "<link href='/ass";
        let ctx = context(line, line.len(), &dir.join("src/p.html"), Some(&dir)).unwrap();
        assert_eq!(entries(&ctx)[0].insert, "assets/");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[core::prelude::v1::test]
    fn ignores_non_paths_and_closed_strings() {
        let file = Path::new("/tmp/x.js");
        assert!(context("let s = \"hello", 14, file, None).is_none());
        assert!(context("let s = \"./a\" + b", 17, file, None).is_none());
        assert!(context("let s = ./a", 11, file, None).is_none());
    }
}
