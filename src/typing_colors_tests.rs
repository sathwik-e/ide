//! What is typed gets its colors while the typing goes on, however large the
//! file, and they are the ones a parse of the whole text would give.

use gpui_kit::component::{
    Rope, RopeExt,
    highlighter::{HighlightTheme, Search, SyntaxHighlighter},
};
use std::time::Duration;
use tree_sitter::InputEdit;

const LONG: Duration = Duration::from_secs(60);

/// Replace the bytes `at..at + gone` with `new`.
fn edit(highlighter: &mut SyntaxHighlighter, text: &mut Rope, at: usize, gone: usize, new: &str) {
    let point = |text: &Rope, at: usize| {
        let point = text.offset_to_point(at);
        tree_sitter::Point::new(point.row, point.column)
    };
    let mut edit = InputEdit {
        start_byte: at,
        old_end_byte: at + gone,
        new_end_byte: at + new.len(),
        start_position: point(text, at),
        old_end_position: point(text, at + gone),
        new_end_position: Default::default(),
    };
    text.replace(at..at + gone, new);
    edit.new_end_position = point(text, at + new.len());
    highlighter.edit_tree(Some(edit), text);
}

fn opened(language: &str, text: &Rope) -> SyntaxHighlighter {
    let mut highlighter = SyntaxHighlighter::new(language);
    highlighter.update(None, text, None);
    highlighter
}

fn colors(highlighter: &SyntaxHighlighter) -> Vec<(std::ops::Range<usize>, gpui_kit::gpui::HighlightStyle)> {
    let theme = HighlightTheme::default_dark();
    highlighter.styles(&(0..highlighter.text().len()), &*theme)
}

fn whole_char(text: &Rope, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Repeatable, so that a failure can be looked into.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % sides.max(1)
    }
}

const FILES: [(&str, &str, &[&str]); 6] = [
    ("rust", "/// Doc\npub fn one(a: &[u8]) -> f64 {\n    println!(\"é {} {}\", a.len(), vec![1, 2].len());\n    let s = \"text\"; // note\n    1.5\n}\n\nmacro_rules! m { ($a:expr) => { $a + 1 } }\n\n", &["x", "\"", "{", "}", "(", ")", "!", "\n", "// ", "/*", "println!(\"{}\", 1);", "fn a() {}", "é", "vec![", "]"]),
    ("markdown", "# Head *one*\n\nSome **bold** `code` [a](b) text.\n\n```rust\nfn a() { let x = 1; }\n```\n\n- item `x`\n\n<b>raw</b>\n\n", &["*", "`", "```", "\n", "\n\n", "#", "**b**", "```js\nlet a = 1;\n```\n", "json", "é", "<i>", "- "]),
    ("javascript", "/** @param {a} b */\nfunction one(a) {\n  const s = css`a { color: red }`;\n  return css(`b { top: 0 }`) + /a+b/g.test(`x${a}`);\n}\n\n", &["`", "/", "{", "}", "\n", "css(`a{}`)", "/* ", "*/", "a", "\"", "html"]),
    ("html", "<div class=\"a\">Text <b>é</b></div>\n<style>.a { color: red }</style>\n<script>let a = 1;</script>\n", &["<", ">", "</style>", "<script>", "a", "\"", "\n", "<style>", "{", "}"]),
    ("php", "<h1>Hi</h1>\n<?php\n/** @return int */\nfunction a() { return 1; }\n$x = <<<HTML\n<b>x</b>\nHTML;\n?>\n<p>é</p>\n", &["<?php", "?>", "\n", "<b>", "{", "}", "/**", "*/", "$a = 1;", "\""]),
    ("json", "{\"id\": 1, \"name\": \"é\", \"on\": true}\n", &["\"", "{", "}", ",", "1", "\n", "true"]),
];

/// Edits at random places, brought up to date at once, in the background with
/// more edits meanwhile, or not at all for a while.
#[core::prelude::v1::test]
fn colors_after_any_edits_are_those_of_a_whole_parse() {
    let seed: u64 = std::env::var("SEED").ok().and_then(|seed| seed.parse().ok()).unwrap_or(1);
    std::thread::scope(|scope| {
        for (language, part, typed) in FILES {
            scope.spawn(move || {
                let mut dice = Dice(language.len() as u64 * 7919 + seed);
                let mut searched_less = [0; 4];
                let mut unchanged = 0;
                for round in 0..12 {
                    let mut text = Rope::from(part.repeat(1 + dice.roll(if round % 4 == 3 { 40 } else { 8 })).as_str());
                    let mut highlighter = opened(language, &text);
                    for step in 0..40 {
                        let some = |text: &mut Rope, highlighter: &mut SyntaxHighlighter, dice: &mut Dice| {
                            let at = whole_char(text, dice.roll(text.len() + 1));
                            let end = whole_char(text, (at + dice.roll(3) * dice.roll(12)).min(text.len()));
                            edit(highlighter, text, at, end.max(at) - at, if dice.roll(4) == 0 { "" } else { typed[dice.roll(typed.len())] });
                        };
                        some(&mut text, &mut highlighter, &mut dice);
                        match dice.roll(5) {
                            0 => assert!(highlighter.catch_up(LONG)),
                            1 => drop(highlighter.catch_up(Duration::ZERO)),
                            2 => {
                                let parse = highlighter.background_parse(Search::Changed).unwrap();
                                let meanwhile = dice.roll(3);
                                for _ in 0..meanwhile {
                                    some(&mut text, &mut highlighter, &mut dice);
                                }
                                let done = parse.run(&|| false).unwrap();
                                assert_eq!(highlighter.install(done), meanwhile == 0);
                            }
                            // As a frame does that is drawn before all is found.
                            3 => {
                                let parse = highlighter.background_parse(Search::Changed).unwrap();
                                let before = dice.roll(2);
                                for _ in 0..before {
                                    some(&mut text, &mut highlighter, &mut dice);
                                }
                                let mut tree = None;
                                let done = parse.run_telling(&|| false, |found| tree = Some(found.clone())).unwrap();
                                // None when the tree already was that of the text.
                                let shown = tree.map(|tree| assert_eq!(highlighter.show_tree(tree), before == 0)).is_some();
                                let after = dice.roll(2);
                                for _ in 0..after {
                                    some(&mut text, &mut highlighter, &mut dice);
                                }
                                let then = colors(&highlighter);
                                let (current, same) = highlighter.install_rest(done);
                                assert_eq!(current, before + after == 0);
                                if shown && current && same {
                                    assert_eq!(colors(&highlighter), then, "{language}, round {round}, step {step}: no frame would show this");
                                    unchanged += 1;
                                }
                            }
                            _ => {}
                        }
                        if dice.roll(3) == 0 {
                            assert!(highlighter.catch_up(LONG));
                            let fresh = opened(language, &text);
                            let whole = colors(&fresh);
                            searched_less[1] += 1;
                            searched_less[0] += (colors(&highlighter) == whole) as usize;
                            // A long file rests in two steps, a short one in one.
                            if dice.roll(2) == 0 {
                                let step = highlighter.background_parse(Search::Continued).unwrap().run(&|| false).unwrap();
                                assert!(highlighter.install(step));
                                searched_less[3] += 1;
                                searched_less[2] += (colors(&highlighter) == whole) as usize;
                            }
                            let rest = highlighter.background_parse(Search::Whole).unwrap().run(&|| false).unwrap();
                            assert!(highlighter.install(rest));
                            let now = colors(&highlighter);
                            // In broken code tree-sitter may go on from a tree in another
                            // way than it starts from nothing.
                            let tree = |highlighter: &SyntaxHighlighter| highlighter.tree().unwrap().root_node().to_sexp();
                            if now != whole && tree(&highlighter) != tree(&fresh) {
                                assert!(fresh.tree().unwrap().root_node().has_error());
                                continue;
                            }
                            if now != whole {
                                let at = now.iter().zip(&whole).position(|(a, b)| a != b);
                                panic!("{language}, round {round}, step {step}, run {at:?}: {:?} is not {:?} in\n{text}", at.map(|at| &now[at]), at.map(|at| &whole[at]));
                            }
                        }
                    }
                }
                let [typing, of, first, rests] = searched_less;
                println!("{language}: right while typing in {typing} of {of}, after the first rest in {first} of {rests}, nothing new after the tree {unchanged} times");
            });
        }
    });
}
