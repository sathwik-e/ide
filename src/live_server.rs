//! Live Server: serves the open folder over HTTP and reloads pages when files
//! change. HTML responses get a tiny long-poll script injected; any file
//! change in the folder bumps a version counter that wakes those polls.

use crate::util::Canonical as _;
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use notify::{RecursiveMode, Watcher};
use tiny_http::{Header, Response, Server, StatusCode};

/// Injected into every HTML page. Long-polls for changes; if only CSS
/// changed since the page loaded it swaps stylesheets in place (keeping
/// scroll position and state), otherwise it reloads.
const RELOAD_SCRIPT: &str = r#"<script>(function(){var v=null;function css(){var ls=document.querySelectorAll('link[rel~="stylesheet"]');for(var i=0;i<ls.length;i++){try{var u=new URL(ls[i].href);u.searchParams.set('_live',Date.now());ls[i].href=u.toString()}catch(e){}}}function apply(n,full){if(v===null){v=n;return false}if(n<=v)return false;if(full>v){location.reload();return true}css();v=n;return false}window.__qstarLive=apply;function poll(){fetch('/__ide_live?v='+(v===null?'':v),{cache:'no-store'}).then(function(r){return r.text()}).then(function(t){var p=t.split(':'),n=parseInt(p[0],10),full=parseInt(p[1]||p[0],10);if(apply(n,full))return;poll()}).catch(function(){setTimeout(poll,1000)})}poll()})();</script>"#;

pub struct LiveServer {
    pub port: u16,
    pub root: PathBuf,
    stop: Arc<AtomicBool>,
    server: Arc<Server>,
    changes: smol::channel::Receiver<(u64, u64)>,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for LiveServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.server.unblock();
    }
}

struct Version {
    /// (current version, version of the last change that wasn't CSS-only)
    value: Mutex<(u64, u64)>,
    changed: Condvar,
}

fn excluded(name: &std::ffi::OsStr) -> bool {
    matches!(name.to_str(), Some(".git" | "node_modules" | "target"))
}

fn stylesheet(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("css"))
}

// File timestamps retain subsecond precision. Never hash the whole project
// or follow links to an unrelated tree. No scanning on the UI thread.
type Snapshot = std::collections::HashMap<PathBuf, (std::time::SystemTime, u64)>;

fn snapshot(root: &Path, stopped: &AtomicBool) -> Snapshot {
    ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(|entry| entry.depth() == 0 || !excluded(entry.file_name()))
        .build()
        .take_while(|_| !stopped.load(Ordering::Acquire))
        .filter_map(|item| {
            let entry = item.ok()?;
            if !entry.file_type()?.is_file() { return None; }
            let metadata = entry.metadata().ok()?;
            Some((entry.into_path(), (metadata.modified().ok()?, metadata.len())))
        }).collect()
}

fn change_kind(old: &Snapshot, new: &Snapshot) -> Option<bool> {
    let changed = new.iter().filter(|(p, stamp)| old.get(*p) != Some(*stamp)).map(|(p, _)| p);
    let removed = old.keys().filter(|p| !new.contains_key(*p));
    let mut css = None;
    for path in changed.chain(removed) {
        if !stylesheet(path) { return Some(false); }
        css = Some(true);
    }
    css
}

impl LiveServer {
    pub fn start(root: PathBuf, preferred_port: u16) -> anyhow::Result<Self> {
        let mut last_err = None;
        let mut bound = None;
        for port in preferred_port..preferred_port.saturating_add(20) {
            match Server::http(("127.0.0.1", port)) {
                Ok(server) => {
                    bound = Some((server, port));
                    break;
                }
                Err(err) => last_err = Some(err),
            }
        }
        let (server, port) = bound.ok_or_else(|| {
            anyhow::anyhow!("no free port near {preferred_port}: {last_err:?}")
        })?;
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let version = Arc::new(Version {
            value: Mutex::new((0, 0)),
            changed: Condvar::new(),
        });

        let watch_version = version.clone();
        let (change_tx, changes) = smol::channel::unbounded::<(u64, u64)>();
        let publish = move |css_only: bool| {
            let mut v = watch_version.value.lock().unwrap();
            v.0 += 1;
            if !css_only {
                v.1 = v.0;
            }
            log::info!("live: change v{} ({})", v.0, if css_only { "css" } else { "reload" });
            let _ = change_tx.try_send(*v);
            watch_version.changed.notify_all();
        };
        let native = publish.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res
                && (event.kind.is_modify() || event.kind.is_create() || event.kind.is_remove())
                && event.paths.iter().any(|p| !p.components().any(|c| excluded(c.as_os_str())))
            {
                native(event.paths.iter().all(|p| stylesheet(p)));
            }
        }).and_then(|mut watcher| {
            watcher.watch(&root, RecursiveMode::Recursive)?;
            Ok(watcher)
        });
        let watcher = match watcher {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                // FSEvents can be unavailable on restricted or remote volumes.
                // Keep the native fast path everywhere else.
                let folder = root.canonicalize()?;
                std::fs::read_dir(&folder)?;
                log::warn!("live: native watcher unavailable ({error}), checking file metadata");
                let stopped = stop.clone();
                thread::Builder::new().name("live-file-check".into()).spawn(move || {
                    let mut last = snapshot(&folder, &stopped);
                    while !stopped.load(Ordering::Acquire) {
                        let start = std::time::Instant::now();
                        thread::sleep(Duration::from_millis(75));
                        if stopped.load(Ordering::Acquire) { break; }
                        let next = snapshot(&folder, &stopped);
                        if stopped.load(Ordering::Acquire) { break; }
                        if let Some(css) = change_kind(&last, &next) {
                            publish(css);
                        }
                        last = next;
                        // Back off on large trees instead of keeping a core busy.
                        let work = start.elapsed().saturating_sub(Duration::from_millis(75));
                        thread::sleep((work * 10).min(Duration::from_secs(2)));
                    }
                })?;
                None
            }
        };

        let accept_server = server.clone();
        let accept_stop = stop.clone();
        let serve_root = root.clone();
        thread::Builder::new()
            .name("live-server".into())
            .spawn(move || {
                for request in accept_server.incoming_requests() {
                    if accept_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let root = serve_root.clone();
                    let version = version.clone();
                    let stop = accept_stop.clone();
                    thread::spawn(move || handle(request, &root, &version, &stop));
                }
            }).map_err(|err| {
                stop.store(true, Ordering::Release);
                err
            })?;

        Ok(Self {
            port,
            root,
            stop,
            server,
            changes,
            _watcher: watcher,
        })
    }

    /// (version, last full-reload version) after each change, for pushing
    /// updates straight into QStar's own browser.
    pub fn changes(&self) -> smol::channel::Receiver<(u64, u64)> {
        self.changes.clone()
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    /// URL for a file inside the served folder.
    pub fn url_for(&self, file: &Path) -> String {
        match file.strip_prefix(&self.root) {
            Ok(rel) => {
                let rel = rel
                    .components()
                    .map(|c| percent_encode(&c.as_os_str().to_string_lossy()))
                    .collect::<Vec<_>>()
                    .join("/");
                format!("{}{}", self.url(), rel)
            }
            Err(_) => self.url(),
        }
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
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

fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

/// Only answer requests addressed to this machine by name or loopback
/// address. A web page that rebinds its own domain to 127.0.0.1 still sends
/// its domain in `Host`, so it can't read the project through the server.
fn local_host(request: &tiny_http::Request) -> bool {
    let Some(host) = request.headers().iter().find(|h| h.field.equiv("Host")) else { return false };
    let host = host.value.as_str();
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.parse::<u16>().is_ok() => name,
        _ => host,
    };
    matches!(name.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

/// `rel` (already percent-decoded) as a path that stays inside the served
/// folder: no `..`, no absolute paths (`%2Fetc%2Fpasswd`), no NUL bytes.
fn inside(rel: &str) -> bool {
    !rel.contains('\0')
        && !rel.contains('\\')
        && Path::new(rel).components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

/// `file` (if it exists) really lives inside `root`: a symlink committed to
/// a cloned repo (`assets/k -> ~/.ssh`) must not let its pages read files
/// elsewhere on the Mac. Links that stay inside the folder still work.
fn contained(root: &Path, file: &Path) -> bool {
    match (root.canon(), file.canon()) {
        (Ok(root), Ok(real)) => real.starts_with(root),
        // Missing files are answered with a 404 further on.
        (_, Err(_)) => true,
        (Err(_), Ok(_)) => false,
    }
}

fn forbidden(request: tiny_http::Request) {
    let _ = request.respond(Response::from_string("Forbidden").with_status_code(403));
}

fn handle(request: tiny_http::Request, root: &Path, version: &Version, stop: &AtomicBool) {
    if !local_host(&request) {
        let _ = request.respond(Response::from_string("Forbidden").with_status_code(403));
        return;
    }
    let url = request.url().to_string();
    let (path_part, query) = url.split_once('?').unwrap_or((&url, ""));

    if path_part == "/__ide_live" {
        let known = query
            .strip_prefix("v=")
            .and_then(|v| v.parse::<u64>().ok());
        log::debug!("live: poll v={known:?}");
        let mut v = version.value.lock().unwrap();
        if let Some(known) = known {
            let deadline = std::time::Instant::now() + Duration::from_secs(25);
            while v.0 == known && !stop.load(Ordering::SeqCst) {
                let now = std::time::Instant::now();
                if now >= deadline {
                    break;
                }
                let (guard, _) = version.changed.wait_timeout(v, deadline - now).unwrap();
                v = guard;
            }
        }
        let body = format!("{}:{}", v.0, v.1);
        drop(v);
        let _ = request.respond(
            Response::from_string(body).with_header(header("Cache-Control", "no-store")),
        );
        return;
    }

    log::info!("live: {} {}", request.method(), url);
    let rel = percent_decode(path_part.trim_start_matches('/'));
    if !inside(&rel) {
        let _ = request.respond(Response::from_string("Forbidden").with_status_code(403));
        return;
    }
    let mut file = root.join(&rel);
    if !contained(root, &file) {
        return forbidden(request);
    }
    if file.is_dir() {
        if !path_part.ends_with('/') && !path_part.is_empty() && path_part != "/" {
            let location = format!("{path_part}/");
            let _ = request.respond(
                Response::empty(StatusCode(301)).with_header(header("Location", &location)),
            );
            return;
        }
        let index = file.join("index.html");
        if index.exists() {
            if !contained(root, &index) {
                return forbidden(request);
            }
            file = index;
        } else {
            let listing = directory_listing(&file, path_part);
            let body = inject(listing);
            let _ = request.respond(
                Response::from_string(body)
                    .with_header(header("Content-Type", "text/html; charset=utf-8")),
            );
            return;
        }
    }
    match std::fs::read(&file) {
        Ok(bytes) => {
            let content_type = mime(&file);
            let data = if content_type.starts_with("text/html") {
                inject(String::from_utf8_lossy(&bytes).into_owned()).into_bytes()
            } else {
                bytes
            };
            let len = data.len();
            let response = Response::new(
                StatusCode(200),
                vec![
                    header("Content-Type", content_type),
                    header("Cache-Control", "no-store"),
                ],
                Cursor::new(data),
                Some(len),
                None,
            );
            let _ = request.respond(response);
        }
        Err(_) => {
            let body = inject(format!(
                "<!doctype html><meta charset=utf-8><title>Not found</title>\
                 <body style=\"font:14px -apple-system,sans-serif;padding:40px;color:#555\">\
                 <h2>404</h2><p>{}</p></body>",
                html_escape(&rel)
            ));
            let _ = request.respond(
                Response::from_string(body)
                    .with_status_code(404)
                    .with_header(header("Content-Type", "text/html; charset=utf-8")),
            );
        }
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn inject(mut html: String) -> String {
    if let Some(pos) = html.rfind("</body>") {
        html.insert_str(pos, RELOAD_SCRIPT);
    } else {
        html.push_str(RELOAD_SCRIPT);
    }
    html
}

fn directory_listing(dir: &Path, url_path: &str) -> String {
    let mut entries: Vec<(bool, String)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| (e.path().is_dir(), e.file_name().to_string_lossy().to_string()))
                .filter(|(_, n)| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    let mut out = format!(
        "<!doctype html><meta charset=utf-8><title>{0}</title>\
         <body style=\"font:14px -apple-system,sans-serif;padding:32px 40px;color:#333\">\
         <h3 style=\"font-weight:600\">{0}</h3><ul style=\"list-style:none;padding:0;line-height:1.9\">",
        html_escape(url_path)
    );
    for (is_dir, name) in entries {
        let slash = if is_dir { "/" } else { "" };
        out.push_str(&format!(
            "<li><a style=\"color:#4a6cf7;text-decoration:none\" href=\"{0}{1}\">{2}{1}</a></li>",
            percent_encode(&name),
            slash,
            html_escape(&name)
        ));
    }
    out.push_str("</ul></body>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_backend_handles_removal_and_subsecond_edits() {
        use std::time::UNIX_EPOCH;
        let first = (UNIX_EPOCH, 10);
        let later = (UNIX_EPOCH + Duration::from_millis(1), 10);
        let mut files = Snapshot::from([(PathBuf::from("page.CSS"), first)]);
        assert_eq!(change_kind(&files, &files), None);
        assert_eq!(change_kind(&files, &Snapshot::new()), Some(true));
        let old = files.clone();
        files.insert(PathBuf::from("page.CSS"), later);
        assert_eq!(change_kind(&old, &files), Some(true));
        files.insert(PathBuf::from("index.html"), first);
        assert_eq!(change_kind(&old, &files), Some(false));
        assert_eq!(change_kind(&files, &old), Some(false));
        for name in [".git", "node_modules", "target"] { assert!(excluded(name.as_ref())); }
    }

    #[test]
    fn percent_decode_multibyte() {
        assert_eq!(percent_decode("/%a€"), "/%a€");
        assert_eq!(percent_decode("/caf%C3%A9"), "/café");
    }
    #[cfg(unix)]
    use std::io::{Read, Write};
    #[cfg(unix)]
    use std::net::TcpStream;

    #[cfg(unix)]
    fn get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    #[cfg(unix)]
    fn serves_injects_and_reloads() {
        let dir = std::env::temp_dir().join(format!("ide-live-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub dir")).unwrap();
        std::fs::write(dir.join("index.html"), "<html><body>hi</body></html>").unwrap();
        std::fs::write(dir.join("sub dir/app.css"), "body{}").unwrap();
        let server = LiveServer::start(dir.clone(), 18500).unwrap();
        let port = server.port;

        let index = get(port, "/");
        assert!(index.contains("200 OK") && index.contains("hi") && index.contains("__ide_live"));
        let css = get(port, "/sub%20dir/app.css");
        assert!(css.contains("text/css") && !css.contains("__ide_live"));
        assert!(get(port, "/../etc/passwd").contains("403") || get(port, "/../etc/passwd").contains("404"));
        assert!(get(port, "/missing.html").contains("404"));
        // Absolute paths smuggled in as %2F must not escape the folder.
        assert!(get(port, "/%2Fetc%2Fpasswd").contains("403"));
        assert!(get(port, "/%2E%2E/%2E%2E/etc/passwd").contains("403"));
        // A rebound domain keeps its own name in Host and is refused.
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET / HTTP/1.1\r\nHost: evil.example:{port}\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.contains("403"), "{out}");
        // A symlink pointing out of the folder is refused; one inside works.
        let outside = std::env::temp_dir().join(format!("ide-live-secret-{}", std::process::id()));
        std::fs::write(&outside, "secret").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("leak.txt")).unwrap();
        std::os::unix::fs::symlink(dir.join("index.html"), dir.join("alias.html")).unwrap();
        let leak = get(port, "/leak.txt");
        assert!(leak.contains("403") && !leak.contains("secret"), "{leak}");
        assert!(get(port, "/alias.html").contains("200 OK"));
        let _ = std::fs::remove_file(&outside);
        assert_eq!(server.url_for(&dir.join("sub dir/app.css")), format!("http://127.0.0.1:{port}/sub%20dir/app.css"));

        let body0 = get(port, "/__ide_live?v=").rsplit("\r\n").next().unwrap().to_string();
        let v0 = body0.split(':').next().unwrap().to_string();
        let waiter = thread::spawn(move || get(port, &format!("/__ide_live?v={v0}")));
        thread::sleep(Duration::from_millis(400));
        std::fs::write(dir.join("index.html"), "<html><body>changed</body></html>").unwrap();
        let woke = waiter.join().unwrap();
        assert!(woke.contains("200 OK"));
        // An HTML change is a full reload: version == last full-reload version.
        // (macOS may report one save as several events; let them settle.)
        thread::sleep(Duration::from_millis(500));
        let settled = get(port, "/__ide_live?v=");
        let body1 = settled.rsplit("\r\n").next().unwrap().to_string();
        let (n1, f1) = body1.split_once(':').unwrap();
        assert_eq!(n1, f1, "html change must request a reload: {body1}");

        // A CSS-only change bumps the version but not the reload marker.
        let waiter = thread::spawn({
            let n1 = n1.to_string();
            move || get(port, &format!("/__ide_live?v={n1}"))
        });
        thread::sleep(Duration::from_millis(400));
        std::fs::write(dir.join("sub dir/app.css"), "body{color:red}").unwrap();
        let body2 = waiter.join().unwrap().rsplit("\r\n").next().unwrap().to_string();
        let (n2, f2) = body2.split_once(':').unwrap();
        assert!(n2.parse::<u64>().unwrap() > n1.parse::<u64>().unwrap(), "{body2}");
        assert_eq!(f2, f1, "css-only change must not force a reload: {body2}");
        drop(server);
        let _ = std::fs::remove_dir_all(dir);
    }
}
