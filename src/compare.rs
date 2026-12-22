//! Comparing two texts: a unified diff the diff tab can show.

/// A unified diff from `old` to `new`, with git-style headers naming them
/// `old_name` and `new_name`; None when they're the same.
pub fn patch(old_name: &str, new_name: &str, old: &str, new: &str) -> Option<String> {
    // Line endings alone don't make two files different to read.
    let old = old.replace("\r\n", "\n");
    let new = new.replace("\r\n", "\n");
    if old == new {
        return None;
    }
    let diff = similar::TextDiff::configure().algorithm(similar::Algorithm::Patience).diff_lines(&old, &new);
    let mut out = format!("diff --git a/{old_name} b/{new_name}\n--- a/{old_name}\n+++ b/{new_name}\n");
    let hunks = diff.unified_diff().context_radius(3).missing_newline_hint(true).to_string();
    // `similar` writes its own ---/+++ lines only when given a header; the
    // hunks start at the first @@.
    let body = hunks.find("@@").map_or(hunks.as_str(), |i| &hunks[i..]);
    out.push_str(body);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// A display name for a path in a diff header: relative to `root` when
/// inside it, with forward slashes, and no spaces (the patch format splits
/// headers on them).
pub fn header_name(path: &std::path::Path, root: Option<&std::path::Path>) -> String {
    let shown = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
    let name = shown.to_string_lossy().replace('\\', "/").replace(' ', "\u{00a0}");
    name.trim_start_matches('/').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::diff::DiffFile;

    #[test]
    fn same_text_has_no_patch() {
        assert!(patch("a", "b", "x\n", "x\n").is_none());
        assert!(patch("a", "b", "x\r\ny\r\n", "x\ny\n").is_none(), "line endings alone are not a difference");
    }

    #[test]
    fn patch_parses_in_the_diff_view() {
        let old = (1..=20).map(|i| format!("line {i}\n")).collect::<String>();
        let new = old.replace("line 3\n", "line three\n").replace("line 18\n", "") + "line 21";
        let p = patch("src/a.rs", "src/a.rs", &old, &new).unwrap();
        let files = DiffFile::parse(&p).expect("the diff view reads it");
        assert_eq!(files.len(), 1);
        assert!(p.contains("-line 3\n+line three\n"), "{p}");
        assert!(p.contains("-line 18\n"), "{p}");
        assert!(p.contains("\\ No newline at end of file"), "{p}");
        assert_eq!(p.lines().filter(|l| l.starts_with("@@")).count(), 2, "two hunks, far apart: {p}");
    }

    #[test]
    fn empty_sides_parse() {
        for (old, new) in [("", "a\nb\n"), ("a\nb\n", "")] {
            let p = patch("x.txt", "y.txt", old, new).unwrap();
            assert_eq!(DiffFile::parse(&p).unwrap().len(), 1, "{p}");
        }
    }

    #[test]
    fn header_names() {
        let root = std::path::Path::new("/w");
        assert_eq!(header_name(std::path::Path::new("/w/src/a b.rs"), Some(root)), "src/a\u{a0}b.rs");
        assert_eq!(header_name(std::path::Path::new("/elsewhere/x.rs"), Some(root)), "elsewhere/x.rs");
    }
}
