//! Getting files into QStar from anywhere: Finder double-click, "Open With",
//! dropping on the Dock icon, `open -a QStar file`, the command line, or the
//! Open dialog. Also decides how any file's bytes become something viewable.

use crate::util::Canonical as _;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use gpui_kit::{AnyWindowHandle, App, Bounds, Global, WeakEntity, WindowBounds, point, px, size};

use crate::workspace::Workspace;

/// One thing macOS (or the `qstar` command) asked us to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// `qstar://new-window`: what follows opens in a new window.
    NewWindow,
    /// `qstar://goto/<line>/<col>`: the next path opens at this position.
    Goto(u32, u32),
    Path(PathBuf),
}

/// Items received but not handled yet.
#[derive(Clone, Default)]
pub struct Incoming(pub Arc<Mutex<Vec<Item>>>);
impl Global for Incoming {}

impl Incoming {
    pub fn take(&self) -> Vec<Item> {
        self.0.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().map(|v| v.is_empty()).unwrap_or(true)
    }

    /// Take the items before the first new-window request, leaving the rest
    /// queued (the first window claims only what was meant for it).
    pub fn take_leading(&self) -> Vec<Item> {
        let Ok(mut v) = self.0.lock() else { return Vec::new() };
        let cut = v.iter().position(|i| *i == Item::NewWindow).unwrap_or(v.len());
        v.drain(..cut).collect()
    }
}

/// A file or folder to open, optionally at a line and column (1-based).
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

impl Request {
    pub fn new(path: PathBuf) -> Self {
        Self { path, line: None, col: None }
    }

    /// `src/main.rs:12:5` → main.rs at 12:5, unless a file with that exact
    /// name exists.
    pub fn parse(arg: &str) -> Self {
        let plain = PathBuf::from(arg);
        if plain.exists() {
            return Self::new(plain);
        }
        let mut parts = arg.rsplitn(3, ':');
        let last = parts.next().and_then(|n| n.parse::<u32>().ok());
        let mid = parts.next();
        match (last, mid.and_then(|m| m.parse::<u32>().ok()), parts.next()) {
            (Some(col), Some(line), Some(path)) if !path.is_empty() => {
                Self { path: PathBuf::from(path), line: Some(line), col: Some(col) }
            }
            (Some(line), _, _) if mid.is_some_and(|m| !m.is_empty()) => {
                let path = arg.rsplit_once(':').map(|(p, _)| p).unwrap_or(arg);
                Self { path: PathBuf::from(path), line: Some(line), col: None }
            }
            _ => Self::new(plain),
        }
    }
}

/// Every open window and its workspace, least recently used first. The
/// order is QStar's own (created or focused), so it's right even while macOS
/// is still activating the app.
#[derive(Default)]
pub struct Windows(pub Vec<(AnyWindowHandle, WeakEntity<Workspace>)>);
impl Global for Windows {}

impl Windows {
    pub fn register(cx: &mut App, window: AnyWindowHandle, workspace: WeakEntity<Workspace>) {
        let windows = cx.default_global::<Windows>();
        windows.0.retain(|(w, _)| *w != window);
        windows.0.push((window, workspace));
    }

    /// Mark a window as the most recently used.
    pub fn touch(cx: &mut App, window: AnyWindowHandle) {
        let windows = cx.default_global::<Windows>();
        if let Some(pos) = windows.0.iter().position(|(w, _)| *w == window) {
            let entry = windows.0.remove(pos);
            windows.0.push(entry);
        }
    }

    /// The most recently used workspace window, if any.
    pub fn front(cx: &mut App) -> Option<(AnyWindowHandle, WeakEntity<Workspace>)> {
        let windows = cx.default_global::<Windows>();
        windows.0.retain(|(_, ws)| ws.upgrade().is_some());
        windows.0.last().cloned()
    }

    pub fn count(cx: &mut App) -> usize {
        let windows = cx.default_global::<Windows>();
        windows.0.retain(|(_, ws)| ws.upgrade().is_some());
        windows.0.len()
    }

    /// Open windows, least recently used first.
    pub fn all(cx: &mut App) -> Vec<(AnyWindowHandle, WeakEntity<Workspace>)> {
        let open: Vec<AnyWindowHandle> = cx.windows();
        let windows = cx.default_global::<Windows>();
        windows.0.retain(|(w, ws)| ws.upgrade().is_some() && open.contains(w));
        windows.0.clone()
    }

    /// Remember the open windows (folder and position) for the next launch.
    /// Call it outside any workspace update (e.g. from `cx.defer`).
    pub fn save_layout(cx: &mut App) {
        if cx.has_global::<Quitting>() {
            return;
        }
        let mut saved = Vec::new();
        for (handle, ws) in Self::all(cx) {
            let Some(ws) = ws.upgrade() else { continue };
            let folder = ws.read(cx).folder(cx);
            match handle.update(cx, |_, window, _| window.window_bounds()) {
                Ok(bounds) => saved.push(SavedWindow::new(folder, bounds)),
                // The window is busy (we're inside its update): keep it, at
                // its last known position.
                Err(_) => {
                    let session = crate::settings::SharedSession::get(cx);
                    let previous = session.borrow().windows.iter().find(|w| w.folder == folder).cloned();
                    saved.push(previous.unwrap_or(SavedWindow { folder, ..Default::default() }));
                }
            }
        }
        // Closing the last window quits: keep it, so it comes back.
        if saved.is_empty() {
            return;
        }
        let session = crate::settings::SharedSession::get(cx);
        let mut session = session.borrow_mut();
        if session.windows != saved {
            session.windows = saved;
            session.save();
        }
    }
}

/// Set while QStar quits, so windows closing on the way out aren't
/// forgotten.
pub struct Quitting;
impl Global for Quitting {}

use crate::settings::SavedWindow;

impl SavedWindow {
    pub fn new(folder: Option<PathBuf>, bounds: WindowBounds) -> Self {
        let (b, maximized, fullscreen) = match bounds {
            WindowBounds::Windowed(b) => (b, false, false),
            WindowBounds::Maximized(b) => (b, true, false),
            WindowBounds::Fullscreen(b) => (b, false, true),
        };
        Self {
            folder,
            bounds: Some([f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]),
            maximized,
            fullscreen,
        }
    }

    /// The saved position, if it still fits on a connected display.
    pub fn window_bounds(&self, cx: &App) -> Option<WindowBounds> {
        let [x, y, w, h] = self.bounds?;
        if !(w >= 300. && h >= 200.) {
            return None;
        }
        let b = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let visible = cx.displays().iter().any(|d| {
            let i = d.bounds().intersect(&b);
            i.size.width >= px(120.) && i.size.height >= px(80.)
        });
        if !visible {
            return None;
        }
        Some(if self.fullscreen {
            WindowBounds::Fullscreen(b)
        } else if self.maximized {
            WindowBounds::Maximized(b)
        } else {
            WindowBounds::Windowed(b)
        })
    }

    /// Worth reopening: no folder (a welcome window) or a folder that exists.
    pub fn is_valid(&self) -> bool {
        self.folder.as_ref().is_none_or(|f| f.is_dir())
    }
}

/// `file://` URLs (from Apple Events), `qstar://` commands or plain paths.
pub fn items_from_urls(urls: &[String]) -> Vec<Item> {
    urls.iter()
        .flat_map(|u| -> Vec<Item> {
            if let Some(query) = u.strip_prefix("qstar://open?") {
                return parse_open(query);
            }
            item_from_url(u).into_iter().collect()
        })
        .collect()
}

fn item_from_url(u: &str) -> Option<Item> {
            if let Some(cmd) = u.strip_prefix("qstar://") {
                let cmd = cmd.trim_end_matches('/');
                if cmd == "new-window" {
                    return Some(Item::NewWindow);
                }
                // A file that doesn't exist yet (`open` refuses those).
                if let Some(path) = cmd.strip_prefix("new-file/") {
                    return crate::lsp::uri_to_path(&format!("file:///{path}")).map(Item::Path);
                }
                if let Some(pos) = cmd.strip_prefix("goto/") {
                    let mut it = pos.split('/').map(|n| n.parse::<u32>().ok());
                    let line = it.next().flatten()?;
                    let col = it.next().flatten().unwrap_or(1);
                    return Some(Item::Goto(line.max(1), col.max(1)));
                }
                return None;
            }
            let path = if u.starts_with("file://") {
                crate::lsp::uri_to_path(u)?
            } else if u.contains("://") {
                return None;
            } else {
                PathBuf::from(u)
            };
            let s = path.to_string_lossy();
            // Finder sends directories with a trailing slash.
            Some(Item::Path(if s.len() > 1 && s.ends_with('/') { PathBuf::from(s.trim_end_matches('/')) } else { path }))
}

/// `n=1&g=12:5&p=/a%20b` → the items, in order (sent by the `qstar` command).
fn parse_open(query: &str) -> Vec<Item> {
    query
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match key {
                "n" => Some(Item::NewWindow),
                "g" => {
                    let (l, c) = value.split_once(':').unwrap_or((value, "1"));
                    Some(Item::Goto(l.parse::<u32>().ok()?.max(1), c.parse::<u32>().unwrap_or(1).max(1)))
                }
                "p" if value.starts_with('/') => crate::lsp::uri_to_path(&format!("file://{value}")).map(Item::Path),
                _ => None,
            }
        })
        .collect()
}

/// A run of requests and whether they asked for a new window.
#[derive(Debug, PartialEq)]
pub struct Batch {
    pub new_window: bool,
    pub requests: Vec<Request>,
}

pub fn batches(items: Vec<Item>) -> Vec<Batch> {
    let mut out: Vec<Batch> = Vec::new();
    let mut goto: Option<(u32, u32)> = None;
    for item in items {
        match item {
            Item::NewWindow => out.push(Batch { new_window: true, requests: Vec::new() }),
            Item::Goto(l, c) => goto = Some((l, c)),
            Item::Path(path) => {
                if out.is_empty() {
                    out.push(Batch { new_window: false, requests: Vec::new() });
                }
                let (line, col) = match goto.take() {
                    Some((l, c)) => (Some(l), Some(c)),
                    None => (None, None),
                };
                out.last_mut().expect("pushed above").requests.push(Request { path, line, col });
            }
        }
    }
    out
}

/// Handle everything queued. Files open in the front window; a folder opens
/// in the front window only if it is empty, otherwise in a new window (like
/// `code .`). `qstar -n` always opens a new window.
pub fn deliver(cx: &mut App) {
    let Some(incoming) = cx.try_global::<Incoming>().cloned() else { return };
    // Before the first window exists, it picks the queue up itself.
    if Windows::count(cx) == 0 {
        return;
    }
    let items = incoming.take();
    if items.is_empty() {
        return;
    }

    crate::util::activate_app(cx);
    for batch in batches(items) {
        let target = if batch.new_window { None } else { Windows::front(cx) };
        let Some((window, workspace)) = target else {
            crate::open_workspace_window(crate::workspace::Start::Paths(batch.requests), cx);
            continue;
        };
        let empty = workspace.upgrade().is_some_and(|ws| ws.read(cx).is_empty(cx));

        let (folders, files): (Vec<Request>, Vec<Request>) = batch.requests.into_iter().partition(|r| r.path.is_dir());
        let mut folders = folders.into_iter();
        let mut here = files;
        if empty && let Some(first) = folders.next() {
            here.insert(0, first);
        }
        for folder in folders {
            if let Some((w, _)) = window_showing(&folder.path, cx) {
                let _ = w.update(cx, |_, window, _| window.activate_window());
                continue;
            }
            crate::open_workspace_window(crate::workspace::Start::Paths(vec![folder]), cx);
        }
        if !here.is_empty() {
            let _ = window.update(cx, |_, window, cx| {
                window.activate_window();
                if let Some(ws) = workspace.upgrade() {
                    ws.update(cx, |ws, cx| ws.open_requests(here, window, cx));
                }
            });
        }
    }
}

/// Activate QStar and its front window.
pub fn bring_to_front(cx: &mut App) {
    crate::util::activate_app(cx);
    if let Some((window, _)) = Windows::front(cx) {
        let _ = window.update(cx, |_, window, _| window.activate_window());
    }
}

/// The window whose project is `folder`, if one is open.
fn window_showing(folder: &std::path::Path, cx: &mut App) -> Option<(AnyWindowHandle, WeakEntity<Workspace>)> {
    let folder = folder.canon().unwrap_or_else(|_| folder.to_path_buf());
    Windows::all(cx).into_iter().rev().find(|(_, ws)| {
        ws.upgrade().and_then(|ws| ws.read(cx).folder(cx)).as_deref() == Some(folder.as_path())
    })
}

/// Decode file bytes as text, or `None` if they're binary.
///
/// Handles UTF-8 (with or without BOM), UTF-16 LE/BE (with BOM, or detected
/// from the byte pattern) and falls back to lossy UTF-8 for stray bytes.
pub fn decode_text(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(rest).into_owned());
    }
    let utf16 = |data: &[u8], le: bool| -> String {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return Some(utf16(rest, true));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return Some(utf16(rest, false));
    }
    let sample = &bytes[..bytes.len().min(8192)];
    if !sample.contains(&0) {
        return Some(String::from_utf8_lossy(bytes).into_owned());
    }
    // BOM-less UTF-16: NULs only in every other byte, and the rest printable.
    if sample.len() >= 4 {
        let even_nuls = sample.iter().step_by(2).filter(|b| **b == 0).count();
        let odd_nuls = sample.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
        let half = sample.len() / 2;
        if odd_nuls * 10 >= half * 9 && even_nuls == 0 {
            return Some(utf16(bytes, true));
        }
        if even_nuls * 10 >= half * 9 && odd_nuls == 0 {
            return Some(utf16(bytes, false));
        }
    }
    None
}

/// One hex-dump row: offset, hex bytes, printable ASCII.
pub fn hex_row(bytes: &[u8], row: usize) -> (String, String, String) {
    let start = row * 16;
    let chunk = &bytes[start.min(bytes.len())..(start + 16).min(bytes.len())];
    let mut hex = String::with_capacity(48);
    for (i, b) in chunk.iter().enumerate() {
        if i == 8 {
            hex.push(' ');
        }
        hex.push_str(&format!("{b:02x} "));
    }
    let ascii: String = chunk
        .iter()
        .map(|b| if b.is_ascii_graphic() || *b == b' ' { *b as char } else { '·' })
        .collect();
    (format!("{start:08x}"), hex, ascii)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_common_encodings() {
        assert_eq!(decode_text(b"hello\n").as_deref(), Some("hello\n"));
        assert_eq!(decode_text(&[0xEF, 0xBB, 0xBF, b'h', b'i']).as_deref(), Some("hi"));
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("héllo".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(decode_text(&le).as_deref(), Some("héllo"));
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain("abc".encode_utf16().flat_map(|u| u.to_be_bytes())).collect();
        assert_eq!(decode_text(&be).as_deref(), Some("abc"));
        let bomless: Vec<u8> = "plain text file".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_text(&bomless).as_deref(), Some("plain text file"));
        // Invalid UTF-8 still opens (lossy), it isn't treated as binary.
        assert!(decode_text(&[b'a', 0xFF, b'b']).is_some());
        // Real binary (PNG header with NULs scattered) is binary.
        assert!(decode_text(&[0x89, b'P', b'N', b'G', 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 1, 0]).is_none());
    }

    #[test]
    fn converts_urls_to_items() {
        let items = items_from_urls(&[
            "file:///Users/me/My%20Code/main.py".into(),
            "file:///Users/me/project/".into(),
            "/tmp/plain.txt".into(),
            "https://example.com".into(),
            "qstar://new-window".into(),
            "qstar://goto/12/5".into(),
            "qstar://new-file/Users/me/new%20notes.md".into(),
            "qstar://open?n=1&g=3:4&p=/tmp/a%26b%3D.txt&p=relative&x=1".into(),
            "qstar://bogus".into(),
        ]);
        assert_eq!(
            items,
            vec![
                Item::Path(PathBuf::from("/Users/me/My Code/main.py")),
                Item::Path(PathBuf::from("/Users/me/project")),
                Item::Path(PathBuf::from("/tmp/plain.txt")),
                Item::NewWindow,
                Item::Goto(12, 5),
                Item::Path(PathBuf::from("/Users/me/new notes.md")),
                Item::NewWindow,
                Item::Goto(3, 4),
                Item::Path(PathBuf::from("/tmp/a&b=.txt")),
            ]
        );
    }

    #[test]
    fn groups_items_into_batches() {
        let p = |s: &str| Item::Path(PathBuf::from(s));
        let b = batches(vec![p("/a"), Item::NewWindow, Item::Goto(3, 1), p("/b"), p("/c")]);
        assert_eq!(b.len(), 2);
        assert!(!b[0].new_window && b[0].requests == vec![Request::new("/a".into())]);
        assert!(b[1].new_window);
        assert_eq!(b[1].requests[0], Request { path: "/b".into(), line: Some(3), col: Some(1) });
        assert_eq!(b[1].requests[1], Request::new("/c".into()));
        // A bare new-window request is an empty window.
        assert_eq!(batches(vec![Item::NewWindow]), vec![Batch { new_window: true, requests: vec![] }]);
    }

    #[test]
    fn parses_line_and_column_suffixes() {
        assert_eq!(Request::parse("/nope/main.rs:12:5"), Request { path: "/nope/main.rs".into(), line: Some(12), col: Some(5) });
        assert_eq!(Request::parse("/nope/main.rs:12"), Request { path: "/nope/main.rs".into(), line: Some(12), col: None });
        assert_eq!(Request::parse("/nope/main.rs"), Request::new("/nope/main.rs".into()));
        assert_eq!(Request::parse("/nope/a:b"), Request::new("/nope/a:b".into()));
    }

    #[test]
    fn hex_rows() {
        let (off, hex, ascii) = hex_row(b"ABC\x00", 0);
        assert_eq!(off, "00000000");
        assert_eq!(hex, "41 42 43 00 ");
        assert_eq!(ascii, "ABC·");
    }
}
