//! Selection-first editing. Use the editor's current range, including mouse
//! selections. Do not retain byte offsets across edits or document changes.
use super::*;

impl Vim {
    pub fn helix_key(
        &mut self,
        key: &str,
        t: &str,
        cursor: usize,
        sel: Range<usize>,
        ctx: &Ctx,
    ) -> Outcome {
        let mut out = Outcome {
            consumed: true,
            ..Default::default()
        };
        let c = t.floor_char_boundary(cursor.min(t.len()));
        let selection = t.floor_char_boundary(sel.start.min(sel.end).min(t.len()))
            ..t.floor_char_boundary(sel.end.max(sel.start).min(t.len()));
        let r = if selection.is_empty() {
            c..next(t, c)
        } else {
            selection.clone()
        };
        if key == "escape" || key == "ctrl-[" {
            self.reset();
            return out;
        }
        if self.mode == Mode::Insert {
            return Outcome::default();
        }
        let extend = self.mode == Mode::Visual;
        let anchor = if c == selection.start {
            selection.end
        } else {
            selection.start
        };
        let prefix = self.pending.pop();
        if !matches!(key, "j" | "k") {
            self.want_col = None;
        }
        let mut backwards = false;
        let mut range = if prefix.as_deref() == Some("g") {
            match key {
                "g" => 0..next(t, 0),
                "e" => prev(t, t.len())..t.len(),
                "h" => {
                    let i = line_start(t, c);
                    i..next(t, i)
                }
                "l" => {
                    let i = last_char(t, line_start(t, c));
                    i..next(t, i)
                }
                "d" => {
                    out.act = Some(Act::GoToDefinition);
                    return out;
                }
                _ => return out,
            }
        } else {
            match key {
                "g" => {
                    self.pending.push("g".into());
                    return out;
                }
                "v" => {
                    self.mode = if extend { Mode::Normal } else { Mode::Visual };
                    return out;
                }
                ";" => {
                    self.reset();
                    out.cursor = Some(c);
                    return out;
                }
                "%" => 0..t.len(),
                "x" => {
                    let end = if !selection.is_empty()
                        && t[..selection.end].ends_with('\n')
                        && selection.start == line_start(t, selection.start)
                    {
                        line_end_incl(t, selection.end)
                    } else {
                        line_end_incl(
                            t,
                            if selection.is_empty() {
                                c
                            } else {
                                prev(t, selection.end)
                            },
                        )
                    };
                    line_start(t, selection.start)..end
                }
                "w" | "W" => c..word_fwd(t, c, key == "W"),
                "e" | "E" => c..next(t, word_end(t, c, key == "E")),
                "b" | "B" => {
                    backwards = true;
                    word_back(t, c, key == "B")..c
                }
                "h" | "j" | "k" | "l" | "ctrl-u" | "ctrl-d" => {
                    let head = if !selection.is_empty() && c == selection.end {
                        prev(t, c)
                    } else {
                        c
                    };
                    let Ok(Some((i, _))) = self.motion(&[key.into()], t, head, 1, ctx) else {
                        return out;
                    };
                    backwards = i < head;
                    i..next(t, i)
                }
                "i" | "a" | "I" | "A" => {
                    self.mode = Mode::Insert;
                    out.cursor = Some(match key {
                        "i" => r.start,
                        "a" => r.end,
                        "I" => first_nonblank(t, c),
                        _ => line_end(t, c),
                    });
                    return out;
                }
                "d" | "c" | "y" => {
                    if !r.is_empty() {
                        out.yanked = self.set_register(t[r.clone()].to_owned(), false);
                    }
                    self.reset();
                    if key != "y" {
                        out.cursor = Some(r.start);
                        if !r.is_empty() {
                            out.text = Some(splice(t, r, ""));
                        }
                        if key == "c" {
                            self.mode = Mode::Insert;
                        }
                    }
                    return out;
                }
                "p" | "P" | "R" => {
                    let s = self.paste_source(ctx).text;
                    if s.is_empty() {
                        return out;
                    }
                    let at = match key {
                        "p" => r.end..r.end,
                        "P" => r.start..r.start,
                        _ => r,
                    };
                    let start = at.start;
                    out.text = Some(splice(t, at, &s));
                    self.reset();
                    self.vcursor = start + s.len();
                    out.select = Some(start..self.vcursor);
                    return out;
                }
                "u" | "U" | ":" | "/" | "?" => {
                    out.act = Some(match key {
                        "u" => Act::Undo,
                        "U" => Act::Redo,
                        ":" => Act::CommandLine,
                        _ => Act::Search {
                            forward: key == "/",
                        },
                    });
                    return out;
                }
                _ => return out,
            }
        };
        if extend {
            backwards = range.end <= anchor;
            range = range.start.min(anchor)..range.end.max(anchor);
        }
        self.vcursor = if backwards { range.start } else { range.end };
        out.select = Some(range);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_then_delete_unicode_word() {
        let mut v = Vim::default();
        let t = "café laps";
        let r = v
            .helix_key("w", t, 0, 0..0, &Ctx::default())
            .select
            .unwrap();
        assert_eq!(&t[r.clone()], "café ");
        let out = v.helix_key("d", t, r.end, r, &Ctx::default());
        assert_eq!(out.text.as_deref(), Some("laps"));
        assert_eq!(out.yanked.as_deref(), Some("café "));
    }
    #[test]
    fn lines_extend_and_change_enters_insert() {
        let mut v = Vim::default();
        let t = "a\nb\nc";
        let mut r = 0..0;
        for _ in 0..2 {
            r = v
                .helix_key("x", t, r.end, r, &Ctx::default())
                .select
                .unwrap();
        }
        assert_eq!(r, 0..4);
        let out = v.helix_key("c", t, 4, r, &Ctx::default());
        assert_eq!(out.text.as_deref(), Some("c"));
        assert_eq!(v.mode, Mode::Insert);
        assert!(!v.helix_key("x", "c", 0, 0..0, &Ctx::default()).consumed);
    }
    #[test]
    fn selection_end_and_reversed_selection() {
        let mut v = Vim::default();
        let t = "a🚗";
        let ctx = Ctx::default();
        assert_eq!(
            v.helix_key("d", t, t.len(), t.len()..t.len(), &ctx).text,
            None
        );
        assert_eq!(v.helix_key("d", t, 1, 1..5, &ctx).text.unwrap(), "a");
        assert_eq!(v.helix_key("P", "a", 0, 0..0, &ctx).text.unwrap(), "🚗a");
        assert_eq!(v.helix_key("%", t, 0, 0..0, &ctx).select, Some(0..5));
    }
}
