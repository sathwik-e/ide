//! Emmet: abbreviations that expand into HTML (`ul>li.item$*3`) or CSS
//! (`m10-20`, `df`, `w100p`).
//!
//! The expansion is a snippet (see [`gpui_kit::component::input::Snippet`]):
//! empty attributes and empty elements become places Tab moves between.
//!
//! HTML syntax: `tag#id.class[attr=value]{text}`, `>` child, `+` sibling,
//! `^` up a level, `*N` repeat, `$` (or `$$`, `$@-`) the repeat number,
//! `( )` groups, and `!` for an HTML5 page. A missing tag is implied from
//! its parent (`li` in a list, `td` in a row, otherwise `div`).

/// Characters an HTML abbreviation is made of outside `[...]` and `{...}`.
fn abbrev_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '#' | '>' | '+' | '^' | '*' | '$' | '@' | '!' | ':' | '_' | '-' | '(' | ')')
}

/// The abbreviation that ends at the end of `before` (the text of the line
/// up to the cursor): its byte start. `None` when there's nothing there or
/// the cursor is inside a tag (`<div cla|`).
pub fn abbreviation_start(before: &str) -> Option<usize> {
    if let (Some(open), close) = (before.rfind('<'), before.rfind('>')) {
        if close.is_none_or(|c| c < open) {
            return None;
        }
    }
    // Don't reach back into a tag that's already written (`<p>hello`).
    let limit = match before.rfind('<') {
        Some(open) => before[open..].find('>').map(|c| open + c + 1).unwrap_or(0),
        None => 0,
    };
    let chars: Vec<(usize, char)> = before[limit..].char_indices().map(|(i, c)| (i + limit, c)).collect();
    let mut depth_brace = 0usize;
    let mut depth_bracket = 0usize;
    let mut start = before.len();
    for &(i, c) in chars.iter().rev() {
        match c {
            '}' => depth_brace += 1,
            '{' if depth_brace > 0 => depth_brace -= 1,
            ']' if depth_brace == 0 => depth_bracket += 1,
            '[' if depth_brace == 0 && depth_bracket > 0 => depth_bracket -= 1,
            _ if depth_brace > 0 || depth_bracket > 0 => {}
            c if abbrev_char(c) => {}
            _ => break,
        }
        start = i;
    }
    if depth_brace > 0 || depth_bracket > 0 || start == before.len() {
        return None;
    }
    // `>` right after text (`a > b` in prose) isn't an abbreviation start.
    let abbr = &before[start..];
    let abbr = abbr.trim_start_matches(['>', '+', '^', ')']);
    if abbr.is_empty() {
        return None;
    }
    Some(before.len() - abbr.len())
}

#[derive(Debug, Clone, Default)]
struct Node {
    tag: String,
    id: String,
    classes: Vec<String>,
    attrs: Vec<(String, Option<String>)>,
    text: Option<String>,
    children: Vec<Node>,
    repeat: usize,
    /// A `( )` group: renders only its children.
    group: bool,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];
/// Inline-level elements: one of these alone inside a parent stays on the
/// parent's line (`<p><a href=""></a></p>`).
const INLINE: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "br", "button", "cite", "code", "data", "dfn", "em", "i", "img", "input", "kbd", "label",
    "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr",
];

/// HTML tags Emmet knows, so a plain word like `section` expands but `hello`
/// doesn't.
const TAGS: &[&str] = &[
    "a", "abbr", "address", "article", "aside", "audio", "b", "blockquote", "body", "br", "button", "canvas", "caption", "code",
    "col", "colgroup", "dd", "details", "dialog", "div", "dl", "dt", "em", "embed", "fieldset", "figcaption", "figure", "footer",
    "form", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hr", "html", "i", "iframe", "img", "input", "label", "legend",
    "li", "link", "main", "meta", "nav", "noscript", "ol", "optgroup", "option", "output", "p", "picture", "pre", "progress",
    "q", "script", "section", "select", "slot", "small", "source", "span", "strong", "style", "sub", "summary", "sup", "svg",
    "table", "tbody", "td", "template", "textarea", "tfoot", "th", "thead", "time", "title", "tr", "u", "ul", "video",
];

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn ident(&mut self) -> String {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '$' | '@' | ':')) {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    fn number(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect::<String>().parse().ok()
    }

    /// Siblings at one level, and how many `^` are still to climb.
    fn siblings(&mut self) -> Option<(Vec<Node>, usize)> {
        let mut out = Vec::new();
        loop {
            let mut item = self.term()?;
            let mut climb = 0;
            if self.eat('>') {
                let (children, c) = self.siblings()?;
                let target = if item.group { item.children.last_mut()? } else { &mut item };
                target.children.extend(children);
                climb = c;
            }
            out.push(item);
            if climb > 0 {
                climb -= 1;
                if climb > 0 {
                    return Some((out, climb));
                }
                continue;
            }
            if self.eat('+') {
                continue;
            }
            if self.peek() == Some('^') {
                let mut n = 0;
                while self.eat('^') {
                    n += 1;
                }
                return Some((out, n));
            }
            return Some((out, 0));
        }
    }

    fn term(&mut self) -> Option<Node> {
        let mut node = if self.eat('(') {
            let (children, _) = self.siblings()?;
            if !self.eat(')') {
                return None;
            }
            Node { group: true, children, ..Default::default() }
        } else {
            self.element()?
        };
        node.repeat = 1;
        if self.eat('*') {
            node.repeat = self.number()?.clamp(1, 1000);
        }
        Some(node)
    }

    fn element(&mut self) -> Option<Node> {
        let mut node = Node { tag: self.ident(), ..Default::default() };
        let mut any = !node.tag.is_empty();
        loop {
            match self.peek() {
                Some('#') => {
                    self.pos += 1;
                    node.id = self.ident();
                }
                Some('.') => {
                    self.pos += 1;
                    let class = self.ident();
                    if class.is_empty() {
                        return None;
                    }
                    node.classes.push(class);
                }
                Some('[') => {
                    self.pos += 1;
                    self.attrs(&mut node)?;
                }
                Some('{') => {
                    self.pos += 1;
                    let mut depth = 0;
                    let mut text = String::new();
                    loop {
                        let c = self.peek()?;
                        self.pos += 1;
                        match c {
                            '{' => depth += 1,
                            '}' if depth == 0 => break,
                            '}' => depth -= 1,
                            _ => {}
                        }
                        text.push(c);
                    }
                    node.text = Some(text);
                }
                _ => break,
            }
            any = true;
        }
        any.then_some(node)
    }

    fn attrs(&mut self, node: &mut Node) -> Option<()> {
        loop {
            while self.eat(' ') {}
            if self.eat(']') {
                return Some(());
            }
            let start = self.pos;
            while self.peek().is_some_and(|c| !matches!(c, '=' | ' ' | ']')) {
                self.pos += 1;
            }
            let name: String = self.chars[start..self.pos].iter().collect();
            if name.is_empty() {
                return None;
            }
            let value = if self.eat('=') {
                let quote = self.peek().filter(|c| *c == '"' || *c == '\'');
                let mut v = String::new();
                if let Some(q) = quote {
                    self.pos += 1;
                    loop {
                        let c = self.peek()?;
                        self.pos += 1;
                        if c == q {
                            break;
                        }
                        v.push(c);
                    }
                } else {
                    while self.peek().is_some_and(|c| c != ' ' && c != ']') {
                        v.push(self.peek()?);
                        self.pos += 1;
                    }
                }
                Some(v)
            } else {
                None
            };
            node.attrs.push((name, value));
        }
    }
}

/// Escape text so the snippet syntax takes it literally.
fn lit(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '$' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Replace `$` runs with the repeat number (`$$` pads to two digits; `$@-`
/// counts down; `$@3` starts at 3).
fn number(s: &str, i: usize, n: usize) -> String {
    // Outside a repeat a `$` is just a dollar sign.
    if n == 0 {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] != '$' {
            out.push(chars[k]);
            k += 1;
            continue;
        }
        let mut width = 0;
        while k < chars.len() && chars[k] == '$' {
            width += 1;
            k += 1;
        }
        let mut value = i;
        if k < chars.len() && chars[k] == '@' {
            k += 1;
            let reverse = k < chars.len() && chars[k] == '-';
            if reverse {
                k += 1;
            }
            let start_digits: String = chars[k..].iter().take_while(|c| c.is_ascii_digit()).collect();
            k += start_digits.len();
            let base: usize = start_digits.parse().unwrap_or(1);
            value = if reverse { base + n - i } else { base + i - 1 };
        }
        out.push_str(&format!("{value:0width$}"));
    }
    out
}

struct Render {
    stop: usize,
    jsx: bool,
}

impl Render {
    fn next(&mut self) -> usize {
        self.stop += 1;
        self.stop
    }

    /// `{text}` with nothing else: a text node, not an element.
    fn is_text(node: &Node) -> bool {
        node.tag.is_empty()
            && node.id.is_empty()
            && node.classes.is_empty()
            && node.attrs.is_empty()
            && node.text.is_some()
            && node.children.is_empty()
    }

    fn is_inline(node: &Node, parent: &str) -> bool {
        if Self::is_text(node) {
            return true;
        }
        if node.group {
            return node.children.iter().all(|c| Self::is_inline(c, parent));
        }
        let tag = Self::tag(node, parent);
        INLINE.contains(&tag.as_str()) && node.children.iter().all(|c| Self::is_inline(c, &tag))
    }

    fn tag(node: &Node, parent: &str) -> String {
        if !node.tag.is_empty() {
            return node.tag.clone();
        }
        match parent {
            "ul" | "ol" => "li",
            "table" | "tbody" | "thead" | "tfoot" => "tr",
            "tr" => "td",
            "select" | "optgroup" => "option",
            "em" | "strong" | "span" | "a" | "b" | "i" | "p" | "label" | "button" => "span",
            _ => "div",
        }
        .into()
    }

    /// The nodes as lines of text (without indentation, lines joined later).
    fn nodes(&mut self, nodes: &[Node], parent: &str, num: (usize, usize), out: &mut Vec<String>) {
        for node in nodes {
            for i in 1..=node.repeat.max(1) {
                let num = if node.repeat > 1 { (i, node.repeat) } else { num };
                if node.group {
                    self.nodes(&node.children, parent, num, out);
                } else {
                    self.element(node, parent, num, out);
                }
            }
        }
    }

    fn element(&mut self, node: &Node, parent: &str, (i, n): (usize, usize), out: &mut Vec<String>) {
        if Self::is_text(node) {
            out.push(lit(&number(node.text.as_deref().unwrap_or(""), i, n)));
            return;
        }
        let tag = number(&Self::tag(node, parent), i, n);
        let mut open = format!("<{tag}");
        if !node.id.is_empty() {
            open.push_str(&format!(" id=\"{}\"", lit(&number(&node.id, i, n))));
        }
        if !node.classes.is_empty() {
            let classes: Vec<String> = node.classes.iter().map(|c| lit(&number(c, i, n))).collect();
            let attr = if self.jsx { "className" } else { "class" };
            open.push_str(&format!(" {attr}=\"{}\"", classes.join(" ")));
        }
        let mut attrs: Vec<(String, Option<String>)> = node.attrs.clone();
        let defaults: &[(&str, &str)] = match tag.as_str() {
            "a" => &[("href", "")],
            "img" => &[("src", ""), ("alt", "")],
            "link" => &[("rel", "stylesheet"), ("href", "")],
            "input" => &[("type", "text")],
            "form" => &[("action", "")],
            "label" => &[("for", "")],
            "iframe" => &[("src", "")],
            "script" if attrs.is_empty() => &[],
            "meta" if attrs.is_empty() => &[("name", ""), ("content", "")],
            _ => &[],
        };
        for (name, value) in defaults {
            if !attrs.iter().any(|(a, _)| a == name) {
                attrs.push((name.to_string(), if value.is_empty() { None } else { Some(value.to_string()) }));
            }
        }
        for (name, value) in &attrs {
            let name = if self.jsx && name == "for" { "htmlFor".to_string() } else { number(name, i, n) };
            match value {
                Some(v) => open.push_str(&format!(" {}=\"{}\"", lit(&name), lit(&number(v, i, n)))),
                None => {
                    let stop = self.next();
                    open.push_str(&format!(" {}=\"${stop}\"", lit(&name)));
                }
            }
        }
        if VOID.contains(&tag.as_str()) {
            open.push_str(if self.jsx { " />" } else { ">" });
            out.push(open);
            return;
        }
        open.push('>');
        let text = node.text.as_ref().map(|t| lit(&number(t, i, n)));
        let close = format!("</{tag}>");
        if node.children.is_empty() {
            let inner = match text {
                Some(t) => t,
                None => format!("${}", self.next()),
            };
            out.push(format!("{open}{inner}{close}"));
            return;
        }
        let inline = node.children.len() == 1 && node.children[0].repeat <= 1 && Self::is_inline(&node.children[0], &tag);
        let mut inner = Vec::new();
        self.nodes(&node.children, &tag, (i, n), &mut inner);
        if inline && inner.len() == 1 {
            out.push(format!("{open}{}{}{close}", text.unwrap_or_default(), inner[0]));
            return;
        }
        out.push(open);
        if let Some(t) = text {
            out.push(format!("\t{t}"));
        }
        for line in inner {
            for l in line.split('\n') {
                out.push(format!("\t{l}"));
            }
        }
        out.push(close);
    }
}

const HTML5: &str = "<!DOCTYPE html>\n<html lang=\"${1:en}\">\n<head>\n\t<meta charset=\"UTF-8\">\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\t<title>${2:Document}</title>\n</head>\n<body>\n\t$0\n</body>\n</html>";

/// Expand an HTML abbreviation into a snippet. `jsx` writes `className` and
/// self-closing void tags. `None` when it isn't an abbreviation, including
/// plain words that aren't HTML tags (so typing prose offers nothing).
pub fn expand_html(abbr: &str, jsx: bool) -> Option<String> {
    if abbr == "!" || abbr == "html:5" {
        return Some(HTML5.into());
    }
    let mut parser = Parser { chars: abbr.chars().collect(), pos: 0 };
    let (nodes, _) = parser.siblings()?;
    if parser.pos != parser.chars.len() || nodes.is_empty() {
        return None;
    }
    // A single bare word must be a known tag (or custom element with a dash).
    let plain_word = abbr.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if plain_word && !TAGS.contains(&abbr) && !abbr.contains('-') {
        return None;
    }
    if plain_word && abbr.starts_with('-') {
        return None;
    }
    let mut r = Render { stop: 0, jsx };
    let mut lines = Vec::new();
    r.nodes(&nodes, "", (1, 0), &mut lines);
    Some(lines.join("\n"))
}

/// CSS property abbreviations.
const CSS_PROPS: &[(&str, &str)] = &[
    ("m", "margin"), ("mt", "margin-top"), ("mr", "margin-right"), ("mb", "margin-bottom"), ("ml", "margin-left"),
    ("p", "padding"), ("pt", "padding-top"), ("pr", "padding-right"), ("pb", "padding-bottom"), ("pl", "padding-left"),
    ("w", "width"), ("h", "height"), ("maw", "max-width"), ("mah", "max-height"), ("miw", "min-width"), ("mih", "min-height"),
    ("fz", "font-size"), ("fw", "font-weight"), ("ff", "font-family"), ("lh", "line-height"), ("c", "color"),
    ("bg", "background"), ("bgc", "background-color"), ("bd", "border"), ("bdr", "border-radius"), ("br", "border-radius"),
    ("d", "display"), ("pos", "position"), ("t", "top"), ("r", "right"), ("b", "bottom"), ("l", "left"), ("z", "z-index"),
    ("op", "opacity"), ("ta", "text-align"), ("td", "text-decoration"), ("tt", "text-transform"), ("ov", "overflow"),
    ("g", "gap"), ("jc", "justify-content"), ("ai", "align-items"), ("ac", "align-content"), ("fxd", "flex-direction"),
    ("fx", "flex"), ("fxw", "flex-wrap"), ("gtc", "grid-template-columns"), ("gtr", "grid-template-rows"),
    ("cur", "cursor"), ("bxsh", "box-shadow"), ("trs", "transition"), ("trf", "transform"), ("ws", "white-space"),
    ("ls", "letter-spacing"), ("bxz", "box-sizing"), ("ol", "outline"), ("v", "visibility"), ("ins", "inset"),
];

const CSS_WHOLE: &[(&str, &str)] = &[
    ("df", "display: flex;"), ("dif", "display: inline-flex;"), ("dg", "display: grid;"), ("db", "display: block;"),
    ("dib", "display: inline-block;"), ("di", "display: inline;"), ("dn", "display: none;"),
    ("posa", "position: absolute;"), ("posr", "position: relative;"), ("posf", "position: fixed;"), ("poss", "position: sticky;"),
    ("tac", "text-align: center;"), ("tal", "text-align: left;"), ("tar", "text-align: right;"),
    ("jcc", "justify-content: center;"), ("jcsb", "justify-content: space-between;"), ("jcsa", "justify-content: space-around;"),
    ("jcfs", "justify-content: flex-start;"), ("jcfe", "justify-content: flex-end;"),
    ("aic", "align-items: center;"), ("ais", "align-items: stretch;"), ("aifs", "align-items: flex-start;"), ("aife", "align-items: flex-end;"),
    ("fxdc", "flex-direction: column;"), ("fxdr", "flex-direction: row;"), ("fxww", "flex-wrap: wrap;"),
    ("fwb", "font-weight: bold;"), ("fwn", "font-weight: normal;"), ("fsi", "font-style: italic;"),
    ("tdn", "text-decoration: none;"), ("tdu", "text-decoration: underline;"), ("ttu", "text-transform: uppercase;"),
    ("ovh", "overflow: hidden;"), ("ova", "overflow: auto;"), ("cp", "cursor: pointer;"), ("bxzbb", "box-sizing: border-box;"),
    ("wsnw", "white-space: nowrap;"), ("m0a", "margin: 0 auto;"),
];

/// Properties whose bare numbers have no unit.
const UNITLESS: &[&str] = &["z-index", "opacity", "font-weight", "line-height", "flex"];

/// Expand a CSS abbreviation (`m10-20`, `w100p`, `df`, `c#333`, `p`) into a
/// snippet. `None` when it isn't one.
pub fn expand_css(abbr: &str) -> Option<String> {
    if let Some((_, whole)) = CSS_WHOLE.iter().find(|(a, _)| *a == abbr) {
        return Some(whole.to_string());
    }
    // The longest property abbreviation the text starts with.
    let (key, prop) = CSS_PROPS
        .iter()
        .filter(|(a, _)| abbr.starts_with(a))
        .max_by_key(|(a, _)| a.len())?;
    let rest = &abbr[key.len()..];
    if rest.is_empty() {
        return Some(format!("{prop}: $1;"));
    }
    if let Some(color) = rest.strip_prefix('#') {
        if !color.is_empty() && color.len() <= 8 && color.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("{prop}: #{color};"));
        }
        return None;
    }
    if rest == "a" {
        return Some(format!("{prop}: auto;"));
    }
    let mut values = Vec::new();
    // Values are separated by `-` (a leading `-` on a value is a minus).
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in rest.chars() {
        if c == '-' && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    for part in parts {
        let (neg, digits) = match part.strip_prefix('-') {
            Some(d) => ("-", d),
            None => ("", part.as_str()),
        };
        let num_len = digits.chars().take_while(|c| c.is_ascii_digit() || *c == '.').count();
        if num_len == 0 {
            return None;
        }
        let (num, unit) = digits.split_at(num_len);
        if num.parse::<f64>().is_err() {
            return None;
        }
        let unit = match unit {
            "" if UNITLESS.contains(prop) || num == "0" => "",
            "" => "px",
            "p" => "%",
            "e" => "em",
            "r" => "rem",
            "x" => "ex",
            "vw" | "vh" | "px" | "em" | "rem" | "fr" | "ch" | "s" | "ms" | "deg" => unit,
            _ => return None,
        };
        values.push(format!("{neg}{num}{unit}"));
    }
    Some(format!("{prop}: {};", values.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::input::Snippet;

    fn text(s: &str) -> String {
        Snippet::parse(s, &|_| None).text
    }

    #[core::prelude::v1::test]
    fn finds_the_abbreviation_before_the_cursor() {
        assert_eq!(abbreviation_start("  ul>li*3"), Some(2));
        assert_eq!(abbreviation_start("x div[title=\"a b\"]{hi there}"), Some(2));
        assert_eq!(abbreviation_start("<div cla"), None);
        assert_eq!(abbreviation_start("<p>hello"), Some(3));
        assert_eq!(abbreviation_start("   "), None);
        assert_eq!(abbreviation_start("a > b"), Some(4));
    }

    #[core::prelude::v1::test]
    fn expands_html() {
        assert_eq!(text(&expand_html("div.a.b#x", false).unwrap()), "<div id=\"x\" class=\"a b\"></div>");
        assert_eq!(
            text(&expand_html("ul>li.item$*3", false).unwrap()),
            "<ul>\n\t<li class=\"item1\"></li>\n\t<li class=\"item2\"></li>\n\t<li class=\"item3\"></li>\n</ul>"
        );
        assert_eq!(text(&expand_html("p>a{Go}", false).unwrap()), "<p><a href=\"\">Go</a></p>");
        assert_eq!(
            text(&expand_html("div>p^span", false).unwrap()),
            "<div>\n\t<p></p>\n</div>\n<span></span>"
        );
        assert_eq!(text(&expand_html(".card", true).unwrap()), "<div className=\"card\"></div>");
        assert_eq!(text(&expand_html("img", true).unwrap()), "<img src=\"\" alt=\"\" />");
        assert_eq!(text(&expand_html("li*2>{n$$@-}", false).unwrap()), "<li>n02</li>\n<li>n01</li>");
        assert_eq!(
            text(&expand_html("(dt+dd)*2", false).unwrap()),
            "<dt></dt>\n<dd></dd>\n<dt></dt>\n<dd></dd>"
        );
        assert_eq!(text(&expand_html("table>tr>.c", false).unwrap()), "<table>\n\t<tr>\n\t\t<td class=\"c\"></td>\n\t</tr>\n</table>");
        assert!(expand_html("!", false).unwrap().starts_with("<!DOCTYPE html>"));
        assert_eq!(text(&expand_html("a{cost $5}", false).unwrap()), "<a href=\"\">cost $5</a>");
        assert_eq!(text(&expand_html("my-el", false).unwrap()), "<my-el></my-el>");
    }

    #[core::prelude::v1::test]
    fn plain_words_are_not_abbreviations() {
        assert!(expand_html("hello", false).is_none());
        assert!(expand_html("div..x", false).is_none());
        assert!(expand_html("(div", false).is_none());
        assert!(expand_html("", false).is_none());
    }

    #[core::prelude::v1::test]
    fn places_to_fill_in() {
        let s = Snippet::parse(&expand_html("a+div", false).unwrap(), &|_| None);
        assert_eq!(s.text, "<a href=\"\"></a>\n<div></div>");
        assert_eq!(s.stops.len(), 4); // href, a's text, div's text, end
    }

    #[core::prelude::v1::test]
    fn expands_css() {
        assert_eq!(expand_css("m10-20").unwrap(), "margin: 10px 20px;");
        assert_eq!(expand_css("w100p").unwrap(), "width: 100%;");
        assert_eq!(expand_css("df").unwrap(), "display: flex;");
        assert_eq!(expand_css("c#f00").unwrap(), "color: #f00;");
        assert_eq!(expand_css("z10").unwrap(), "z-index: 10;");
        assert_eq!(expand_css("mt-5").unwrap(), "margin-top: -5px;");
        assert_eq!(expand_css("lh1.5").unwrap(), "line-height: 1.5;");
        assert_eq!(expand_css("p").unwrap(), "padding: $1;");
        assert_eq!(expand_css("fz1.2r").unwrap(), "font-size: 1.2rem;");
        assert!(expand_css("color").is_none());
        assert!(expand_css("hello").is_none());
    }
}
