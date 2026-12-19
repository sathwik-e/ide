//! Office documents as HTML, read by QStar itself so previews work on every
//! system (macOS's converters exist only there): Word (.docx), Excel
//! (.xlsx), PowerPoint (.pptx) and OpenDocument (.odt, .ods, .odp). They
//! are zip archives of XML. Older binary formats (.doc, .xls, .ppt) go
//! through LibreOffice when it's installed.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use quick_xml::{Reader, XmlVersion};
use quick_xml::events::{BytesStart, Event};

/// Largest part of an archive QStar reads (a zip bomb stops here).
const MAX_PART: u64 = 32 * 1024 * 1024;
/// Spreadsheet cells shown per sheet.
const MAX_ROWS: usize = 1000;
const MAX_COLS: usize = 60;

/// What a converted document is.
#[derive(Debug, PartialEq)]
pub enum Doc {
    /// Paragraphs, headings, lists and tables, for a page of paper.
    Text(String),
    /// Named sheets of cells.
    Sheets(Vec<(String, Vec<Vec<String>>)>),
    /// Slides of paragraphs (the first is the title).
    Slides(Vec<Vec<String>>),
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

struct Archive(zip::ZipArchive<std::fs::File>);

impl Archive {
    fn open(path: &Path) -> Option<Self> {
        zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok().map(Archive)
    }

    fn read(&mut self, name: &str) -> Option<String> {
        let entry = self.0.by_name(name).ok()?;
        let mut out = String::new();
        entry.take(MAX_PART).read_to_string(&mut out).ok()?;
        Some(out)
    }

    fn names(&self) -> Vec<String> {
        self.0.file_names().flatten().map(|n| n.to_string()).collect()
    }
}

/// The local name of an element or attribute ("w:t" → "t").
fn local(name: &[u8]) -> &[u8] {
    name.rsplit(|b| *b == b':').next().unwrap_or(name)
}

fn attr(e: &BytesStart, key: &[u8]) -> Option<String> {
    e.attributes().flatten().find(|a| local(a.key.as_ref()) == key).and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()))
}

/// The attribute named exactly `key` ("r:id"), for documents that use the
/// same local name twice.
fn attr_exact(e: &BytesStart, key: &[u8]) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.as_ref() == key).and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.to_string()))
}

/// The characters a text, CDATA or entity reference event stands for
/// (quick-xml reports `&lt;` and `&#233;` as events of their own).
fn chunk(ev: &Event) -> String {
    match ev {
        Event::Text(t) => t.xml10_content().map(|t| t.to_string()).unwrap_or_default(),
        Event::CData(t) => t.decode().map(|t| t.to_string()).unwrap_or_default(),
        Event::GeneralRef(r) => {
            let name = r.decode().map(|n| n.to_string()).unwrap_or_default();
            match name.as_str() {
                "lt" => "<".into(),
                "gt" => ">".into(),
                "amp" => "&".into(),
                "quot" => "\"".into(),
                "apos" => "'".into(),
                n => {
                    let code = if let Some(hex) = n.strip_prefix("#x").or_else(|| n.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        n.strip_prefix('#').and_then(|d| d.parse().ok())
                    };
                    code.and_then(char::from_u32).map(String::from).unwrap_or_default()
                }
            }
        }
        _ => String::new(),
    }
}

/// Read `path` if it's a format QStar understands.
pub fn read(path: &Path) -> Option<Doc> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let mut zip = Archive::open(path)?;
    match ext.as_str() {
        "docx" | "docm" | "dotx" => Some(Doc::Text(docx(&zip.read("word/document.xml")?))),
        "xlsx" | "xlsm" => xlsx(&mut zip).map(Doc::Sheets),
        "pptx" | "pptm" => pptx(&mut zip).map(Doc::Slides),
        "odt" | "ods" | "odp" => odf(&zip.read("content.xml")?, &ext),
        _ => None,
    }
}

// ------------------------------------------------------------------- Word

pub fn docx(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    let mut out = String::new();
    // The paragraph being built: its tag, list mark and text.
    let mut para = String::new();
    // The run being read; styled as a whole when it ends.
    let mut run = String::new();
    let mut tag = "p";
    let mut listed = false;
    let (mut bold, mut italic, mut in_run_props, mut in_text) = (false, false, false, false);
    let mut cell_depth = 0usize;
    loop {
        match r.read_event() {
            Ok(ev @ (Event::Start(_) | Event::Empty(_))) => {
                let empty = matches!(ev, Event::Empty(_));
                let (Event::Start(e) | Event::Empty(e)) = ev else { continue };
                match local(e.name().as_ref()) {
                    b"p" if empty => {
                        if cell_depth == 0 {
                            out.push_str("<p class=\"gap\"></p>");
                        }
                    }
                    b"p" => {
                        para.clear();
                        tag = "p";
                        listed = false;
                    }
                    b"pStyle" => {
                        let style = attr(&e, b"val").unwrap_or_default().to_ascii_lowercase();
                        // "ListBullet", "ListNumber": bullets by style.
                        if style.starts_with("list") && style != "listparagraph" {
                            listed = true;
                        }
                        tag = match style.as_str() {
                            "title" => "h1",
                            s if s.starts_with("heading") => match s.trim_start_matches("heading").trim() {
                                "1" => "h1",
                                "2" => "h2",
                                "3" => "h3",
                                _ => "h4",
                            },
                            _ => tag,
                        };
                    }
                    b"numPr" => listed = true,
                    b"rPr" if !empty => in_run_props = true,
                    b"b" if in_run_props => bold = attr(&e, b"val").is_none_or(|v| v != "0" && v != "false"),
                    b"i" if in_run_props => italic = attr(&e, b"val").is_none_or(|v| v != "0" && v != "false"),
                    b"r" if !empty => {
                        bold = false;
                        italic = false;
                        run.clear();
                    }
                    b"t" if !empty => in_text = true,
                    b"tab" => run.push_str("&emsp;"),
                    b"br" | b"cr" => run.push_str("<br>"),
                    b"tbl" => out.push_str("<table class=\"doc\">"),
                    b"tr" => out.push_str("<tr>"),
                    b"tc" => {
                        cell_depth += 1;
                        out.push_str("<td>");
                    }
                    _ => {}
                }
            }
            Ok(ref ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_))) if in_text => run.push_str(&esc(&chunk(ev))),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"t" => in_text = false,
                b"r" => {
                    let s = std::mem::take(&mut run);
                    match (bold, italic) {
                        _ if s.is_empty() => {}
                        (true, true) => para.push_str(&format!("<b><i>{s}</i></b>")),
                        (true, false) => para.push_str(&format!("<b>{s}</b>")),
                        (false, true) => para.push_str(&format!("<i>{s}</i>")),
                        _ => para.push_str(&s),
                    }
                }
                b"rPr" => in_run_props = false,
                b"p" => {
                    if listed {
                        out.push_str(&format!("<p class=\"li\">• {para}</p>"));
                    } else if para.is_empty() && cell_depth == 0 {
                        out.push_str("<p class=\"gap\"></p>");
                    } else {
                        out.push_str(&format!("<{tag}>{para}</{tag}>"));
                    }
                    para.clear();
                }
                b"tc" => {
                    cell_depth = cell_depth.saturating_sub(1);
                    out.push_str("</td>");
                }
                b"tr" => out.push_str("</tr>"),
                b"tbl" => out.push_str("</table>"),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

// ------------------------------------------------------------------ Excel

/// "B12" → (11, 1).
pub fn cell_ref(r: &str) -> Option<(usize, usize)> {
    let letters: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits = &r[letters.len()..];
    let col = letters.to_ascii_uppercase().bytes().try_fold(0usize, |acc, b| Some(acc * 26 + (b - b'A' + 1) as usize))?;
    let row: usize = digits.parse().ok()?;
    (col > 0 && row > 0).then(|| (row - 1, col - 1))
}

/// Column letters for a 0-based index (0 → A, 26 → AA).
pub fn col_name(mut ix: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (ix % 26) as u8);
        if ix < 26 {
            break;
        }
        ix = ix / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn shared_strings(xml: &str) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    let (mut cur, mut in_t, mut in_si, mut in_rph) = (String::new(), false, false, false);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"si" => {
                    in_si = true;
                    cur.clear();
                }
                b"rPh" => in_rph = true,
                b"t" if in_si && !in_rph => in_t = true,
                _ => {}
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"si" => out.push(String::new()),
            Ok(ref ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_))) if in_t => cur.push_str(&chunk(ev)),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"t" => in_t = false,
                b"rPh" => in_rph = false,
                b"si" => {
                    in_si = false;
                    out.push(std::mem::take(&mut cur));
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// `rId` → target, from a .rels part.
fn relationships(xml: &str) -> Vec<(String, String)> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"Relationship" => {
                if let (Some(id), Some(target)) = (attr(&e, b"Id"), attr(&e, b"Target")) {
                    out.push((id, target));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// A part's path from a relationship target relative to `base` ("xl/").
fn part(base: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base.trim_end_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

pub fn sheet_cells(xml: &str, strings: &[String]) -> Vec<Vec<String>> {
    let mut r = Reader::from_str(xml);
    let mut grid: Vec<Vec<String>> = Vec::new();
    let (mut row, mut col) = (0usize, 0usize);
    let mut kind = String::new();
    let (mut in_v, mut in_t) = (false, false);
    let mut val = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"row" => {
                    row = attr(&e, b"r").and_then(|v| v.parse::<usize>().ok()).map(|n| n.saturating_sub(1)).unwrap_or(grid.len());
                    col = 0;
                }
                b"c" => {
                    if let Some((r0, c0)) = attr(&e, b"r").as_deref().and_then(cell_ref) {
                        row = r0;
                        col = c0;
                    }
                    kind = attr(&e, b"t").unwrap_or_default();
                    val.clear();
                }
                b"v" => in_v = true,
                b"t" => in_t = true,
                _ => {}
            },
            Ok(ref ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_))) if in_v || in_t => val.push_str(&chunk(ev)),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"v" => in_v = false,
                b"t" => in_t = false,
                b"c" => {
                    if row < MAX_ROWS && col < MAX_COLS {
                        let shown = match kind.as_str() {
                            "s" => val.trim().parse::<usize>().ok().and_then(|i| strings.get(i)).cloned().unwrap_or_default(),
                            "b" => if val.trim() == "1" { "TRUE".into() } else { "FALSE".into() },
                            _ => val.clone(),
                        };
                        if !shown.is_empty() {
                            if grid.len() <= row {
                                grid.resize(row + 1, Vec::new());
                            }
                            if grid[row].len() <= col {
                                grid[row].resize(col + 1, String::new());
                            }
                            grid[row][col] = shown;
                        }
                    }
                    col += 1;
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    grid
}

fn xlsx(zip: &mut Archive) -> Option<Vec<(String, Vec<Vec<String>>)>> {
    let strings = zip.read("xl/sharedStrings.xml").map(|x| shared_strings(&x)).unwrap_or_default();
    let rels = relationships(&zip.read("xl/_rels/workbook.xml.rels").unwrap_or_default());
    let workbook = zip.read("xl/workbook.xml")?;
    let mut sheets: Vec<(String, String)> = Vec::new();
    let mut r = Reader::from_str(&workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sheet" => {
                let name = attr(&e, b"name").unwrap_or_default();
                let id = attr_exact(&e, b"r:id").or_else(|| attr(&e, b"id")).unwrap_or_default();
                if let Some((_, target)) = rels.iter().find(|(rid, _)| *rid == id) {
                    sheets.push((name, part("xl/", target)));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let out: Vec<_> = sheets.into_iter().filter_map(|(name, p)| zip.read(&p).map(|x| (name, sheet_cells(&x, &strings)))).collect();
    (!out.is_empty()).then_some(out)
}

// ------------------------------------------------------------- PowerPoint

/// A slide's paragraphs (`a:p` of `a:t` runs).
pub fn slide_text(xml: &str) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    let (mut cur, mut in_t) = (String::new(), false);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"t" => in_t = true,
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"br" => cur.push('\n'),
            Ok(ref ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_))) if in_t => cur.push_str(&chunk(ev)),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"t" => in_t = false,
                b"p" => {
                    if !cur.trim().is_empty() {
                        out.push(cur.trim().to_string());
                    }
                    cur.clear();
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn pptx(zip: &mut Archive) -> Option<Vec<Vec<String>>> {
    let rels = relationships(&zip.read("ppt/_rels/presentation.xml.rels").unwrap_or_default());
    let pres = zip.read("ppt/presentation.xml").unwrap_or_default();
    let mut order: Vec<String> = Vec::new();
    let mut r = Reader::from_str(&pres);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sldId" => {
                let id = attr_exact(&e, b"r:id").unwrap_or_default();
                if let Some((_, target)) = rels.iter().find(|(rid, _)| *rid == id) {
                    order.push(part("ppt/", target));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if order.is_empty() {
        // No order recorded: slide1.xml, slide2.xml…
        let mut names: Vec<(u32, String)> = zip
            .names()
            .into_iter()
            .filter_map(|n| {
                let num = n.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok()?;
                Some((num, n))
            })
            .collect();
        names.sort();
        order = names.into_iter().map(|(_, n)| n).collect();
    }
    let slides: Vec<Vec<String>> = order.iter().filter_map(|p| zip.read(p).map(|x| slide_text(&x))).collect();
    (!slides.is_empty()).then_some(slides)
}

// ------------------------------------------------------------ OpenDocument

fn repeat(e: &BytesStart, key: &[u8]) -> usize {
    attr(e, key).and_then(|v| v.parse().ok()).unwrap_or(1).max(1)
}

pub fn odf(xml: &str, ext: &str) -> Option<Doc> {
    let mut r = Reader::from_str(xml);
    let mut text = String::new();
    let mut sheets: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    let mut slides: Vec<Vec<String>> = Vec::new();
    let mut para = String::new();
    let mut in_para = 0usize;
    let mut heading = false;
    let mut list_depth = 0usize;
    // Spreadsheet state: rows of the current table, the row being read, the
    // current cell's text and how often the row/cell repeats.
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let (mut in_cell, mut cell_repeat, mut row_repeat) = (false, 1usize, 1usize);
    let mut table_name = String::new();
    let mut in_table = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"h" => {
                    in_para += 1;
                    heading = true;
                    para.clear();
                }
                b"p" => {
                    in_para += 1;
                    if !in_cell {
                        para.clear();
                    }
                }
                b"list" => list_depth += 1,
                b"table" => {
                    in_table = true;
                    table_name = attr(&e, b"name").unwrap_or_default();
                    rows.clear();
                }
                b"table-row" => {
                    row.clear();
                    row_repeat = repeat(&e, b"number-rows-repeated");
                }
                b"table-cell" | b"covered-table-cell" => {
                    in_cell = true;
                    cell.clear();
                    cell_repeat = repeat(&e, b"number-columns-repeated");
                }
                b"page" => slides.push(Vec::new()),
                _ => {}
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"table-cell" | b"covered-table-cell" => {
                    let n = repeat(&e, b"number-columns-repeated").min(MAX_COLS);
                    row.extend(std::iter::repeat_n(String::new(), n));
                }
                b"s" => para.push(' '),
                b"tab" => para.push('\t'),
                b"line-break" => para.push('\n'),
                _ => {}
            },
            Ok(ref ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_))) if in_para > 0 => para.push_str(&chunk(ev)),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"h" | b"p" => {
                    in_para = in_para.saturating_sub(1);
                    if in_cell {
                        if !cell.is_empty() {
                            cell.push('\n');
                        }
                        cell.push_str(&para);
                        para.clear();
                    } else if let Some(slide) = slides.last_mut().filter(|_| ext == "odp") {
                        if !para.trim().is_empty() {
                            slide.push(para.trim().to_string());
                        }
                    } else if !in_table || ext == "odt" {
                        let body = esc(&para).replace('\n', "<br>");
                        if heading {
                            text.push_str(&format!("<h2>{body}</h2>"));
                        } else if list_depth > 0 {
                            text.push_str(&format!("<p class=\"li\">• {body}</p>"));
                        } else if body.is_empty() {
                            text.push_str("<p class=\"gap\"></p>");
                        } else {
                            text.push_str(&format!("<p>{body}</p>"));
                        }
                    }
                    heading = false;
                    para.clear();
                }
                b"list" => list_depth = list_depth.saturating_sub(1),
                b"table-cell" | b"covered-table-cell" => {
                    in_cell = false;
                    let n = cell_repeat.min(MAX_COLS);
                    row.extend(std::iter::repeat_n(cell.clone(), n));
                }
                b"table-row" => {
                    // Trailing empty cells (a sheet's "rest of the row") don't count.
                    while row.last().is_some_and(String::is_empty) {
                        row.pop();
                    }
                    row.truncate(MAX_COLS);
                    let n = if row.is_empty() { row_repeat.min(1) } else { row_repeat };
                    for _ in 0..n {
                        if rows.len() < MAX_ROWS {
                            rows.push(row.clone());
                        }
                    }
                }
                b"table" => {
                    in_table = false;
                    while rows.last().is_some_and(Vec::is_empty) {
                        rows.pop();
                    }
                    if ext == "odt" {
                        text.push_str("<table class=\"doc\">");
                        for r in &rows {
                            text.push_str("<tr>");
                            for c in r {
                                text.push_str(&format!("<td>{}</td>", esc(c).replace('\n', "<br>")));
                            }
                            text.push_str("</tr>");
                        }
                        text.push_str("</table>");
                    } else {
                        sheets.push((std::mem::take(&mut table_name), std::mem::take(&mut rows)));
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    match ext {
        "ods" => Some(Doc::Sheets(sheets)),
        "odp" => Some(Doc::Slides(slides)),
        _ => Some(Doc::Text(text)),
    }
}

// --------------------------------------------------------------- Rendering

/// The body and extra CSS of a preview page for `doc`.
pub fn render(doc: &Doc, line: &str, muted: &str) -> (String, String) {
    match doc {
        Doc::Text(html) => (
            format!("<article class=\"paper\">{html}</article>"),
            ".paper{background:#fff;color:#1d1d1f;border-radius:10px;padding:48px 56px;box-shadow:0 10px 40px rgba(0,0,0,.35);line-height:1.55}\
             .paper h1{font-size:26px;margin:.2em 0 .6em}.paper h2{font-size:20px;margin:1em 0 .4em}.paper h3,.paper h4{font-size:16px;margin:1em 0 .3em}\
             .paper p{margin:0 0 .6em}.paper p.gap{height:.4em;margin:0}.paper p.li{padding-left:1.2em;text-indent:-.8em}\
             table.doc{border-collapse:collapse;margin:.8em 0}table.doc td{border:1px solid #c9c9cf;padding:4px 8px;vertical-align:top}"
                .into(),
        ),
        Doc::Sheets(sheets) => {
            let mut body = String::new();
            for (name, grid) in sheets {
                let cols = grid.iter().map(Vec::len).max().unwrap_or(0);
                body.push_str(&format!("<h3 class=\"sheet-name\">{}</h3>", esc(name)));
                if grid.is_empty() {
                    body.push_str(&format!("<div class=\"muted\">Empty sheet</div>"));
                    continue;
                }
                body.push_str("<div class=\"scroll\"><table class=\"sheet\"><tr><th></th>");
                for c in 0..cols {
                    body.push_str(&format!("<th>{}</th>", col_name(c)));
                }
                body.push_str("</tr>");
                for (i, row) in grid.iter().enumerate() {
                    body.push_str(&format!("<tr><th>{}</th>", i + 1));
                    for c in 0..cols {
                        let v = row.get(c).map(String::as_str).unwrap_or("");
                        let num = !v.is_empty() && v.parse::<f64>().is_ok();
                        body.push_str(&format!("<td{}>{}</td>", if num { " class=\"num\"" } else { "" }, esc(v).replace('\n', "<br>")));
                    }
                    body.push_str("</tr>");
                }
                body.push_str("</table></div>");
                if grid.len() >= MAX_ROWS {
                    body.push_str(&format!("<div class=\"muted\">First {MAX_ROWS} rows shown.</div>"));
                }
            }
            (
                body,
                format!(
                    ".sheet-name{{margin:18px 0 8px;font-size:14px}}.scroll{{overflow:auto;max-width:100%}}\
                     table.sheet{{border-collapse:collapse;font-size:12.5px}}table.sheet td,table.sheet th{{border:1px solid {line};padding:3px 8px;white-space:nowrap}}\
                     table.sheet th{{color:{muted};font-weight:500;position:sticky;top:0}}table.sheet td.num{{text-align:right;font-variant-numeric:tabular-nums}}"
                ),
            )
        }
        Doc::Slides(slides) => {
            let mut body = String::new();
            for (i, slide) in slides.iter().enumerate() {
                let (title, rest) = slide.split_first().map(|(t, r)| (t.as_str(), r)).unwrap_or(("", &[]));
                body.push_str(&format!("<section class=\"slide\"><div class=\"num\">{}</div><h2>{}</h2>", i + 1, esc(title).replace('\n', "<br>")));
                for p in rest {
                    body.push_str(&format!("<p>{}</p>", esc(p).replace('\n', "<br>")));
                }
                body.push_str("</section>");
            }
            (
                body,
                ".slide{position:relative;background:#fff;color:#1d1d1f;border-radius:10px;padding:34px 44px;margin:0 0 22px;aspect-ratio:16/9;max-width:880px;box-shadow:0 10px 40px rgba(0,0,0,.35);overflow:hidden}\
                 .slide h2{font-size:26px;margin:0 0 14px}.slide p{font-size:16px;margin:0 0 8px}.slide .num{position:absolute;right:16px;bottom:10px;font-size:12px;color:#8e8e93}"
                    .into(),
            )
        }
    }
}

/// LibreOffice, if it's installed.
pub fn soffice() -> Option<PathBuf> {
    let mac = PathBuf::from("/Applications/LibreOffice.app/Contents/MacOS/soffice");
    if cfg!(target_os = "macos") && mac.is_file() {
        return Some(mac);
    }
    if cfg!(windows) {
        let p = PathBuf::from("C:\\Program Files\\LibreOffice\\program\\soffice.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    crate::formatter::find_tool("soffice").or_else(|| crate::formatter::find_tool("libreoffice"))
}

/// Convert `path` to HTML with LibreOffice; the HTML file.
pub fn convert_with_libreoffice(path: &Path) -> Option<PathBuf> {
    let soffice = soffice()?;
    let out = std::env::temp_dir().join(format!("qstar-office-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&out);
    // Its own profile, so a LibreOffice window that's open doesn't swallow
    // the request.
    let profile = out.join("profile");
    let status = crate::util::cmd(soffice)
        .arg(format!("-env:UserInstallation={}", crate::lsp::path_to_uri(&profile)))
        .args(["--headless", "--norestore", "--convert-to", "html", "--outdir"])
        .arg(&out)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    let html = out.join(format!("{}.html", path.file_stem()?.to_string_lossy()));
    (status.success() && html.is_file()).then_some(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn word_paragraphs_headings_lists_and_tables() {
        let xml = r#"<w:document xmlns:w="w"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plan</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r><w:r><w:t xml:space="preserve"> and &lt;plain&gt;</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#;
        let html = docx(xml);
        assert!(html.contains("<h1>Plan</h1>"), "{html}");
        assert!(html.contains("<p><b>Bold</b> and &lt;plain&gt;</p>"), "{html}");
        assert!(html.contains("<p class=\"li\">• Item</p>"), "{html}");
        assert!(html.contains("<table class=\"doc\"><tr><td><p>A1</p></td><td><p>B1</p></td></tr></table>"), "{html}");
    }

    #[core::prelude::v1::test]
    fn excel_cells() {
        assert_eq!(cell_ref("B12"), Some((11, 1)));
        assert_eq!(cell_ref("AA1"), Some((0, 26)));
        assert_eq!(col_name(0), "A");
        assert_eq!(col_name(26), "AA");
        assert_eq!(col_name(701), "ZZ");
        let strings = shared_strings(r#"<sst><si><t>Name</t></si><si><r><t>Ada</t></r><r><t> L.</t></r></si></sst>"#);
        assert_eq!(strings, ["Name", "Ada L."]);
        let grid = sheet_cells(
            r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><v>3.5</v></c></row><row r="3"><c r="B3" t="s"><v>1</v></c><c r="C3" t="b"><v>1</v></c><c r="D3" t="inlineStr"><is><t>x</t></is></c></row></sheetData></worksheet>"#,
            &strings,
        );
        assert_eq!(grid, vec![vec!["Name".to_string(), String::new(), "3.5".into()], vec![], vec![String::new(), "Ada L.".into(), "TRUE".into(), "x".into()]]);
        assert_eq!(part("xl/", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(part("ppt/", "/ppt/slides/slide2.xml"), "ppt/slides/slide2.xml");
        assert_eq!(part("xl/worksheets/", "../media/a.png"), "xl/media/a.png");
    }

    #[core::prelude::v1::test]
    fn slides_and_opendocument() {
        let s = slide_text(r#"<p:sld><a:p><a:r><a:t>Title</a:t></a:r></a:p><a:p><a:r><a:t>Point </a:t></a:r><a:r><a:t>one</a:t></a:r></a:p><a:p></a:p></p:sld>"#);
        assert_eq!(s, ["Title", "Point one"]);
        let odt = odf(r#"<office:document-content><office:body><office:text><text:h>Intro</text:h><text:p>Hello<text:s/>world</text:p><text:list><text:list-item><text:p>Bullet</text:p></text:list-item></text:list></office:text></office:body></office:document-content>"#, "odt");
        let Some(Doc::Text(html)) = odt else { panic!() };
        assert!(html.contains("<h2>Intro</h2><p>Hello world</p><p class=\"li\">• Bullet</p>"), "{html}");
        let ods = odf(
            r#"<office:spreadsheet><table:table table:name="Q1"><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"><text:p>b</text:p></table:table-cell><table:table-cell table:number-columns-repeated="1000"/></table:table-row><table:table-row table:number-rows-repeated="1048000"><table:table-cell table:number-columns-repeated="1024"/></table:table-row></table:table></office:spreadsheet>"#,
            "ods",
        );
        assert_eq!(ods, Some(Doc::Sheets(vec![("Q1".into(), vec![vec!["a".into(), "b".into(), "b".into()]])])));
        let odp = odf(r#"<office:presentation><draw:page><draw:frame><draw:text-box><text:p>Hi</text:p><text:p>There</text:p></draw:text-box></draw:frame></draw:page></office:presentation>"#, "odp");
        assert_eq!(odp, Some(Doc::Slides(vec![vec!["Hi".into(), "There".into()]])));
    }

    /// Files made by real producers (python-docx, openpyxl, python-pptx,
    /// odfpy, textutil): QSTAR_OFFICE_SAMPLES=dir cargo test -- --ignored office
    #[core::prelude::v1::test]
    #[ignore]
    fn real_documents() {
        let Some(dir) = std::env::var_os("QSTAR_OFFICE_SAMPLES").map(PathBuf::from) else { return };
        let html = |f: &str| {
            let doc = read(&dir.join(f)).unwrap_or_else(|| panic!("{f} didn't read"));
            let (body, _) = render(&doc, "#ddd", "#666");
            (doc, body)
        };
        let (_, b) = html("plan.docx");
        assert!(b.contains("Quarterly Plan") && b.contains("<b>12% &amp; more</b>") && b.contains("• First item") && b.contains("<td><p>EMEA</p></td>"), "{b}");
        let (d, b) = html("sales.xlsx");
        let Doc::Sheets(sheets) = &d else { panic!() };
        assert_eq!(sheets.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["Sales", "Notes"]);
        assert_eq!(sheets[0].1[1], ["EMEA", "4200", "5100.5"]);
        assert_eq!(sheets[0].1[2], ["APAC <x>", "3900", "TRUE"]);
        assert_eq!(sheets[1].1[1], ["", "café"]);
        assert!(b.contains("APAC &lt;x&gt;"), "{b}");
        let (d, _) = html("deck.pptx");
        assert_eq!(d, Doc::Slides(vec![vec!["Launch".into(), "Ship QStar 0.9.5".into(), "Tell everyone".into()], vec!["Thanks".into()]]));
        let (d, _) = html("budget.ods");
        assert_eq!(d, Doc::Sheets(vec![("Budget".into(), vec![vec!["Item".into(), "Cost".into()], vec!["Rent".into(), "1200".into()]])]));
        let (d, _) = html("roadmap.odp");
        assert_eq!(d, Doc::Slides(vec![vec!["Roadmap".into(), "Multi-folder workspaces".into()]]));
        for f in ["apple.docx", "apple.odt"] {
            let (_, b) = html(f);
            assert!(b.contains("Apple Notes") && b.contains("textutil") && b.contains("&amp; friends") && b.contains("One"), "{f}: {b}");
        }
    }
}
