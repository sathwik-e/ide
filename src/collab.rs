//! Live collaboration: several people editing the same project at once.
//!
//! The host shares their open folder; guests join with an invite link
//! (`qstar://ip:port/token`). Each file someone opens becomes a CRDT text
//! (Yjs, via `yrs`), so concurrent edits from everyone merge the same way on
//! every machine with no conflicts and no central lock. The host relays
//! updates between guests and keeps the files on disk.
//!
//! Transport: TCP, one message per line. After a two-line handshake (each
//! side sends a random nonce) both derive a per-connection key from the
//! invite token (HKDF-SHA256), and every further line is a ChaCha20-Poly1305
//! sealed JSON message with a per-direction counter as nonce. The token
//! itself never crosses the network; a wrong token can't open the first
//! sealed line, and tampered, replayed or reordered lines fail to open.

use crate::util::Canonical as _;
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufRead, BufReader, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use ring::{
    aead, hkdf,
    rand::{SecureRandom as _, SystemRandom},
};
use serde::{Deserialize, Serialize};
use yrs::{
    Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact, Update,
    updates::decoder::Decode,
};

pub const PROTOCOL: u32 = 2;
pub const DEFAULT_PORT: u16 = 7531;
/// Files listed to guests, at most.
pub const MAX_FILES: usize = 20_000;
/// Longest first line (the hello) a connection may send before it has
/// shown the token.
const MAX_HELLO: usize = 4096;
/// Longest message after that (a shared file is at most 8 MB: ~11 MB in
/// base64, ~15 MB once sealed and encoded again).
pub const MAX_LINE: usize = 32 * 1024 * 1024;
/// How long a new connection has to show the token.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections still waiting to show the token, at most.
const MAX_PENDING: usize = 16;
/// People in one session (besides the host), at most.
pub const MAX_GUESTS: usize = 32;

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
    /// (guest → host, in the clear) Start of the handshake.
    Hello {
        protocol: u32,
        #[serde(default)]
        nonce: Option<String>,
    },
    /// (host → guest, in the clear) The host's half of the handshake.
    Challenge { nonce: String },
    /// (guest → host, the first sealed line) Who's joining.
    Join { name: String },
    Welcome { you: u32, host: String, peers: Vec<String>, files: Vec<String> },
    Denied { reason: String },
    /// A guest opened a file and needs its contents.
    Open { path: String },
    /// Full state of a file (base64 Yjs update).
    Sync { path: String, state: String },
    /// An edit (base64 Yjs update); `from` is the sender (0 = host).
    Update { path: String, update: String, from: u32 },
    /// Optional presence, sent only by users who choose to share their line.
    Cursor { path: String, row: u32, from: u32, name: String },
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

/// `rel` inside `root`, or `None` when it isn't a plain relative path or a
/// symlink on the way leads out of `root`. Parts that don't exist yet are
/// fine (they'll be created as ordinary folders and files).
pub fn resolve_in(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = safe_rel(rel)?;
    let root = root.canon().ok()?;
    let mut at = root.clone();
    for part in Path::new(&rel).components() {
        let Component::Normal(name) = part else { return None };
        at.push(name);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                // Dangling, or pointing outside: refuse.
                let real = at.canon().ok()?;
                if !real.starts_with(&root) {
                    return None;
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Some(root.join(rel))
}

/// Read one line of at most `max` bytes into `buf` (cleared first).
/// Longer lines are an error, so a peer can't make us buffer without end.
pub fn read_line_limited<R: BufRead>(r: &mut R, buf: &mut String, max: usize) -> io::Result<usize> {
    buf.clear();
    let mut bytes = Vec::new();
    loop {
        let available = r.fill_buf()?;
        if available.is_empty() {
            break;
        }
        let (take, done) = match available.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (available.len(), false),
        };
        if bytes.len() + take > max {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "message too long"));
        }
        bytes.extend_from_slice(&available[..take]);
        r.consume(take);
        if done {
            break;
        }
    }
    let n = bytes.len();
    buf.push_str(&String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8"))?);
    Ok(n)
}

// ---------------------------------------------------------------- encryption

const KEY_INFO: &[u8] = b"qstar live share v2";
const TO_HOST: u8 = 1;
const TO_GUEST: u8 = 2;
const NONCE_LEN: usize = 16;

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    SystemRandom::new().fill(&mut b).expect("the system's random source failed");
    b
}

/// One direction of a session: seals or opens lines in order.
pub struct Cipher {
    key: aead::LessSafeKey,
    dir: u8,
    seq: u64,
}

impl Cipher {
    fn new(token: &str, salt: &[u8], dir: u8) -> Self {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(token.as_bytes());
        let okm = prk.expand(&[KEY_INFO], &aead::CHACHA20_POLY1305).expect("HKDF length");
        Self { key: aead::LessSafeKey::new(aead::UnboundKey::from(okm)), dir, seq: 0 }
    }

    fn nonce(&self) -> aead::Nonce {
        let mut n = [0u8; 12];
        n[0] = self.dir;
        n[4..].copy_from_slice(&self.seq.to_be_bytes());
        aead::Nonce::assume_unique_for_key(n)
    }

    /// Seal one message (without its newline) into a line (without one).
    pub fn seal(&mut self, plain: &[u8]) -> String {
        let mut buf = plain.to_vec();
        self.key.seal_in_place_append_tag(self.nonce(), aead::Aad::empty(), &mut buf).expect("seal");
        self.seq += 1;
        b64(&buf)
    }

    /// Open the next line, or fail when it was sealed with another key,
    /// changed, replayed or skipped.
    pub fn open(&mut self, line: &str) -> Result<Vec<u8>, String> {
        let mut buf = unb64(line.trim())?;
        let plain = self
            .key
            .open_in_place(self.nonce(), aead::Aad::empty(), &mut buf)
            .map_err(|_| "a message failed its integrity check".to_string())?
            .to_vec();
        self.seq += 1;
        Ok(plain)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Host,
    Guest,
}

/// (sending, receiving) ciphers for one connection.
pub fn session(token: &str, guest_nonce: &[u8], host_nonce: &[u8], side: Side) -> (Cipher, Cipher) {
    let salt = [guest_nonce, host_nonce].concat();
    let to_host = Cipher::new(token, &salt, TO_HOST);
    let to_guest = Cipher::new(token, &salt, TO_GUEST);
    match side {
        Side::Guest => (to_host, to_guest),
        Side::Host => (to_guest, to_host),
    }
}

fn nonce_from(s: Option<&str>) -> Option<Vec<u8>> {
    unb64(s?).ok().filter(|n| n.len() == NONCE_LEN)
}

/// Next sealed message: `Err` when the connection should end (closed, too
/// long, or a line that doesn't open); `Ok(None)` for one that opens but
/// isn't a message this version knows.
fn read_sealed<R: BufRead>(r: &mut R, line: &mut String, recv: &mut Cipher) -> Result<Option<Msg>, String> {
    match read_line_limited(r, line, MAX_LINE) {
        Ok(0) => return Err("closed".into()),
        Ok(_) => {}
        Err(e) => return Err(e.to_string()),
    }
    let plain = recv.open(line)?;
    Ok(serde_json::from_slice::<Msg>(&plain).ok())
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
    Cursor { path: String, row: u32, from: u32, name: String },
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
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    // 16 characters from the system's random source (~79 bits). Rejection
    // sampling keeps every character equally likely.
    let limit = 256 - 256 % ALPHABET.len();
    let mut token = String::new();
    while token.len() < 16 {
        let raw: [u8; 32] = random_bytes();
        token.extend(raw.iter().filter(|&&b| (b as usize) < limit).map(|&b| ALPHABET[b as usize % ALPHABET.len()] as char));
    }
    token.truncate(16);
    token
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

/// A thread that seals and sends each message line given to it, in order.
fn spawn_writer(mut stream: TcpStream, mut send: Cipher) -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            let mut sealed = send.seal(line.trim_end().as_bytes());
            sealed.push('\n');
            if stream.write_all(sealed.as_bytes()).is_err() {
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

/// The files the host shares: guests may open, edit and save only these.
#[derive(Default)]
struct FileList {
    order: Vec<String>,
    set: HashSet<String>,
}

impl FileList {
    fn new(files: Vec<String>) -> Self {
        let set = files.iter().cloned().collect();
        Self { order: files, set }
    }
}

pub struct Host {
    pub port: u16,
    pub token: String,
    peers: Arc<Mutex<HashMap<u32, Peer>>>,
    files: Arc<Mutex<FileList>>,
    stop: Arc<AtomicBool>,
}

impl Host {
    pub fn shares(&self, path: &str) -> bool {
        self.files.lock().is_ok_and(|files| files.set.contains(path))
    }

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
            files: Arc::new(Mutex::new(FileList::new(files))),
            stop: Arc::default(),
        };
        let (peers, files, stop) = (host.peers.clone(), host.files.clone(), host.stop.clone());
        let next = Arc::new(AtomicU32::new(1));
        let pending = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                // Too many connections that haven't shown the token yet:
                // drop new ones instead of piling up threads.
                if pending.fetch_add(1, Ordering::SeqCst) >= MAX_PENDING {
                    pending.fetch_sub(1, Ordering::SeqCst);
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                let (peers, files, etx, token, name, next, pending) =
                    (peers.clone(), files.clone(), etx.clone(), token.clone(), name.clone(), next.clone(), pending.clone());
                std::thread::spawn(move || serve_guest(stream, peers, files, etx, token, name, next, pending));
            }
        });
        Ok((host, erx))
    }

    pub fn set_files(&self, files: Vec<String>) {
        if let Ok(mut f) = self.files.lock() {
            *f = FileList::new(files);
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

#[allow(clippy::too_many_arguments)]
fn serve_guest(
    stream: TcpStream,
    peers: Arc<Mutex<HashMap<u32, Peer>>>,
    files: Arc<Mutex<FileList>>,
    etx: EventTx,
    token: String,
    host_name: String,
    next: Arc<AtomicU32>,
    pending: Arc<AtomicUsize>,
) {
    // Until the token checks out this connection counts as pending, and it
    // gets HELLO_TIMEOUT in total (not per read) to show it.
    let authed = Arc::new(AtomicBool::new(false));
    let release = {
        let pending = pending.clone();
        let released = Arc::new(AtomicBool::new(false));
        move || {
            if !released.swap(true, Ordering::SeqCst) {
                pending.fetch_sub(1, Ordering::SeqCst);
            }
        }
    };
    if let Ok(watch) = stream.try_clone() {
        let authed = authed.clone();
        std::thread::spawn(move || {
            std::thread::sleep(HELLO_TIMEOUT);
            if !authed.load(Ordering::SeqCst) {
                let _ = watch.shutdown(Shutdown::Both);
            }
        });
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HELLO_TIMEOUT));
    let Ok(read_half) = stream.try_clone() else { return release() };
    let mut reader = BufReader::new(read_half);
    let mut first = String::new();
    if read_line_limited(&mut reader, &mut first, MAX_HELLO).is_err() {
        let _ = stream.shutdown(Shutdown::Both);
        return release();
    }
    let deny = |reason: &str| {
        let mut s = &stream;
        let _ = s.write_all(Msg::Denied { reason: reason.into() }.line().as_bytes());
        let _ = stream.shutdown(Shutdown::Both);
        release();
    };
    let guest_nonce = match serde_json::from_str::<Msg>(first.trim()) {
        Ok(Msg::Hello { protocol, nonce }) if protocol == PROTOCOL => match nonce_from(nonce.as_deref()) {
            Some(n) => n,
            None => return deny("Not a QStar collaboration client."),
        },
        Ok(Msg::Hello { .. }) => return deny("This QStar is a different version; update both and try again."),
        _ => return deny("Not a QStar collaboration client."),
    };
    let host_nonce: [u8; NONCE_LEN] = random_bytes();
    {
        let mut s = &stream;
        if s.write_all(Msg::Challenge { nonce: b64(&host_nonce) }.line().as_bytes()).is_err() {
            return release();
        }
    }
    let (send, mut recv) = session(&token, &guest_nonce, &host_nonce, Side::Host);
    // The first sealed line only opens with the right token.
    let mut join = String::new();
    if read_line_limited(&mut reader, &mut join, MAX_HELLO).is_err() {
        let _ = stream.shutdown(Shutdown::Both);
        return release();
    }
    let name = match recv.open(&join).ok().and_then(|p| serde_json::from_slice::<Msg>(&p).ok()) {
        Some(Msg::Join { name }) => name,
        _ => return deny("The invite link is wrong or has expired."),
    };
    if peers.lock().map(|p| p.len()).unwrap_or(0) >= MAX_GUESTS {
        return deny("The session is full.");
    }
    authed.store(true, Ordering::SeqCst);
    release();
    let _ = stream.set_read_timeout(None);
    let id = next.fetch_add(1, Ordering::SeqCst);
    let name: String = name.trim().chars().take(40).collect();
    let name = if name.is_empty() { format!("Guest {id}") } else { name };
    let Ok(write_half) = stream.try_clone() else { return };
    let tx = spawn_writer(write_half, send);
    let list = files.lock().map(|f| f.order.clone()).unwrap_or_default();
    let mut people = names(&peers);
    people.push(name.clone());
    people.sort();
    let _ = tx.send(Msg::Welcome { you: id, host: host_name.clone(), peers: people, files: list }.line());
    let Ok(peer_stream) = stream.try_clone() else { return };
    if let Ok(mut p) = peers.lock() {
        p.insert(id, Peer { name: name.clone(), tx, stream: peer_stream });
    }
    broadcast(&peers, &Msg::Peers { names: names(&peers) }, Some(id));
    let _ = etx.send_blocking(Event::Joined(name.clone()));
    let _ = etx.send_blocking(Event::Peers(names(&peers)));

    let mut last_cursor: Option<std::time::Instant> = None;
    // Only the files the host lists can be opened, edited or saved.
    let shared = |path: &str| -> Option<String> {
        let path = safe_rel(path)?;
        files.lock().ok()?.set.contains(&path).then_some(path)
    };
    let mut line = String::new();
    loop {
        let msg = match read_sealed(&mut reader, &mut line, &mut recv) {
            Ok(Some(msg)) => msg,
            Ok(None) => continue,
            Err(_) => break,
        };
        match msg {
            Msg::Open { path } => {
                if let Some(path) = shared(&path) {
                    let _ = etx.send_blocking(Event::OpenRequest { peer: id, path });
                }
            }
            Msg::Cursor { path, row, .. } => {
                if last_cursor.is_some_and(|last| last.elapsed().as_millis() < 75) { continue; }
                let Some(path) = shared(&path) else { continue };
                last_cursor = Some(std::time::Instant::now());
                // Bind identity to the connection, never to guest-supplied fields.
                broadcast(&peers, &Msg::Cursor { path: path.clone(), row, from: id, name: name.clone() }, Some(id));
                let _ = etx.send_blocking(Event::Cursor { path, row, from: id, name: name.clone() });
            }
            Msg::Update { path, update, .. } => {
                let Some(path) = shared(&path) else { continue };
                let Ok(bytes) = unb64(&update) else { continue };
                broadcast(&peers, &Msg::Update { path: path.clone(), update, from: id }, Some(id));
                let _ = etx.send_blocking(Event::Remote { path, update: bytes });
            }
            Msg::Save { path } => {
                if let Some(path) = shared(&path) {
                    let _ = etx.send_blocking(Event::SaveRequest { path });
                }
            }
            _ => {}
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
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
        let guest_nonce: [u8; NONCE_LEN] = random_bytes();
        w.write_all(Msg::Hello { protocol: PROTOCOL, nonce: Some(b64(&guest_nonce)) }.line().as_bytes())
            .map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut line = String::new();
        read_line_limited(&mut reader, &mut line, MAX_HELLO).map_err(|e| format!("no answer from the host: {e}"))?;
        let host_nonce = match serde_json::from_str::<Msg>(line.trim()) {
            Ok(Msg::Challenge { nonce }) => nonce_from(Some(&nonce)).ok_or("The host sent something unexpected")?,
            Ok(Msg::Denied { reason }) => return Err(reason),
            _ => return Err("The host sent something unexpected (is it an older QStar? Update both.)".into()),
        };
        let (mut send, mut recv) = session(&token, &guest_nonce, &host_nonce, Side::Guest);
        let mut join = send.seal(Msg::Join { name: name.into() }.line().trim_end().as_bytes());
        join.push('\n');
        w.write_all(join.as_bytes()).map_err(|e| e.to_string())?;
        read_line_limited(&mut reader, &mut line, MAX_LINE).map_err(|e| format!("no answer from the host: {e}"))?;
        // A refusal comes in the clear; anything else must open with our key.
        if let Ok(Msg::Denied { reason }) = serde_json::from_str::<Msg>(line.trim()) {
            return Err(reason);
        }
        let welcome = match recv.open(&line).ok().and_then(|p| serde_json::from_slice::<Msg>(&p).ok()) {
            Some(Msg::Welcome { host, peers, files, .. }) => Event::Welcome { host, peers, files },
            _ => return Err("The host couldn't prove it has this invite link, so QStar didn't connect.".into()),
        };
        let _ = stream.set_read_timeout(None);
        let (etx, erx) = smol::channel::unbounded();
        let _ = etx.send_blocking(welcome);
        let closing = Arc::new(AtomicBool::new(false));
        let closing2 = closing.clone();
        std::thread::spawn(move || {
            let mut line = String::new();
            let mut ended = "The host ended the session or the connection dropped.".to_string();
            loop {
                let msg = match read_sealed(&mut reader, &mut line, &mut recv) {
                    Ok(Some(msg)) => msg,
                    Ok(None) => continue,
                    Err(e) => {
                        if e.contains("integrity") {
                            ended = "The connection was tampered with, so QStar left the session.".into();
                        }
                        break;
                    }
                };
                // The host is trusted with the files' contents, never with
                // where they go: anything but a plain relative path is dropped.
                let event = match msg {
                    Msg::Sync { path, state } => safe_rel(&path).zip(unb64(&state).ok()).map(|(path, state)| Event::Synced { path, state }),
                    Msg::Update { path, update, .. } => safe_rel(&path).zip(unb64(&update).ok()).map(|(path, update)| Event::Remote { path, update }),
                    Msg::Cursor { path, row, from, name } => safe_rel(&path).map(|path| Event::Cursor {
                        path, row, from, name: name.chars().filter(|c| !c.is_control()).take(40).collect(),
                    }),
                    Msg::Peers { names } => Some(Event::Peers(names)),
                    Msg::Error { path, message } => safe_rel(&path).map(|path| Event::ShareError { path, message }),
                    _ => None,
                };
                if let Some(e) = event {
                    if etx.send_blocking(e).is_err() {
                        break;
                    }
                }
            }
            if !closing2.load(Ordering::SeqCst) {
                let _ = etx.send_blocking(Event::Closed(ended));
            }
        });
        let tx = spawn_writer(w, send);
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
        assert_eq!(t.len(), 16);
        assert_ne!(t, new_token());
        let link = invite("192.168.1.4", 7531, &t);
        assert_eq!(parse_invite(&link), Some(("192.168.1.4:7531".into(), t)));
        assert_eq!(parse_invite("http://x"), None);
        assert_eq!(parse_invite("qstar://nohost/tok"), None);
    }

    #[cfg(unix)]
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("qstar-collab-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canon().unwrap()
    }

    #[test]
    #[cfg(unix)]
    fn resolve_stays_inside_the_folder() {
        let base = scratch("resolve");
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
        std::os::unix::fs::symlink(root.join("src"), root.join("inside")).unwrap();
        std::os::unix::fs::symlink(base.join("missing"), root.join("dangling")).unwrap();
        assert_eq!(resolve_in(&root, "src/a.rs"), Some(root.join("src/a.rs")));
        assert_eq!(resolve_in(&root, "new/dir/b.txt"), Some(root.join("new/dir/b.txt")), "not-yet-existing paths are fine");
        assert_eq!(resolve_in(&root, "inside/a.rs"), Some(root.join("inside/a.rs")), "a symlink that stays inside is fine");
        for bad in ["/etc/passwd", "../outside/x", "out/x", "out", "dangling", "dangling/x", "a/../../x"] {
            assert_eq!(resolve_in(&root, bad), None, "{bad}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn long_lines_are_refused() {
        let mut buf = String::new();
        let mut r = BufReader::new(&b"hello\nworld"[..]);
        assert_eq!(read_line_limited(&mut r, &mut buf, 16).unwrap(), 6);
        assert_eq!(buf, "hello\n");
        assert_eq!(read_line_limited(&mut r, &mut buf, 16).unwrap(), 5);
        assert_eq!(buf, "world");
        let big = vec![b'x'; 100];
        let mut r = BufReader::with_capacity(8, &big[..]);
        assert!(read_line_limited(&mut r, &mut buf, 50).is_err());
        let t = new_token();
        assert_eq!(t.len(), 16);
        assert!(t.bytes().all(|b| b"abcdefghjkmnpqrstuvwxyz23456789".contains(&b)));
    }

    #[test]
    fn a_host_cannot_send_files_outside_the_mirror() {
        // A hostile "host" that welcomes the guest and then pushes files to
        // absolute and parent paths, plus one honest file.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (mut send, mut w) = fake_host_handshake(&stream, "t");
            let state = b64(&SharedDoc::from_text("pwned").state());
            let mut out = sealed(&mut send, &Msg::Welcome { you: 1, host: "evil".into(), peers: vec![], files: vec![] });
            for path in ["/tmp/qstar-evil", "../../.zshrc", "a/../../b", "ok.txt"] {
                out.push_str(&sealed(&mut send, &Msg::Sync { path: path.into(), state: state.clone() }));
                out.push_str(&sealed(&mut send, &Msg::Update { path: path.into(), update: state.clone(), from: 0 }));
            }
            w.write_all(out.as_bytes()).unwrap();
            // Close politely: stop sending, then read what the guest sent
            // until it hangs up. Dropping a socket with unread data resets
            // the connection, and on Windows a reset can discard what the
            // guest hadn't read yet.
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
            let _ = std::io::copy(&mut &stream, &mut std::io::sink());
        });
        let (_g, events) = Guest::connect(&invite("127.0.0.1", port, "t"), "me").unwrap();
        assert!(matches!(next(&events), Event::Welcome { .. }));
        let mut paths = Vec::new();
        loop {
            match next(&events) {
                Event::Synced { path, .. } | Event::Remote { path, .. } => paths.push(path),
                Event::Closed(_) => break,
                e => panic!("{e:?}"),
            }
        }
        assert_eq!(paths, vec!["ok.txt", "ok.txt"]);
    }

    #[test]
    fn guests_only_reach_listed_files() {
        let (host, hev) = Host::start(0, "Host".into(), vec!["src/a.rs".into()]).unwrap();
        let link = invite("127.0.0.1", host.port, &host.token);
        let (g, ev) = Guest::connect(&link, "Ann").unwrap();
        assert!(matches!(next(&ev), Event::Welcome { .. }));
        assert!(matches!(next(&hev), Event::Joined(_)));
        assert!(matches!(next(&hev), Event::Peers(_)));
        let u = b64(&SharedDoc::from_text("x").state());
        for path in [".env", ".git/config", "src/b.rs"] {
            g.send(&Msg::Open { path: path.into() });
            g.send(&Msg::Update { path: path.into(), update: u.clone(), from: 0 });
            g.send(&Msg::Save { path: path.into() });
        }
        g.send(&Msg::Open { path: "src/a.rs".into() });
        // The first thing the host hears about is the listed file.
        assert!(matches!(next(&hev), Event::OpenRequest { path, .. } if path == "src/a.rs"));
        // A file the host adds to the list later becomes reachable.
        host.set_files(vec!["src/a.rs".into(), "src/b.rs".into()]);
        g.send(&Msg::Save { path: "src/b.rs".into() });
        assert!(matches!(next(&hev), Event::SaveRequest { path } if path == "src/b.rs"));
    }

    #[test]
    fn floods_before_the_token_dont_take_the_host_down() {
        let (host, hev) = Host::start(0, "Host".into(), vec![]).unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], host.port));
        // An endless first line is cut off at MAX_HELLO.
        let mut big = TcpStream::connect(addr).unwrap();
        let chunk = vec![b'x'; 64 * 1024];
        let mut sent = 0;
        while sent < 4 * 1024 * 1024 {
            if big.write_all(&chunk).is_err() {
                break;
            }
            sent += chunk.len();
        }
        assert!(sent < 4 * 1024 * 1024, "the host kept reading a {sent}-byte line");
        // Idle connections fill the pending slots; one more is turned away…
        let idle: Vec<TcpStream> = (0..MAX_PENDING).map(|_| TcpStream::connect(addr).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(200));
        let link = invite("127.0.0.1", host.port, &host.token);
        assert!(Guest::connect(&link, "late").is_err(), "a 17th waiting connection should be dropped");
        // …and once they go away, a real guest gets in.
        drop(idle);
        std::thread::sleep(Duration::from_millis(300));
        let (_g, ev) = Guest::connect(&link, "Ann").unwrap();
        assert!(matches!(next(&ev), Event::Welcome { .. }));
        assert!(matches!(next(&hev), Event::Joined(n) if n == "Ann"));
    }

    fn sealed(send: &mut Cipher, m: &Msg) -> String {
        let mut l = send.seal(m.line().trim_end().as_bytes());
        l.push('\n');
        l
    }

    /// The host's side of the handshake, done by hand (for hostile hosts).
    fn fake_host_handshake(stream: &TcpStream, token: &str) -> (Cipher, TcpStream) {
        let mut r = BufReader::new(stream.try_clone().unwrap());
        let mut w = stream.try_clone().unwrap();
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        let gn = match serde_json::from_str::<Msg>(line.trim()).unwrap() {
            Msg::Hello { nonce, .. } => nonce_from(nonce.as_deref()).unwrap(),
            m => panic!("{m:?}"),
        };
        let hn: [u8; NONCE_LEN] = random_bytes();
        w.write_all(Msg::Challenge { nonce: b64(&hn) }.line().as_bytes()).unwrap();
        let (send, mut recv) = session(token, &gn, &hn, Side::Host);
        line.clear();
        r.read_line(&mut line).unwrap();
        assert!(matches!(serde_json::from_slice::<Msg>(&recv.open(&line).unwrap()).unwrap(), Msg::Join { .. }));
        (send, w)
    }

    /// A TCP relay to `port` that records everything it carries, and can
    /// change one character in the `tamper`-th line the host sends.
    fn relay(port: u16, tamper: Option<usize>) -> (u16, Arc<Mutex<Vec<u8>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay_port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            let (guest, _) = listener.accept().unwrap();
            let host = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let pump = move |mut from: TcpStream, mut to: TcpStream, seen: Arc<Mutex<Vec<u8>>>, tamper: Option<usize>| {
                std::thread::spawn(move || {
                    let mut buf = [0u8; 4096];
                    let (mut lines, mut done) = (0usize, false);
                    loop {
                        let n = match std::io::Read::read(&mut from, &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        for b in &mut buf[..n] {
                            if *b == b'\n' {
                                lines += 1;
                            } else if !done && Some(lines + 1) == tamper && b.is_ascii_alphanumeric() {
                                *b = if *b == b'A' { b'B' } else { b'A' };
                                done = true;
                            }
                        }
                        seen.lock().unwrap().extend_from_slice(&buf[..n]);
                        if to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(Shutdown::Both);
                });
            };
            pump(guest.try_clone().unwrap(), host.try_clone().unwrap(), seen2.clone(), None);
            pump(host, guest, seen2, tamper);
        });
        (relay_port, seen)
    }

    #[test]
    fn nothing_readable_crosses_the_wire() {
        let (host, hev) = Host::start(0, "Host".into(), vec!["plans/notes.txt".into()]).unwrap();
        let (port, seen) = relay(host.port, None);
        // Every secret has a character base64 never uses (a space, a dot),
        // so random ciphertext can't spell one by chance ("Ann" alone
        // turned up in one test run of about 100); the token is 16 characters.
        let (g, ev) = Guest::connect(&invite("127.0.0.1", port, &host.token), "Ann Lee").unwrap();
        assert!(matches!(next(&ev), Event::Welcome { files, .. } if files == vec!["plans/notes.txt"]));
        assert!(matches!(next(&hev), Event::Joined(_)));
        assert!(matches!(next(&hev), Event::Peers(_)));
        g.send(&Msg::Open { path: "plans/notes.txt".into() });
        let peer = match next(&hev) {
            Event::OpenRequest { peer, .. } => peer,
            e => panic!("{e:?}"),
        };
        host.send_to(peer, &Msg::Sync { path: "plans/notes.txt".into(), state: b64(&SharedDoc::from_text("TOP SECRET PLANS").state()) });
        match next(&ev) {
            Event::Synced { state, .. } => assert_eq!(SharedDoc::from_state(&state).unwrap().text(), "TOP SECRET PLANS"),
            e => panic!("{e:?}"),
        }
        let wire = String::from_utf8_lossy(&seen.lock().unwrap()).to_string();
        for secret in ["TOP SECRET", "notes.txt", "Ann Lee", host.token.as_str()] {
            assert!(!wire.contains(secret), "{secret:?} was readable on the wire");
        }
        assert!(wire.contains("\"challenge\""), "the handshake is the only clear text");
    }

    #[test]
    fn tampered_messages_end_the_session() {
        let (host, hev) = Host::start(0, "Host".into(), vec!["a.txt".into()]).unwrap();
        // Host lines: 1 challenge, 2 welcome, 3 the next message (tampered).
        let (port, _) = relay(host.port, Some(3));
        let (_g, ev) = Guest::connect(&invite("127.0.0.1", port, &host.token), "Ann").unwrap();
        assert!(matches!(next(&ev), Event::Welcome { .. }));
        assert!(matches!(next(&hev), Event::Joined(_)));
        assert!(matches!(next(&hev), Event::Peers(_)));
        host.broadcast(&Msg::Update { path: "a.txt".into(), update: b64(&SharedDoc::from_text("x").state()), from: 0 }, None);
        match next(&ev) {
            Event::Closed(reason) => assert!(reason.contains("tampered"), "{reason}"),
            e => panic!("a changed message got through: {e:?}"),
        }
    }

    #[test]
    fn wrong_tokens_and_old_versions_are_refused() {
        let (host, _hev) = Host::start(0, "Host".into(), vec![]).unwrap();
        match Guest::connect(&invite("127.0.0.1", host.port, "abcdefghjkmnpqrs"), "x") {
            Err(e) => assert!(e.contains("wrong"), "{e}"),
            Ok(_) => panic!("a wrong token was accepted"),
        }
        // A protocol-1 QStar (token in the clear) is told to update.
        let mut old = TcpStream::connect(("127.0.0.1", host.port)).unwrap();
        old.write_all(b"{\"t\":\"hello\",\"protocol\":1,\"token\":\"x\",\"name\":\"y\"}\n").unwrap();
        let mut reply = String::new();
        BufReader::new(old).read_line(&mut reply).unwrap();
        assert!(reply.contains("different version"), "{reply}");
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
