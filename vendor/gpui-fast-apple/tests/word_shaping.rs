//! Lines put together from cached words against CoreText's own (added by QStar).
#![cfg(all(target_os = "macos", feature = "font-kit", feature = "test-support"))]

use gpui_apple::AppleTextSystem;
use gpui::{Font, FontRun, FontStyle, FontWeight, LineLayout, Pixels, PlatformTextSystem, font, px};
use std::time::{Duration, Instant};

/// The same glyphs in the same places, to a thousandth of a pixel.
fn agree(ours: &LineLayout, theirs: &LineLayout) -> bool {
    let close = |a: Pixels, b: Pixels| (a.as_f32() - b.as_f32()).abs() <= 1e-3;
    let glyphs = |l: &LineLayout| -> Vec<_> {
        l.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| (r.font_id, g.id, g.index, g.is_emoji))).collect()
    };
    let places = |l: &LineLayout| -> Vec<_> { l.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| g.position)).collect() };
    glyphs(ours) == glyphs(theirs)
        && ours.runs.len() == theirs.runs.len()
        && places(ours).iter().zip(places(theirs)).all(|(a, b)| close(a.x, b.x) && close(a.y, b.y))
        && close(ours.width, theirs.width)
        && (ours.len, ours.font_size, ours.ascent, ours.descent)
            == (theirs.len, theirs.font_size, theirs.ascent, theirs.descent)
}

fn editor_fonts() -> (AppleTextSystem, [gpui::FontId; 3]) {
    let fonts = AppleTextSystem::new();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/JetBrainsMono-");
    let load = |face: &str| std::fs::read(format!("{dir}{face}.ttf")).unwrap().into();
    fonts.add_fonts(["Regular", "Bold", "Italic"].map(load).into()).unwrap();
    let regular = font("JetBrains Mono");
    let bold = Font { weight: FontWeight::BOLD, ..regular.clone() };
    let italic = Font { style: FontStyle::Italic, ..regular.clone() };
    let ids = [regular, bold, italic].map(|f| fonts.font_id(&f).unwrap());
    (fonts, ids)
}

/// Everything a line of code can hold, ligatures above all.
fn lines() -> Vec<String> {
    let mut lines: Vec<String> = [
        "fn main() -> Result<(), Box<dyn Error>> { a != b && c == d || e => f; }",
        "=== !== >>= <<= |> <| <$> <*> ::: :: ... ..= .. /// // /* */ #{} #[] #! --- --> <-- <--> ~> www",
        "0xFF 0x1F 1x2 fi fl ffi Fl Tl [ERROR] [INFO] [TODO] TODO FIXME ## ### #### __ ___ ;; ?? ?. ?:",
        "        indented    with   gaps ",
        " ",
        "a",
        "trailing   ",
        "tab\there",
        "h\u{e9}llo \u{2192} w\u{f6}rld \u{1f600} ok",
        "https://example.com/a/very/long/path/that/is/more/than/forty/eight/bytes?x=1&y=2",
    ]
    .map(String::from)
    .into();
    for file in ["src/text_system.rs", "src/metal_renderer.rs", "src/open_type.rs"] {
        let text = std::fs::read_to_string(format!("{}/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        lines.extend(text.lines().filter(|l| !l.is_empty()).map(String::from));
    }
    // Every pair of printable characters, and each beside a space.
    for a in b' '..=b'~' {
        lines.push((b' '..=b'~').flat_map(|b| [a as char, b as char, ' ']).collect());
    }
    lines
}

/// Lines put together from words are the lines CoreText shapes: the same
/// glyphs in the same places, whatever the words, runs and size.
#[test]
fn lines_from_words_match_coretext() {
    let (fonts, ids) = editor_fonts();
    for size in [13., 14., 15.5, 21.] {
        for (n, line) in lines().iter().enumerate() {
            let one = vec![FontRun { len: line.len(), font_id: ids[n % 3] }];
            let mut splits = vec![one];
            // Split where a comment or a bold name would, mid-word too.
            for cut in [line.len() / 3, line.len() / 2] {
                if cut > 0 && line.is_char_boundary(cut) {
                    splits.push(vec![
                        FontRun { len: cut, font_id: ids[0] },
                        FontRun { len: line.len() - cut, font_id: ids[1 + n % 2] },
                    ]);
                }
            }
            for runs in splits {
                let theirs = fonts.layout_line_from_platform(line, px(size), &runs);
                // Twice: with words shaped now, and with words kept.
                for _ in 0..2 {
                    let ours = fonts.layout_line(line, px(size), &runs);
                    assert!(agree(&ours, &theirs), "{line:?} at {size} in {runs:?}\n{ours:?}\n{theirs:?}");
                }
            }
        }
    }
    assert_eq!(fonts.fonts_given_up(), 0, "a font was left to the platform");
}

/// A proportional font has kerning around spaces: never put together.
#[test]
fn proportional_fonts_are_left_alone() {
    let fonts = AppleTextSystem::new();
    let font_id = fonts.font_id(&font("Helvetica")).unwrap();
    let line = "To AV T. A y";
    let runs = [FontRun { len: line.len(), font_id }];
    for _ in 0..2 {
        let ours = fonts.layout_line(line, px(16.), &runs);
        assert!(agree(&ours, &fonts.layout_line_from_platform(line, px(16.), &runs)));
    }
}

/// `cargo test --release -- --ignored --nocapture speed`
#[test]
#[ignore]
fn speed() {
    let (fonts, ids) = editor_fonts();
    // Real code only: the made-up pairs are more words than are kept.
    let mut lines = lines();
    lines.truncate(lines.len() - 95);
    let run = |f: &dyn Fn(&str, &[FontRun])| -> Duration {
        let start = Instant::now();
        for line in &lines {
            f(line, &[FontRun { len: line.len(), font_id: ids[0] }]);
        }
        start.elapsed() / lines.len() as u32
    };
    println!("coretext   {:?} a line", run(&|l, r| drop(fonts.layout_line_from_platform(l, px(14.), r))));
    println!("words, new {:?}", run(&|l, r| drop(fonts.layout_line(l, px(14.), r))));
    println!("words kept {:?}", run(&|l, r| drop(fonts.layout_line(l, px(14.), r))));
}
