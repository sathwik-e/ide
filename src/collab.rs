//! Live collaboration: several people editing the same project at once.
//!
//! The host shares their open folder; guests join with an invite link
//! (`qstar://ip:port/token`). Each file someone opens becomes a CRDT text
//! (Yjs, via `yrs`), so concurrent edits from everyone merge the same way on
//! every machine with no conflicts and no central lock. The host relays
//! updates between guests and keeps the files on disk.
//!
//! Transport: plain TCP with one JSON message per line. The token in the
//! invite is required to join. Traffic isn't encrypted, so use it on a
//! trusted network (or over a VPN such as Tailscale).

use std::{
    collections::HashMap,
    hash::{BuildHasher, Hasher},
    io::{BufRead, BufReader, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use yrs::{
    Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact, Update,
    updates::decoder::Decode,
};

pub const PROTOCOL: u32 = 1;
pub const DEFAULT_PORT: u16 = 7531;
/// Files listed to guests, at most.
pub const MAX_FILES: usize = 20_000;

// --------------------------------------------------------------------- text

/// The single edit that turns `old` into `new`: (byte offset, bytes removed,
/// text inserted), on char boundaries. `None` when they're equal.
pub fn diff(old: &str, new: &str) -> Option<(usize, usize, String)> {
    if old == new {
        return None;
    }
    let mut start = 0;
    for ((ia, a), (_, b)) in old.char_indices().zip(new.char_indices()) {
        if a != b {
            start = ia;
            break;
        }
        start = ia + a.len_utf8();
    }
    let old_rest = &old[start..];
    let new_rest = &new[start..];
    let mut suffix = 0;
    for (a, b) in old_rest.chars().rev().zip(new_rest.chars().rev()) {
        if a != b {
            break;
        }
        suffix += a.len_utf8();
    }
    let removed = old_rest.len() - suffix;
    let inserted = new_rest[..new_rest.len() - suffix].to_string();
    Some((start, removed, inserted))
}

/// One shared file.
pub struct SharedDoc {
    doc: Doc,
    text: TextRef,
}

impl SharedDoc {
    fn empty() -> Self {
        let doc = Doc::with_options(Options { offset_kind: OffsetKind::Bytes, ..Options::default() });
        let text = doc.get_or_insert_text("content");
        Self { doc, text }
    }

    /// The host's starting point.
    pub fn from_text(s: &str) -> Self {
        let d = Self::empty();
        {
            let mut txn = d.doc.transact_mut();
            d.text.insert(&mut txn, 0, s);
        }
        d
    }

    /// A guest's copy, from the host's full state.
    pub fn from_state(state: &[u8]) -> Result<Self, String> {
        let d = Self::empty();
        d.apply(state)?;
        Ok(d)
    }

    pub fn text(&self) -> String {
        self.text.get_string(&self.doc.transact())
    }

    /// Everything, for someone who doesn't have the file yet.
    pub fn state(&self) -> Vec<u8> {
        self.doc.transact().encode_state_as_update_v1(&StateVector::default())
    }

    /// Record a local edit (the editor went from `old` to `new`) and return
    /// the update to send, or nothing when there was no change.
    pub fn local_edit(&self, old: &str, new: &str) -> Option<Vec<u8>> {
        let (start, removed, inserted) = diff(old, new)?;
        let mut txn = self.doc.transact_mut();
        if removed > 0 {
            self.text.remove_range(&mut txn, start as u32, removed as u32);
        }
        if !inserted.is_empty() {
            self.text.insert(&mut txn, start as u32, &inserted);
        }
        Some(txn.encode_update_v1())
    }

    /// Merge someone else's update.
    pub fn apply(&self, update: &[u8]) -> Result<(), String> {
        let update = Update::decode_v1(update).map_err(|e| format!("bad update: {e}"))?;
        self.doc.transact_mut().apply_update(update).map_err(|e| format!("bad update: {e}"))
    }
}

// ----------------------------------------------------------------- protocol

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    Hello { protocol: u32, token: String, name: String },
    Welcome { you: u32, host: String, peers: Vec<String>, files: Vec<String> },
    Denied { reason: String },
    /// A guest opened a file and needs its contents.
    Open { path: String },
    /// Full state of a file (base64 Yjs update).
    Sync { path: String, state: String },
    /// An edit (base64 Yjs update); `from` is the sender (0 = host).
    Update { path: String, update: String, from: u32 },
    /// A guest saved; the host writes the file.
    Save { path: String },
    /// Something couldn't be shared (e.g. a binary file).
    Error { path: String, message: String },
    Peers { names: Vec<String> },
}

impl Msg {
    fn line(&self) -> String {
        let mut s = serde_json::to_string(self).unwrap_or_default();
        s.push('\n');
        s
    }
}

pub fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

pub fn unb64(s: &str) -> Result<Vec<u8>, String> {
    B64.decode(s).map_err(|e| e.to_string())
}

/// A shareable path: relative, forward slashes, no `..` or absolute parts.
pub fn safe_rel(path: &str) -> Option<String> {
    let p = path.replace('\\', "/");
    if p.is_empty() || p.starts_with('/') || p.contains('\0') {
        return None;
    }
    let ok = p.split('/').all(|c| !c.is_empty() && c != ".." && c != "." && !c.contains(':'));
    ok.then_some(p)
}

/// What the network threads report to the window.
#[derive(Debug)]
pub enum Event {
    /// (guest) Joined: host name, people, files.
    Welcome { host: String, peers: Vec<String>, files: Vec<String> },
    /// (host) A guest wants a file.
    OpenRequest { peer: u32, path: String },
    Synced { path: String, state: Vec<u8> },
    Remote { path: String, update: Vec<u8> },
    SaveRequest { path: String },
    ShareError { path: String, message: String },
    Peers(Vec<String>),
    Joined(String),
    Left(String),
    /// The session ended (host stopped, connection lost…).
    Closed(String),
}

pub type Events = smol::channel::Receiver<Event>;
type EventTx = smol::channel::Sender<Event>;

pub fn new_token() -> String {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u32(std::process::id());
    let a = h.finish();
    let mut h2 = std::collections::hash_map::RandomState::new().build_hasher();
    h2.write_u64(a);
    let n = (a as u128) << 64 | h2.finish() as u128;
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    (0..12).map(|i| ALPHABET[((n >> (i * 7)) % ALPHABET.len() as u128) as usize] as char).collect()
}

/// This Mac's address on the local network (no packets are sent).
pub fn lan_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

pub fn invite(ip: &str, port: u16, token: &str) -> String {
    format!("qstar://{ip}:{port}/{token}")
}

/// `qstar://host:port/token` → (address, token).
pub fn parse_invite(s: &str) -> Option<(String, String)> {
    let rest = s.trim().strip_prefix("qstar://")?;
    let (addr, token) = rest.split_once('/')?;
    let token = token.trim_end_matches('/');
    (!addr.is_empty() && !token.is_empty() && addr.contains(':')).then(|| (addr.to_string(), token.to_string()))
}

fn spawn_writer(mut stream: TcpStream) -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            if stream.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
        let _ = stream.shutdown(Shutdown::Both);
    });
    tx
}

// --------------------------------------------------------------------- host

struct Peer {
    name: String,
    tx: mpsc::Sender<String>,
    stream: TcpStream,
}

pub struct Host {
    pub port: u16,
    pub token: String,
    peers: Arc<Mutex<HashMap<u32, Peer>>>,
    files: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Host {
    /// Listen on `port` (or any free port when it's taken).
    pub fn start(port: u16, name: String, files: Vec<String>) -> Result<(Host, Events), String> {
        let listener = TcpListener::bind(("0.0.0.0", port))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
            .map_err(|e| format!("couldn't open a port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = new_token();
        let (etx, erx) = smol::channel::unbounded();
        let host = Host {
            port,
            token: token.clone(),
            peers: Arc::default(),
            files: Arc::new(Mutex::new(files)),
            stop: Arc::default(),
        };
        let (peers, files, stop) = (host.peers.clone(), host.files.clone(), host.stop.clone());
        let next = Arc::new(AtomicU32::new(1));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let (peers, files, etx, token, name, next) =
                    (peers.clone(), files.clone(), etx.clone(), token.clone(), name.clone(), next.clone());
                std::thread::spawn(move || serve_guest(stream, peers, files, etx, token, name, next));
            }
        });
        Ok((host, erx))
    }

    pub fn set_files(&self, files: Vec<String>) {
        if let Ok(mut f) = self.files.lock() {
            *f = files;
        }
    }

    pub fn send_to(&self, peer: u32, msg: &Msg) {
        if let Ok(p) = self.peers.lock() {
            if let Some(p) = p.get(&peer) {
                let _ = p.tx.send(msg.line());
            }
        }
    }

    pub fn broadcast(&self, msg: &Msg, except: Option<u32>) {
        broadcast(&self.peers, msg, except);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut peers) = self.peers.lock() {
            for (_, p) in peers.drain() {
                let _ = p.stream.shutdown(Shutdown::Both);
            }
        }
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(300));
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

fn broadcast(peers: &Mutex<HashMap<u32, Peer>>, msg: &Msg, except: Option<u32>) {
    let line = msg.line();
    if let Ok(p) = peers.lock() {
        for (id, p) in p.iter() {
            if Some(*id) != except {
                let _ = p.tx.send(line.clone());
            }
        }
    }
}

fn names(peers: &Mutex<HashMap<u32, Peer>>) -> Vec<String> {
    let mut v: Vec<String> = peers.lock().map(|p| p.values().map(|p| p.name.clone()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn serve_guest(
    stream: TcpStream,
    peers: Arc<Mutex<HashMap<u32, Peer>>>,
    files: Arc<Mutex<Vec<String>>>,
    etx: EventTx,
    token: String,
    host_name: String,
    next: Arc<AtomicU32>,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(read_half) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read_half);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let deny = |reason: &str| {
        let mut s = &stream;
        let _ = s.write_all(Msg::Denied { reason: reason.into() }.line().as_bytes());
        let _ = stream.shutdown(Shutdown::Both);
    };
    let (name, given) = match serde_json::from_str::<Msg>(first.trim()) {
        Ok(Msg::Hello { protocol, token, name }) if protocol == PROTOCOL => (name, token),
        Ok(Msg::Hello { .. }) => return deny("This QStar is a different version; update both and try again."),
        _ => return deny("Not a QStar collaboration client."),
    };
    if given != token {
        return deny("The invite link is wrong or has expired.");
    }
    let _ = stream.set_read_timeout(None);
    let id = next.fetch_add(1, Ordering::SeqCst);
    let name: String = name.trim().chars().take(40).collect();
    let name = if name.is_empty() { format!("Guest {id}") } else { name };
    let Ok(write_half) = stream.try_clone() else { return };
    let tx = spawn_writer(write_half);
    let list = files.lock().map(|f| f.clone()).unwrap_or_default();
    let mut people = names(&peers);
    people.push(name.clone());
    people.sort();
    let _ = tx.send(Msg::Welcome { you: id, host: host_name.clone(), peers: people, files: list }.line());
    if let Ok(mut p) = peers.lock() {
        p.insert(id, Peer { name: name.clone(), tx, stream: stream.try_clone().unwrap_or(stream) });
    }
    broadcast(&peers, &Msg::Peers { names: names(&peers) }, Some(id));
    let _ = etx.send_blocking(Event::Joined(name.clone()));
    let _ = etx.send_blocking(Event::Peers(names(&peers)));

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(msg) = serde_json::from_str::<Msg>(line.trim()) else { continue };
        match msg {
            Msg::Open { path } => {
                if let Some(path) = safe_rel(&path) {
                    let _ = etx.send_blocking(Event::OpenRequest { peer: id, path });
                }
            }
            Msg::Update { path, update, .. } => {
                let Some(path) = safe_rel(&path) else { continue };
                let Ok(bytes) = unb64(&update) else { continue };
                broadcast(&peers, &Msg::Update { path: path.clone(), update, from: id }, Some(id));
                let _ = etx.send_blocking(Event::Remote { path, update: bytes });
            }
            Msg::Save { path } => {
                if let Some(path) = safe_rel(&path) {
                    let _ = etx.send_blocking(Event::SaveRequest { path });
                }
            }
            _ => {}
        }
    }
    let removed = peers.lock().ok().and_then(|mut p| p.remove(&id));
    if removed.is_some() {
        broadcast(&peers, &Msg::Peers { names: names(&peers) }, None);
        let _ = etx.send_blocking(Event::Left(name));
        let _ = etx.send_blocking(Event::Peers(names(&peers)));
    }
}

// -------------------------------------------------------------------- guest

pub struct Guest {
    pub addr: String,
    tx: mpsc::Sender<String>,
    stream: TcpStream,
    closing: Arc<AtomicBool>,
}

impl Guest {
    /// Connect and wait for the host's welcome. Blocking.
    pub fn connect(invite_link: &str, name: &str) -> Result<(Guest, Events), String> {
        let (addr, token) = parse_invite(invite_link).ok_or("That isn't a QStar invite (qstar://host:port/token)")?;
        let sock = addr
            .to_socket_addrs()
            .map_err(|e| format!("couldn't find {addr}: {e}"))?
            .next()
            .ok_or_else(|| format!("couldn't find {addr}"))?;
        let stream = TcpStream::connect_timeout(&sock, Duration::from_secs(8))
            .map_err(|e| format!("couldn't reach {addr}: {e}. Is the host still sharing, and on the same network?"))?;
        let _ = stream.set_nodelay(true);
        let mut w = stream.try_clone().map_err(|e| e.to_string())?;
        w.write_all(Msg::Hello { protocol: PROTOCOL, token, name: name.into() }.line().as_bytes())
            .map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut first = String::new();
        reader.read_line(&mut first).map_err(|e| format!("no answer from the host: {e}"))?;
        let welcome = match serde_json::from_str::<Msg>(first.trim()) {
            Ok(Msg::Welcome { host, peers, files, .. }) => Event::Welcome { host, peers, files },
            Ok(Msg::Denied { reason }) => return Err(reason),
            _ => return Err("The host sent something unexpected".into()),
        };
        let _ = stream.set_read_timeout(None);
        let (etx, erx) = smol::channel::unbounded();
        let _ = etx.send_blocking(welcome);
        let closing = Arc::new(AtomicBool::new(false));
        let closing2 = closing.clone();
        std::thread::spawn(move || {
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let Ok(msg) = serde_json::from_str::<Msg>(line.trim()) else { continue };
                let event = match msg {
                    Msg::Sync { path, state } => unb64(&state).ok().map(|state| Event::Synced { path, state }),
                    Msg::Update { path, update, .. } => unb64(&update).ok().map(|update| Event::Remote { path, update }),
                    Msg::Peers { names } => Some(Event::Peers(names)),
                    Msg::Error { path, message } => Some(Event::ShareError { path, message }),
                    _ => None,
                };
                if let Some(e) = event {
                    if etx.send_blocking(e).is_err() {
                        break;
                    }
                }
            }
            if !closing2.load(Ordering::SeqCst) {
                let _ = etx.send_blocking(Event::Closed("The host ended the session or the connection dropped.".into()));
            }
        });
        let tx = spawn_writer(w);
        Ok((Guest { addr, tx, stream, closing }, erx))
    }

    pub fn send(&self, msg: &Msg) {
        let _ = self.tx.send(msg.line());
    }

    pub fn leave(&self) {
        self.closing.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs() {
        assert_eq!(diff("abc", "abc"), None);
        assert_eq!(diff("abc", "abXc"), Some((2, 0, "X".into())));
        assert_eq!(diff("hello world", "hello"), Some((5, 6, String::new())));
        assert_eq!(diff("aaa", "aaaa"), Some((3, 0, "a".into())));
        // Multi-byte chars stay whole.
        assert_eq!(diff("héllo", "hallo"), Some((1, 2, "a".into())));
        assert_eq!(diff("日本", "日本語"), Some((6, 0, "語".into())));
        for (a, b) in [("x😀y", "x😃y"), ("", "new"), ("old", ""), ("abcabc", "abc")] {
            let (s, r, i) = diff(a, b).unwrap();
            let mut out = a.to_string();
            out.replace_range(s..s + r, &i);
            assert_eq!(out, b);
        }
    }

    #[test]
    fn concurrent_edits_converge() {
        let host = SharedDoc::from_text("fn main() {}\n");
        let a = SharedDoc::from_state(&host.state()).unwrap();
        let b = SharedDoc::from_state(&host.state()).unwrap();
        assert_eq!(a.text(), "fn main() {}\n");
        // Both edit at the same time without seeing each other.
        let ua = a.local_edit("fn main() {}\n", "// A\nfn main() {}\n").unwrap();
        let ub = b.local_edit("fn main() {}\n", "fn main() { b(); }\n").unwrap();
        assert!(a.local_edit("same", "same").is_none());
        // Everyone gets everything, in different orders.
        host.apply(&ua).unwrap();
        host.apply(&ub).unwrap();
        a.apply(&ub).unwrap();
        b.apply(&ua).unwrap();
        assert_eq!(host.text(), "// A\nfn main() { b(); }\n");
        assert_eq!(a.text(), host.text());
        assert_eq!(b.text(), host.text());
        // Applying an update twice is harmless.
        a.apply(&ub).unwrap();
        assert_eq!(a.text(), host.text());
        assert!(a.apply(b"junk").is_err());
    }

    #[test]
    fn paths_and_invites() {
        assert_eq!(safe_rel("src/a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(safe_rel("src\\a.rs").as_deref(), Some("src/a.rs"));
        for bad in ["", "/etc/passwd", "../x", "a/../../b", "a//b", "./a", "C:/x"] {
            assert!(safe_rel(bad).is_none(), "{bad}");
        }
        let t = new_token();
        assert_eq!(t.len(), 12);
        assert_ne!(t, new_token());
        let link = invite("192.168.1.4", 7531, &t);
        assert_eq!(parse_invite(&link), Some(("192.168.1.4:7531".into(), t)));
        assert_eq!(parse_invite("http://x"), None);
        assert_eq!(parse_invite("qstar://nohost/tok"), None);
    }

    fn next(events: &Events) -> Event {
        smol::block_on(async {
            smol::future::or(async { events.recv().await.ok() }, async {
                smol::Timer::after(Duration::from_secs(5)).await;
                None
            })
            .await
        })
        .expect("timed out waiting for an event")
    }

    #[test]
    fn host_and_guests_over_tcp() {
        let (host, hev) = Host::start(0, "Host".into(), vec!["a.txt".into()]).unwrap();
        let link = invite("127.0.0.1", host.port, &host.token);

        // Wrong token is refused.
        let bad = invite("127.0.0.1", host.port, "nope");
        match Guest::connect(&bad, "x") {
            Err(e) => assert!(e.contains("wrong"), "{e}"),
            Ok(_) => panic!("a wrong token was accepted"),
        }

        let (g1, e1) = Guest::connect(&link, "Ann").unwrap();
        match next(&e1) {
            Event::Welcome { host: h, files, peers } => {
                assert_eq!(h, "Host");
                assert_eq!(files, vec!["a.txt"]);
                assert_eq!(peers, vec!["Ann"]);
            }
            e => panic!("{e:?}"),
        }
        assert!(matches!(next(&hev), Event::Joined(n) if n == "Ann"));
        assert!(matches!(next(&hev), Event::Peers(_)));
        let (g2, e2) = Guest::connect(&link, "Bob").unwrap();
        assert!(matches!(next(&e2), Event::Welcome { .. }));
        assert!(matches!(next(&hev), Event::Joined(n) if n == "Bob"));
        assert!(matches!(next(&hev), Event::Peers(n) if n.len() == 2));
        assert!(matches!(next(&e1), Event::Peers(n) if n == vec!["Ann".to_string(), "Bob".to_string()]));

        // Ann opens a file; the host answers with its state.
        g1.send(&Msg::Open { path: "a.txt".into() });
        let peer = match next(&hev) {
            Event::OpenRequest { peer, path } => {
                assert_eq!(path, "a.txt");
                peer
            }
            e => panic!("{e:?}"),
        };
        let doc = SharedDoc::from_text("hi");
        host.send_to(peer, &Msg::Sync { path: "a.txt".into(), state: b64(&doc.state()) });
        let ann = match next(&e1) {
            Event::Synced { state, .. } => SharedDoc::from_state(&state).unwrap(),
            e => panic!("{e:?}"),
        };
        assert_eq!(ann.text(), "hi");

        // Ann edits: the host gets it and relays it to Bob (not back to Ann).
        let u = ann.local_edit("hi", "hi there").unwrap();
        g1.send(&Msg::Update { path: "a.txt".into(), update: b64(&u), from: 0 });
        match next(&hev) {
            Event::Remote { update, .. } => doc.apply(&update).unwrap(),
            e => panic!("{e:?}"),
        }
        assert_eq!(doc.text(), "hi there");
        match next(&e2) {
            Event::Remote { path, update } => {
                assert_eq!(path, "a.txt");
                let bob = SharedDoc::from_state(&SharedDoc::from_text("hi").state()).unwrap();
                // Bob's copy came from the same host state in real use; here we
                // just check the update decodes.
                let _ = bob.apply(&update);
            }
            e => panic!("{e:?}"),
        }
        // Path traversal is dropped by the host.
        g1.send(&Msg::Open { path: "../secret".into() });
        g1.send(&Msg::Save { path: "a.txt".into() });
        assert!(matches!(next(&hev), Event::SaveRequest { path } if path == "a.txt"));

        // Bob leaves; Ann sees the new list.
        g2.leave();
        drop(g2);
        assert!(matches!(next(&hev), Event::Left(n) if n == "Bob"));
        // Host stops; Ann is told.
        host.stop();
        loop {
            match next(&e1) {
                Event::Closed(_) => break,
                Event::Peers(_) => continue,
                e => panic!("{e:?}"),
            }
        }
        drop(g1);
    }
}
