// Added by QStar.
//! Lines of code put together from words shaped before.
//!
//! CoreText sets a font's OpenType rules up again for every line, and a
//! programming font has a lot of them: in JetBrains Mono, about 90 % of the
//! time a line takes to shape. A page of code is some fifty lines the
//! platform has never seen, made almost wholly of words it has. In a
//! fixed-width font nothing reaches across a space (no kerning, and no
//! ligature has one inside), so a line is its words set side by side. Each is
//! shaped by CoreText once per font and size, ligatures and all, and kept.
//!
//! What is taken is kept narrow, and checked: printable ASCII only, in fonts
//! that say they are fixed-width, and only words that come out exactly as wide
//! as their characters (ligatures in programming fonts are built that way).
//! Anything else goes to CoreText as before, as
//! does a font where a line put together and a line shaped ever differ. The
//! first lines in each font and size are compared, and one in every few
//! hundred after that.

use collections::FxHashMap;
use gpui::{FontId, GlyphId, LineLayout, Pixels, ShapedGlyph, ShapedRun, point, px};

/// Words kept per font and size; past this they start over. A 12,000-line
/// file has fewer different ones than this.
const MAX_WORDS: usize = 8192;
/// Longer words (a URL, a data blob) are unlikely to come back.
const MAX_WORD: usize = 48;
/// Fonts and sizes kept; zooming goes through many.
const MAX_FACES: usize = 16;
const CHECKED_FIRST: u32 = 64;
const CHECKED_EVERY: u32 = 512;
/// CoreText adds advances up one by one; a product may differ in the last bits.
const TOLERANCE: f32 = 1e-3;

/// A fixed-width font at one size.
pub(crate) struct Face {
    /// The font CoreText says it drew with, which can be another id of the same font.
    pub(crate) drawn: FontId,
    /// The width of every character.
    pub(crate) advance: f64,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
    pub(crate) units_per_em: f32,
    space: GlyphId,
    /// Each word's glyphs; `None` if it isn't as wide as its characters.
    words: FxHashMap<Box<str>, Option<Box<[WordGlyph]>>>,
    lines: u32,
}

/// A glyph in a word.
#[derive(Clone, Copy)]
struct WordGlyph {
    id: u32,
    /// The character it stands for, counted in the word.
    index: u8,
    /// How far it is from that character's column: fonts nudge a colon or a
    /// ligature's parts.
    nudge: [f32; 2],
}

#[derive(Default)]
pub(crate) struct WordShaping {
    /// `None`: a font lines aren't put together in.
    faces: FxHashMap<(FontId, u32), Option<Face>>,
}

impl WordShaping {
    /// Fonts were added or loaded: what is drawn with what may have changed.
    pub(crate) fn clear(&mut self) {
        self.faces.clear();
    }

    /// The font `font_id` at `size`, set up by `new` the first time.
    pub(crate) fn face(
        &mut self,
        font_id: FontId,
        size: Pixels,
        new: impl FnOnce() -> Option<Face>,
    ) -> Option<&mut Face> {
        let key = (font_id, f32::from(size).to_bits());
        if self.faces.len() >= MAX_FACES && !self.faces.contains_key(&key) {
            self.faces.clear();
        }
        self.faces.entry(key).or_insert_with(new).as_mut()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn given_up(&self) -> usize {
        self.faces.values().filter(|face| face.is_none()).count()
    }

    /// Leave a font and size to the platform from now on.
    pub(crate) fn give_up(&mut self, font_id: FontId, size: Pixels) {
        self.faces.insert((font_id, f32::from(size).to_bits()), None);
    }
}

/// Whether a line's text is taken at all.
pub(crate) fn takes(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| (b' '..=b'~').contains(&b))
}

impl Face {
    /// `space` is the shaped line of a space on its own.
    pub(crate) fn new(space: &LineLayout, advance: f64, ascent: f32, descent: f32, units_per_em: f32) -> Option<Self> {
        let [run] = space.runs.as_slice() else { return None };
        let [glyph] = run.glyphs.as_slice() else { return None };
        ((space.width.as_f32() - advance as f32).abs() <= TOLERANCE && !glyph.is_emoji).then(|| Self {
            drawn: run.font_id,
            advance,
            ascent,
            descent,
            units_per_em,
            space: glyph.id,
            words: FxHashMap::default(),
            lines: 0,
        })
    }

    /// The words of `text` not shaped yet, side by side, to be shaped in one go.
    pub(crate) fn missing(&mut self, text: &str) -> Option<String> {
        let mut missing = String::new();
        for word in text.split(' ').filter(|w| !w.is_empty()) {
            if word.len() > MAX_WORD {
                return None;
            }
            if !self.words.contains_key(word) {
                if !missing.is_empty() {
                    missing.push(' ');
                }
                missing.push_str(word);
            }
        }
        if self.words.len() > MAX_WORDS && !missing.is_empty() {
            self.words.clear();
            return self.missing(text);
        }
        Some(missing)
    }

    /// Keep the words of `text`, which the platform shaped as `layout`.
    pub(crate) fn learn(&mut self, text: &str, layout: &LineLayout) {
        let column = |index: usize| (index as f64 * self.advance) as f32;
        let mut glyphs = Vec::with_capacity(text.len());
        for run in &layout.runs {
            for glyph in &run.glyphs {
                let known = run.font_id == self.drawn && !glyph.is_emoji;
                let snap = |v: f32| if v.abs() <= TOLERANCE { 0. } else { v };
                let nudge = [
                    snap(glyph.position.x.as_f32() - column(glyph.index)),
                    snap(glyph.position.y.as_f32()),
                ];
                glyphs.push((glyph.index, known.then_some((glyph.id, nudge))));
            }
        }
        // Whether what follows a word stands in its own column.
        let in_place = |index: usize| {
            if index == text.len() {
                (layout.width.as_f32() - column(index)).abs() <= TOLERANCE
            } else {
                let mut here = glyphs.iter().filter(|(i, _)| *i == index);
                matches!((here.next(), here.next()), (Some((_, Some((id, [0., 0.])))), None) if *id == self.space)
            }
        };
        let mut start = 0;
        let mut learned = Vec::new();
        for word in text.split(' ') {
            let end = start + word.len();
            if !word.is_empty() {
                let shaped = (in_place(end) && (start == 0 || in_place(start - 1))).then(|| {
                    glyphs
                        .iter()
                        .filter(|(index, _)| (start..end).contains(index))
                        .map(|(index, glyph)| {
                            glyph.map(|(id, nudge)| WordGlyph { id: id.0, index: (index - start) as u8, nudge })
                        })
                        .collect::<Option<Box<[_]>>>()
                });
                learned.push((word.into(), shaped.flatten()));
            }
            start = end + 1;
        }
        self.words.extend(learned);
    }

    /// Add the glyphs of `text`, which starts at byte `start` of its line and
    /// at `x`, to `runs`. `false` if a word in it isn't simple.
    pub(crate) fn put(&self, text: &str, start: usize, x: f64, runs: &mut Vec<ShapedRun>) -> bool {
        if runs.last().is_none_or(|run| run.font_id != self.drawn) {
            runs.push(ShapedRun { font_id: self.drawn, glyphs: Vec::with_capacity(text.len()) });
        }
        let Some(run) = runs.last_mut() else { return false };
        let mut push = |id: GlyphId, column: usize, nudge: [f32; 2]| {
            run.glyphs.push(ShapedGlyph {
                id,
                position: point(
                    px((x + column as f64 * self.advance + nudge[0] as f64) as f32),
                    px(nudge[1]),
                ),
                index: start + column,
                is_emoji: false,
            });
        };
        let mut column = 0;
        for (i, word) in text.split(' ').enumerate() {
            if i > 0 {
                push(self.space, column, [0., 0.]);
                column += 1;
            }
            if !word.is_empty() {
                let Some(Some(glyphs)) = self.words.get(word) else { return false };
                for glyph in glyphs {
                    push(GlyphId(glyph.id), column + glyph.index as usize, glyph.nudge);
                }
                column += word.len();
            }
        }
        true
    }

    /// Whether this line should be compared with the platform's.
    pub(crate) fn check(&mut self) -> bool {
        self.lines = self.lines.wrapping_add(1);
        self.lines <= CHECKED_FIRST || self.lines.is_multiple_of(CHECKED_EVERY)
    }
}

/// Whether a line put together is the one the platform shaped.
pub(crate) fn agree(ours: &LineLayout, theirs: &LineLayout) -> bool {
    let close = |a: Pixels, b: Pixels| (a.as_f32() - b.as_f32()).abs() <= TOLERANCE;
    ours.len == theirs.len
        && ours.font_size == theirs.font_size
        && close(ours.width, theirs.width)
        && ours.ascent == theirs.ascent
        && ours.descent == theirs.descent
        && ours.runs.len() == theirs.runs.len()
        && ours.runs.iter().zip(&theirs.runs).all(|(ours, theirs)| {
            ours.font_id == theirs.font_id
                && ours.glyphs.len() == theirs.glyphs.len()
                && ours.glyphs.iter().zip(&theirs.glyphs).all(|(ours, theirs)| {
                    ours.id == theirs.id
                        && ours.index == theirs.index
                        && ours.is_emoji == theirs.is_emoji
                        && close(ours.position.x, theirs.position.x)
                        && close(ours.position.y, theirs.position.y)
                })
        })
}
