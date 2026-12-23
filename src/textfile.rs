//! A text file's encoding and line endings: detected when it opens, kept
//! when it's saved, so saving a file changes only what was edited.

/// How a file's text is stored as bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// A single-byte or multi-byte legacy encoding encoding_rs knows.
    Legacy(&'static encoding_rs::Encoding),
}

/// The encodings offered when reopening or saving with another one:
/// (label, encoding).
pub fn choices() -> Vec<(&'static str, Encoding)> {
    use encoding_rs::{BIG5, EUC_JP, EUC_KR, GB18030, GBK, ISO_8859_15, KOI8_R, SHIFT_JIS, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258};
    vec![
        ("UTF-8", Encoding::Utf8),
        ("UTF-8 with BOM", Encoding::Utf8Bom),
        ("UTF-16 LE", Encoding::Utf16Le),
        ("UTF-16 BE", Encoding::Utf16Be),
        ("Western (Windows 1252)", Encoding::Legacy(WINDOWS_1252)),
        ("Western (ISO 8859-15)", Encoding::Legacy(ISO_8859_15)),
        ("Central European (Windows 1250)", Encoding::Legacy(WINDOWS_1250)),
        ("Cyrillic (Windows 1251)", Encoding::Legacy(WINDOWS_1251)),
        ("Cyrillic (KOI8-R)", Encoding::Legacy(KOI8_R)),
        ("Greek (Windows 1253)", Encoding::Legacy(WINDOWS_1253)),
        ("Turkish (Windows 1254)", Encoding::Legacy(WINDOWS_1254)),
        ("Hebrew (Windows 1255)", Encoding::Legacy(WINDOWS_1255)),
        ("Arabic (Windows 1256)", Encoding::Legacy(WINDOWS_1256)),
        ("Baltic (Windows 1257)", Encoding::Legacy(WINDOWS_1257)),
        ("Vietnamese (Windows 1258)", Encoding::Legacy(WINDOWS_1258)),
        ("Thai (Windows 874)", Encoding::Legacy(WINDOWS_874)),
        ("Japanese (Shift JIS)", Encoding::Legacy(SHIFT_JIS)),
        ("Japanese (EUC-JP)", Encoding::Legacy(EUC_JP)),
        ("Simplified Chinese (GBK)", Encoding::Legacy(GBK)),
        ("Simplified Chinese (GB 18030)", Encoding::Legacy(GB18030)),
        ("Traditional Chinese (Big5)", Encoding::Legacy(BIG5)),
        ("Korean (EUC-KR)", Encoding::Legacy(EUC_KR)),
    ]
}

impl Encoding {
    /// The short name for the status bar.
    pub fn label(self) -> String {
        match self {
            Encoding::Utf8 => "UTF-8".into(),
            Encoding::Utf8Bom => "UTF-8 with BOM".into(),
            Encoding::Utf16Le => "UTF-16 LE".into(),
            Encoding::Utf16Be => "UTF-16 BE".into(),
            Encoding::Legacy(e) => choices().into_iter().find(|(_, c)| *c == self).map_or_else(|| e.name().to_string(), |(l, _)| l.to_string()),
        }
    }

    /// Decode `bytes` as this encoding (a BOM matching it is skipped).
    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned(),
            Encoding::Utf16Le => utf16(bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes), true),
            Encoding::Utf16Be => utf16(bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes), false),
            Encoding::Legacy(e) => e.decode_without_bom_handling(bytes).0.into_owned(),
        }
    }

    /// The bytes for `text`, or the first character this encoding can't
    /// store (nothing is replaced behind the user's back).
    pub fn encode(self, text: &str) -> Result<Vec<u8>, char> {
        match self {
            Encoding::Utf8 => Ok(text.as_bytes().to_vec()),
            Encoding::Utf8Bom => Ok([&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat()),
            Encoding::Utf16Le => Ok([0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()),
            Encoding::Utf16Be => Ok([0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect()),
            Encoding::Legacy(e) => {
                let (bytes, _, had_errors) = e.encode(text);
                if !had_errors {
                    return Ok(bytes.into_owned());
                }
                // Find which character didn't fit, to name it.
                let mut buf = [0u8; 4];
                Err(text
                    .chars()
                    .find(|c| e.encode(c.encode_utf8(&mut buf)).2)
                    .unwrap_or('\u{fffd}'))
            }
        }
    }
}

impl Encoding {
    /// Most buffers already have the exact required disk representation.
    pub fn save_bytes(self, eol: Eol, text: &str) -> Result<std::borrow::Cow<'_, [u8]>, char> {
        if self == Self::Utf8 && eol == Eol::Lf && !text.contains('\r') {
            return Ok(std::borrow::Cow::Borrowed(text.as_bytes()));
        }
        self.encode(&eol.apply(text)).map(std::borrow::Cow::Owned)
    }
}

#[test]
fn save_bytes_keep_encoding_errors_and_line_endings() {
    use std::borrow::Cow;
    assert!(matches!(Encoding::Utf8.save_bytes(Eol::Lf, "🏁\n"), Ok(Cow::Borrowed(_))));
    for (_, enc) in choices() {
        for eol in [Eol::Lf, Eol::Crlf] {
            for text in ["", "x\r\ny\nz\r", "🏁\n", "été\n"] {
                assert_eq!(enc.save_bytes(eol, text).map(Cow::into_owned), enc.encode(&eol.apply(text)));
            }
        }
    }
}

fn utf16(data: &[u8], le: bool) -> String {
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
        .collect();
    String::from_utf16_lossy(&units)
}

/// Reuse the read allocation for plain UTF-8. Other encodings and
/// binary files follow the same detection rules as borrowed input.
pub fn decode_owned(bytes: Vec<u8>) -> Result<(String, Encoding), Vec<u8>> {
    let special = bytes.starts_with(&[0xef, 0xbb, 0xbf])
        || bytes[..bytes.len().min(8192)].contains(&0);
    let bytes = if special {
        bytes
    } else {
        match String::from_utf8(bytes) {
            Ok(text) => return Ok((text, Encoding::Utf8)),
            Err(err) => err.into_bytes(),
        }
    };
    decode(&bytes).ok_or(bytes)
}

#[test]
fn owned_decode_matches_detection_and_reuses_utf8() {
    let bytes = "🏁 race".as_bytes().to_vec();
    let address = bytes.as_ptr();
    assert_eq!(decode_owned(bytes).unwrap().0.as_ptr(), address);
    for input in [b"".as_slice(), b"a\x00b", b"\xef\xbb\xbfabc", b"\xfe\xff\x00a", b"\xff\xfea\x00", b"\x91test", b"a\r\nb"] {
        assert_eq!(decode_owned(input.to_vec()).ok(), decode(input));
    }
}

/// Decode file bytes: (text, encoding), or `None` if they're binary.
///
/// UTF-8 (with or without BOM), UTF-16 LE/BE (with BOM, or detected from
/// the byte pattern). Bytes that aren't valid UTF-8 are read as Windows
/// 1252, which keeps every byte, so saving writes them back unchanged.
pub fn decode(bytes: &[u8]) -> Option<(String, Encoding)> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some((Encoding::Utf8Bom.decode(bytes), Encoding::Utf8Bom));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Some((Encoding::Utf16Le.decode(bytes), Encoding::Utf16Le));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Some((Encoding::Utf16Be.decode(bytes), Encoding::Utf16Be));
    }
    let sample = &bytes[..bytes.len().min(8192)];
    if !sample.contains(&0) {
        return Some(match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_string(), Encoding::Utf8),
            Err(_) => {
                let e = Encoding::Legacy(encoding_rs::WINDOWS_1252);
                (e.decode(bytes), e)
            }
        });
    }
    // BOM-less UTF-16: NULs only in every other byte.
    if sample.len() >= 4 {
        let even_nuls = sample.iter().step_by(2).filter(|b| **b == 0).count();
        let odd_nuls = sample.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
        let half = sample.len() / 2;
        if odd_nuls * 10 >= half * 9 && even_nuls == 0 {
            return Some((utf16(bytes, true), Encoding::Utf16Le));
        }
        if even_nuls * 10 >= half * 9 && odd_nuls == 0 {
            return Some((utf16(bytes, false), Encoding::Utf16Be));
        }
    }
    None
}

/// Line endings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Eol {
    #[default]
    Lf,
    Crlf,
}

impl Eol {
    /// The file's line endings: CRLF if most lines end that way, else LF;
    /// a file with no line breaks takes `default`.
    pub fn detect(text: &str, default: Eol) -> Eol {
        let crlf = text.matches("\r\n").count();
        let lf = text.matches('\n').count() - crlf;
        match (crlf, lf) {
            (0, 0) => default,
            (c, l) if c > l => Eol::Crlf,
            _ => Eol::Lf,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Eol::Lf => "LF",
            Eol::Crlf => "CRLF",
        }
    }

    /// `text` with every line break made this kind (a new line typed in a
    /// CRLF file ends with CRLF too).
    pub fn apply(self, text: &str) -> String {
        let lf = if text.contains('\r') { text.replace("\r\n", "\n") } else { text.to_string() };
        match self {
            Eol::Lf => lf,
            Eol::Crlf => lf.replace('\n', "\r\n"),
        }
    }

    /// The setting's value (`"lf"`, `"crlf"`, or `"auto"`: the system's).
    pub fn from_setting(s: &str) -> Eol {
        match s.to_ascii_lowercase().as_str() {
            "crlf" => Eol::Crlf,
            "lf" => Eol::Lf,
            _ => {
                if cfg!(windows) {
                    Eol::Crlf
                } else {
                    Eol::Lf
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_file_saves_back_byte_for_byte() {
        let samples: Vec<Vec<u8>> = vec![
            b"plain\nascii\n".to_vec(),
            "caf\u{e9} \u{2603}\n".as_bytes().to_vec(),
            [&[0xEF, 0xBB, 0xBF][..], "bom \u{e9}\r\n".as_bytes()].concat(),
            [0xFF, 0xFE].into_iter().chain("h\u{e9}llo\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect(),
            [0xFE, 0xFF].into_iter().chain("h\u{e9}llo\n".encode_utf16().flat_map(u16::to_be_bytes)).collect(),
            // Latin-1 / Windows 1252: é and € as single bytes, plus the
            // bytes 1252 leaves undefined.
            vec![b'c', b'a', b'f', 0xE9, b' ', 0x80, b' ', 0x81, 0x8D, 0x8F, 0x90, 0x9D, b'\n'],
        ];
        for bytes in samples {
            let (text, enc) = decode(&bytes).expect("text");
            assert!(!text.contains('\u{fffd}'), "{enc:?} lost a character: {text:?}");
            assert_eq!(enc.encode(&text).unwrap(), bytes, "{enc:?}");
        }
    }

    #[test]
    fn latin1_reads_as_the_letters_it_holds() {
        let (text, enc) = decode(&[b'c', b'a', b'f', 0xE9, b' ', 0x80]).unwrap();
        assert_eq!(text, "caf\u{e9} \u{20ac}");
        assert_eq!(enc.label(), "Western (Windows 1252)");
    }

    #[test]
    fn binary_is_not_text() {
        assert!(decode(&[0x89, b'P', b'N', b'G', 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 1, 0]).is_none());
    }

    #[test]
    fn a_character_the_encoding_lacks_is_named_not_replaced() {
        let e = Encoding::Legacy(encoding_rs::WINDOWS_1252);
        assert_eq!(e.encode("ok \u{2603} snow"), Err('\u{2603}'));
        assert_eq!(e.encode("caf\u{e9}"), Ok(vec![b'c', b'a', b'f', 0xE9]));
    }

    #[test]
    fn reopening_with_another_encoding_rereads_the_bytes() {
        // Shift JIS for 日本.
        let bytes = [0x93, 0xFA, 0x96, 0x7B];
        let sjis = Encoding::Legacy(encoding_rs::SHIFT_JIS);
        assert_eq!(sjis.decode(&bytes), "\u{65e5}\u{672c}");
        assert_eq!(sjis.encode("\u{65e5}\u{672c}").unwrap(), bytes);
    }

    #[test]
    fn line_endings_are_detected_and_kept() {
        assert_eq!(Eol::detect("a\r\nb\r\nc\n", Eol::Lf), Eol::Crlf);
        assert_eq!(Eol::detect("a\nb\r\n", Eol::Crlf), Eol::Lf);
        assert_eq!(Eol::detect("one line", Eol::Crlf), Eol::Crlf);
        // A line typed in a CRLF file (the editor inserts \n) gets CRLF.
        assert_eq!(Eol::Crlf.apply("a\r\nnew\nb\r\n"), "a\r\nnew\r\nb\r\n");
        assert_eq!(Eol::Lf.apply("a\r\nb\r\n"), "a\nb\n");
        assert_eq!(Eol::Lf.apply("a\nb"), "a\nb");
        // A lone \r is left alone.
        assert_eq!(Eol::Crlf.apply("a\rb\n"), "a\rb\r\n");
    }
}
