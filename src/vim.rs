//! Vim mode: the key language, as a pure function of the text.
//!
//! The workspace feeds keys here while Vim mode is on and the code editor
//! has focus. Each key returns an [`Outcome`]: maybe new text (applied as one
//! undo step), where the cursor or selection goes, and anything the
//! workspace has to do (undo, save, open the `:` line). Offsets are UTF-8
//! bytes on character boundaries.

use std::ops::Range;

#[path = "helix.rs"]
mod helix;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "VISUAL LINE",
        }
    }
}

/// What the workspace does for a key, beyond the text and cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Undo,
    Redo,
    /// Open the `:` command line.
    CommandLine,
    /// Open the `/` (forward) or `?` (backward) search line.
    Search { forward: bool },
    Save,
    SaveAll,
    Close,
    SaveClose,
    GoToDefinition,
    NextTab,
    PrevTab,
    /// Tell the person something (an unknown `:` command, a failed search).
    Message(String),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    /// The key belonged to Vim; don't let the editor see it.
    pub consumed: bool,
    /// The whole new text, when it changed.
    pub text: Option<String>,
    /// The cursor afterwards, in the new text.
    pub cursor: Option<usize>,
    /// The selection to show (Visual modes), in the new text.
    pub select: Option<Range<usize>>,
    pub act: Option<Act>,
    /// Text that went to the register, for the system clipboard.
    pub yanked: Option<String>,
}

/// What the workspace tells Vim about the editor for each key.
pub struct Ctx {
    /// One level of indentation (`"    "` or `"\t"`).
    pub indent: String,
    /// What's on the system clipboard, if it's text.
    pub clipboard: Option<String>,
    /// About half the visible lines (Ctrl-D and Ctrl-U).
    pub half_page: usize,
}

impl Default for Ctx {
    fn default() -> Self {
        Self { indent: "    ".into(), clipboard: None, half_page: 15 }
    }
}

#[derive(Debug, Clone, Default)]
struct Register {
    text: String,
    linewise: bool,
}

/// The last change, for `.`.
#[derive(Debug, Clone, Default)]
struct Change {
    keys: Vec<String>,
    inserted: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

pub struct Vim {
    pub mode: Mode,
    pending: Vec<String>,
    register: Register,
    last_find: Option<(char, char)>,
    /// Pattern, forward, whole words only (`*` and `#`).
    last_search: Option<(String, bool, bool)>,
    want_col: Option<usize>,
    anchor: usize,
    /// The Visual mode cursor (Vim owns it; the editor shows a selection).
    vcursor: usize,
    last_change: Option<Change>,
    /// Keys of the change being made, while it enters Insert mode.
    open_change: Option<Change>,
    /// Where Insert mode began and how long the text was then.
    insert_from: Option<(usize, usize)>,
    replaying: bool,
}

impl Default for Vim {
    fn default() -> Self {
        Self::new()
    }
}

// ------------------------------------------------------------------ text

fn ch(t: &str, i: usize) -> Option<char> {
    t.get(i..).and_then(|s| s.chars().next())
}
fn next(t: &str, i: usize) -> usize {
    ch(t, i).map_or(t.len(), |c| i + c.len_utf8())
}
fn prev(t: &str, i: usize) -> usize {
    t[..i.min(t.len())].char_indices().next_back().map_or(0, |(j, _)| j)
}
fn line_start(t: &str, i: usize) -> usize {
    t[..i.min(t.len())].rfind('\n').map_or(0, |p| p + 1)
}
fn line_end(t: &str, i: usize) -> usize {
    t[i.min(t.len())..].find('\n').map_or(t.len(), |p| i + p)
}
fn first_nonblank(t: &str, i: usize) -> usize {
    let s = line_start(t, i);
    let e = line_end(t, i);
    t[s..e].find(|c: char| c != ' ' && c != '\t').map_or(e, |p| s + p)
}
fn line_of(t: &str, i: usize) -> usize {
    t[..i.min(t.len())].matches('\n').count()
}
fn line_count(t: &str) -> usize {
    t.matches('\n').count() + usize::from(!t.ends_with('\n') || t.is_empty())
}
fn start_of_line(t: &str, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    t.match_indices('\n').nth(n - 1).map_or(t.len(), |(p, _)| p + 1)
}
/// The last character of the line (Normal mode's limit), or its start if empty.
fn last_char(t: &str, i: usize) -> usize {
    let s = line_start(t, i);
    let e = line_end(t, i);
    if e > s { prev(t, e) } else { s }
}
fn clamp_normal(t: &str, i: usize) -> usize {
    let i = i.min(t.len());
    let e = line_end(t, i);
    if i >= e && e > line_start(t, i) { prev(t, e) } else { i }
}
fn col(t: &str, i: usize) -> usize {
    t[line_start(t, i)..i].chars().count()
}
fn at_col(t: &str, line_start_at: usize, col: usize, normal: bool) -> usize {
    let e = line_end(t, line_start_at);
    let mut i = line_start_at;
    for _ in 0..col {
        if i >= e {
            break;
        }
        i = next(t, i);
    }
    if normal && i >= e && e > line_start_at { prev(t, e) } else { i.min(e) }
}
/// End of the line including its newline (where the next line starts).
fn line_end_incl(t: &str, i: usize) -> usize {
    let e = line_end(t, i);
    if e < t.len() { e + 1 } else { e }
}
fn indent_of(t: &str, i: usize) -> &str {
    let s = line_start(t, i);
    &t[s..first_nonblank(t, i)]
}
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}
fn splice(t: &str, r: Range<usize>, with: &str) -> String {
    let mut s = String::with_capacity(t.len() + with.len());
    s.push_str(&t[..r.start]);
    s.push_str(with);
    s.push_str(&t[r.end..]);
    s
}

// ---------------------------------------------------------------- motions

fn word_fwd(t: &str, i: usize, big: bool) -> usize {
    let n = t.len();
    if i >= n {
        return n;
    }
    let mut j = i;
    let c = class(ch(t, i).unwrap_or(' '), big);
    if c != 0 {
        while j < n && ch(t, j).is_some_and(|x| x != '\n' && class(x, big) == c) {
            j = next(t, j);
        }
    }
    let mut crossed = false;
    while j < n {
        let x = ch(t, j).unwrap_or(' ');
        if x == '\n' {
            if crossed {
                return j;
            }
            crossed = true;
            j = next(t, j);
            continue;
        }
        if x.is_whitespace() {
            j = next(t, j);
            continue;
        }
        break;
    }
    j
}

fn word_back(t: &str, i: usize, big: bool) -> usize {
    if i == 0 {
        return 0;
    }
    let mut j = prev(t, i);
    while j > 0 && ch(t, j).is_some_and(char::is_whitespace) {
        if ch(t, j) == Some('\n') && line_start(t, j) == j {
            return j;
        }
        j = prev(t, j);
    }
    let c = class(ch(t, j).unwrap_or(' '), big);
    while j > 0 {
        let p = prev(t, j);
        let pc = ch(t, p).unwrap_or('\n');
        if pc == '\n' || class(pc, big) != c {
            break;
        }
        j = p;
    }
    j
}

fn word_end(t: &str, i: usize, big: bool) -> usize {
    let n = t.len();
    let mut j = next(t, i);
    while j < n && ch(t, j).is_some_and(char::is_whitespace) {
        j = next(t, j);
    }
    if j >= n {
        return if n == 0 { 0 } else { prev(t, n) };
    }
    let c = class(ch(t, j).unwrap_or(' '), big);
    loop {
        let k = next(t, j);
        if k >= n || ch(t, k).is_none_or(|x| x == '\n' || class(x, big) != c) {
            break;
        }
        j = k;
    }
    j
}

fn word_end_back(t: &str, i: usize, big: bool) -> usize {
    let mut j = i;
    let c0 = class(ch(t, i).unwrap_or(' '), big);
    if c0 != 0 {
        while j > 0 {
            let p = prev(t, j);
            if ch(t, p).is_none_or(|x| x == '\n' || class(x, big) != c0) {
                break;
            }
            j = p;
        }
    }
    if j == 0 {
        return 0;
    }
    j = prev(t, j);
    while j > 0 && ch(t, j).is_some_and(char::is_whitespace) {
        if ch(t, j) == Some('\n') && line_start(t, j) == j {
            return j;
        }
        j = prev(t, j);
    }
    j
}

fn blank_line(t: &str, line: usize) -> bool {
    let s = start_of_line(t, line);
    line_end(t, s) == s
}

fn paragraph(t: &str, i: usize, forward: bool) -> usize {
    let last = line_count(t).saturating_sub(1);
    let mut l = line_of(t, i);
    if forward {
        while l < last && blank_line(t, l) {
            l += 1;
        }
        while l < last && !blank_line(t, l) {
            l += 1;
        }
        if l >= last && !blank_line(t, l) {
            return last_char(t, start_of_line(t, last));
        }
    } else {
        while l > 0 && blank_line(t, l) {
            l -= 1;
        }
        while l > 0 && !blank_line(t, l) {
            l -= 1;
        }
    }
    start_of_line(t, l)
}

fn matching_bracket(t: &str, i: usize) -> Option<usize> {
    const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
    let e = line_end(t, i);
    let (at, c) = t[i..e].char_indices().find(|(_, c)| "()[]{}".contains(*c)).map(|(p, c)| (i + p, c))?;
    let (open, close, forward) = PAIRS
        .iter()
        .find_map(|&(o, cl)| if c == o { Some((o, cl, true)) } else if c == cl { Some((o, cl, false)) } else { None })?;
    let mut depth = 0i32;
    if forward {
        for (p, x) in t[at..].char_indices() {
            if x == open {
                depth += 1;
            } else if x == close {
                depth -= 1;
                if depth == 0 {
                    return Some(at + p);
                }
            }
        }
    } else {
        for (p, x) in t[..=at].char_indices().rev() {
            if x == close {
                depth += 1;
            } else if x == open {
                depth -= 1;
                if depth == 0 {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// The `count`th `c` on the line from `i`: `f` lands on it, `t` just
/// before it, `F` and `T` look left. `repeat` (`;` and `,`) skips a `c`
/// right next to the cursor for `t` and `T`, so repeating moves on.
fn find_in_line(t: &str, i: usize, kind: char, c: char, count: usize, repeat: bool) -> Option<usize> {
    let s = line_start(t, i);
    let e = line_end(t, i);
    match kind {
        'f' | 't' => {
            let mut from = next(t, i).min(e);
            if kind == 't' && repeat && ch(t, from) == Some(c) {
                from = next(t, from).min(e);
            }
            let mut found = None;
            for _ in 0..count.max(1) {
                let q = t.get(from..e)?.find(c)? + from;
                found = Some(q);
                from = next(t, q).min(e);
            }
            let q = found?;
            Some(if kind == 'f' { q } else { prev(t, q).max(i) })
        }
        _ => {
            let mut to = i;
            if kind == 'T' && repeat && i > s && ch(t, prev(t, i)) == Some(c) {
                to = prev(t, i);
            }
            let mut found = None;
            for _ in 0..count.max(1) {
                let q = t[s..to].rfind(c)? + s;
                found = Some(q);
                to = q;
            }
            let q = found?;
            Some(if kind == 'F' { q } else { next(t, q).min(i) })
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn search(t: &str, from: usize, pat: &str, forward: bool, whole: bool) -> Option<usize> {
    if pat.is_empty() {
        return None;
    }
    let ok = |p: usize| {
        !whole
            || (t[..p].chars().next_back().is_none_or(|c| !is_word(c)) && t[p + pat.len()..].chars().next().is_none_or(|c| !is_word(c)))
    };
    let hits: Vec<usize> = t.match_indices(pat).map(|(p, _)| p).filter(|&p| ok(p)).collect();
    if hits.is_empty() {
        return None;
    }
    if forward {
        hits.iter().copied().find(|&p| p > from).or(hits.first().copied())
    } else {
        hits.iter().copied().rev().find(|&p| p < from).or(hits.last().copied())
    }
}

fn word_under(t: &str, i: usize) -> Option<Range<usize>> {
    let e = line_end(t, i);
    // The word at or after the cursor on this line.
    let at = t[i..e].char_indices().find(|(_, c)| is_word(*c)).map(|(p, _)| i + p)?;
    let mut s = at;
    while s > 0 && ch(t, prev(t, s)).is_some_and(is_word) {
        s = prev(t, s);
    }
    let mut end = at;
    while end < t.len() && ch(t, end).is_some_and(is_word) {
        end = next(t, end);
    }
    Some(s..end)
}

// ---------------------------------------------------------- text objects

fn object(t: &str, i: usize, around: bool, obj: char) -> Option<Range<usize>> {
    match obj {
        'w' | 'W' => {
            let big = obj == 'W';
            let s0 = line_start(t, i);
            let e0 = line_end(t, i);
            if i >= e0 {
                return None;
            }
            let c = class(ch(t, i)?, big);
            let mut s = i;
            while s > s0 && ch(t, prev(t, s)).is_some_and(|x| class(x, big) == c) {
                s = prev(t, s);
            }
            let mut e = i;
            while e < e0 && ch(t, e).is_some_and(|x| class(x, big) == c) {
                e = next(t, e);
            }
            if around && c != 0 {
                let mut e2 = e;
                while e2 < e0 && ch(t, e2).is_some_and(|x| x == ' ' || x == '\t') {
                    e2 = next(t, e2);
                }
                if e2 > e {
                    e = e2;
                } else {
                    while s > s0 && ch(t, prev(t, s)).is_some_and(|x| x == ' ' || x == '\t') {
                        s = prev(t, s);
                    }
                }
            }
            Some(s..e)
        }
        '"' | '\'' | '`' => {
            let s0 = line_start(t, i);
            let e0 = line_end(t, i);
            let mut quotes = Vec::new();
            let mut esc = false;
            for (p, c) in t[s0..e0].char_indices() {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == obj {
                    quotes.push(s0 + p);
                }
            }
            let pair = quotes
                .chunks(2)
                .filter(|p| p.len() == 2)
                .find(|p| i >= p[0] && i <= p[1])
                .or_else(|| quotes.chunks(2).filter(|p| p.len() == 2).find(|p| p[0] > i))?;
            Some(if around { pair[0]..pair[1] + 1 } else { pair[0] + 1..pair[1] })
        }
        _ => {
            let (open, close) = match obj {
                '(' | ')' | 'b' => ('(', ')'),
                '[' | ']' => ('[', ']'),
                '{' | '}' | 'B' => ('{', '}'),
                '<' | '>' => ('<', '>'),
                _ => return None,
            };
            // The innermost pair around the cursor.
            let mut depth = 0;
            let mut o = None;
            let start = if ch(t, i) == Some(close) { i } else { next(t, i) };
            for (p, c) in t[..start.min(t.len())].char_indices().rev() {
                if c == close && p != i {
                    depth += 1;
                } else if c == open {
                    if depth == 0 {
                        o = Some(p);
                        break;
                    }
                    depth -= 1;
                }
            }
            let o = o?;
            let mut depth = 0;
            let mut cl = None;
            for (p, c) in t[o..].char_indices() {
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        cl = Some(o + p);
                        break;
                    }
                }
            }
            let cl = cl?;
            if around {
                return Some(o..cl + 1);
            }
            let mut s = o + 1;
            let mut e = cl;
            // A block on its own lines: just the lines inside.
            if ch(t, s) == Some('\n') && t[line_start(t, cl)..cl].trim().is_empty() && line_of(t, s) < line_of(t, cl) {
                s += 1;
                e = line_start(t, cl);
            }
            Some(s..e.max(s))
        }
    }
}

// ------------------------------------------------------------------ engine

impl Vim {
    pub fn new() -> Self {
        Self {
            mode: Mode::Normal,
            pending: Vec::new(),
            register: Register::default(),
            last_find: None,
            last_search: None,
            want_col: None,
            anchor: 0,
            vcursor: 0,
            last_change: None,
            open_change: None,
            insert_from: None,
            replaying: false,
        }
    }

    /// The keys typed so far of an unfinished command (`d2`, `"f"`).
    pub fn pending(&self) -> String {
        self.pending.concat()
    }

    /// Back to Normal mode (Vim turned on, or the tab changed).
    pub fn reset(&mut self) {
        self.mode = Mode::Normal;
        self.pending.clear();
        self.open_change = None;
        self.insert_from = None;
    }

    /// The selection shown for a Visual mode.
    fn visual_range(&self, t: &str) -> Range<usize> {
        let (a, b) = (self.anchor.min(self.vcursor), self.anchor.max(self.vcursor));
        match self.mode {
            Mode::VisualLine => line_start(t, a)..line_end_incl(t, b),
            _ => a..next(t, b).min(t.len()).max(a),
        }
    }

    fn set_register(&mut self, text: String, linewise: bool) -> Option<String> {
        self.register = Register { text: text.clone(), linewise };
        Some(text)
    }

    /// The register to paste: the system clipboard when something else put
    /// text there since Vim last copied.
    fn paste_source(&self, ctx: &Ctx) -> Register {
        match &ctx.clipboard {
            Some(c) if !c.is_empty() && *c != self.register.text => Register { text: c.clone(), linewise: c.ends_with('\n') },
            _ => self.register.clone(),
        }
    }

    /// Feed one key. `text` and `cursor` are the editor's now.
    pub fn key(&mut self, key: &str, text: &str, cursor: usize, ctx: &Ctx) -> Outcome {
        match self.mode {
            Mode::Insert => self.insert_key(key, text, cursor),
            Mode::Normal => self.normal_key(key, text, cursor, ctx),
            Mode::Visual | Mode::VisualLine => self.visual_key(key, text, ctx),
        }
    }

    fn insert_key(&mut self, key: &str, text: &str, cursor: usize) -> Outcome {
        if key != "escape" && key != "ctrl-[" {
            return Outcome::default();
        }
        // Remember what was typed, for `.`.
        if let Some(mut change) = self.open_change.take() {
            if let Some((from, len)) = self.insert_from.take()
                && cursor >= from
                && text.len() >= len
                && cursor - from == text.len() - len
            {
                change.inserted = Some(text[from..cursor].to_string());
            }
            if !self.replaying {
                self.last_change = Some(change);
            }
        }
        self.insert_from = None;
        self.mode = Mode::Normal;
        let c = if cursor > line_start(text, cursor) { prev(text, cursor) } else { cursor };
        // The editor also gets Escape (to close a menu or end a snippet).
        Outcome { consumed: false, cursor: Some(c), ..Default::default() }
    }

    fn enter_insert(&mut self, text_len: usize, at: usize, keys: Vec<String>) {
        self.mode = Mode::Insert;
        self.insert_from = Some((at, text_len));
        if !self.replaying {
            self.open_change = Some(Change { keys, inserted: None });
        }
    }

    /// Split the pending keys into a count and the rest.
    fn split_count(keys: &[String]) -> (Option<usize>, usize) {
        let mut n = String::new();
        let mut used = 0;
        for k in keys {
            let c = k.chars().next().unwrap_or(' ');
            if k.len() == 1 && c.is_ascii_digit() && !(c == '0' && n.is_empty()) {
                n.push(c);
                used += 1;
            } else {
                break;
            }
        }
        (n.parse().ok(), used)
    }

    /// A motion from the keys: Ok(Some(target, kind)), Ok(None) when more
    /// keys are needed, Err when the keys aren't a motion.
    fn motion(&mut self, keys: &[String], t: &str, i: usize, count: usize, ctx: &Ctx) -> Result<Option<(usize, Kind)>, ()> {
        let Some(k) = keys.first() else { return Ok(None) };
        let n = count.max(1);
        let rep = |f: &dyn Fn(usize) -> usize| (0..n).fold(i, |p, _| f(p));
        let vertical = |vim: &mut Vim, down: bool, lines: usize| {
            let want = *vim.want_col.get_or_insert_with(|| col(t, i));
            let l = line_of(t, i);
            let last = line_count(t).saturating_sub(1);
            let target = if down { (l + lines).min(last) } else { l.saturating_sub(lines) };
            (at_col(t, start_of_line(t, target), want, true), Kind::Linewise)
        };
        let r = match k.as_str() {
            "h" | "backspace" => (rep(&|p| if p > line_start(t, p) { prev(t, p) } else { p }), Kind::Exclusive),
            "l" | " " => (rep(&|p| if p < line_end(t, p) { next(t, p) } else { p }), Kind::Exclusive),
            "j" | "down" | "ctrl-n" => return Ok(Some(vertical(self, true, n))),
            "k" | "up" | "ctrl-p" => return Ok(Some(vertical(self, false, n))),
            "enter" | "+" => {
                let l = (line_of(t, i) + n).min(line_count(t).saturating_sub(1));
                (first_nonblank(t, start_of_line(t, l)), Kind::Linewise)
            }
            "-" => (first_nonblank(t, start_of_line(t, line_of(t, i).saturating_sub(n))), Kind::Linewise),
            "ctrl-d" => return Ok(Some(vertical(self, true, ctx.half_page))),
            "ctrl-u" => return Ok(Some(vertical(self, false, ctx.half_page))),
            "w" | "W" => (rep(&|p| word_fwd(t, p, k == "W")), Kind::Exclusive),
            "b" | "B" => (rep(&|p| word_back(t, p, k == "B")), Kind::Exclusive),
            "e" | "E" => (rep(&|p| word_end(t, p, k == "E")), Kind::Inclusive),
            "0" | "home" => (line_start(t, i), Kind::Exclusive),
            "^" => (first_nonblank(t, i), Kind::Exclusive),
            "$" | "end" => {
                let l = (line_of(t, i) + n - 1).min(line_count(t).saturating_sub(1));
                let s = start_of_line(t, l);
                self.want_col = Some(usize::MAX);
                return Ok(Some((last_char(t, s), Kind::Inclusive)));
            }
            "G" => {
                let l = if count > 0 { count - 1 } else { line_count(t).saturating_sub(1) };
                (first_nonblank(t, start_of_line(t, l.min(line_count(t).saturating_sub(1)))), Kind::Linewise)
            }
            "g" => match keys.get(1).map(String::as_str) {
                None => return Ok(None),
                Some("g") => {
                    let l = count.saturating_sub(1).min(line_count(t).saturating_sub(1));
                    (first_nonblank(t, start_of_line(t, l)), Kind::Linewise)
                }
                Some("e") => (rep(&|p| word_end_back(t, p, false)), Kind::Inclusive),
                Some("E") => (rep(&|p| word_end_back(t, p, true)), Kind::Inclusive),
                Some("_") => (last_char(t, i), Kind::Inclusive),
                _ => return Err(()),
            },
            "f" | "F" | "t" | "T" => {
                let Some(c) = keys.get(1) else { return Ok(None) };
                let c = c.chars().next().filter(|_| c.chars().count() == 1).ok_or(())?;
                let kind = k.chars().next().unwrap_or('f');
                self.last_find = Some((kind, c));
                let Some(p) = find_in_line(t, i, kind, c, n, false) else { return Ok(Some((i, Kind::Exclusive))) };
                (p, if kind == 'f' || kind == 't' { Kind::Inclusive } else { Kind::Exclusive })
            }
            ";" | "," => {
                let Some((kind, c)) = self.last_find else { return Ok(Some((i, Kind::Exclusive))) };
                let kind = if k == "," {
                    match kind {
                        'f' => 'F',
                        'F' => 'f',
                        't' => 'T',
                        _ => 't',
                    }
                } else {
                    kind
                };
                let Some(p) = find_in_line(t, i, kind, c, n, true) else { return Ok(Some((i, Kind::Exclusive))) };
                (p, if kind == 'f' || kind == 't' { Kind::Inclusive } else { Kind::Exclusive })
            }
            "%" => (matching_bracket(t, i).unwrap_or(i), Kind::Inclusive),
            "}" => (rep(&|p| paragraph(t, p, true)), Kind::Exclusive),
            "{" => (rep(&|p| paragraph(t, p, false)), Kind::Exclusive),
            "n" | "N" => {
                let Some((pat, fwd, whole)) = self.last_search.clone() else { return Ok(Some((i, Kind::Exclusive))) };
                let fwd = if k == "N" { !fwd } else { fwd };
                (rep(&|p| search(t, p, &pat, fwd, whole).unwrap_or(p)), Kind::Exclusive)
            }
            "*" | "#" => {
                let Some(w) = word_under(t, i) else { return Ok(Some((i, Kind::Exclusive))) };
                let pat = t[w.clone()].to_string();
                let fwd = k == "*";
                self.last_search = Some((pat.clone(), fwd, true));
                (rep(&|p| search(t, if p == i { w.start } else { p }, &pat, fwd, true).unwrap_or(p)), Kind::Exclusive)
            }
            _ => return Err(()),
        };
        if !matches!(k.as_str(), "j" | "k" | "down" | "up" | "ctrl-n" | "ctrl-p" | "ctrl-d" | "ctrl-u") {
            self.want_col = None;
        }
        Ok(Some(r))
    }

    /// The range an operator covers, from the cursor to a motion's target.
    fn span(t: &str, i: usize, target: usize, kind: Kind) -> (Range<usize>, bool) {
        let (a, b) = (i.min(target), i.max(target));
        match kind {
            Kind::Exclusive => (a..b, false),
            Kind::Inclusive => (a..next(t, b).min(t.len()), false),
            Kind::Linewise => {
                let s = line_start(t, a);
                let e = line_end_incl(t, b);
                // The last line has no newline after it: take the one before.
                if e == t.len() && !t.ends_with('\n') && s > 0 { (s - 1..e, true) } else { (s..e, true) }
            }
        }
    }

    fn shift(t: &str, lines: Range<usize>, right: bool, ctx: &Ctx) -> String {
        let s = line_start(t, lines.start);
        let e = line_end(t, lines.end.max(lines.start));
        let block: Vec<String> = t[s..e]
            .split('\n')
            .map(|l| {
                if l.is_empty() {
                    String::new()
                } else if right {
                    format!("{}{l}", ctx.indent)
                } else if let Some(rest) = l.strip_prefix(&ctx.indent) {
                    rest.to_string()
                } else if let Some(rest) = l.strip_prefix('\t') {
                    rest.to_string()
                } else {
                    l.trim_start_matches(' ').to_string()
                }
            })
            .collect();
        splice(t, s..e, &block.join("\n"))
    }

    /// What a range puts in the register: whole lines end with a newline
    /// (the last line's range starts at the newline before it).
    fn yank_text(t: &str, r: &Range<usize>, linewise: bool) -> String {
        let s = &t[r.clone()];
        if !linewise {
            return s.to_string();
        }
        if r.end == t.len() && !t.ends_with('\n') && s.starts_with('\n') && r.start > 0 {
            format!("{}\n", &s[1..])
        } else if s.ends_with('\n') {
            s.to_string()
        } else {
            format!("{s}\n")
        }
    }

    /// Where a linewise range's first line starts.
    fn first_line_start(t: &str, r: &Range<usize>) -> usize {
        if r.start > 0 && r.end == t.len() && !t.ends_with('\n') && ch(t, r.start) == Some('\n') { r.start + 1 } else { r.start }
    }

    /// Apply an operator to a range. Returns the outcome; may enter Insert.
    fn operate(&mut self, op: &str, t: &str, r: Range<usize>, linewise: bool, cursor: usize, ctx: &Ctx, keys: Vec<String>) -> Outcome {
        let mut out = Outcome { consumed: true, ..Default::default() };
        match op {
            "y" => {
                out.yanked = self.set_register(Self::yank_text(t, &r, linewise), linewise);
                out.cursor = Some(if linewise {
                    // `yk` goes up to the first line; `yy` and `yj` stay.
                    let first = Self::first_line_start(t, &r);
                    if first < line_start(t, cursor) { at_col(t, first, col(t, cursor), true) } else { cursor }
                } else {
                    clamp_normal(t, r.start.min(cursor.max(r.start)))
                });
            }
            "d" => {
                out.yanked = self.set_register(Self::yank_text(t, &r, linewise), linewise);
                let nt = splice(t, r.clone(), "");
                let c = if linewise { first_nonblank(&nt, r.start.min(nt.len())) } else { clamp_normal(&nt, r.start) };
                let c = if linewise && r.start > 0 && r.start >= nt.len() { first_nonblank(&nt, line_start(&nt, nt.len().saturating_sub(1))) } else { c };
                out.text = Some(nt);
                out.cursor = Some(c);
                self.record(keys);
            }
            "c" => {
                let (r, insert_at) = if linewise {
                    // Keep the line's indentation, change the rest.
                    let s = line_start(t, r.start + usize::from(ch(t, r.start) == Some('\n') && r.start > 0));
                    let e = line_end(t, if r.end > 0 { prev(t, r.end) } else { 0 });
                    let fnb = first_nonblank(t, s);
                    (fnb..e.max(fnb), fnb)
                } else {
                    (r.clone(), r.start)
                };
                out.yanked = self.set_register(t[r.clone()].to_string(), false);
                let nt = splice(t, r, "");
                out.cursor = Some(insert_at);
                self.enter_insert(nt.len(), insert_at, keys);
                out.text = Some(nt);
            }
            ">" | "<" => {
                let nt = Self::shift(t, r.start..r.end.saturating_sub(1).max(r.start), op == ">", ctx);
                out.cursor = Some(first_nonblank(&nt, line_start(&nt, r.start.min(nt.len()))));
                out.text = Some(nt);
                self.record(keys);
            }
            "g~" | "gu" | "gU" => {
                let s: String = t[r.clone()]
                    .chars()
                    .map(|c| match op {
                        "gu" => c.to_lowercase().collect::<String>(),
                        "gU" => c.to_uppercase().collect::<String>(),
                        _ if c.is_uppercase() => c.to_lowercase().collect(),
                        _ => c.to_uppercase().collect(),
                    })
                    .collect();
                let nt = splice(t, r.clone(), &s);
                out.cursor = Some(clamp_normal(&nt, r.start));
                out.text = Some(nt);
                self.record(keys);
            }
            _ => {}
        }
        out
    }

    fn record(&mut self, keys: Vec<String>) {
        if !self.replaying {
            self.last_change = Some(Change { keys, inserted: None });
        }
    }

    fn normal_key(&mut self, key: &str, t: &str, cursor: usize, ctx: &Ctx) -> Outcome {
        let cursor = clamp_normal(t, cursor);
        if key == "escape" || key == "ctrl-[" {
            let had = !self.pending.is_empty();
            self.pending.clear();
            // A lone Escape still reaches the editor (closes menus, hovers).
            return Outcome { consumed: had, ..Default::default() };
        }
        self.pending.push(key.to_string());
        let keys = self.pending.clone();
        let (count, used) = Self::split_count(&keys);
        let rest = &keys[used..];
        let Some(k) = rest.first().map(String::as_str) else {
            return Outcome { consumed: true, ..Default::default() };
        };
        let n = count.unwrap_or(1);
        let done = |s: &mut Vim| s.pending.clear();
        let mut out = Outcome { consumed: true, ..Default::default() };

        // Operators: d c y > < g~ gu gU.
        let op = match k {
            "d" | "c" | "y" | ">" | "<" => Some((k.to_string(), 1)),
            "g" if matches!(rest.get(1).map(String::as_str), Some("~" | "u" | "U")) => Some((format!("g{}", rest[1]), 2)),
            _ => None,
        };
        if let Some((op, op_len)) = op {
            let after = &rest[op_len..];
            if after.is_empty() {
                return out;
            }
            let (count2, used2) = Self::split_count(after);
            let mrest = &after[used2..];
            if mrest.is_empty() {
                return out;
            }
            let total = n * count2.unwrap_or(1);
            let given = count.is_some() || count2.is_some();
            // Doubled: dd, cc, yy, >>, <<, g~~, guu, gUU.
            let doubled = mrest[0] == op || (op.len() == 2 && mrest[0] == op[1..]);
            if doubled {
                let last = line_count(t).saturating_sub(1);
                let l = line_of(t, cursor);
                let end_line = (l + total - 1).min(last);
                let (r, lw) = Self::span(t, cursor, start_of_line(t, end_line), Kind::Linewise);
                done(self);
                return self.operate(&op, t, r, lw, cursor, ctx, keys);
            }
            // Text objects.
            if mrest[0] == "i" || mrest[0] == "a" {
                let Some(o) = mrest.get(1) else { return out };
                done(self);
                let Some(r) = object(t, cursor, mrest[0] == "a", o.chars().next().unwrap_or(' ')) else { return out };
                return self.operate(&op, t, r, false, cursor, ctx, keys);
            }
            // `cw` changes to the end of the word, like `ce`.
            let mut mkeys: Vec<String> = mrest.to_vec();
            if op == "c" && (mkeys[0] == "w" || mkeys[0] == "W") && ch(t, cursor).is_some_and(|c| !c.is_whitespace()) {
                mkeys[0] = if mkeys[0] == "w" { "e".into() } else { "E".into() };
                // On the word's last letter, `ce` would reach the next word.
                let big = mkeys[0] == "E";
                let c0 = class(ch(t, cursor).unwrap_or(' '), big);
                let nx = next(t, cursor);
                if total == 1 && ch(t, nx).is_none_or(|x| x == '\n' || class(x, big) != c0) {
                    done(self);
                    return self.operate(&op, t, cursor..nx, false, cursor, ctx, keys);
                }
            }
            let mcount = if matches!(mkeys[0].as_str(), "G" | "g") {
                if given { total } else { 0 }
            } else {
                total
            };
            match self.motion(&mkeys, t, cursor, mcount, ctx) {
                Ok(None) => out,
                Err(()) => {
                    done(self);
                    out
                }
                Ok(Some((target, kind))) => {
                    done(self);
                    let (mut r, lw) = Self::span(t, cursor, target, kind);
                    // `dw` on a line's last word stops at the line's end.
                    if (mkeys[0] == "w" || mkeys[0] == "W") && line_of(t, target) > line_of(t, cursor) {
                        let e = line_end(t, cursor);
                        if e > cursor {
                            r = cursor..e;
                        }
                    }
                    self.operate(&op, t, r, lw, cursor, ctx, keys)
                }
            }
        } else {
            // Commands that aren't motions.
            let simple = |s: &mut Vim, o: Outcome| {
                s.pending.clear();
                o
            };
            match k {
                "i" | "a" | "I" | "A" | "o" | "O" => {
                    let (nt, at) = match k {
                        "i" => (t.to_string(), cursor),
                        "a" => (t.to_string(), if line_end(t, cursor) > cursor { next(t, cursor) } else { cursor }),
                        "I" => (t.to_string(), first_nonblank(t, cursor)),
                        "A" => (t.to_string(), line_end(t, cursor)),
                        "o" => {
                            let e = line_end(t, cursor);
                            let ind = indent_of(t, cursor).to_string();
                            let at = e + 1 + ind.len();
                            (splice(t, e..e, &format!("\n{ind}")), at)
                        }
                        _ => {
                            let s = line_start(t, cursor);
                            let ind = indent_of(t, cursor).to_string();
                            (splice(t, s..s, &format!("{ind}\n")), s + ind.len())
                        }
                    };
                    if nt != t {
                        out.text = Some(nt.clone());
                    }
                    out.cursor = Some(at);
                    self.pending.clear();
                    self.enter_insert(nt.len(), at, keys);
                    out
                }
                "x" | "X" | "s" | "D" | "C" | "S" | "Y" => {
                    let s = line_start(t, cursor);
                    let e = line_end(t, cursor);
                    let (op, r, lw) = match k {
                        "x" => {
                            let mut j = cursor;
                            for _ in 0..n {
                                if j < e {
                                    j = next(t, j);
                                }
                            }
                            ("d", cursor..j, false)
                        }
                        "s" => {
                            let mut j = cursor;
                            for _ in 0..n {
                                if j < e {
                                    j = next(t, j);
                                }
                            }
                            ("c", cursor..j, false)
                        }
                        "X" => {
                            let mut j = cursor;
                            for _ in 0..n {
                                if j > s {
                                    j = prev(t, j);
                                }
                            }
                            ("d", j..cursor, false)
                        }
                        "D" | "C" => {
                            let l = (line_of(t, cursor) + n - 1).min(line_count(t).saturating_sub(1));
                            (if k == "D" { "d" } else { "c" }, cursor..line_end(t, start_of_line(t, l)), false)
                        }
                        "S" => {
                            let l = (line_of(t, cursor) + n - 1).min(line_count(t).saturating_sub(1));
                            let (r, lw) = Self::span(t, cursor, start_of_line(t, l), Kind::Linewise);
                            ("c", r, lw)
                        }
                        _ => {
                            let l = (line_of(t, cursor) + n - 1).min(line_count(t).saturating_sub(1));
                            let (r, lw) = Self::span(t, cursor, start_of_line(t, l), Kind::Linewise);
                            ("y", r, lw)
                        }
                    };
                    self.pending.clear();
                    if r.is_empty() && op != "c" {
                        return out;
                    }
                    self.operate(op, t, r, lw, cursor, ctx, keys)
                }
                "p" | "P" => {
                    let reg = self.paste_source(ctx);
                    if reg.text.is_empty() {
                        return simple(self, out);
                    }
                    let body = reg.text.repeat(n);
                    let (nt, c) = if reg.linewise {
                        let body = if body.ends_with('\n') { body } else { format!("{body}\n") };
                        if k == "p" {
                            let at = line_end_incl(t, cursor);
                            if at == t.len() && !t.ends_with('\n') {
                                let nt = format!("{t}\n{}", body.trim_end_matches('\n'));
                                let c = first_nonblank(&nt, t.len() + 1);
                                (nt, c)
                            } else {
                                let nt = splice(t, at..at, &body);
                                (nt.clone(), first_nonblank(&nt, at))
                            }
                        } else {
                            let at = line_start(t, cursor);
                            let nt = splice(t, at..at, &body);
                            (nt.clone(), first_nonblank(&nt, at))
                        }
                    } else {
                        let at = if k == "p" && line_end(t, cursor) > cursor { next(t, cursor) } else { cursor };
                        let nt = splice(t, at..at, &body);
                        let end = at + body.len();
                        (nt.clone(), clamp_normal(&nt, prev(&nt, end)))
                    };
                    out.text = Some(nt);
                    out.cursor = Some(c);
                    self.record(keys);
                    simple(self, out)
                }
                "J" => {
                    let times = n.max(2) - 1;
                    let mut nt = t.to_string();
                    let mut c = cursor;
                    for _ in 0..times {
                        let e = line_end(&nt, c);
                        if e >= nt.len() {
                            break;
                        }
                        let ns = e + 1;
                        let fnb = first_nonblank(&nt, ns);
                        let next_line_empty = fnb == line_end(&nt, ns);
                        let sep = if next_line_empty || nt[..e].ends_with(' ') || ch(&nt, fnb) == Some(')') { "" } else { " " };
                        nt = splice(&nt, e..fnb, sep);
                        c = if sep.is_empty() { e } else { e };
                    }
                    out.cursor = Some(clamp_normal(&nt, c));
                    out.text = Some(nt);
                    self.record(keys);
                    simple(self, out)
                }
                "r" => {
                    let Some(rc) = rest.get(1) else { return out };
                    let rc = if rc == "enter" { "\n".to_string() } else { rc.clone() };
                    if rc.chars().count() != 1 {
                        return simple(self, out);
                    }
                    let e = line_end(t, cursor);
                    let mut j = cursor;
                    let mut chars = 0;
                    while chars < n && j < e {
                        j = next(t, j);
                        chars += 1;
                    }
                    if chars < n {
                        return simple(self, out);
                    }
                    let nt = splice(t, cursor..j, &rc.repeat(n));
                    let c = if rc == "\n" { cursor + n } else { prev(&nt, cursor + rc.len() * n) };
                    out.cursor = Some(clamp_normal(&nt, c));
                    out.text = Some(nt);
                    self.record(keys);
                    simple(self, out)
                }
                "~" => {
                    let e = line_end(t, cursor);
                    let mut j = cursor;
                    for _ in 0..n {
                        if j < e {
                            j = next(t, j);
                        }
                    }
                    let s: String = t[cursor..j]
                        .chars()
                        .map(|c| if c.is_uppercase() { c.to_lowercase().collect::<String>() } else { c.to_uppercase().collect() })
                        .collect();
                    let nt = splice(t, cursor..j, &s);
                    out.cursor = Some(clamp_normal(&nt, cursor + s.len()));
                    out.text = Some(nt);
                    self.record(keys);
                    simple(self, out)
                }
                "u" => {
                    out.act = Some(Act::Undo);
                    simple(self, out)
                }
                "ctrl-r" => {
                    out.act = Some(Act::Redo);
                    simple(self, out)
                }
                "ctrl-a" | "ctrl-x" => {
                    // The number at or after the cursor on this line.
                    let e = line_end(t, cursor);
                    let Some(d) = t[cursor..e].find(|c: char| c.is_ascii_digit()).map(|p| cursor + p) else { return simple(self, out) };
                    let mut s = d;
                    while s > line_start(t, s) && ch(t, prev(t, s)).is_some_and(|c| c.is_ascii_digit()) {
                        s = prev(t, s);
                    }
                    let neg = s > 0 && ch(t, s - 1) == Some('-');
                    let mut end = d;
                    while end < e && ch(t, end).is_some_and(|c| c.is_ascii_digit()) {
                        end += 1;
                    }
                    let start = if neg { s - 1 } else { s };
                    let Ok(v) = t[start..end].parse::<i64>() else { return simple(self, out) };
                    let v = if k == "ctrl-a" { v + n as i64 } else { v - n as i64 };
                    let s2 = v.to_string();
                    let nt = splice(t, start..end, &s2);
                    out.cursor = Some(start + s2.len() - 1);
                    out.text = Some(nt);
                    self.record(keys);
                    simple(self, out)
                }
                "v" | "V" => {
                    self.mode = if k == "v" { Mode::Visual } else { Mode::VisualLine };
                    self.anchor = cursor;
                    self.vcursor = cursor;
                    out.select = Some(self.visual_range(t));
                    simple(self, out)
                }
                "." => {
                    self.pending.clear();
                    let Some(change) = self.last_change.clone() else { return out };
                    self.replay(change, t, cursor, ctx)
                }
                ":" => {
                    out.act = Some(Act::CommandLine);
                    simple(self, out)
                }
                "/" | "?" => {
                    out.act = Some(Act::Search { forward: k == "/" });
                    simple(self, out)
                }
                "Z" => match rest.get(1).map(String::as_str) {
                    None => out,
                    Some("Z") => {
                        out.act = Some(Act::SaveClose);
                        simple(self, out)
                    }
                    Some("Q") => {
                        out.act = Some(Act::Close);
                        simple(self, out)
                    }
                    _ => simple(self, out),
                },
                "g" if matches!(rest.get(1).map(String::as_str), Some("d" | "t" | "T" | "J")) => {
                    match rest[1].as_str() {
                        "d" => out.act = Some(Act::GoToDefinition),
                        "t" => out.act = Some(Act::NextTab),
                        "T" => out.act = Some(Act::PrevTab),
                        _ => {
                            // Join without adding spaces.
                            let e = line_end(t, cursor);
                            if e < t.len() {
                                let nt = splice(t, e..e + 1, "");
                                out.cursor = Some(clamp_normal(&nt, e));
                                out.text = Some(nt);
                                self.record(keys);
                            }
                        }
                    }
                    simple(self, out)
                }
                _ => match self.motion(rest, t, cursor, count.unwrap_or(0).max(if matches!(k, "G" | "g") { 0 } else { n }), ctx) {
                    Ok(None) => out,
                    Err(()) => simple(self, out),
                    Ok(Some((target, _))) => {
                        out.cursor = Some(clamp_normal(t, target));
                        simple(self, out)
                    }
                },
            }
        }
    }

    fn visual_key(&mut self, key: &str, t: &str, ctx: &Ctx) -> Outcome {
        let mut out = Outcome { consumed: true, ..Default::default() };
        self.vcursor = self.vcursor.min(t.len());
        self.anchor = self.anchor.min(t.len());
        let exit = |s: &mut Vim, out: &mut Outcome, c: usize, text: &str| {
            s.mode = Mode::Normal;
            s.pending.clear();
            out.cursor = Some(clamp_normal(text, c));
        };
        if key == "escape" || key == "ctrl-[" {
            let c = self.vcursor;
            exit(self, &mut out, c, t);
            return out;
        }
        self.pending.push(key.to_string());
        let keys = self.pending.clone();
        let (count, used) = Self::split_count(&keys);
        let rest = keys[used..].to_vec();
        let Some(k) = rest.first().map(String::as_str) else { return out };
        let linewise = self.mode == Mode::VisualLine;
        let r = if linewise {
            // Whole lines, the last one with the newline before it.
            Self::span(t, self.anchor.min(self.vcursor), self.anchor.max(self.vcursor), Kind::Linewise).0
        } else {
            self.visual_range(t)
        };
        match k {
            "v" | "V" => {
                let want = if k == "v" { Mode::Visual } else { Mode::VisualLine };
                if self.mode == want {
                    let c = self.vcursor;
                    exit(self, &mut out, c, t);
                } else {
                    self.mode = want;
                    self.pending.clear();
                    out.select = Some(self.visual_range(t));
                }
                out
            }
            "o" => {
                std::mem::swap(&mut self.anchor, &mut self.vcursor);
                self.pending.clear();
                out.select = Some(self.visual_range(t));
                out
            }
            "d" | "x" | "y" | "c" | "s" | ">" | "<" | "~" | "u" | "U" | "D" | "X" | "Y" | "C" | "S" | "R" => {
                let (op, r, lw) = match k {
                    "d" | "x" => ("d", r, linewise),
                    "D" | "X" => {
                        let (r2, _) = Self::span(t, r.start, prev(t, r.end).max(r.start), Kind::Linewise);
                        ("d", r2, true)
                    }
                    "Y" => {
                        let (r2, _) = Self::span(t, r.start, prev(t, r.end).max(r.start), Kind::Linewise);
                        ("y", r2, true)
                    }
                    "C" | "S" | "R" => {
                        let (r2, _) = Self::span(t, r.start, prev(t, r.end).max(r.start), Kind::Linewise);
                        ("c", r2, true)
                    }
                    "y" => ("y", r, linewise),
                    "c" | "s" => ("c", r, linewise),
                    ">" | "<" => (k, r, true),
                    "~" => ("g~", r, false),
                    "u" => ("gu", r, false),
                    _ => ("gU", r, false),
                };
                self.mode = Mode::Normal;
                self.pending.clear();
                let start = r.start;
                let mut o = self.operate(op, t, r, lw, start, ctx, Vec::new());
                if op == "y" {
                    o.cursor = Some(clamp_normal(t, start));
                }
                // Repeating a Visual change with `.` isn't supported.
                o
            }
            "J" => {
                let lines = line_of(t, prev(t, r.end).max(r.start)) - line_of(t, r.start) + 1;
                self.mode = Mode::Normal;
                self.pending.clear();
                let start = r.start;
                let keys = vec![lines.max(2).to_string(), "J".to_string()];
                let saved = self.last_change.clone();
                self.normal_key(&keys[0], t, start, ctx);
                let o = self.normal_key(&keys[1], t, start, ctx);
                self.last_change = saved;
                o
            }
            "p" | "P" => {
                let reg = self.paste_source(ctx);
                let old = t[r.clone()].to_string();
                let body = if reg.linewise && !linewise { reg.text.trim_end_matches('\n').to_string() } else { reg.text.clone() };
                let nt = splice(t, r.clone(), &body);
                if k == "p" {
                    out.yanked = self.set_register(old, linewise);
                }
                self.mode = Mode::Normal;
                self.pending.clear();
                out.cursor = Some(clamp_normal(&nt, (r.start + body.len()).saturating_sub(1).max(r.start)));
                out.text = Some(nt);
                out
            }
            "r" => {
                let Some(rc) = rest.get(1) else { return out };
                self.mode = Mode::Normal;
                self.pending.clear();
                if rc.chars().count() != 1 {
                    return out;
                }
                let s: String = t[r.clone()].chars().map(|c| if c == '\n' { "\n".to_string() } else { rc.clone() }).collect();
                let nt = splice(t, r.clone(), &s);
                out.cursor = Some(clamp_normal(&nt, r.start));
                out.text = Some(nt);
                out
            }
            "i" | "a" => {
                let Some(o) = rest.get(1) else { return out };
                self.pending.clear();
                if let Some(obj) = object(t, self.vcursor, k == "a", o.chars().next().unwrap_or(' '))
                    && !obj.is_empty()
                {
                    self.mode = Mode::Visual;
                    self.anchor = obj.start;
                    self.vcursor = prev(t, obj.end);
                }
                out.select = Some(self.visual_range(t));
                out
            }
            ":" => {
                out.act = Some(Act::CommandLine);
                self.pending.clear();
                out
            }
            _ => {
                let n = count.unwrap_or(0);
                let n = if matches!(k, "G" | "g") { n } else { n.max(1) };
                match self.motion(&rest, t, self.vcursor, n, ctx) {
                    Ok(None) => out,
                    Err(()) => {
                        self.pending.clear();
                        out
                    }
                    Ok(Some((target, _))) => {
                        self.pending.clear();
                        // Visual mode may sit on a line's newline only when empty.
                        self.vcursor = clamp_normal(t, target);
                        out.select = Some(self.visual_range(t));
                        out
                    }
                }
            }
        }
    }

    /// The cursor to show in Visual mode (the selection's moving end).
    pub fn visual_cursor(&self) -> usize {
        self.vcursor
    }

    /// Run the last change again on `t` (`.`), as one edit.
    fn replay(&mut self, change: Change, t: &str, cursor: usize, ctx: &Ctx) -> Outcome {
        self.replaying = true;
        let mut text = t.to_string();
        let mut c = cursor;
        for k in &change.keys {
            let o = self.key(k, &text, c, ctx);
            if let Some(nt) = o.text {
                text = nt;
            }
            if let Some(nc) = o.cursor {
                c = nc;
            }
        }
        if self.mode == Mode::Insert {
            if let Some(ins) = &change.inserted {
                text = splice(&text, c..c, ins);
                c += ins.len();
            }
            let o = self.key("escape", &text, c, ctx);
            if let Some(nc) = o.cursor {
                c = nc;
            }
        }
        self.pending.clear();
        self.replaying = false;
        Outcome { consumed: true, text: (text != t).then_some(text), cursor: Some(c), ..Default::default() }
    }

    /// Search for `pat` from the cursor (`/` and `?`).
    pub fn search_for(&mut self, pat: &str, forward: bool, t: &str, cursor: usize) -> Outcome {
        self.last_search = Some((pat.to_string(), forward, false));
        match search(t, cursor, pat, forward, false) {
            Some(p) => Outcome { consumed: true, cursor: Some(p), ..Default::default() },
            None => Outcome { consumed: true, act: Some(Act::Message(format!("Pattern not found: {pat}"))), ..Default::default() },
        }
    }

    /// A `:` command.
    pub fn ex(&mut self, cmd: &str, t: &str, cursor: usize) -> Outcome {
        let cmd = cmd.trim().trim_start_matches(':').trim();
        let mut out = Outcome { consumed: true, ..Default::default() };
        if let Ok(n) = cmd.parse::<usize>() {
            let l = n.saturating_sub(1).min(line_count(t).saturating_sub(1));
            out.cursor = Some(first_nonblank(t, start_of_line(t, l)));
            return out;
        }
        if cmd == "$" {
            out.cursor = Some(first_nonblank(t, start_of_line(t, line_count(t).saturating_sub(1))));
            return out;
        }
        out.act = match cmd {
            "w" | "write" => Some(Act::Save),
            "wa" | "wall" => Some(Act::SaveAll),
            "q" | "quit" | "q!" | "quit!" | "close" => Some(Act::Close),
            "wq" | "x" | "xit" | "exit" => Some(Act::SaveClose),
            "noh" | "nohlsearch" | "" => None,
            _ => None,
        };
        if out.act.is_some() || matches!(cmd, "noh" | "nohlsearch" | "") {
            return out;
        }
        // :s/a/b/[g] on this line, :%s/a/b/[g] everywhere.
        let (whole, sub) = match cmd.strip_prefix('%') {
            Some(rest) => (true, rest),
            None => (false, cmd),
        };
        if let Some(body) = sub.strip_prefix("s").filter(|b| b.len() > 1) {
            let delim = body.chars().next().unwrap_or('/');
            let parts: Vec<&str> = body[delim.len_utf8()..].splitn(3, delim).collect();
            if parts.len() >= 2 {
                let (pat, rep) = (parts[0], parts[1]);
                let flags = parts.get(2).copied().unwrap_or("");
                let Ok(re) = regex::Regex::new(pat) else {
                    out.act = Some(Act::Message(format!("Invalid pattern: {pat}")));
                    return out;
                };
                // Vim's \1 is the regex crate's ${1}; & is the whole match.
                let mut r = String::new();
                let mut it = rep.chars().peekable();
                while let Some(c) = it.next() {
                    match c {
                        '\\' => match it.next() {
                            Some(d) if d.is_ascii_digit() => r.push_str(&format!("${{{d}}}")),
                            Some('n') => r.push('\n'),
                            Some('t') => r.push('\t'),
                            Some(o) => r.push(o),
                            None => {}
                        },
                        '&' => r.push_str("${0}"),
                        '$' => r.push_str("$$"),
                        o => r.push(o),
                    }
                }
                let global = flags.contains('g');
                let range = if whole { 0..t.len() } else { line_start(t, cursor)..line_end(t, cursor) };
                let region = &t[range.clone()];
                let new_region = if whole {
                    region
                        .split('\n')
                        .map(|l| if global { re.replace_all(l, r.as_str()).into_owned() } else { re.replace(l, r.as_str()).into_owned() })
                        .collect::<Vec<_>>()
                        .join("\n")
                } else if global {
                    re.replace_all(region, r.as_str()).into_owned()
                } else {
                    re.replace(region, r.as_str()).into_owned()
                };
                if new_region == region {
                    out.act = Some(Act::Message(format!("Pattern not found: {pat}")));
                    return out;
                }
                let nt = splice(t, range.clone(), &new_region);
                out.cursor = Some(first_nonblank(&nt, line_start(&nt, range.start.min(nt.len()))));
                out.text = Some(nt);
                return out;
            }
        }
        out.act = Some(Act::Message(format!("Not an editor command: {cmd}")));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run keys from `start` (where `|` marks the cursor) and return the text
    /// with the cursor marked again.
    fn run(start: &str, keys: &[&str]) -> (String, Vim) {
        let mut vim = Vim::new();
        run_with(&mut vim, start, keys)
    }

    fn run_with(vim: &mut Vim, start: &str, keys: &[&str]) -> (String, Vim) {
        let c = start.find('|').expect("cursor");
        let mut text = start.replacen('|', "", 1);
        let mut cursor = c;
        let ctx = Ctx { clipboard: None, ..Default::default() };
        for k in keys {
            let o = vim.key(k, &text, cursor, &ctx);
            if let Some(t) = o.text {
                text = t;
            }
            if let Some(c) = o.cursor {
                cursor = c;
            }
            if vim.mode == Mode::Insert && k.len() == 1 && !o.consumed && !["escape"].contains(k) {
                // Typing in Insert mode goes to the editor.
            }
        }
        let shown = if matches!(vim.mode, Mode::Visual | Mode::VisualLine) { vim.visual_cursor() } else { cursor };
        let mut out = text.clone();
        out.insert(shown.min(out.len()), '|');
        let state = std::mem::take(vim);
        (out, state)
    }

    /// Type text in Insert mode (what the editor would do).
    fn insert(text: &mut String, cursor: &mut usize, s: &str) {
        text.insert_str(*cursor, s);
        *cursor += s.len();
    }

    #[core::prelude::v1::test]
    fn motions() {
        assert_eq!(run("|foo bar.baz", &["w"]).0, "foo |bar.baz");
        assert_eq!(run("|foo bar.baz", &["w", "w"]).0, "foo bar|.baz");
        assert_eq!(run("|foo bar.baz", &["W"]).0, "foo |bar.baz");
        assert_eq!(run("|foo bar.baz qux", &["2", "W"]).0, "foo bar.baz |qux");
        assert_eq!(run("foo bar|.baz", &["b"]).0, "foo |bar.baz");
        assert_eq!(run("|foo bar", &["e"]).0, "fo|o bar");
        assert_eq!(run("|foo bar", &["e", "e"]).0, "foo ba|r");
        assert_eq!(run("foo ba|r", &["g", "e"]).0, "fo|o bar");
        assert_eq!(run("  hello |world", &["0"]).0, "|  hello world");
        assert_eq!(run("  hello |world", &["^"]).0, "  |hello world");
        assert_eq!(run("|hello world", &["$"]).0, "hello worl|d");
        assert_eq!(run("|abc\n\ndef", &["w"]).0, "abc\n|\ndef");
        assert_eq!(run("|abc\n\ndef", &["w", "w"]).0, "abc\n\n|def");
        assert_eq!(run("abc\n\n|def", &["b"]).0, "abc\n|\ndef");
        assert_eq!(run("ab|cdef", &["h", "h", "h"]).0, "|abcdef");
        assert_eq!(run("abcde|f", &["l"]).0, "abcde|f");
        assert_eq!(run("a|bcdef\nxy\nlonger line", &["j"]).0, "abcdef\nx|y\nlonger line");
        assert_eq!(run("abcde|f\nxy\nlonger line", &["j", "j"]).0, "abcdef\nxy\nlonge|r line");
        assert_eq!(run("one\n  two\nthree|", &["g", "g"]).0, "|one\n  two\nthree");
        assert_eq!(run("|one\n  two\nthree", &["G"]).0, "one\n  two\n|three");
        assert_eq!(run("|one\n  two\nthree", &["2", "G"]).0, "one\n  |two\nthree");
        assert_eq!(run("|a(b)c(d)", &["f", "("]).0, "a|(b)c(d)");
        assert_eq!(run("|a(b)c(d)", &["f", "(", ";"]).0, "a(b)c|(d)");
        assert_eq!(run("|a(b)c(d)", &["t", "("]).0, "|a(b)c(d)");
        assert_eq!(run("|a(b)c(d)", &["2", "t", "("]).0, "a(b)|c(d)");
        assert_eq!(run("a(b)c(|d)", &["F", "("]).0, "a(b)c|(d)");
        assert_eq!(run("a(b)c(|d)", &["2", "F", "("]).0, "a|(b)c(d)");
        assert_eq!(run("|f(a, (b))", &["%"]).0, "f(a, (b)|)");
        assert_eq!(run("f(a, (b)|)", &["%"]).0, "f|(a, (b))");
        assert_eq!(run("|a\nb\n\nc\nd", &["}"]).0, "a\nb\n|\nc\nd");
        assert_eq!(run("a\nb\n\nc\n|d", &["{"]).0, "a\nb\n|\nc\nd");
        assert_eq!(run("|foo x foo foobar foo", &["*"]).0, "foo x |foo foobar foo");
        assert_eq!(run("|foo x foo foobar foo", &["*", "n"]).0, "foo x foo foobar |foo");
        assert_eq!(run("|foo x foo foobar foo", &["*", "N"]).0, "|foo x foo foobar foo");
    }

    #[core::prelude::v1::test]
    fn operators() {
        assert_eq!(run("|foo bar baz", &["d", "w"]).0, "|bar baz");
        assert_eq!(run("|foo bar baz", &["2", "d", "w"]).0, "|baz");
        assert_eq!(run("|foo bar baz", &["d", "2", "w"]).0, "|baz");
        assert_eq!(run("foo |bar\nnext", &["d", "w"]).0, "foo| \nnext");
        assert_eq!(run("|foo bar", &["d", "e"]).0, "| bar");
        assert_eq!(run("foo |bar baz", &["d", "$"]).0, "foo| ");
        assert_eq!(run("foo b|ar baz", &["D"]).0, "foo |b");
        assert_eq!(run("foo b|ar baz", &["d", "0"]).0, "|ar baz");
        assert_eq!(run("one\nt|wo\nthree", &["d", "d"]).0, "one\n|three");
        assert_eq!(run("one\ntwo\nthr|ee", &["d", "d"]).0, "one\n|two");
        assert_eq!(run("o|ne\ntwo\nthree", &["2", "d", "d"]).0, "|three");
        assert_eq!(run("o|ne\ntwo\nthree", &["d", "j"]).0, "|three");
        assert_eq!(run("one\ntwo\nth|ree", &["d", "k"]).0, "|one");
        assert_eq!(run("one\n|two\nthree\nfour", &["d", "G"]).0, "|one");
        assert_eq!(run("|abc", &["x"]).0, "|bc");
        assert_eq!(run("ab|c", &["x"]).0, "a|b");
        assert_eq!(run("|abcd", &["3", "x"]).0, "|d");
        assert_eq!(run("abc|d", &["X"]).0, "ab|d");
        assert_eq!(run("|aBc", &["~", "~"]).0, "Ab|c");
        assert_eq!(run("|abc", &["r", "x"]).0, "|xbc");
        assert_eq!(run("|abc", &["3", "r", "x"]).0, "xx|x");
        assert_eq!(run("|a\n  b\nc", &["J"]).0, "a| b\nc");
        assert_eq!(run("|a\n  b\nc", &["3", "J"]).0, "a b| c");
        assert_eq!(run("|foo\nbar", &[">", ">"]).0, "    |foo\nbar");
        assert_eq!(run("    |foo\nbar", &["<", "<"]).0, "|foo\nbar");
        assert_eq!(run("|a\nb\nc", &[">", "j"]).0, "    |a\n    b\nc");
        assert_eq!(run("|hello world", &["g", "U", "w"]).0, "|HELLO world");
        assert_eq!(run("|Hello", &["g", "u", "u"]).0, "|hello");
        assert_eq!(run("x = |5;", &["ctrl-a"]).0, "x = |6;");
        assert_eq!(run("|x = 9;", &["3", "ctrl-a"]).0, "x = 1|2;");
        assert_eq!(run("|x = -1;", &["2", "ctrl-x"]).0, "x = -|3;");
    }

    #[core::prelude::v1::test]
    fn text_objects() {
        assert_eq!(run("foo b|ar baz", &["d", "i", "w"]).0, "foo | baz");
        assert_eq!(run("foo b|ar baz", &["d", "a", "w"]).0, "foo |baz");
        assert_eq!(run("say \"hel|lo there\" ok", &["d", "i", "\""]).0, "say \"|\" ok");
        assert_eq!(run("say \"hel|lo there\" ok", &["d", "a", "\""]).0, "say | ok");
        assert_eq!(run("|x = 'a'", &["d", "i", "'"]).0, "x = '|'");
        assert_eq!(run("f(a, (b|), c)", &["d", "i", "("]).0, "f(a, (|), c)");
        assert_eq!(run("f(a, (b), |c)", &["d", "i", "("]).0, "f(|)");
        assert_eq!(run("f(a, (b), |c)", &["d", "a", "b"]).0, "|f");
        assert_eq!(run("fn f() {\n    a;|\n    b;\n}\n", &["d", "i", "{"]).0, "fn f() {\n|}\n");
        assert_eq!(run("v = [1, |2]", &["d", "i", "]"]).0, "v = [|]");
    }

    #[core::prelude::v1::test]
    fn change_and_insert() {
        let (s, v) = run("|foo bar", &["c", "w"]);
        assert_eq!((s.as_str(), v.mode), ("| bar", Mode::Insert));
        let (s, v) = run("fo|o bar", &["c", "w"]);
        assert_eq!((s.as_str(), v.mode), ("fo| bar", Mode::Insert));
        let (s, _) = run("    foo |bar\nx", &["c", "c"]);
        assert_eq!(s, "    |\nx");
        let (s, _) = run("foo |bar baz", &["C"]);
        assert_eq!(s, "foo |");
        let (s, _) = run("|abc", &["s"]);
        assert_eq!(s, "|bc");
        let (s, v) = run("  ab|c\nd", &["o"]);
        assert_eq!((s.as_str(), v.mode), ("  abc\n  |\nd", Mode::Insert));
        let (s, _) = run("  ab|c\nd", &["O"]);
        assert_eq!(s, "  |\n  abc\nd");
        assert_eq!(run("  ab|c", &["I"]).0, "  |abc");
        assert_eq!(run("  a|bc", &["A"]).0, "  abc|");
        assert_eq!(run("a|bc", &["a"]).0, "ab|c");
        // Escape steps back onto the last character typed.
        let mut vim = Vim::new();
        let ctx = Ctx::default();
        let mut text = "ab".to_string();
        let mut cursor = 0;
        let o = vim.key("A", &text, cursor, &ctx);
        cursor = o.cursor.unwrap();
        insert(&mut text, &mut cursor, "cd");
        let o = vim.key("escape", &text, cursor, &ctx);
        assert!(!o.consumed);
        assert_eq!((o.cursor, vim.mode), (Some(3), Mode::Normal));
    }

    #[core::prelude::v1::test]
    fn yank_and_paste() {
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|one\ntwo", &["y", "y", "p"]);
        assert_eq!(s, "one\n|one\ntwo");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|one\ntwo", &["y", "y", "j", "p"]);
        assert_eq!(s, "one\ntwo\n|one");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "one\n|two", &["y", "y", "P"]);
        assert_eq!(s, "one\n|two\ntwo");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|foo bar", &["y", "w", "$", "p"]);
        assert_eq!(s, "foo barfoo| ");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|abc", &["x", "p"]);
        assert_eq!(s, "b|ac");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "a\n|b\nc", &["d", "d", "p"]);
        assert_eq!(s, "a\nc\n|b");
        // The system clipboard wins when something else put text there.
        let mut vim = Vim::new();
        let ctx = Ctx { clipboard: Some("XY".into()), ..Default::default() };
        let o = vim.key("p", "|ab".trim_start_matches('|'), 0, &ctx);
        assert_eq!(o.text.as_deref(), Some("aXYb"));
    }

    #[core::prelude::v1::test]
    fn visual() {
        let (s, v) = run("|foo bar", &["v", "e"]);
        assert_eq!((s.as_str(), v.mode), ("fo|o bar", Mode::Visual));
        assert_eq!(run("|foo bar", &["v", "e", "d"]).0, "| bar");
        assert_eq!(run("one\n|two\nthree", &["V", "d"]).0, "one\n|three");
        assert_eq!(run("one\n|two\nthree", &["V", "j", "d"]).0, "|one");
        assert_eq!(run("|a\nb\nc", &["V", "j", ">"]).0, "    |a\n    b\nc");
        assert_eq!(run("|abc def", &["v", "e", "U"]).0, "|ABC def");
        assert_eq!(run("say \"hel|lo\"", &["v", "i", "\"", "d"]).0, "say \"|\"");
        assert_eq!(run("|ab cd", &["v", "l", "c"]).0, "| cd");
        assert_eq!(run("|ab cd", &["v", "l", "r", "x"]).0, "|xx cd");
        assert_eq!(run("ab |cd", &["v", "e", "o", "escape"]).0, "ab |cd");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|ab cd", &["y", "w", "w", "v", "e", "p"]);
        assert_eq!(s, "ab ab| ");
    }

    #[core::prelude::v1::test]
    fn dot_repeats() {
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|a b c d", &["d", "w", "."]);
        assert_eq!(s, "|c d");
        let mut vim = Vim::new();
        let (s, _) = run_with(&mut vim, "|1\n2\n3\n4", &["d", "d", "."]);
        assert_eq!(s, "|3\n4");
        // A change that typed text types it again.
        let mut vim = Vim::new();
        let ctx = Ctx::default();
        let mut text = "foo foo".to_string();
        let mut cursor = 0;
        for k in ["c", "w"] {
            let o = vim.key(k, &text, cursor, &ctx);
            if let Some(t) = o.text {
                text = t;
            }
            cursor = o.cursor.unwrap_or(cursor);
        }
        insert(&mut text, &mut cursor, "bar");
        let o = vim.key("escape", &text, cursor, &ctx);
        cursor = o.cursor.unwrap();
        for k in ["w", "."] {
            let o = vim.key(k, &text, cursor, &ctx);
            if let Some(t) = o.text {
                text = t;
            }
            cursor = o.cursor.unwrap_or(cursor);
        }
        assert_eq!(text, "bar bar");
        assert_eq!(cursor, 6);
    }

    #[core::prelude::v1::test]
    fn ex_commands() {
        let mut vim = Vim::new();
        assert_eq!(vim.ex("w", "", 0).act, Some(Act::Save));
        assert_eq!(vim.ex(":wq", "", 0).act, Some(Act::SaveClose));
        assert_eq!(vim.ex("q", "", 0).act, Some(Act::Close));
        assert_eq!(vim.ex("3", "a\nb\n  c\nd", 0).cursor, Some(6));
        let o = vim.ex("s/foo/bar/", "foo foo\nfoo", 0);
        assert_eq!(o.text.as_deref(), Some("bar foo\nfoo"));
        let o = vim.ex("%s/foo/bar/g", "foo foo\nfoo", 0);
        assert_eq!(o.text.as_deref(), Some("bar bar\nbar"));
        let o = vim.ex(r"%s/(\w+)=(\w+)/\2=\1/", "a=b\nc=d", 0);
        assert_eq!(o.text.as_deref(), Some("b=a\nd=c"));
        assert!(matches!(vim.ex("frobnicate", "", 0).act, Some(Act::Message(_))));
        let o = vim.search_for("needle", true, "hay needle hay needle", 5);
        assert_eq!(o.cursor, Some(15));
        let (s, _) = run_with(&mut vim, "|hay needle hay needle", &["n"]);
        assert_eq!(s, "hay |needle hay needle");
    }

    #[core::prelude::v1::test]
    fn pending_and_escape() {
        let mut vim = Vim::new();
        let ctx = Ctx::default();
        assert!(vim.key("d", "abc", 0, &ctx).consumed);
        assert_eq!(vim.pending(), "d");
        let o = vim.key("escape", "abc", 0, &ctx);
        assert!(o.consumed && vim.pending().is_empty());
        // A lone Escape in Normal mode reaches the editor.
        assert!(!vim.key("escape", "abc", 0, &ctx).consumed);
        // Unknown keys are swallowed, not typed.
        let o = vim.key("q", "abc", 0, &ctx);
        assert!(o.consumed && o.text.is_none());
        assert!(vim.pending().is_empty());
    }
}
