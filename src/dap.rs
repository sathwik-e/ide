//! A Debug Adapter Protocol client (https://microsoft.github.io/debug-adapter-protocol/).
//!
//! The adapter runs as a child process speaking DAP on stdio (debugpy,
//! lldb-dap) or as a server we connect to over TCP (js-debug). Messages are
//! `Content-Length`-framed JSON. Requests return a channel that receives the
//! response; events and the adapter's own requests arrive on one channel per
//! debugger, tagged with the connection they came from.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
};

use serde_json::{Value, json};

/// Something the adapter sent that isn't a response.
#[derive(Debug, Clone)]
pub enum Incoming {
    Event { event: String, body: Value },
    /// A reverse request (`runInTerminal`, `startDebugging`).
    Request { seq: i64, command: String, arguments: Value },
    /// The connection closed.
    Closed,
}

pub type Reply = Result<Value, String>;

type Pending = Arc<Mutex<HashMap<i64, smol::channel::Sender<Reply>>>>;

pub struct Client {
    /// Which connection this is, for routing `Incoming` messages.
    pub id: u64,
    writer: Mutex<Box<dyn Write + Send>>,
    seq: AtomicI64,
    pending: Pending,
    child: Mutex<Option<Child>>,
    closed: Arc<AtomicBool>,
}

/// Encode one message with its header.
pub fn frame(message: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(message).unwrap_or_default();
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend(body);
    out
}

/// Largest message a debug adapter may send.
const MAX_MESSAGE: usize = 128 * 1024 * 1024;

/// Read one framed message, or `None` at the end of the stream.
pub fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut length: Option<usize> = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.trim().eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().ok();
            }
        }
        let Some(length) = length else { continue };
        // A length no real message has: end the stream rather than allocate it.
        if length > MAX_MESSAGE {
            log::warn!("dap: adapter sent a {length}-byte message; disconnecting");
            return None;
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).ok()?;
        match serde_json::from_slice(&body) {
            Ok(value) => return Some(value),
            Err(err) => log::warn!("dap: bad message: {err}"),
        }
    }
}

impl Client {
    fn new(id: u64, writer: Box<dyn Write + Send>, child: Option<Child>) -> Self {
        Self {
            id,
            writer: Mutex::new(writer),
            seq: AtomicI64::new(1),
            pending: Arc::default(),
            child: Mutex::new(child),
            closed: Arc::default(),
        }
    }

    /// Start an adapter that speaks DAP on its stdin/stdout.
    pub fn spawn(
        id: u64,
        program: &Path,
        args: &[String],
        cwd: Option<&Path>,
        events: smol::channel::Sender<(u64, Incoming)>,
        log: smol::channel::Sender<String>,
    ) -> anyhow::Result<Arc<Self>> {
        let mut cmd = crate::util::cmd(program);
        cmd.args(args)
            .env("PATH", crate::util::login_path())
            .envs(crate::kits::env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
        let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("couldn't start {}: {e}", program.display()))?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("no stdout"))?;
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    log::debug!("dap stderr: {line}");
                    let _ = log.try_send(line);
                }
            });
        }
        let client = Arc::new(Self::new(id, Box::new(stdin), Some(child)));
        client.start_reader(Box::new(stdout), events);
        Ok(client)
    }

    /// Connect to an adapter server, retrying while it starts up.
    pub fn connect(
        id: u64,
        port: u16,
        events: smol::channel::Sender<(u64, Incoming)>,
    ) -> anyhow::Result<Arc<Self>> {
        let started = std::time::Instant::now();
        let stream = loop {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(s) => break s,
                Err(err) if started.elapsed() < std::time::Duration::from_secs(10) => {
                    log::debug!("dap: waiting for port {port}: {err}");
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(err) => anyhow::bail!("couldn't connect to the debug adapter on port {port}: {err}"),
            }
        };
        let _ = stream.set_nodelay(true);
        let reader = stream.try_clone()?;
        let client = Arc::new(Self::new(id, Box::new(stream), None));
        client.start_reader(Box::new(reader), events);
        Ok(client)
    }

    fn start_reader(self: &Arc<Self>, stream: Box<dyn Read + Send>, events: smol::channel::Sender<(u64, Incoming)>) {
        let pending = self.pending.clone();
        let closed = self.closed.clone();
        let id = self.id;
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            while let Some(message) = read_message(&mut reader) {
                match message["type"].as_str() {
                    Some("response") => {
                        let Some(seq) = message["request_seq"].as_i64() else { continue };
                        let tx = pending.lock().ok().and_then(|mut p| p.remove(&seq));
                        if let Some(tx) = tx {
                            let reply = if message["success"].as_bool() == Some(true) {
                                Ok(message.get("body").cloned().unwrap_or(Value::Null))
                            } else {
                                Err(error_text(&message))
                            };
                            let _ = tx.try_send(reply);
                        }
                    }
                    Some("event") => {
                        let event = message["event"].as_str().unwrap_or_default().to_string();
                        let body = message.get("body").cloned().unwrap_or(Value::Null);
                        let _ = events.send_blocking((id, Incoming::Event { event, body }));
                    }
                    Some("request") => {
                        let _ = events.send_blocking((
                            id,
                            Incoming::Request {
                                seq: message["seq"].as_i64().unwrap_or(0),
                                command: message["command"].as_str().unwrap_or_default().to_string(),
                                arguments: message.get("arguments").cloned().unwrap_or(Value::Null),
                            },
                        ));
                    }
                    _ => {}
                }
            }
            closed.store(true, Ordering::SeqCst);
            if let Ok(mut p) = pending.lock() {
                for (_, tx) in p.drain() {
                    let _ = tx.try_send(Err("the debug adapter stopped".into()));
                }
            }
            let _ = events.send_blocking((id, Incoming::Closed));
        });
    }

    fn send(&self, message: &Value) -> bool {
        let bytes = frame(message);
        match self.writer.lock() {
            Ok(mut w) => w.write_all(&bytes).and_then(|_| w.flush()).is_ok(),
            Err(_) => false,
        }
    }

    /// Send a request; the channel receives its response.
    pub fn request(&self, command: &str, arguments: Value) -> smol::channel::Receiver<Reply> {
        let (tx, rx) = smol::channel::bounded(1);
        if self.closed.load(Ordering::SeqCst) {
            let _ = tx.try_send(Err("the debug adapter stopped".into()));
            return rx;
        }
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut p) = self.pending.lock() {
            p.insert(seq, tx.clone());
        }
        log::debug!("dap → {command}");
        let message = json!({ "seq": seq, "type": "request", "command": command, "arguments": arguments });
        if !self.send(&message) {
            if let Ok(mut p) = self.pending.lock() {
                p.remove(&seq);
            }
            let _ = tx.try_send(Err("couldn't write to the debug adapter".into()));
        }
        rx
    }

    /// Answer a reverse request.
    pub fn respond(&self, request_seq: i64, command: &str, success: bool, body: Value) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        self.send(&json!({
            "seq": seq,
            "type": "response",
            "request_seq": request_seq,
            "success": success,
            "command": command,
            "body": body,
        }));
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Stop the adapter process (if we started it).
    pub fn kill(&self) {
        if let Ok(mut child) = self.child.lock()
            && let Some(mut c) = child.take()
        {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.kill();
    }
}

fn error_text(message: &Value) -> String {
    // A structured error carries a format string with {variables}.
    if let Some(format) = message["body"]["error"]["format"].as_str() {
        let mut text = format.to_string();
        if let Some(vars) = message["body"]["error"]["variables"].as_object() {
            for (k, v) in vars {
                text = text.replace(&format!("{{{k}}}"), v.as_str().unwrap_or_default());
            }
        }
        return text;
    }
    message["message"].as_str().unwrap_or("request failed").to_string()
}

/// A free TCP port on localhost.
pub fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok().map(|a| a.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn refuses_absurd_message_lengths() {
        // A claimed 100 GB body ends the stream instead of being allocated.
        let mut huge = std::io::Cursor::new(b"Content-Length: 100000000000\r\n\r\n{}".to_vec());
        assert!(read_message(&mut huge).is_none());
        let mut fine = std::io::Cursor::new(frame(&json!({"seq": 1})));
        assert_eq!(read_message(&mut fine), Some(json!({"seq": 1})));
    }

    #[core::prelude::v1::test]
    fn frames_round_trip() {
        let a = json!({"seq": 1, "type": "event", "event": "output", "body": {"output": "héllo\n"}});
        let b = json!({"seq": 2, "type": "response", "request_seq": 7, "success": true});
        let mut bytes = frame(&a);
        bytes.extend(b"X-Other: 1\r\n");
        bytes.extend(frame(&b));
        let mut reader = BufReader::new(&bytes[..]);
        assert_eq!(read_message(&mut reader), Some(a));
        assert_eq!(read_message(&mut reader), Some(b));
        assert_eq!(read_message(&mut reader), None);
    }

    #[core::prelude::v1::test]
    fn error_messages_fill_in_variables() {
        let m = json!({"success": false, "message": "x", "body": {"error": {"format": "No file {path}", "variables": {"path": "a.py"}}}});
        assert_eq!(error_text(&m), "No file a.py");
        assert_eq!(error_text(&json!({"message": "nope"})), "nope");
    }

    /// A fake adapter: answers `initialize`, sends an event and a reverse
    /// request, then exits when told to disconnect.
    #[core::prelude::v1::test]
    #[cfg(unix)]
    fn talks_to_an_adapter_process() {
        let script = r#"
import sys, json
def read():
    n = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line: sys.exit(0)
        line = line.strip()
        if not line: break
        k, v = line.split(b":", 1)
        if k.lower() == b"content-length": n = int(v)
    return json.loads(sys.stdin.buffer.read(n))
def send(m):
    b = json.dumps(m).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(b) + b)
    sys.stdout.buffer.flush()
while True:
    m = read()
    if m["type"] != "request": continue
    if m["command"] == "initialize":
        send({"seq": 1, "type": "response", "request_seq": m["seq"], "success": True, "command": "initialize", "body": {"supportsConfigurationDoneRequest": True}})
        send({"seq": 2, "type": "event", "event": "initialized"})
        send({"seq": 3, "type": "request", "command": "runInTerminal", "arguments": {"args": ["x"]}})
    elif m["command"] == "bad":
        send({"seq": 4, "type": "response", "request_seq": m["seq"], "success": False, "command": "bad", "message": "unsupported"})
    elif m["command"] == "disconnect":
        send({"seq": 5, "type": "response", "request_seq": m["seq"], "success": True, "command": "disconnect"})
        sys.exit(0)
"#;
        let (tx, rx) = smol::channel::unbounded();
        let (log_tx, _log_rx) = smol::channel::unbounded();
        let client = Client::spawn(9, Path::new("/usr/bin/python3"), &["-c".into(), script.into()], None, tx, log_tx).unwrap();
        let caps = smol::block_on(client.request("initialize", json!({"adapterID": "x"})).recv()).unwrap().unwrap();
        assert_eq!(caps["supportsConfigurationDoneRequest"], true);
        let (id, first) = smol::block_on(rx.recv()).unwrap();
        assert_eq!(id, 9);
        assert!(matches!(first, Incoming::Event { ref event, .. } if event == "initialized"));
        let (_, second) = smol::block_on(rx.recv()).unwrap();
        assert!(matches!(second, Incoming::Request { ref command, .. } if command == "runInTerminal"));
        let err = smol::block_on(client.request("bad", Value::Null).recv()).unwrap();
        assert_eq!(err, Err("unsupported".into()));
        assert!(smol::block_on(client.request("disconnect", json!({})).recv()).unwrap().is_ok());
        let (_, last) = smol::block_on(rx.recv()).unwrap();
        assert!(matches!(last, Incoming::Closed));
        assert!(client.is_closed());
        let after = smol::block_on(client.request("threads", Value::Null).recv()).unwrap();
        assert!(after.is_err());
    }
}
