//! QStar patch: asking a language server about a long file a part at a time.
//!
//! Working out the colors or the type hints of all of a 12,000-line file takes
//! rust-analyzer a second or two and close to 100 MB, and it has to be done
//! again after every edit. The reader sees 50 lines of it. So a long file is
//! asked about where it is on screen, and some way ahead of that, so that
//! scrolling finds the answers already there.

use std::ops::Range;

use ropey::Rope;

use crate::input::RopeExt as _;

/// Files up to this many lines are asked about whole: that is quick, and
/// every place in them is ready before it is looked at.
pub(crate) const WHOLE_LINES: usize = 2_000;

/// Rows on screen with fewer hidden (folded) rows than this between them are
/// asked about in one go.
const JOIN_ROWS: usize = 40;

/// Which parts of a text a language server has answered for.
#[derive(Default, Debug)]
pub(crate) struct Parts {
    /// Answered at some time. The answers have moved with the edits since.
    known: Vec<Range<usize>>,
    /// Answered since the last edit.
    fresh: Vec<Range<usize>>,
    /// Goes up whenever an answer on its way would be for something else.
    revision: u64,
}

impl Parts {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The bytes to ask about next, in whole lines. `None`: nothing for now.
    ///
    /// `shown` holds the rows on screen, in order. `whole`: the server only
    /// answers for a whole file.
    pub(crate) fn next(&self, shown: &[usize], text: &Rope, whole: bool) -> Option<Range<usize>> {
        let lines = text.lines_len();
        if text.len() == 0 {
            return None;
        }
        if whole || lines <= WHOLE_LINES {
            let all = 0..text.len();
            return missing(&self.fresh, all.clone()).map(|_| all);
        }
        let (first, last) = (*shown.first()?, (*shown.last()?).min(lines - 1));
        let first = first.min(last);
        let bytes = |rows: Range<usize>| {
            let end = if rows.end >= lines { text.len() } else { text.line_start_offset(rows.end) };
            text.line_start_offset(rows.start)..end
        };
        let whole_lines = |part: Range<usize>| {
            let end = text.offset_to_point(part.end - 1).row + 1;
            bytes(text.offset_to_point(part.start).row..end)
        };
        let screen = shown.len().max(20);

        // Runs of rows on screen, with nothing long folded away inside them.
        let mut runs: Vec<Range<usize>> = Vec::new();
        for &row in shown.iter().filter(|row| **row < lines) {
            match runs.last_mut() {
                Some(run) if row < run.end + JOIN_ROWS => run.end = row + 1,
                _ => runs.push(row..row + 1),
            }
        }
        // Shown without an answer: just that, so that it comes at once.
        for run in &runs {
            if let Some(part) = missing(&self.known, bytes(run.clone())) {
                return Some(whole_lines(part));
            }
        }
        // Shown with an answer from before an edit: with the lines around it,
        // so that scrolling on slowly doesn't ask for every line.
        for run in &runs {
            if missing(&self.fresh, bytes(run.clone())).is_some() {
                let around = run.start.saturating_sub(screen)..(run.end + screen).min(lines);
                return missing(&self.fresh, bytes(around)).map(whole_lines);
            }
        }
        // Less than a screen left to scroll to: three screens more.
        let wider = |screens: usize| {
            first.saturating_sub(screens * screen)..(last + 1 + screens * screen).min(lines)
        };
        for (near, far) in [
            (last + 1..wider(1).end, last + 1..wider(3).end),
            (wider(1).start..first, wider(3).start..first),
        ] {
            if missing(&self.known, bytes(near)).is_some() {
                return missing(&self.known, bytes(far)).map(whole_lines);
            }
        }
        None
    }

    /// The server answered for `part` (or said it can't: asking again before
    /// something changes would get the same).
    pub(crate) fn answered(&mut self, part: &Range<usize>) {
        add(&mut self.known, part);
        add(&mut self.fresh, part);
    }

    /// The text changed: `range` was replaced by `inserted` bytes.
    pub(crate) fn edited(&mut self, range: &Range<usize>, inserted: usize) {
        for part in &mut self.known {
            *part = crate::input::decorations::adjust_range(part, range, inserted);
        }
        self.known.retain(|part| part.start < part.end);
        self.stale();
    }

    /// The server would answer differently now.
    pub(crate) fn stale(&mut self) {
        self.fresh.clear();
        self.revision += 1;
    }

    /// The answers are gone.
    pub(crate) fn clear(&mut self) {
        self.known.clear();
        self.stale();
    }
}

/// From the first to the last byte of `want` that `have` doesn't cover.
fn missing(have: &[Range<usize>], want: Range<usize>) -> Option<Range<usize>> {
    let Range { mut start, mut end } = want;
    for part in have {
        if part.start <= start && start < part.end {
            start = part.end;
        }
    }
    if start >= end {
        return None;
    }
    for part in have.iter().rev() {
        if part.start < end && end <= part.end {
            end = part.start;
        }
    }
    (start < end).then_some(start..end)
}

/// Add `part` to sorted, separate ranges, joining those it touches.
fn add(have: &mut Vec<Range<usize>>, part: &Range<usize>) {
    if part.is_empty() {
        return;
    }
    let from = have.partition_point(|r| r.end < part.start);
    let to = have.partition_point(|r| r.start <= part.end);
    let joined = have[from..to]
        .iter()
        .fold(part.clone(), |all, r| all.start.min(r.start)..all.end.max(r.end));
    have.splice(from..to, [joined]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 bytes a line.
    fn text(lines: usize) -> Rope {
        Rope::from("line 6789\n".repeat(lines).as_str())
    }

    fn rows(part: Option<Range<usize>>) -> Option<Range<usize>> {
        part.map(|p| {
            assert_eq!((p.start % 10, p.end % 10), (0, 0), "whole lines");
            p.start / 10..p.end / 10
        })
    }

    /// Ask until there is nothing more to ask; what was asked, in rows.
    fn settle(parts: &mut Parts, shown: &[usize], text: &Rope) -> Vec<Range<usize>> {
        let mut asked = Vec::new();
        while let Some(part) = parts.next(shown, text, false) {
            parts.answered(&part);
            asked.push(rows(Some(part)).unwrap());
            assert!(asked.len() < 100, "asks for ever: {asked:?}");
        }
        asked
    }

    fn screen(from: usize) -> Vec<usize> {
        (from..from + 50).collect()
    }

    #[test]
    fn test_short_files_are_asked_about_whole() {
        let text = text(100);
        let mut parts = Parts::default();
        assert_eq!(parts.next(&screen(0), &text, false), Some(0..1000));
        parts.answered(&(0..1000));
        assert_eq!(parts.next(&screen(50), &text, false), None);
        parts.edited(&(5..5), 0);
        assert_eq!(parts.next(&screen(50), &text, false), Some(0..1000));
        assert_eq!(Parts::default().next(&[0], &Rope::from(""), false), None);
    }

    #[test]
    fn test_a_server_without_ranges_is_asked_for_everything() {
        let text = text(9000);
        assert_eq!(rows(Parts::default().next(&screen(500), &text, true)), Some(0..9000));
    }

    #[test]
    fn test_what_is_shown_comes_first_then_what_is_around_it() {
        let text = text(9000);
        let mut parts = Parts::default();
        assert_eq!(settle(&mut parts, &screen(500), &text), [500..550, 550..700, 350..500]);
        // Within a screen of the edge of what's known nothing is asked...
        assert_eq!(settle(&mut parts, &screen(540), &text), Vec::<Range<usize>>::new());
        assert_eq!(settle(&mut parts, &screen(600), &text), Vec::<Range<usize>>::new());
        // ...and past that, the next stretch and nothing that is known.
        assert_eq!(settle(&mut parts, &screen(610), &text), [700..810]);
        // A jump asks for the new place first.
        assert_eq!(settle(&mut parts, &screen(8000), &text)[0], 8000..8050);
    }

    #[test]
    fn test_the_ends_of_the_file() {
        let text = text(9000);
        let mut parts = Parts::default();
        assert_eq!(settle(&mut parts, &screen(0), &text), [0..50, 50..200]);
        // The last row is the empty one after the last line break.
        let shown: Vec<usize> = (8960..9001).collect();
        assert_eq!(settle(&mut parts, &shown, &text), [8960..9000, 8837..8960]);
        // Rows from a layout of a longer text.
        assert_eq!(settle(&mut parts, &screen(20_000), &text), Vec::<Range<usize>>::new());
    }

    #[test]
    fn test_after_an_edit_only_what_is_shown_is_asked_again() {
        let mut text = text(9000);
        let mut parts = Parts::default();
        settle(&mut parts, &screen(500), &text);
        // A line typed at row 510.
        text.insert(5100, "line 6789\n");
        parts.edited(&(5100..5100), 10);
        assert_eq!(settle(&mut parts, &screen(500), &text), [450..600]);
        // Scrolling into what was known before the edit refreshes it.
        assert_eq!(settle(&mut parts, &screen(590), &text)[0], 600..690);
    }

    #[test]
    fn test_answers_move_with_edits() {
        let text = text(9000);
        let mut parts = Parts::default();
        parts.answered(&(1000..2000));
        parts.edited(&(0..0), 30);
        assert_eq!(parts.known, [1030..2030]);
        parts.edited(&(0..40), 0);
        assert_eq!(parts.known, [990..1990]);
        let before = parts.revision();
        parts.edited(&(0..5000), 0);
        assert!(parts.known.is_empty() && parts.revision() != before);
        assert_eq!(rows(parts.next(&screen(0), &text, false)), Some(0..50));
    }

    #[test]
    fn test_folded_rows_are_not_asked_about() {
        let text = text(9000);
        let mut parts = Parts::default();
        // Rows 110 to 4,999 are folded away.
        let shown: Vec<usize> = (100..110).chain(5000..5040).collect();
        let asked = settle(&mut parts, &shown, &text);
        assert_eq!(asked[..2], [100..110, 5000..5040]);
        assert!(asked.iter().all(|r| r.end <= 200 || r.start >= 5000), "{asked:?}");
    }

    #[test]
    fn test_ranges_join_and_gaps_are_found() {
        let mut have = Vec::new();
        for part in [10..20, 30..40, 0..5, 20..25] {
            add(&mut have, &part);
        }
        assert_eq!(have, [0..5, 10..25, 30..40]);
        assert_eq!(missing(&have, 12..20), None);
        assert_eq!(missing(&have, 0..40), Some(5..30));
        assert_eq!(missing(&have, 35..50), Some(40..50));
        assert_eq!(missing(&have, 6..9), Some(6..9));
        assert_eq!(missing(&have, 7..7), None);
        add(&mut have, &(5..30));
        assert_eq!(have, [0..40]);
    }
}
