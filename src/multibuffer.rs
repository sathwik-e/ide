//! Multibuffers: excerpts of many files in one editable tab.
//!
//! Find in Files, Find All References and the Problems list can open their
//! results as one text: each excerpt is a heading line naming the file and
//! line, then the lines around a result. Edit any of them and save (⌘S): each
//! changed excerpt is written back into its own file, which is checked first
//! to still have the lines the excerpt was made from, so a file changed
//! elsewhere in the meantime is never overwritten.
//!
//! This module is the text side: building the tab's text, reading the edited
//! text back into excerpts, and applying the changes to a file's text.

use std::ops::Range;
use std::path::PathBuf;

/// Lines of context shown above and below each result.
pub const CONTEXT: usize = 2;

/// Marks a heading line; nothing in source code starts a line with it.
const HEADING: &str = "━━ ";

#[derive(Clone, Debug, PartialEq)]
pub struct Excerpt {
    pub path: PathBuf,
    /// As shown: relative to the project.
    pub rel: String,
    /// 0-based first line.
    pub start: usize,
    // Stable across saves so the original text remains valid for Undo.
    anchor: usize,
    /// The file's lines as they were read, without line endings.
    pub lines: Vec<String>,
    /// The file's lines end in `\r\n`.
    pub crlf: bool,
    /// 0-based lines of the results in it, for jumping to them.
    pub hits: Vec<usize>,
}

impl Excerpt {
    pub fn heading(&self) -> String {
        format!("{HEADING}{}:{}", self.rel, self.anchor + 1)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MultiBuffer {
    /// For the tab: what the results are of.
    pub title: String,
    pub excerpts: Vec<Excerpt>,
}

/// One file's results: its text and the 0-based lines of the results.
pub struct FileResults {
    pub path: PathBuf,
    pub rel: String,
    pub text: String,
    pub lines: Vec<usize>,
}

impl MultiBuffer {
    /// Excerpts around each result, `context` lines either side; results
    /// close together share one excerpt.
    pub fn build(title: impl Into<String>, files: Vec<FileResults>, context: usize) -> Self {
        let mut excerpts = Vec::new();
        for f in files {
            let crlf = f.text.contains("\r\n");
            let all: Vec<&str> = split_lines(&f.text);
            if all.is_empty() {
                continue;
            }
            let mut hits = f.lines;
            hits.sort_unstable();
            hits.dedup();
            let mut ranges: Vec<(Range<usize>, Vec<usize>)> = Vec::new();
            for h in hits.into_iter().filter(|&h| h < all.len()) {
                let r = h.saturating_sub(context)..(h + context + 1).min(all.len());
                match ranges.last_mut() {
                    Some((last, hs)) if r.start <= last.end => {
                        last.end = last.end.max(r.end);
                        hs.push(h);
                    }
                    _ => ranges.push((r, vec![h])),
                }
            }
            for (r, hits) in ranges {
                excerpts.push(Excerpt {
                    path: f.path.clone(),
                    rel: f.rel.clone(),
                    start: r.start,
                    anchor: r.start,
                    lines: all[r.clone()].iter().map(|l| l.to_string()).collect(),
                    crlf,
                    hits,
                });
            }
        }
        Self { title: title.into(), excerpts }
    }

    /// The tab's text: each excerpt's heading, then its lines.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for e in &self.excerpts {
            out.push_str(&e.heading());
            out.push('\n');
            for l in &e.lines {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    }

    /// The excerpt and its 0-based file line at 0-based `line` of the text,
    /// for jumping to the source. A heading goes to its first line.
    pub fn source_at(&self, line: usize) -> Option<(&Excerpt, usize)> {
        let mut at = 0;
        for e in &self.excerpts {
            let end = at + 1 + e.lines.len();
            if line < end {
                return Some((e, e.start + line.saturating_sub(at + 1)));
            }
            at = end;
        }
        None
    }

    /// Each excerpt's lines in the edited `text`. An error if a heading was
    /// changed, removed or moved, since then it isn't clear which lines
    /// belong to which file.
    pub fn read(&self, text: &str) -> Result<Vec<Vec<String>>, String> {
        let mut lines: Vec<&str> = text.split('\n').collect();
        if lines.last() == Some(&"") {
            lines.pop();
        }
        let mut out: Vec<Vec<String>> = Vec::with_capacity(self.excerpts.len());
        let mut next = 0;
        for (i, line) in lines.iter().enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if next < self.excerpts.len() && line == self.excerpts[next].heading() {
                out.push(Vec::new());
                next += 1;
            } else if line.starts_with(HEADING) {
                return Err(format!("The heading on line {} was changed. Undo that change, then save again.", i + 1));
            } else if let Some(cur) = out.last_mut() {
                cur.push(line.to_string());
            } else {
                return Err("Text was added above the first heading. Move it under a heading, then save again.".into());
            }
        }
        if next < self.excerpts.len() {
            return Err(format!("The heading for {} is missing. Undo that change, then save again.", self.excerpts[next].heading().trim_start_matches(HEADING)));
        }
        Ok(out)
    }

    /// Map the current row even before saving insertions or deletions.
    pub fn edited_source(&self, text: &str, line: usize) -> Result<Option<(PathBuf, usize)>, String> {
        let rows = self.read(text)?;
        let mut at = 0;
        for (e, body) in self.excerpts.iter().zip(rows) {
            if line <= at + body.len() {
                let offset = line.saturating_sub(at + 1).min(e.lines.len().saturating_sub(1));
                return Ok(Some((e.path.clone(), e.start + offset)));
            }
            at += 1 + body.len();
        }
        Ok(None)
    }

    /// The changed excerpts in `text`, grouped by file: (excerpt index, new
    /// lines).
    pub fn changes(&self, text: &str) -> Result<Vec<(PathBuf, Vec<(usize, Vec<String>)>)>, String> {
        let read = self.read(text)?;
        let mut files: Vec<(PathBuf, Vec<(usize, Vec<String>)>)> = Vec::new();
        for (i, (e, new)) in self.excerpts.iter().zip(read).enumerate() {
            if new == e.lines {
                continue;
            }
            match files.iter_mut().find(|(p, _)| *p == e.path) {
                Some((_, list)) => list.push((i, new)),
                None => files.push((e.path.clone(), vec![(i, new)])),
            }
        }
        Ok(files)
    }

    /// `file` (the file's current text) with excerpts `changes` written in.
    /// An error if the file no longer has an excerpt's original lines.
    pub fn apply(&self, file: &str, changes: &[(usize, Vec<String>)]) -> Result<String, String> {
        // The file's lines with their endings.
        let mut lines: Vec<String> = file.split_inclusive('\n').map(str::to_string).collect();
        let body = |l: &str| l.trim_end_matches('\n').trim_end_matches('\r').to_string();
        let mut order: Vec<&(usize, Vec<String>)> = changes.iter().collect();
        // From the bottom up, so earlier excerpts' line numbers still hold.
        order.sort_by_key(|(i, _)| std::cmp::Reverse(self.excerpts[*i].start));
        for (i, new) in order {
            let e = &self.excerpts[*i];
            let range = e.start..e.start + e.lines.len();
            let now: Option<Vec<String>> = lines.get(range.clone()).map(|ls| ls.iter().map(|l| body(l)).collect());
            if now.as_ref() != Some(&e.lines) {
                return Err(format!("{} changed since the results were made (near line {}). Search again to edit it.", e.rel, e.start + 1));
            }
            let eol = if e.crlf { "\r\n" } else { "\n" };
            // The last line of the file may have no line ending: keep it so.
            let ends_open = range.end == lines.len() && !lines.last().is_some_and(|l| l.ends_with('\n'));
            let n = new.len();
            let text = new
                .iter()
                .enumerate()
                .map(|(k, l)| if ends_open && k + 1 == n { l.clone() } else { format!("{l}{eol}") });
            lines.splice(range, text);
        }
        Ok(lines.concat())
    }

    /// After a save wrote `changes` into `path`: the excerpts hold the new
    /// lines, and later excerpts of that file move by the lines added.
    pub fn saved(&mut self, path: &std::path::Path, changes: &[(usize, Vec<String>)]) {
        let mut shifts: Vec<(usize, isize)> = changes
            .iter()
            .map(|(i, new)| (self.excerpts[*i].start, new.len() as isize - self.excerpts[*i].lines.len() as isize))
            .collect();
        shifts.sort_unstable();
        for (i, new) in changes {
            self.excerpts[*i].lines = new.clone();
        }
        for e in self.excerpts.iter_mut().filter(|e| e.path == path) {
            let by: isize = shifts.iter().filter(|(s, _)| *s < e.start).map(|(_, d)| d).sum();
            e.start = (e.start as isize + by).max(0) as usize;
            e.hits = e.hits.iter().map(|&h| (h as isize + by).max(0) as usize).collect();
        }
    }
}

/// A text's lines without their endings; a final line ending adds no line.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel: &str, text: &str, lines: &[usize]) -> FileResults {
        FileResults { path: PathBuf::from(format!("/p/{rel}")), rel: rel.into(), text: text.into(), lines: lines.to_vec() }
    }

    const A: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";

    #[test]
    fn excerpts_merge_close_results_and_read_back() {
        let mb = MultiBuffer::build("t", vec![file("a.rs", A, &[1, 3, 8]), file("b.rs", "x\ny\n", &[0])], 1);
        let starts: Vec<(usize, usize)> = mb.excerpts.iter().map(|e| (e.start, e.lines.len())).collect();
        assert_eq!(starts, vec![(0, 5), (7, 3), (0, 2)]);
        let text = mb.text();
        assert!(text.starts_with("━━ a.rs:1\none\ntwo\nthree\nfour\nfive\n━━ a.rs:8\n"));
        assert_eq!(mb.changes(&text).unwrap(), vec![]);
        // Jumps: line 0 is a heading (to its first line), line 2 is "two".
        assert_eq!(mb.source_at(2).map(|(e, l)| (e.rel.as_str(), l)), Some(("a.rs", 1)));
        assert_eq!(mb.source_at(6).map(|(e, l)| (e.rel.as_str(), l)), Some(("a.rs", 7)));
    }

    #[test]
    fn edits_go_back_into_each_file() {
        let mut mb = MultiBuffer::build("t", vec![file("a.rs", A, &[1, 8])], 1);
        let text = mb.text().replace("two\n", "TWO\nand a half\n").replace("nine\n", "NINE\n");
        let changes = mb.changes(&text).unwrap();
        assert_eq!(changes.len(), 1);
        let out = mb.apply(A, &changes[0].1).unwrap();
        assert_eq!(out, "one\nTWO\nand a half\nthree\nfour\nfive\nsix\nseven\neight\nNINE\nten\n");
        // After saving, the excerpts match the file and a second edit works.
        let (path, list) = &changes[0];
        mb.saved(path, list);
        assert_eq!(mb.excerpts[1].start, 8);
        // The editor still contains the original heading after a save.
        assert_eq!(mb.text(), text);
        assert!(mb.changes(&text).unwrap().is_empty());
        let text2 = mb.text().replace("NINE\n", "9\n");
        let changes2 = mb.changes(&text2).unwrap();
        let out2 = mb.apply(&out, &changes2[0].1).unwrap();
        assert_eq!(out2, "one\nTWO\nand a half\nthree\nfour\nfive\nsix\nseven\neight\n9\nten\n");
    }

    #[test]
    fn jump_and_undo_across_changed_excerpt_lengths() {
        let mut mb = MultiBuffer::build("t", vec![file("a.rs", A, &[1, 8]), file("b.rs", "b", &[0])], 1);
        let original = mb.text();
        let edited = original.replace("two\n", "a\nb\nc\n");
        assert_eq!(mb.edited_source(&edited, 7).unwrap(), Some((PathBuf::from("/p/a.rs"), 7)));
        let (path, edits) = mb.changes(&edited).unwrap().remove(0);
        let out = mb.apply(A, &edits).unwrap();
        mb.saved(&path, &edits);
        assert_eq!(mb.edited_source(&edited, 7).unwrap(), Some((path, 9)));
        let undo = mb.changes(&original).unwrap();
        assert_eq!(mb.apply(&out, &undo[0].1).unwrap(), A);
    }

    #[test]
    fn crlf_files_and_a_last_line_without_newline() {
        let text = "a\r\nb\r\nc";
        let mb = MultiBuffer::build("t", vec![file("w.txt", text, &[2])], 1);
        let edited = mb.text().replace("c\n", "C\nD\n");
        let changes = mb.changes(&edited).unwrap();
        assert_eq!(mb.apply(text, &changes[0].1).unwrap(), "a\r\nb\r\nC\r\nD");
    }

    #[test]
    fn a_file_changed_elsewhere_is_not_overwritten() {
        let mb = MultiBuffer::build("t", vec![file("a.rs", A, &[4])], 1);
        let edited = mb.text().replace("five\n", "5\n");
        let changes = mb.changes(&edited).unwrap();
        let moved = A.replace("four\n", "four!\n");
        assert!(mb.apply(&moved, &changes[0].1).is_err());
    }

    #[test]
    fn changed_or_missing_headings_are_refused() {
        let mb = MultiBuffer::build("t", vec![file("a.rs", A, &[1]), file("b.rs", A, &[1])], 1);
        let text = mb.text();
        assert!(mb.read(&text.replace("━━ b.rs:1", "━━ b.rs:9")).is_err());
        assert!(mb.read(&text.replace("━━ b.rs:1\n", "")).is_err());
        assert!(mb.read(&format!("stray\n{text}")).is_err());
        // Removing every line of an excerpt is fine: it deletes them.
        let emptied = text.replace("one\ntwo\nthree\n━━ b.rs", "━━ b.rs");
        let read = mb.read(&emptied).unwrap();
        assert!(read[0].is_empty());
    }
}

impl MultiBuffer {
    /// Resolve proposals against the displayed snapshot. No provider-supplied
    /// string is ever used as a filesystem path or a command.
    pub fn proposed_text(&self, original: &str, reply: &str) -> Result<String, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Proposal {
            heading: String,
            before: String,
            after: String,
        }
        if original.len() > 200_000 || reply.len() > 400_000 {
            return Err("The proposal is too large.".into());
        }
        let reply = reply.trim();
        let json = reply.strip_prefix("```json").and_then(|s| s.strip_suffix("```")).unwrap_or(reply);
        let proposals: Vec<Proposal> = serde_json::from_str(json).map_err(|_| "Invalid edit proposal. No edits applied.")?;
        if proposals.len() > 64 {
            return Err("Request at most 64 edits at once.".into());
        }
        let mut bodies = self.read(original)?;
        let mut changes = std::collections::BTreeMap::<usize, Vec<Proposal>>::new();
        for p in proposals {
            let mut ids = self.excerpts.iter().enumerate().filter(|(_, e)| e.heading() == p.heading);
            let (ix, _) = ids.next().ok_or("Unknown excerpt.")?;
            if ids.next().is_some() || p.before.is_empty() || p.after.contains(['\r', '\0']) {
                return Err("Invalid or ambiguous edit.".into());
            }
            changes.entry(ix).or_default().push(p);
        }
        for (ix, group) in changes {
            let mut text = bodies[ix].join("\n");
            let mut edits = Vec::new();
            for p in group {
                let start = text.find(&p.before).ok_or("The proposed text was not found.")?;
                if text.rfind(&p.before) != Some(start) {
                    return Err("The proposed text occurs more than once.".into());
                }
                edits.push((start..start + p.before.len(), p.after));
            }
            edits.sort_by_key(|(range, _)| range.start);
            let mut limit = text.len();
            for (range, after) in edits.into_iter().rev() {
                if range.end > limit { return Err("Proposed edits overlap.".into()); }
                limit = range.start;
                text.replace_range(range, &after);
            }
            bodies[ix] = text.split('\n').map(String::from).collect();
        }
        let mut result = String::new();
        for (e, body) in self.excerpts.iter().zip(bodies) {
            result.push_str(&e.heading());
            result.push('\n');
            for line in body {
                result.push_str(&line);
                result.push('\n');
            }
        }
        if !original.ends_with('\n') && result.ends_with('\n') { result.pop(); }
        self.read(&result)?;
        Ok(result)
    }
}

#[cfg(test)]
mod proposal_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn review_across_two_files_without_disk_access() {
        let m = MultiBuffer::build("test", ["a","b"].into_iter().map(|f| FileResults {
            path: f.into(), rel: f.into(), lines: vec![0], text: "lap = 17".into()
        }).collect(), 2);
        let reply = json!([{"heading":"━━ a:1","before":"17","after":"19"},{"heading":"━━ b:1","before":"lap","after":"laps"}]);
        let text = m.proposed_text(&m.text(), &reply.to_string()).unwrap();
        assert_eq!(m.changes(&text).unwrap().len(), 2);
        assert!(text.contains("lap = 19") && text.contains("laps = 17"));
    }

    #[test]
    fn refuse_ambiguous_overlapping_and_injected_edits() {
        let m = MultiBuffer::build("test", vec![FileResults {
            path:"a".into(), rel:"a".into(), lines:vec![0], text:"aaa race".into()
        }], 2);
        let p = |from:&str, to:&str| json!({"heading":"━━ a:1","before":from,"after":to});
        for edits in [json!([p("aa","b")]), json!([p("race","test"),p("ace","xx")]),
                      json!([p("race","\n━━ b:1")]), json!([p("stale","b")]),
                      json!([{"heading":"━━ ../../b:1","before":"race","after":"test"}])] {
            assert!(m.proposed_text(&m.text(), &edits.to_string()).is_err());
        }
    }
}
