//! Line-level git features: blame for one line (inline, GitLens-style) and
//! changed-line markers against HEAD (gutter).

use std::{
    io::Write as _,
    path::Path,
    process::Stdio,
    time::{SystemTime, UNIX_EPOCH},
};

/// The repository root containing `path`, if any.
pub fn repo_root(path: &Path) -> Option<std::path::PathBuf> {
    let dir = path.parent()?;
    let out = crate::git::command(dir)
        .args(["rev-parse", "--show-toplevel"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

/// The committed (HEAD) contents of `path`, or `None` when it isn't tracked.
pub fn head_contents(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    let out = crate::git::read_only(root)
        .args(["show", "--no-textconv", &format!("HEAD:{rel}")])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Modified,
    /// Lines were removed just before this line.
    Deleted,
}

/// Changed lines of `current` compared with `base`: (0-based line range, kind).
/// A `Deleted` entry has an empty range at the line after the removal.
pub fn changed_lines(base: &str, current: &str) -> Vec<(std::ops::Range<usize>, Change)> {
    use similar::{DiffOp, TextDiff};
    let diff = TextDiff::configure()
        .algorithm(similar::Algorithm::Myers)
        .timeout(std::time::Duration::from_millis(200))
        .diff_lines(base, current);
    let mut out = Vec::new();
    for op in diff.ops() {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Insert { new_index, new_len, .. } => out.push((new_index..new_index + new_len, Change::Added)),
            DiffOp::Delete { new_index, .. } => out.push((new_index..new_index, Change::Deleted)),
            DiffOp::Replace { new_index, new_len, .. } => out.push((new_index..new_index + new_len, Change::Modified)),
        }
    }
    out
}

/// One changed region: lines `new` of the current text replaced lines `old`
/// of the committed text (0-based, half-open; either may be empty).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: std::ops::Range<usize>,
    pub new: std::ops::Range<usize>,
}

impl Hunk {
    pub fn kind(&self) -> Change {
        match (self.old.is_empty(), self.new.is_empty()) {
            (true, _) => Change::Added,
            (false, true) => Change::Deleted,
            _ => Change::Modified,
        }
    }

    /// Whether clicking the gutter at `line` (0-based) means this hunk. A
    /// deletion's marker sits on the boundary above line `new.start`.
    pub fn touches(&self, line: usize) -> bool {
        if self.new.is_empty() {
            line == self.new.start || line + 1 == self.new.start
        } else {
            self.new.contains(&line)
        }
    }
}

/// The changed regions between `base` and `current`, in order.
pub fn hunks(base: &str, current: &str) -> Vec<Hunk> {
    use similar::{DiffOp, TextDiff};
    let diff = TextDiff::configure()
        .algorithm(similar::Algorithm::Myers)
        .timeout(std::time::Duration::from_millis(200))
        .diff_lines(base, current);
    let mut out: Vec<Hunk> = Vec::new();
    for op in diff.ops() {
        let hunk = match *op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Insert { old_index, new_index, new_len } => Hunk { old: old_index..old_index, new: new_index..new_index + new_len },
            DiffOp::Delete { old_index, old_len, new_index } => Hunk { old: old_index..old_index + old_len, new: new_index..new_index },
            DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                Hunk { old: old_index..old_index + old_len, new: new_index..new_index + new_len }
            }
        };
        // Adjacent operations (a delete next to an insert) are one change.
        if let Some(last) = out.last_mut()
            && last.old.end == hunk.old.start
            && last.new.end == hunk.new.start
        {
            last.old.end = hunk.old.end;
            last.new.end = hunk.new.end;
            continue;
        }
        out.push(hunk);
    }
    out
}

/// Byte offset where line `line` (0-based) starts; the text length past the end.
pub fn line_offset(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n').nth(line - 1).map(|(i, _)| i + 1).unwrap_or(text.len())
}

/// The lines of `text` in `lines`, as one string (newlines included).
pub fn slice_lines<'a>(text: &'a str, lines: &std::ops::Range<usize>) -> &'a str {
    &text[line_offset(text, lines.start)..line_offset(text, lines.end)]
}

/// The edit that puts the committed lines back: (byte range in `current`,
/// replacement).
pub fn revert_edit(base: &str, current: &str, hunk: &Hunk) -> (std::ops::Range<usize>, String) {
    let range = line_offset(current, hunk.new.start)..line_offset(current, hunk.new.end);
    (range, slice_lines(base, &hunk.old).to_string())
}

/// `base` with one hunk of `current` put in: what the index holds after
/// staging just that change.
pub fn apply_hunk(base: &str, current: &str, hunk: &Hunk) -> String {
    let mut out = String::with_capacity(base.len() + current.len() / 4);
    out.push_str(&base[..line_offset(base, hunk.old.start)]);
    out.push_str(slice_lines(current, &hunk.new));
    out.push_str(&base[line_offset(base, hunk.old.end)..]);
    out
}

/// What's staged for `path`: its bytes in the index, or `None` when it
/// isn't in the index.
pub fn index_contents(root: &Path, path: &Path) -> Option<Vec<u8>> {
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
    let out = crate::git::read_only(root)
        .args(["show", "--no-textconv", &format!(":{rel}")])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Put `text` in the index as `path`'s staged contents, leaving the file on
/// disk as it is. Clean filters (line endings, LFS) apply as for `git add`.
pub fn stage_contents(root: &Path, path: &Path, text: &[u8]) -> Result<(), String> {
    let rel = path.strip_prefix(root).map_err(|_| "not in this repository".to_string())?.to_string_lossy().replace('\\', "/");
    let listed = crate::git::run(root, &["ls-files", "-s", "--", &rel])?;
    let mode = listed.split_whitespace().next().filter(|m| m.len() == 6).unwrap_or("100644").to_string();
    let mut child = crate::git::command(root)
        .args(["hash-object", "-w", "--stdin", "--path", &rel])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child.stdin.take().ok_or("no stdin")?.write_all(text).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    crate::git::run(root, &["update-index", "--cacheinfo", &format!("{mode},{sha},{rel}")]).map(|_| ())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blame {
    pub author: String,
    pub time: i64,
    pub summary: String,
    pub uncommitted: bool,
}

/// Blame one line (1-based) of the buffer's current text. The text is passed
/// on stdin so unsaved edits are accounted for.
pub fn blame_line(root: &Path, path: &Path, line: u32, text: &str) -> Option<Blame> {
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().to_string();
    let mut child = crate::git::read_only(root)
        .args(["blame", "--porcelain", "--no-textconv", "-L", &format!("{line},{line}"), "--contents", "-", "--", &rel])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    {
        let mut stdin = child.stdin.take()?;
        let text = text.to_string();
        // Write from a thread so a large file can't deadlock on a full pipe.
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_porcelain(&String::from_utf8_lossy(&out.stdout), &user_email(root))
}

/// The email git would author commits with here (honours GIT_AUTHOR_*
/// environment variables and every config level).
fn user_email(root: &Path) -> String {
    let ident = crate::git::command(root)
        .args(["var", "GIT_AUTHOR_IDENT"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    match (ident.find('<'), ident.find('>')) {
        (Some(a), Some(b)) if b > a => ident[a + 1..b].trim().to_lowercase(),
        _ => String::new(),
    }
}

/// `me` is the current user's email; their lines say "You".
fn parse_porcelain(out: &str, me: &str) -> Option<Blame> {
    let mut lines = out.lines();
    let sha = lines.next()?.split_whitespace().next()?.to_string();
    let uncommitted = sha.chars().all(|c| c == '0');
    let (mut author, mut time, mut summary, mut mail) = (String::new(), 0i64, String::new(), String::new());
    for l in lines {
        if let Some(v) = l.strip_prefix("author-mail ") {
            mail = v.trim_matches(['<', '>']).trim().to_lowercase();
        } else if let Some(v) = l.strip_prefix("author ") {
            author = v.to_string();
        } else if let Some(v) = l.strip_prefix("author-time ") {
            time = v.parse().unwrap_or(0);
        } else if let Some(v) = l.strip_prefix("summary ") {
            summary = v.to_string();
        } else if l.starts_with('\t') {
            break;
        }
    }
    if !me.is_empty() && mail == me {
        author = "You".into();
    }
    Some(Blame { author, time, summary, uncommitted })
}

/// "3 days ago", "just now"…
pub fn relative_time(then: i64, now: i64) -> String {
    let secs = (now - then).max(0);
    let (n, unit) = match secs {
        s if s < 45 => return "just now".into(),
        s if s < 3600 => ((s + 30) / 60, "minute"),
        s if s < 86_400 => ((s + 1800) / 3600, "hour"),
        s if s < 86_400 * 30 => ((s + 43_200) / 86_400, "day"),
        s if s < 86_400 * 365 => ((s + 86_400 * 15) / (86_400 * 30), "month"),
        s => ((s + 86_400 * 182) / (86_400 * 365), "year"),
    };
    let n = n.max(1);
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

impl Blame {
    pub fn label(&self) -> String {
        if self.uncommitted {
            return "You • Uncommitted changes".into();
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let summary: String = self.summary.chars().take(80).collect();
        format!("{}, {} • {}", self.author, relative_time(self.time, now), summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn changed_lines_classifies_edits() {
        let base = "a\nb\nc\nd\n";
        assert_eq!(changed_lines(base, "a\nB\nc\nd\n"), vec![(1..2, Change::Modified)]);
        assert_eq!(changed_lines(base, "a\nb\nx\ny\nc\nd\n"), vec![(2..4, Change::Added)]);
        assert_eq!(changed_lines(base, "a\nd\n"), vec![(1..1, Change::Deleted)]);
        assert!(changed_lines(base, base).is_empty());
    }

    #[core::prelude::v1::test]
    fn applying_one_hunk_keeps_the_others_out() {
        let base = "a\nb\nc\nd\n";
        let current = "a\nB\nc\nD";
        let h = hunks(base, current);
        assert_eq!(h.len(), 2);
        assert_eq!(apply_hunk(base, current, &h[0]), "a\nB\nc\nd\n");
        assert_eq!(apply_hunk(base, current, &h[1]), "a\nb\nc\nD", "the last line, without its newline");
        let added = hunks("x\n", "x\ny\n");
        assert_eq!(apply_hunk("x\n", "x\ny\n", &added[0]), "x\ny\n");
        let gone = hunks("x\ny\nz\n", "x\nz\n");
        assert_eq!(apply_hunk("x\ny\nz\n", "x\nz\n", &gone[0]), "x\nz\n");
    }

    #[test]
    fn hunks_revert_to_the_committed_text() {
        let cases = [
            ("a\nb\nc\nd\n", "a\nB\nc\nd\n"),
            ("a\nb\nc\nd\n", "a\nb\nx\ny\nc\nd\n"),
            ("a\nb\nc\nd\n", "a\nd\n"),
            ("a\nb\nc", "a\nb"),
            ("a\nb", "a\nb\nc\n"),
            ("one\ntwo\nthree\n", ""),
            ("", "new\nfile\n"),
            ("x\ny\nz\n", "X\ny\nZ\nw\n"),
        ];
        for (base, current) in cases {
            let all = hunks(base, current);
            assert!(!all.is_empty(), "{base:?} -> {current:?}");
            // Reverting every hunk, last first, gives the committed text back.
            let mut text = current.to_string();
            for hunk in all.iter().rev() {
                let (range, with) = revert_edit(base, &text, hunk);
                text.replace_range(range, &with);
            }
            assert_eq!(text, base, "{current:?}");
            // Reverting any single hunk removes exactly that one.
            for (i, hunk) in all.iter().enumerate() {
                let mut one = current.to_string();
                let (range, with) = revert_edit(base, &one, hunk);
                one.replace_range(range, &with);
                assert_eq!(hunks(base, &one).len(), all.len() - 1, "hunk {i} of {current:?}");
            }
        }
        let h = hunks("a\nb\nc\nd\n", "a\nd\n");
        assert_eq!(h, vec![Hunk { old: 1..3, new: 1..1 }]);
        assert_eq!(h[0].kind(), Change::Deleted);
        assert!(h[0].touches(0) && h[0].touches(1) && !h[0].touches(2));
        assert_eq!(slice_lines("a\nb\nc\nd\n", &(1..3)), "b\nc\n");
    }

    #[core::prelude::v1::test]
    fn porcelain_and_times() {
        let out = "abc123 1 1 1\nauthor Ada\nauthor-mail <Ada@Example.com>\nauthor-time 1700000000\nsummary Fix the thing\n\tcode\n";
        let b = parse_porcelain(out, "ada@example.com").unwrap();
        assert_eq!((b.author.as_str(), b.time, b.summary.as_str(), b.uncommitted), ("You", 1700000000, "Fix the thing", false));
        let b = parse_porcelain("0000000000000000000000000000000000000000 1 1 1\nauthor Not Committed Yet\n", "").unwrap();
        assert!(b.uncommitted);
        assert_eq!(relative_time(0, 10), "just now");
        assert_eq!(relative_time(0, 3 * 86_400), "3 days ago");
        assert_eq!(relative_time(0, 3600), "1 hour ago");
        assert_eq!(relative_time(0, 400 * 86_400), "1 year ago");
    }

    #[core::prelude::v1::test]
    fn blame_and_head_on_a_real_repo() {
        let dir = std::env::temp_dir().join(format!("qstar-blame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            assert!(std::process::Command::new("git").args(args).current_dir(&dir).output().unwrap().status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "user.name", "Tester"]);
        git(&["config", "user.email", "t@example.com"]);
        std::fs::write(dir.join("f.txt"), "one\ntwo\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first commit"]);
        let root = repo_root(&dir.join("f.txt")).unwrap();
        let file = root.join("f.txt");
        assert_eq!(head_contents(&root, &file).as_deref(), Some("one\ntwo\n"));
        let b = blame_line(&root, &file, 2, "one\ntwo\nthree\n").unwrap();
        // Whoever git says the current author is, their own commit is "You".
        assert_eq!((b.author.as_str(), b.summary.as_str()), ("You", "first commit"));
        assert!(parse_porcelain("abc 1 1 1\nauthor Bob\nauthor-mail <bob@x.org>\n", "me@x.org").unwrap().author == "Bob");
        let b = blame_line(&root, &file, 3, "one\ntwo\nthree\n").unwrap();
        assert!(b.uncommitted);
        assert!(head_contents(&root, &root.join("untracked.txt")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
