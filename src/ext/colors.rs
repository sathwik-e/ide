//! Color Highlight: finds color literals (`#rgb`, `#rrggbb`, `#rrggbbaa`,
//! `rgb()`, `rgba()`, `hsl()`, `hsla()`) so the editor can paint each one in
//! its own color.

use std::ops::Range;

/// An sRGB color with alpha, each channel 0.0–1.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    /// Relative luminance, for picking readable text over the color.
    pub fn luminance(&self) -> f32 {
        let lin = |c: f32| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }
}

/// Languages where short `#abc` / `#abcd` forms are common enough to trust.
fn short_hex_ok(lang: &str) -> bool {
    matches!(
        lang,
        "css" | "scss" | "less" | "sass" | "styl" | "html" | "vue" | "svelte" | "astro" | "javascript"
            | "typescript" | "tsx" | "jsx" | "json" | "yaml" | "toml" | "xml" | "svg"
    )
}

fn hex_val(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

pub fn scan(text: &str, lang: &str) -> Vec<(Range<usize>, Rgba)> {
    let bytes = text.as_bytes();
    let short_ok = short_hex_ok(lang);
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'#' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'&') {
            let digits = bytes[i + 1..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
            let end = i + 1 + digits;
            let ends_cleanly = bytes.get(end).is_none_or(|c| !is_word(*c));
            if ends_cleanly && (matches!(digits, 6 | 8) || (short_ok && matches!(digits, 3 | 4))) {
                if let Some(rgba) = parse_hex(&bytes[i + 1..end]) {
                    out.push((i..end, rgba));
                }
                i = end;
                continue;
            }
            i = end.max(i + 1);
            continue;
        }
        if matches!(b, b'r' | b'h' | b'R' | b'H') && (i == 0 || !is_word(bytes[i - 1])) {
            if let Some((len, rgba)) = parse_function(&text[i..]) {
                out.push((i..i + len, rgba));
                i += len;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn parse_hex(d: &[u8]) -> Option<Rgba> {
    let v: Vec<u8> = d.iter().map(|b| hex_val(*b)).collect::<Option<_>>()?;
    let (r, g, b, a) = match v.len() {
        3 => (v[0] * 17, v[1] * 17, v[2] * 17, 255),
        4 => (v[0] * 17, v[1] * 17, v[2] * 17, v[3] * 17),
        6 => (v[0] * 16 + v[1], v[2] * 16 + v[3], v[4] * 16 + v[5], 255),
        8 => (v[0] * 16 + v[1], v[2] * 16 + v[3], v[4] * 16 + v[5], v[6] * 16 + v[7]),
        _ => return None,
    };
    Some(Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a: a as f32 / 255. })
}

/// `rgb(255 0 0)`, `rgba(255, 0, 0, .5)`, `hsl(120deg 50% 50% / 40%)`…
fn parse_function(s: &str) -> Option<(usize, Rgba)> {
    let lower = s.get(..5)?.to_ascii_lowercase();
    let (name_len, hsl) = if lower.starts_with("rgba(") {
        (5, false)
    } else if lower.starts_with("hsla(") {
        (5, true)
    } else if lower.starts_with("rgb(") {
        (4, false)
    } else if lower.starts_with("hsl(") {
        (4, true)
    } else {
        return None;
    };
    let close = s[name_len..].find(')')? + name_len;
    if close - name_len > 60 {
        return None;
    }
    let inner = &s[name_len..close];
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let num = |p: &str| -> Option<(f32, bool)> {
        let pct = p.ends_with('%');
        let t = p.trim_end_matches('%').trim_end_matches("deg");
        t.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| (v, pct))
    };
    let alpha = match parts.get(3) {
        Some(p) => {
            let (v, pct) = num(p)?;
            (if pct { v / 100. } else { v }).clamp(0., 1.)
        }
        None => 1.,
    };
    let rgba = if hsl {
        let (h, _) = num(parts[0])?;
        let (s_, _) = num(parts[1])?;
        let (l, _) = num(parts[2])?;
        let (r, g, b) = hsl_to_rgb(h.rem_euclid(360.) / 360., (s_ / 100.).clamp(0., 1.), (l / 100.).clamp(0., 1.));
        Rgba { r, g, b, a: alpha }
    } else {
        let ch = |p: &str| -> Option<f32> {
            let (v, pct) = num(p)?;
            Some(if pct { v / 100. } else { v / 255. }.clamp(0., 1.))
        };
        Rgba { r: ch(parts[0])?, g: ch(parts[1])?, b: ch(parts[2])?, a: alpha }
    };
    Some((close + 1, rgba))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s == 0. {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    let hue = |mut t: f32| {
        if t < 0. {
            t += 1.;
        }
        if t > 1. {
            t -= 1.;
        }
        if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        }
    };
    (hue(h + 1. / 3.), hue(h), hue(h - 1. / 3.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, lang: &str) -> Vec<String> {
        scan(text, lang).into_iter().map(|(r, _)| text[r].to_string()).collect()
    }

    #[core::prelude::v1::test]
    fn finds_hex_and_functions() {
        let css = "a { color: #fff; background: #12345678; border: 1px solid rgb(255, 0, 0); fill: hsl(120deg 50% 50% / 40%) }";
        assert_eq!(found(css, "css"), vec!["#fff", "#12345678", "rgb(255, 0, 0)", "hsl(120deg 50% 50% / 40%)"]);
    }

    #[core::prelude::v1::test]
    fn values_are_right() {
        let c = scan("#ff0000", "css")[0].1;
        assert_eq!((c.r, c.g, c.b, c.a), (1., 0., 0., 1.));
        let c = scan("rgba(0, 255, 0, 0.5)", "css")[0].1;
        assert_eq!((c.r, c.g, c.b, c.a), (0., 1., 0., 0.5));
        let c = scan("hsl(240, 100%, 50%)", "css")[0].1;
        assert!((c.b - 1.).abs() < 1e-5 && c.r.abs() < 1e-5);
    }

    #[core::prelude::v1::test]
    fn avoids_false_positives() {
        // Issue numbers, Rust attributes, ids inside words, too many digits.
        assert!(found("see #123 and #[derive(Debug)]", "markdown").is_empty());
        assert!(found("let x = a#ffffff; #1234567", "rust").is_empty());
        assert!(found("&#123456;", "html").is_empty());
        assert!(found("rgb(1, 2)", "css").is_empty());
        assert_eq!(found("let c = \"#a1b2c3\";", "rust"), vec!["#a1b2c3"]);
    }
}
