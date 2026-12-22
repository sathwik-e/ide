//! QStar patch: snippets with tab stops.
//!
//! A snippet is text with numbered places to fill in, written in the syntax
//! language servers and VS Code use: `$1`, `${1:default}`, `${1|one,two|}`,
//! `$0` for where the cursor ends, `$NAME` / `${NAME:default}` variables and
//! `\$`, `\}`, `\\` escapes. After insertion Tab and Shift-Tab move between
//! the places; a number used twice is edited in both places at once.

use std::ops::Range;

use gpui::{Context, Window};

use super::{EditorMode, InputBaseState, RopeExt as _};

/// Parsed snippet: the text to insert and its tab stops, in visiting order
/// (`$1`, `$2`, … then `$0`). Ranges are byte offsets into `text`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snippet {
    pub text: String,
    pub stops: Vec<Vec<Range<usize>>>,
}

#[derive(Debug, Clone)]
enum Node {
    Text(String),
    Stop { index: u32, children: Vec<Node> },
    Choice { index: u32, first: String },
    Var { name: String, default: Vec<Node> },
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    _src: &'a str,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }

    /// Nodes until end of input or, inside a placeholder, an unescaped `}`.
    fn nodes(&mut self, nested: bool) -> Vec<Node> {
        let mut out = Vec::new();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                match self.peek_at(1) {
                    Some(n @ ('$' | '}' | '\\')) => {
                        text.push(n);
                        self.pos += 2;
                    }
                    _ => {
                        text.push('\\');
                        self.pos += 1;
                    }
                }
                continue;
            }
            if nested && c == '}' {
                break;
            }
            if c == '$' {
                let save = self.pos;
                if let Some(node) = self.dollar() {
                    if !text.is_empty() {
                        out.push(Node::Text(std::mem::take(&mut text)));
                    }
                    out.push(node);
                    continue;
                }
                self.pos = save + 1;
                text.push('$');
                continue;
            }
            text.push(c);
            self.pos += 1;
        }
        if !text.is_empty() {
            out.push(Node::Text(text));
        }
        out
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        self.chars[start..self.pos].iter().collect::<String>().parse().ok()
    }

    fn name(&mut self) -> Option<String> {
        let start = self.pos;
        if !self.peek().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
            return None;
        }
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            self.pos += 1;
        }
        Some(self.chars[start..self.pos].iter().collect())
    }

    /// At a `$`: a tab stop, placeholder, choice or variable. `None` (with
    /// the position left anywhere) when it's a literal dollar sign.
    fn dollar(&mut self) -> Option<Node> {
        self.pos += 1; // $
        if let Some(index) = self.number() {
            return Some(Node::Stop { index, children: Vec::new() });
        }
        if let Some(name) = self.name() {
            return Some(Node::Var { name, default: Vec::new() });
        }
        if self.peek() != Some('{') {
            return None;
        }
        self.pos += 1;
        if let Some(index) = self.number() {
            match self.peek()? {
                '}' => {
                    self.pos += 1;
                    Some(Node::Stop { index, children: Vec::new() })
                }
                ':' => {
                    self.pos += 1;
                    let children = self.nodes(true);
                    (self.peek() == Some('}')).then(|| {
                        self.pos += 1;
                        Node::Stop { index, children }
                    })
                }
                '|' => {
                    self.pos += 1;
                    let mut options = vec![String::new()];
                    loop {
                        match self.peek()? {
                            '\\' => {
                                let n = self.peek_at(1)?;
                                options.last_mut()?.push(n);
                                self.pos += 2;
                            }
                            ',' => {
                                options.push(String::new());
                                self.pos += 1;
                            }
                            '|' if self.peek_at(1) == Some('}') => {
                                self.pos += 2;
                                break;
                            }
                            c => {
                                options.last_mut()?.push(c);
                                self.pos += 1;
                            }
                        }
                    }
                    Some(Node::Choice { index, first: options.swap_remove(0) })
                }
                _ => None,
            }
        } else {
            let name = self.name()?;
            match self.peek()? {
                '}' => {
                    self.pos += 1;
                    Some(Node::Var { name, default: Vec::new() })
                }
                ':' => {
                    self.pos += 1;
                    let default = self.nodes(true);
                    (self.peek() == Some('}')).then(|| {
                        self.pos += 1;
                        Node::Var { name, default }
                    })
                }
                '/' => {
                    // A transform (`${NAME/regex/format/flags}`): keep the
                    // plain value and skip the rest.
                    let mut depth = 0;
                    while let Some(c) = self.peek() {
                        self.pos += 1;
                        match c {
                            '\\' => self.pos += 1,
                            '{' => depth += 1,
                            '}' if depth == 0 => return Some(Node::Var { name, default: Vec::new() }),
                            '}' => depth -= 1,
                            _ => {}
                        }
                    }
                    None
                }
                _ => None,
            }
        }
    }
}

/// The text a placeholder stands for, used where its number appears again.
fn plain(nodes: &[Node], var: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Stop { children, .. } => out.push_str(&plain(children, var)),
            Node::Choice { first, .. } => out.push_str(first),
            Node::Var { name, default } => match var(name) {
                Some(v) => out.push_str(&v),
                None => out.push_str(&plain(default, var)),
            },
        }
    }
    out
}

fn first_placeholders(nodes: &[Node], found: &mut std::collections::HashMap<u32, Vec<Node>>) {
    for node in nodes {
        match node {
            Node::Stop { index, children } => {
                if !children.is_empty() {
                    found.entry(*index).or_insert_with(|| children.clone());
                }
                first_placeholders(children, found);
            }
            Node::Choice { index, first } => {
                found.entry(*index).or_insert_with(|| vec![Node::Text(first.clone())]);
            }
            Node::Var { default, .. } => first_placeholders(default, found),
            Node::Text(_) => {}
        }
    }
}

impl Snippet {
    /// Parse `src`. `var` answers variables such as `TM_FILENAME`; one it
    /// doesn't know uses its default (or nothing).
    pub fn parse(src: &str, var: &dyn Fn(&str) -> Option<String>) -> Snippet {
        let mut parser = Parser { chars: src.chars().collect(), pos: 0, _src: src };
        let mut nodes = parser.nodes(false);
        // A stray `}` at the top level is text.
        while parser.pos < parser.chars.len() {
            parser.pos += 1;
            nodes.push(Node::Text("}".into()));
            nodes.extend(parser.nodes(false));
        }
        let mut defaults = std::collections::HashMap::new();
        first_placeholders(&nodes, &mut defaults);

        let mut text = String::new();
        let mut stops: std::collections::BTreeMap<u32, Vec<Range<usize>>> = Default::default();
        fn render(
            nodes: &[Node],
            text: &mut String,
            stops: &mut std::collections::BTreeMap<u32, Vec<Range<usize>>>,
            defaults: &std::collections::HashMap<u32, Vec<Node>>,
            var: &dyn Fn(&str) -> Option<String>,
        ) {
            for node in nodes {
                match node {
                    Node::Text(t) => text.push_str(t),
                    Node::Stop { index, children } => {
                        let start = text.len();
                        if children.is_empty() {
                            if let Some(d) = defaults.get(index) {
                                text.push_str(&plain(d, var));
                            }
                        } else {
                            render(children, text, stops, defaults, var);
                        }
                        stops.entry(*index).or_default().push(start..text.len());
                    }
                    Node::Choice { index, first } => {
                        let start = text.len();
                        text.push_str(first);
                        stops.entry(*index).or_default().push(start..text.len());
                    }
                    Node::Var { name, default } => match var(name) {
                        Some(v) => text.push_str(&v),
                        None => render(default, text, stops, defaults, var),
                    },
                }
            }
        }
        render(&nodes, &mut text, &mut stops, &defaults, var);

        let last = stops.remove(&0).unwrap_or_else(|| vec![text.len()..text.len()]);
        let mut ordered: Vec<Vec<Range<usize>>> = stops.into_values().collect();
        ordered.push(last);
        Snippet { text, stops: ordered }
    }

    /// Whether there's anywhere to Tab to besides the end.
    pub fn has_placeholders(&self) -> bool {
        self.stops.len() > 1
    }

    /// The snippet as typed at a line indented with `indent`: later lines get
    /// that indentation and each tab becomes `tab`.
    pub fn indented(&self, indent: &str, tab: &str) -> Snippet {
        if !self.text.contains(['\n', '\t']) {
            return self.clone();
        }
        let mut map = Vec::with_capacity(self.text.len() + 1);
        let mut text = String::with_capacity(self.text.len());
        for (i, c) in self.text.char_indices() {
            while map.len() <= i {
                map.push(text.len());
            }
            match c {
                '\n' => {
                    text.push('\n');
                    text.push_str(indent);
                }
                '\t' => text.push_str(tab),
                c => text.push(c),
            }
        }
        while map.len() <= self.text.len() {
            map.push(text.len());
        }
        // A position right after a newline belongs after the indentation.
        let at = |o: usize| map[o];
        let stops = self
            .stops
            .iter()
            .map(|ranges| ranges.iter().map(|r| at(r.start)..at(r.end)).collect())
            .collect();
        Snippet { text, stops }
    }
}

/// The tab stops of the snippet being filled in, in document offsets.
#[derive(Debug, Clone, Default)]
pub(crate) struct SnippetSession {
    pub(crate) stops: Vec<Vec<Range<usize>>>,
    pub(crate) active: usize,
}

impl SnippetSession {
    /// Follow an edit of `range` (old offsets) that left `new_len` bytes.
    /// Returns false when the edit tore through a stop and the session is
    /// over.
    pub(crate) fn adjust(&mut self, range: &Range<usize>, new_len: usize) -> bool {
        let old_len = range.end - range.start;
        let shift = |o: usize| (o + new_len).saturating_sub(old_len);
        for (i, ranges) in self.stops.iter_mut().enumerate() {
            let active = i == self.active;
            for r in ranges.iter_mut() {
                let inside = r.start <= range.start && range.end <= r.end;
                let only_at_edge =
                    range.start == range.end && (range.start == r.start || range.start == r.end);
                if inside && (active || !only_at_edge) {
                    r.end = shift(r.end);
                } else if range.end <= r.start {
                    r.start = shift(r.start);
                    r.end = shift(r.end);
                } else if range.start >= r.end {
                } else {
                    return false;
                }
            }
        }
        true
    }
}

impl InputBaseState<EditorMode> {
    /// QStar patch: replace `range` (byte offsets) with a snippet and select
    /// its first place to fill in. `var` answers snippet variables; the
    /// editor itself knows `TM_SELECTED_TEXT`, `TM_CURRENT_LINE`,
    /// `TM_CURRENT_WORD`, `TM_LINE_INDEX` and `TM_LINE_NUMBER`.
    pub fn insert_snippet(
        &mut self,
        range: Range<usize>,
        snippet: &str,
        var: &dyn Fn(&str) -> Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_editable() {
            return;
        }
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        let line_start = {
            let row = self.text.offset_to_point(range.start).row;
            self.text.line_start_offset(row)
        };
        let line = self.text.slice(line_start..self.text.len()).to_string();
        let line = line.split('\n').next().unwrap_or("").trim_end_matches('\r').to_string();
        let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let selected = self.text.slice(range.clone()).to_string();
        let row = self.text.offset_to_point(range.start).row;
        let word = self
            .text
            .word_range(range.start)
            .map(|r| self.text.slice(r).to_string())
            .unwrap_or_default();
        let builtin = |name: &str| -> Option<String> {
            match name {
                "TM_SELECTED_TEXT" => Some(selected.clone()),
                "TM_CURRENT_LINE" => Some(line.clone()),
                "TM_CURRENT_WORD" => Some(word.clone()),
                "TM_LINE_INDEX" => Some(row.to_string()),
                "TM_LINE_NUMBER" => Some((row + 1).to_string()),
                _ => var(name),
            }
        };
        let tab = self.mode.tab_size().to_string();
        let parsed = Snippet::parse(snippet, &builtin).indented(&indent, &tab);

        self.extras.snippet = None;
        self.selections.remove_all_but_active();
        let start = range.start;
        let was_inserting = self.completion_inserting;
        self.completion_inserting = true;
        let range16 = self.range_to_utf16(&range);
        self.replace_text_in_range_silent(Some(range16), &parsed.text, window, cx);
        self.completion_inserting = was_inserting;

        let stops: Vec<Vec<Range<usize>>> = parsed
            .stops
            .iter()
            .map(|rs| rs.iter().map(|r| start + r.start..start + r.end).collect())
            .collect();
        if parsed.has_placeholders() {
            self.extras.snippet = Some(SnippetSession { stops, active: 0 });
            self.select_snippet_stop(cx);
        } else if let Some(end) = stops.last().and_then(|r| r.first()) {
            self.set_selected_range(end.clone(), cx);
        }
        self.focus(window, cx);
        cx.notify();
    }

    /// Whether Tab is moving between a snippet's places right now.
    pub fn in_snippet(&self) -> bool {
        self.extras.snippet.is_some()
    }

    fn select_snippet_stop(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.extras.snippet.as_ref() else {
            return;
        };
        let ranges = session.stops[session.active].clone();
        let last = session.active + 1 == session.stops.len();
        let mut iter = ranges.into_iter();
        if let Some(first) = iter.next() {
            self.set_selected_range(first, cx);
            for r in iter {
                self.add_selection(r, cx);
            }
        }
        if last {
            self.extras.snippet = None;
        }
        cx.notify();
    }

    /// Select the current place again (after edits elsewhere moved it).
    pub(crate) fn reselect_snippet_stop(&mut self, cx: &mut Context<Self>) {
        self.select_snippet_stop(cx);
    }

    /// Tab (or Shift-Tab) inside a snippet: select the next (previous) place.
    pub(crate) fn snippet_jump(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.extras.snippet.as_mut() else {
            return false;
        };
        if forward {
            session.active = (session.active + 1).min(session.stops.len() - 1);
        } else {
            session.active = session.active.saturating_sub(1);
        }
        self.select_snippet_stop(cx);
        true
    }

    pub(crate) fn end_snippet(&mut self, cx: &mut Context<Self>) -> bool {
        if self.extras.snippet.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(src: &str) -> Snippet {
        Snippet::parse(src, &|name| (name == "TM_FILENAME").then(|| "a.rs".to_string()))
    }

    #[test]
    fn plain_text_ends_at_the_end() {
        let s = p("hello");
        assert_eq!(s.text, "hello");
        assert_eq!(s.stops, vec![vec![5..5]]);
        assert!(!s.has_placeholders());
    }

    #[test]
    fn stops_in_order_with_zero_last() {
        let s = p("fn ${1:name}(${2}) {\n\t$0\n}");
        assert_eq!(s.text, "fn name() {\n\t\n}");
        assert_eq!(s.stops, vec![vec![3..7], vec![8..8], vec![13..13]]);
    }

    #[test]
    fn mirrors_take_the_placeholder() {
        let s = p("${1:i} = 0; $1 < n; $1++");
        assert_eq!(s.text, "i = 0; i < n; i++");
        assert_eq!(s.stops[0], vec![0..1, 7..8, 14..15]);
    }

    #[test]
    fn nested_choice_variables_and_escapes() {
        let s = p("${1:outer ${2:inner}} ${3|a,b|} $TM_FILENAME ${UNKNOWN:dflt} \\$5 \\} $ cost");
        assert_eq!(s.text, "outer inner a a.rs dflt $5 } $ cost");
        assert_eq!(s.stops[0], vec![0..11]);
        assert_eq!(s.stops[1], vec![6..11]);
        assert_eq!(s.stops[2], vec![12..13]);
    }

    #[test]
    fn unterminated_placeholder_is_text() {
        let s = p("${1:abc");
        assert_eq!(s.text, "${1:abc");
    }

    #[test]
    fn transforms_keep_the_value() {
        let s = p("${TM_FILENAME/(.*)\\..+$/$1/}!");
        assert_eq!(s.text, "a.rs!");
    }

    #[test]
    fn indentation_follows_the_line() {
        let s = p("if x {\n\t$1\n}$0").indented("    ", "  ");
        assert_eq!(s.text, "if x {\n      \n    }");
        assert_eq!(s.stops[0], vec![13..13]);
        assert_eq!(s.stops[1], vec![19..19]);
    }

    #[test]
    fn session_grows_the_active_stop_and_shifts_the_rest() {
        let mut s = SnippetSession { stops: vec![vec![3..3, 10..10], vec![12..12]], active: 0 };
        // Type "ab" at the first copy of the active stop.
        assert!(s.adjust(&(3..3), 2));
        assert_eq!(s.stops[0], vec![3..5, 12..12]);
        assert_eq!(s.stops[1], vec![14..14]);
        // Then at the mirror.
        assert!(s.adjust(&(12..12), 2));
        assert_eq!(s.stops[0], vec![3..5, 12..14]);
        assert_eq!(s.stops[1], vec![16..16]);
        // An edit across a stop ends the session.
        assert!(!s.adjust(&(4..13), 0));
    }
}
