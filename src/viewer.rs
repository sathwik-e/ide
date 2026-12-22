//! Document viewers. Anything that isn't plain code opens in a rendered view
//! backed by macOS WebKit through a private `qstar://` scheme: PDFs, SVG,
//! audio and video (with byte-range streaming), fonts, Jupyter notebooks,
//! CSV/TSV tables, Word/RTF/ODT (via macOS `textutil`), Office/iWork files
//! (via the Quick Look previewer), archives, and images WebKit decodes.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use wry::http::{Request, Response, header};

/// A viewer tab is a native web view, which takes the keyboard while it's
/// focused: QStar's tab shortcuts never reach QStar. This passes them back
/// (as a keystroke QStar then handles). Copy, select all and the like stay
/// with the page.
pub const KEYS_SCRIPT: &str = r#"
(() => {
  const named = { Tab: 'tab', PageUp: 'pageup', PageDown: 'pagedown' };
  window.addEventListener('keydown', (e) => {
    if (!(e.ctrlKey || e.metaKey)) return;
    const key = named[e.key] || (e.key.length === 1 ? e.key.toLowerCase() : null);
    if (!key) return;
    const parts = [];
    if (e.ctrlKey) parts.push('ctrl');
    if (e.metaKey) parts.push('cmd');
    if (e.altKey) parts.push('alt');
    if (e.shiftKey) parts.push('shift');
    parts.push(key);
    const stroke = parts.join('-');
    if (!/^(ctrl|cmd)-(shift-)?(w|tab|pageup|pagedown|p|t|n)$/.test(stroke)) return;
    e.preventDefault();
    e.stopPropagation();
    window.ipc.postMessage(stroke);
  }, true);
})();
"#;

/// The shortcuts a viewer may pass on (anything else it sends is ignored).
const PASSED_KEYS: &[&str] = &[
    "ctrl-w",
    "ctrl-tab",
    "ctrl-pageup",
    "ctrl-pagedown",
    "ctrl-p",
    "ctrl-t",
    "ctrl-n",
    "ctrl-shift-w",
    "ctrl-shift-tab",
    "ctrl-shift-pageup",
    "ctrl-shift-pagedown",
    "ctrl-shift-p",
    "ctrl-shift-t",
    "ctrl-shift-n",
    "cmd-w",
    "cmd-tab",
    "cmd-pageup",
    "cmd-pagedown",
    "cmd-p",
    "cmd-t",
    "cmd-n",
    "cmd-shift-w",
    "cmd-shift-tab",
    "cmd-shift-pageup",
    "cmd-shift-pagedown",
    "cmd-shift-p",
    "cmd-shift-t",
    "cmd-shift-n",
];

/// The keystroke a message from a viewer stands for, if it's one it may pass on.
pub fn passed_key(message: &str) -> Option<&'static str> {
    PASSED_KEYS.iter().copied().find(|k| *k == message)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DocKind {
    Pdf,
    Svg,
    Image,
    Audio,
    Video,
    Font,
    Notebook,
    Table,
    Word,
    Office,
    Archive,
}

impl DocKind {
    pub fn label(self) -> &'static str {
        match self {
            DocKind::Pdf => "PDF",
            DocKind::Svg => "SVG",
            DocKind::Image => "Image",
            DocKind::Audio => "Audio",
            DocKind::Video => "Video",
            DocKind::Font => "Font",
            DocKind::Notebook => "Notebook",
            DocKind::Table => "Table",
            DocKind::Word => "Document",
            DocKind::Office => "Document",
            DocKind::Archive => "Archive",
        }
    }

    /// Text formats can also be edited as source.
    pub fn editable_as_text(self) -> bool {
        matches!(self, DocKind::Svg | DocKind::Notebook | DocKind::Table)
    }
}

pub fn classify(path: &Path) -> Option<DocKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(".tar.gz") || name.ends_with(".tar.bz2") || name.ends_with(".tar.xz") {
        return Some(DocKind::Archive);
    }
    Some(match ext.as_str() {
        "pdf" => DocKind::Pdf,
        "svg" => DocKind::Svg,
        "heic" | "heif" | "avif" | "jp2" | "tif" | "tiff" => DocKind::Image,
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "oga" | "opus" | "aiff" | "aif" | "caf" => DocKind::Audio,
        "mp4" | "m4v" | "mov" | "webm" | "ogv" => DocKind::Video,
        "ttf" | "otf" | "woff" | "woff2" => DocKind::Font,
        "ipynb" => DocKind::Notebook,
        "csv" | "tsv" => DocKind::Table,
        "doc" | "docx" | "rtf" | "rtfd" | "odt" | "webarchive" | "wordml" => DocKind::Word,
        "xls" | "xlsx" | "ppt" | "pptx" | "key" | "pages" | "numbers" | "ods" | "odp" | "epub" | "psd" | "ai"
        | "sketch" | "usdz" | "stl" | "obj" | "dae" => DocKind::Office,
        "zip" | "jar" | "war" | "ear" | "apk" | "ipa" | "aar" | "whl" | "tar" | "tgz" | "tbz" | "txz" | "7z" | "rar"
        | "gz" | "bz2" | "xz" => DocKind::Archive,
        _ => return None,
    })
}

/// Colors for generated pages, so they match the editor theme.
#[derive(Clone)]
pub struct Palette {
    pub bg: String,
    pub fg: String,
    pub muted: String,
    pub accent: String,
    pub line: String,
    pub mono: String,
}

impl Palette {
    /// Fixed colors, for tests.
    pub fn plain() -> Self {
        let c = |s: &str| s.to_string();
        Self { bg: c("#fff"), fg: c("#000"), muted: c("#666"), accent: c("#36c"), line: c("#ddd"), mono: c("Menlo") }
    }
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 <= bytes.len() - 1 {
            if let Ok(v) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or(()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// URL that renders `path` in a viewer.
pub fn view_url(path: &Path) -> String {
    format!("qstar://localhost/view{}", encode(&path.to_string_lossy()))
}

fn file_url(path: &Path) -> String {
    format!("qstar://localhost/file{}", encode(&path.to_string_lossy()))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "pdf" => "application/pdf",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" | "heif" => "image/heic",
        "avif" => "image/avif",
        "tif" | "tiff" => "image/tiff",
        "jp2" => "image/jp2",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "aiff" | "aif" => "audio/aiff",
        "caf" => "audio/x-caf",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "html" | "htm" => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Viewer pages show documents from anywhere (a cloned repo, Downloads…),
/// so nothing in them may run: no scripts, no requests off this machine.
/// Converted Word files and notebooks can carry HTML of their own.
const CSP: &str = "default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src qstar: data:; media-src qstar:; font-src qstar: data:; object-src qstar:; frame-src 'self' about:; form-action 'none'; base-uri 'none'";

fn page(title: &str, p: &Palette, body: &str, extra_css: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="{csp}"><title>{t}</title><style>
:root{{color-scheme:dark light}}
html,body{{margin:0;background:{bg};color:{fg};font:14px/1.55 -apple-system,BlinkMacSystemFont,"SF Pro Text",sans-serif}}
.wrap{{max-width:980px;margin:0 auto;padding:28px 32px 60px}}
.muted{{color:{muted}}} a{{color:{accent}}}
pre,code{{font-family:"{mono}",ui-monospace,Menlo,monospace;font-size:12.5px}}
pre{{background:rgba(127,127,127,.08);border:1px solid {line};border-radius:10px;padding:12px 14px;overflow:auto;white-space:pre-wrap}}
.center{{min-height:100vh;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:14px;padding:24px;box-sizing:border-box}}
{extra}
</style></head><body>{body}</body></html>"#,
        t = esc(title),
        csp = CSP,
        bg = p.bg,
        fg = p.fg,
        muted = p.muted,
        accent = p.accent,
        line = p.line,
        mono = p.mono,
        extra = extra_css,
        body = body
    )
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn human_size(path: &Path) -> String {
    std::fs::metadata(path).map(|m| crate::util::human_size(m.len() as usize)).unwrap_or_default()
}

/// Build the page for a document. Returns HTML.
pub fn render(path: &Path, kind: DocKind, p: &Palette) -> String {
    let name = file_name(path);
    let src = file_url(path);
    match kind {
        DocKind::Pdf => page(&name, p, &format!(r#"<embed src="{src}" type="application/pdf" style="position:fixed;inset:0;width:100%;height:100%;border:0">"#), ""),
        DocKind::Svg | DocKind::Image => page(
            &name,
            p,
            &format!(r#"<div class="center"><div class="checker"><img src="{src}" alt="{n}"></div><div class="muted">{n} · {s}</div></div>"#, n = esc(&name), s = human_size(path)),
            ".checker{background:repeating-conic-gradient(rgba(127,127,127,.18) 0 25%,transparent 0 50%) 0 0/20px 20px;border-radius:12px;padding:16px;max-width:92vw;max-height:80vh;display:flex}.checker img{max-width:100%;max-height:76vh;object-fit:contain}",
        ),
        DocKind::Audio => page(
            &name,
            p,
            &format!(r#"<div class="center"><div style="font-size:15px">{n}</div><audio controls preload="metadata" src="{src}" style="width:min(560px,90vw)"></audio><div class="muted">{s}</div></div>"#, n = esc(&name), s = human_size(path)),
            "",
        ),
        DocKind::Video => page(
            &name,
            p,
            &format!(r#"<div class="center"><video controls preload="metadata" src="{src}" style="max-width:94vw;max-height:82vh;border-radius:10px;background:#000"></video><div class="muted">{n} · {s}</div></div>"#, n = esc(&name), s = human_size(path)),
            "",
        ),
        DocKind::Font => {
            let rows: String = [12, 16, 24, 36, 56]
                .iter()
                .map(|sz| format!(r#"<div class="row"><span class="muted">{sz}px</span><div style="font-size:{sz}px">The quick brown fox jumps over the lazy dog</div></div>"#))
                .collect();
            page(
                &name,
                p,
                &format!(
                    r#"<div class="wrap specimen"><div class="muted">{n} · {s}</div><div class="hero">Aa Bb Cc</div>{rows}<div class="glyphs">ABCDEFGHIJKLMNOPQRSTUVWXYZ<br>abcdefghijklmnopqrstuvwxyz<br>0123456789 !@#$%^&amp;*()[]{{}}&lt;&gt;?/\|</div></div>"#,
                    n = esc(&name),
                    s = human_size(path)
                ),
                &format!("@font-face{{font-family:Specimen;src:url('{src}')}}.specimen .hero,.specimen .row div,.specimen .glyphs{{font-family:Specimen}}.hero{{font-size:96px;margin:10px 0 18px}}.row{{display:grid;grid-template-columns:56px 1fr;align-items:baseline;gap:12px;padding:8px 0;border-bottom:1px solid {}}}.glyphs{{font-size:28px;line-height:1.6;margin-top:22px;letter-spacing:.04em}}", p.line),
            )
        }
        DocKind::Notebook => notebook(path, p),
        DocKind::Table => table(path, p),
        DocKind::Word => word(path, p),
        DocKind::Office => office(path, p),
        DocKind::Archive => archive(path, p),
    }
}

fn notice(path: &Path, p: &Palette, message: &str) -> String {
    let name = file_name(path);
    page(&name, p, &format!(r#"<div class="center"><div style="font-size:15px">{}</div><div class="muted">{}</div>{}</div>"#, esc(&name), esc(message), open_link(path)), "")
}

fn open_link(path: &Path) -> String {
    format!(r#"<a href="qstar://localhost/open{}">Open with the default app</a>"#, encode(&path.to_string_lossy()))
}

fn word(path: &Path, p: &Palette) -> String {
    let name = file_name(path);
    let out = crate::util::cmd("/usr/bin/textutil")
        .args(["-convert", "html", "-stdout", "-noload"])
        .arg(path)
        .output();
    match out {
        Ok(o) if o.status.success() && !o.stdout.is_empty() => {
            let html = String::from_utf8_lossy(&o.stdout);
            let inner = html
                .split_once("<body")
                .and_then(|(_, rest)| rest.split_once('>'))
                .map(|(_, body)| body.rsplit_once("</body>").map_or(body, |(b, _)| b))
                .unwrap_or(&html)
                .to_string();
            let styles: String = html
                .split("<style")
                .skip(1)
                .filter_map(|s| s.split_once('>').and_then(|(_, r)| r.split_once("</style>")).map(|(css, _)| css.to_string()))
                .collect();
            page(
                &name,
                p,
                &format!(r#"<div class="wrap"><div class="muted bar">{n} · {s} · {o}</div><article class="paper">{inner}</article></div>"#, n = esc(&name), s = human_size(path), o = open_link(path)),
                &format!(".bar{{margin-bottom:14px}}.paper{{background:#fff;color:#1d1d1f;border-radius:10px;padding:48px 56px;box-shadow:0 10px 40px rgba(0,0,0,.35)}}.paper img{{max-width:100%}}{styles}"),
            )
        }
        _ => built_in_or_libreoffice(path, p),
    }
}

/// A preview from QStar's own Office readers (docx, xlsx, pptx, odt, ods,
/// odp), else LibreOffice's HTML (doc, xls, ppt, rtf…), else a notice.
fn built_in_or_libreoffice(path: &Path, p: &Palette) -> String {
    let name = file_name(path);
    let bar = |what: &str| format!(r#"<div class="muted bar">{n} · {s} · {what}{o}</div>"#, n = esc(&name), s = human_size(path), o = open_link(path));
    if let Some(doc) = crate::office::read(path) {
        let what = match &doc {
            crate::office::Doc::Sheets(s) => format!("{} sheet{} · ", s.len(), if s.len() == 1 { "" } else { "s" }),
            crate::office::Doc::Slides(s) => format!("{} slide{} · text only · ", s.len(), if s.len() == 1 { "" } else { "s" }),
            crate::office::Doc::Text(_) => String::new(),
        };
        let (body, css) = crate::office::render(&doc, &p.line, &p.muted);
        return page(&name, p, &format!(r#"<div class="wrap">{}{body}</div>"#, bar(&what)), &format!(".bar{{margin-bottom:14px}}{css}"));
    }
    if let Some(html) = crate::office::convert_with_libreoffice(path).and_then(|f| std::fs::read_to_string(f).ok()) {
        let inner = html
            .split_once("<body")
            .and_then(|(_, rest)| rest.split_once('>'))
            .map(|(_, body)| body.rsplit_once("</body>").map_or(body, |(b, _)| b))
            .unwrap_or(&html)
            .to_string();
        return page(
            &name,
            p,
            &format!(r#"<div class="wrap">{}<article class="paper">{inner}</article></div>"#, bar("converted by LibreOffice · ")),
            ".bar{margin-bottom:14px}.paper{background:#fff;color:#1d1d1f;border-radius:10px;padding:48px 56px;box-shadow:0 10px 40px rgba(0,0,0,.35);overflow:auto}.paper img{max-width:100%}",
        );
    }
    let hint = if cfg!(target_os = "macos") {
        "macOS has no preview for this file. Installing LibreOffice lets QStar show older Office formats."
    } else if cfg!(windows) {
        "Install LibreOffice (winget install -e --id TheDocumentFoundation.LibreOffice) to preview older Office formats like this one."
    } else {
        "Install LibreOffice (sudo apt install libreoffice) to preview older Office formats like this one."
    };
    notice(path, p, hint)
}

fn office(path: &Path, p: &Palette) -> String {
    let name = file_name(path);
    // Spreadsheets and slides QStar reads itself show in full, the same on
    // every system; the rest get Quick Look's picture of the first page.
    let readable = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(e.to_ascii_lowercase().as_str(), "xlsx" | "xlsm" | "pptx" | "pptm" | "ods" | "odp")
    });
    if readable || !cfg!(target_os = "macos") {
        return built_in_or_libreoffice(path, p);
    }
    let dir = std::env::temp_dir().join("qstar-previews");
    let _ = std::fs::create_dir_all(&dir);
    let _ = crate::util::cmd("/usr/bin/qlmanage")
        .args(["-t", "-s", "1600", "-o"])
        .arg(&dir)
        .arg(path)
        .output();
    let thumb = dir.join(format!("{name}.png"));
    if thumb.exists() {
        page(
            &name,
            p,
            &format!(
                r#"<div class="center"><img src="{t}" style="max-width:92vw;max-height:78vh;border-radius:10px;box-shadow:0 10px 40px rgba(0,0,0,.35);background:#fff"><div class="muted">{n} · {s} · Quick Look preview of the first page · {o}</div></div>"#,
                t = file_url(&thumb),
                n = esc(&name),
                s = human_size(path),
                o = open_link(path)
            ),
            "",
        )
    } else {
        built_in_or_libreoffice(path, p)
    }
}

fn archive(path: &Path, p: &Palette) -> String {
    let name = file_name(path);
    let lower = name.to_ascii_lowercase();
    let zip_like = [".zip", ".jar", ".war", ".ear", ".apk", ".ipa", ".aar", ".whl"].iter().any(|e| lower.ends_with(e));
    let out = if zip_like {
        crate::util::cmd("/usr/bin/unzip").arg("-l").arg(path).output()
    } else if lower.ends_with(".7z") || lower.ends_with(".rar") {
        crate::util::cmd("/usr/bin/env")
            .args(["7z", "l"])
            .arg(path)
            .env("PATH", crate::util::login_path())
            .output()
    } else {
        crate::util::cmd("/usr/bin/tar").arg("-tvf").arg(path).output()
    };
    let listing = match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        Ok(o) => format!("Couldn't list this archive.\n{}", String::from_utf8_lossy(&o.stderr)),
        Err(e) => format!("Couldn't list this archive: {e}"),
    };
    page(&name, p, &format!(r#"<div class="wrap"><div class="muted" style="margin-bottom:12px">{} · {} · {}</div><pre>{}</pre></div>"#, esc(&name), human_size(path), open_link(path), esc(&listing)), "")
}

/// Minimal CSV/TSV parser with quoted fields.
pub fn parse_delimited(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' {
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
        } else if c != '\r' {
            field.push(c);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn table(path: &Path, p: &Palette) -> String {
    const MAX_ROWS: usize = 5000;
    let name = file_name(path);
    let text = std::fs::read(path).ok().and_then(|b| crate::opener::decode_text(&b)).unwrap_or_default();
    let delim = if name.to_ascii_lowercase().ends_with(".tsv") { '\t' } else { ',' };
    let rows = parse_delimited(&text, delim);
    let total = rows.len().saturating_sub(1);
    let mut html = String::from("<table><thead><tr><th>#</th>");
    if let Some(head) = rows.first() {
        for h in head {
            html.push_str(&format!("<th>{}</th>", esc(h)));
        }
    }
    html.push_str("</tr></thead><tbody>");
    for (i, r) in rows.iter().skip(1).take(MAX_ROWS).enumerate() {
        html.push_str(&format!("<tr><td class=n>{}</td>", i + 1));
        for c in r {
            html.push_str(&format!("<td>{}</td>", esc(c)));
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    let note = if total > MAX_ROWS { format!(" · showing the first {MAX_ROWS}") } else { String::new() };
    page(
        &name,
        p,
        &format!(r#"<div class="bar muted">{} · {} rows{note}</div>{html}"#, esc(&name), total),
        &format!("body{{padding:0}}.bar{{padding:10px 16px;position:sticky;top:0;background:{bg};z-index:2}}table{{border-collapse:collapse;font-size:12.5px;font-family:'{mono}',ui-monospace,Menlo,monospace}}th,td{{border-bottom:1px solid {line};padding:5px 12px;text-align:left;white-space:nowrap}}thead th{{position:sticky;top:38px;background:{bg};font-weight:600;z-index:1}}td.n,th:first-child{{color:{muted};text-align:right}}tbody tr:hover td{{background:rgba(127,127,127,.08)}}", bg = p.bg, mono = p.mono, line = p.line, muted = p.muted),
    )
}

/// Tiny Markdown → HTML for notebook text cells (headings, lists, code,
/// emphasis, links). Escapes everything else.
fn md(src: &str) -> String {
    let inline = |s: &str| {
        let s = esc(s);
        let code = regex_lite(&s, '`', "code");
        let bold = wrap_pairs(&code, "**", "strong");
        wrap_pairs(&bold, "*", "em")
    };
    let mut out = String::new();
    let mut in_code = false;
    let mut in_list = false;
    for line in src.lines() {
        if line.trim_start().starts_with("```") {
            out.push_str(if in_code { "</pre>" } else { "<pre>" });
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push_str(&esc(line));
            out.push('\n');
            continue;
        }
        let t = line.trim_start();
        let is_item = t.starts_with("- ") || t.starts_with("* ");
        if in_list && !is_item {
            out.push_str("</ul>");
            in_list = false;
        }
        if let Some(h) = (1..=6).rev().find(|n| t.starts_with(&format!("{} ", "#".repeat(*n)))) {
            out.push_str(&format!("<h{h}>{}</h{h}>", inline(&t[h + 1..])));
        } else if is_item {
            if !in_list {
                out.push_str("<ul>");
                in_list = true;
            }
            out.push_str(&format!("<li>{}</li>", inline(&t[2..])));
        } else if t.is_empty() {
            out.push_str("<div style='height:8px'></div>");
        } else {
            out.push_str(&format!("<p>{}</p>", inline(t)));
        }
    }
    if in_list {
        out.push_str("</ul>");
    }
    if in_code {
        out.push_str("</pre>");
    }
    out
}

fn regex_lite(s: &str, delim: char, tag: &str) -> String {
    let parts: Vec<&str> = s.split(delim).collect();
    if parts.len() < 3 {
        return s.to_string();
    }
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 && i + 1 < parts.len() {
            out.push_str(&format!("<{tag}>{part}</{tag}>"));
        } else {
            if i % 2 == 1 {
                out.push(delim);
            }
            out.push_str(part);
        }
    }
    out
}

fn wrap_pairs(s: &str, delim: &str, tag: &str) -> String {
    let parts: Vec<&str> = s.split(delim).collect();
    if parts.len() < 3 {
        return s.to_string();
    }
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 && i + 1 < parts.len() {
            out.push_str(&format!("<{tag}>{part}</{tag}>"));
        } else {
            if i % 2 == 1 {
                out.push_str(delim);
            }
            out.push_str(part);
        }
    }
    out
}

fn notebook(path: &Path, p: &Palette) -> String {
    let name = file_name(path);
    let Ok(text) = std::fs::read_to_string(path) else {
        return notice(path, p, "This notebook couldn't be read.");
    };
    let Ok(nb) = serde_json::from_str::<serde_json::Value>(&text) else {
        return notice(path, p, "This notebook isn't valid JSON.");
    };
    let joined = |v: &serde_json::Value| match v {
        serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<String>(),
        serde_json::Value::String(s) => s.clone(),
        _ => String::new(),
    };
    let mut body = format!(r#"<div class="wrap"><div class="muted" style="margin-bottom:16px">{}</div>"#, esc(&name));
    let runnable = crate::notebook::language(&nb) == "python";
    for (ix, cell) in nb.get("cells").and_then(|c| c.as_array()).cloned().unwrap_or_default().into_iter().enumerate() {
        let kind = cell.get("cell_type").and_then(|t| t.as_str()).unwrap_or("");
        let source = joined(cell.get("source").unwrap_or(&serde_json::Value::Null));
        match kind {
            "markdown" => body.push_str(&format!(r#"<section class="md">{}</section>"#, md(&source))),
            "code" => {
                let count = cell.get("execution_count").and_then(|c| c.as_u64()).map(|n| n.to_string()).unwrap_or_else(|| " ".into());
                let run = if runnable {
                    format!(r#" <a class="run" title="Run this cell" href="qstar://localhost/run/{ix}{}">▶ Run</a>"#, encode(&path.to_string_lossy()))
                } else {
                    String::new()
                };
                body.push_str(&format!(r#"<section class="cell" id="cell-{ix}"><div class="prompt">In [{count}]{run}</div><pre>{}</pre>"#, esc(&source)));
                for out in cell.get("outputs").and_then(|o| o.as_array()).cloned().unwrap_or_default() {
                    let data = out.get("data");
                    if let Some(png) = data.and_then(|d| d.get("image/png")).map(joined) {
                        // Only base64 characters, so the notebook can't break out of the attribute.
                        let png: String = png.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')).collect();
                        body.push_str(&format!(r#"<img class="out" src="data:image/png;base64,{png}">"#));
                    } else if let Some(html) = data.and_then(|d| d.get("text/html")).map(joined) {
                        // Rendered without scripts.
                        body.push_str(&format!(r#"<iframe class="out html" sandbox srcdoc="{}"></iframe>"#, esc(&html)));
                    } else if let Some(txt) = data.and_then(|d| d.get("text/plain")).map(joined) {
                        body.push_str(&format!(r#"<pre class="out">{}</pre>"#, esc(&txt)));
                    } else if let Some(txt) = out.get("text").map(joined) {
                        body.push_str(&format!(r#"<pre class="out">{}</pre>"#, esc(&txt)));
                    } else if out.get("output_type").and_then(|t| t.as_str()) == Some("error") {
                        let tb = out.get("traceback").map(joined).unwrap_or_default();
                        let clean = tb.split('\u{1b}').map(|s| s.split_once('m').map_or(s, |(_, r)| r)).collect::<String>();
                        body.push_str(&format!(r#"<pre class="out err">{}</pre>"#, esc(&clean)));
                    }
                }
                body.push_str("</section>");
            }
            _ => body.push_str(&format!("<pre>{}</pre>", esc(&source))),
        }
    }
    body.push_str("</div>");
    page(
        &name,
        p,
        &body,
        &format!(".cell{{margin:14px 0}}.prompt{{color:{a};font:12px '{m}',monospace;margin-bottom:4px}}.out{{margin-top:6px}}a.run{{margin-left:10px;text-decoration:none;font:11px -apple-system,sans-serif;padding:1px 8px;border-radius:5px;border:1px solid {l}}}a.run:hover{{background:rgba(127,127,127,.12)}}pre.out{{background:transparent;border-style:dashed}}pre.err{{color:#f2727f}}img.out{{max-width:100%;background:#fff;border-radius:8px}}iframe.html{{width:100%;min-height:160px;border:1px solid {l};border-radius:8px;background:#fff}}.md h1,.md h2,.md h3{{margin:18px 0 6px}}", a = p.accent, m = p.mono, l = p.line),
    )
}

/// Serve `qstar://` requests: generated viewer pages, raw files (with byte
/// ranges for media), and "open with default app".
pub fn handle(request: Request<Vec<u8>>, palette: &Palette) -> Response<Cow<'static, [u8]>> {
    let uri = request.uri().path().to_string();
    let range = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok()).unwrap_or("");
    log::info!("viewer: {} {}", decode(&uri).chars().take(120).collect::<String>(), range);
    let respond = |status: u16, mime: &str, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Cow::Owned(body))
            .unwrap()
    };
    if let Some(rest) = uri.strip_prefix("/view") {
        let path = PathBuf::from(decode(rest));
        let Some(kind) = classify(&path) else {
            return respond(404, "text/plain", b"not viewable".to_vec());
        };
        return respond(200, "text/html; charset=utf-8", render(&path, kind, palette).into_bytes());
    }
    if let Some(rest) = uri.strip_prefix("/open") {
        // Only documents the viewer itself shows: a link in a document must
        // not be able to launch an app or a script.
        let path = PathBuf::from(decode(rest));
        if classify(&path).is_none() || !path.is_file() && !path.is_dir() {
            return respond(403, "text/plain", b"not a document".to_vec());
        }
        let _ = open::that(path);
        return respond(204, "text/plain", Vec::new());
    }
    if let Some(rest) = uri.strip_prefix("/run/") {
        // A notebook page's ▶ Run link: the workspace runs it if that
        // notebook is the tab in front.
        let (cell, path) = rest.split_once('/').map(|(n, p)| (n.parse::<usize>().ok(), PathBuf::from(decode(&format!("/{p}"))))).unwrap_or((None, PathBuf::new()));
        if let Some(cell) = cell
            && classify(&path) == Some(DocKind::Notebook)
        {
            crate::notebook::request(path, cell);
            return respond(204, "text/plain", Vec::new());
        }
        return respond(400, "text/plain", b"bad request".to_vec());
    }
    if let Some(rest) = uri.strip_prefix("/file") {
        let path = PathBuf::from(decode(rest));
        let Ok(meta) = std::fs::metadata(&path) else {
            return respond(404, "text/plain", b"not found".to_vec());
        };
        let len = meta.len();
        let mime = mime(&path);
        // Media elements stream with Range requests.
        if let Some(range) = request.headers().get(header::RANGE).and_then(|v| v.to_str().ok()) {
            if let Some((start, end)) = parse_range(range, len) {
                use std::io::{Read, Seek, SeekFrom};
                let mut buf = vec![0u8; (end - start + 1) as usize];
                let ok = std::fs::File::open(&path)
                    .and_then(|mut f| {
                        f.seek(SeekFrom::Start(start))?;
                        f.read_exact(&mut buf)
                    })
                    .is_ok();
                if ok {
                    return Response::builder()
                        .status(206)
                        .header(header::CONTENT_TYPE, mime)
                        .header(header::ACCEPT_RANGES, "bytes")
                        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
                        .header(header::CONTENT_LENGTH, buf.len().to_string())
                        .body(Cow::Owned(buf))
                        .unwrap();
                }
            }
        }
        return match std::fs::read(&path) {
            Ok(bytes) => Response::builder()
                .status(200)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, bytes.len().to_string())
                .body(Cow::Owned(bytes))
                .unwrap(),
            Err(_) => respond(500, "text/plain", b"read failed".to_vec()),
        };
    }
    respond(404, "text/plain", b"unknown".to_vec())
}

/// `bytes=start-end`, `bytes=start-`, `bytes=-suffix` → inclusive range.
pub fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    if len == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let suffix: u64 = b.parse().ok()?;
        (len.saturating_sub(suffix), len - 1)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tab_shortcuts_are_passed_back() {
        for ok in ["ctrl-w", "cmd-w", "ctrl-tab", "ctrl-shift-tab", "ctrl-pagedown", "ctrl-shift-p", "ctrl-p", "ctrl-shift-t"] {
            assert_eq!(passed_key(ok), Some(ok), "{ok}");
        }
        for no in ["ctrl-c", "ctrl-a", "w", "ctrl-alt-w", "shift-w", "ctrl-shift-r", "ctrl-w; rm", "alt-f4", ""] {
            assert_eq!(passed_key(no), None, "{no}");
        }
    }

    #[test]
    fn decode_percent_before_multibyte_char() {
        assert_eq!(decode("/x/%a€"), "/x/%a€");
        assert_eq!(decode("/a%20b"), "/a b");
    }

    fn pal() -> Palette {
        Palette {
            bg: "#000".into(),
            fg: "#fff".into(),
            muted: "#888".into(),
            accent: "#8ab4ff".into(),
            line: "#222".into(),
            mono: "JetBrains Mono".into(),
        }
    }

    /// Run with QSTAR_OFFICE_SAMPLES set to a folder of real Office files.
    #[test]
    #[ignore]
    fn previews_office_files_in_full() {
        let Some(dir) = std::env::var_os("QSTAR_OFFICE_SAMPLES").map(std::path::PathBuf::from) else { return };
        for (f, want) in [("sales.xlsx", "2 sheets"), ("deck.pptx", "2 slides"), ("budget.ods", "1 sheet"), ("roadmap.odp", "1 slide"), ("plan.docx", "Quarterly Plan")] {
            let path = dir.join(f);
            let kind = classify(&path).unwrap_or_else(|| panic!("{f} isn't a document"));
            let html = render(&path, kind, &pal());
            assert!(html.contains(want), "{f}: {html}");
            assert!(!html.contains("LibreOffice"), "{f} fell back: {html}");
        }
    }

    #[test]
    fn documents_cannot_run_scripts_or_launch_apps() {
        let dir = std::env::temp_dir().join(format!("qstar-viewer-sec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let nb = dir.join("evil.ipynb");
        let evil = r#"{"cells":[{"cell_type":"code","source":"","outputs":[{"data":{"image/png":"AA\"><script>alert(1)</script>"}}]}]}"#;
        std::fs::write(&nb, evil).unwrap();
        let html = render(&nb, DocKind::Notebook, &pal());
        assert!(html.contains("script-src 'none'"));
        assert!(!html.contains("<script"), "{html}");
        let script = dir.join("run.command");
        std::fs::write(&script, "echo hi").unwrap();
        let req = Request::builder().uri(format!("qstar://localhost/open{}", encode(&script.to_string_lossy()))).body(Vec::new()).unwrap();
        assert_eq!(handle(req, &pal()).status(), 403);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn classifies_documents() {
        assert_eq!(classify(Path::new("a.PDF")), Some(DocKind::Pdf));
        assert_eq!(classify(Path::new("song.mp3")), Some(DocKind::Audio));
        assert_eq!(classify(Path::new("clip.mov")), Some(DocKind::Video));
        assert_eq!(classify(Path::new("x.tar.gz")), Some(DocKind::Archive));
        assert_eq!(classify(Path::new("data.csv")), Some(DocKind::Table));
        assert_eq!(classify(Path::new("Report.docx")), Some(DocKind::Word));
        assert_eq!(classify(Path::new("deck.key")), Some(DocKind::Office));
        assert_eq!(classify(Path::new("main.rs")), None);
    }

    #[test]
    fn parses_csv_with_quotes() {
        let rows = parse_delimited("name,note\n\"Ada, L\",\"said \"\"hi\"\"\"\nBob,x\n", ',');
        assert_eq!(rows, vec![vec!["name", "note"], vec!["Ada, L", "said \"hi\""], vec!["Bob", "x"]]);
    }

    #[test]
    fn byte_ranges() {
        assert_eq!(parse_range("bytes=0-1", 10), Some((0, 1)));
        assert_eq!(parse_range("bytes=5-", 10), Some((5, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(parse_range("bytes=20-", 10), None);
    }

    #[test]
    fn renders_pages_for_text_formats() {
        let dir = std::env::temp_dir().join(format!("qstar-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("t.csv");
        std::fs::write(&csv, "a,b\n1,<x>\n").unwrap();
        let html = render(&csv, DocKind::Table, &pal());
        assert!(html.contains("<th>a</th>") && html.contains("&lt;x&gt;"));
        let nb = dir.join("n.ipynb");
        std::fs::write(&nb, r##"{"cells":[{"cell_type":"markdown","source":["# Title\n","Some **bold**"]},{"cell_type":"code","execution_count":1,"source":["print(1)"],"outputs":[{"output_type":"stream","text":["1\n"]}]}]}"##).unwrap();
        let html = render(&nb, DocKind::Notebook, &pal());
        assert!(html.contains("<h1>Title</h1>") && html.contains("<strong>bold</strong>") && html.contains("In [1]") && html.contains("print(1)"));
        let rtf = dir.join("d.rtf");
        std::fs::write(&rtf, r"{\rtf1\ansi Hello {\b World}}").unwrap();
        let html = render(&rtf, DocKind::Word, &pal());
        if cfg!(target_os = "macos") {
            assert!(html.contains("Hello") && html.contains("World"), "textutil conversion");
        } else {
            // LibreOffice converts it when installed; otherwise a notice
            // says how to get it, with a link to open the file.
            let converted = html.contains("Hello") && html.contains("World");
            let notice = html.contains("LibreOffice") && html.contains("Open with the default app");
            assert!(converted || notice, "{html}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
