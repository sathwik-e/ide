//! One QStar at a time on Windows and Linux. They start a new QStar for
//! every double-clicked file, "Open with" and `qstar` command, with the
//! paths as arguments. The new copy hands them to the QStar already running
//! (over a local connection only this user can use) and exits; with none
//! running, it opens them itself. (macOS does this on its own, through
//! Apple Events.)

use std::{
    io::{BufRead as _, BufReader, Write as _},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::opener::{Incoming, Item, Request};

/// What the arguments ask for: `-n` / `--new-window`, then paths (relative
/// ones from `cwd`), each optionally `:line:col`. Other `--` options (the
/// self-tests) are not paths.
pub fn items_from_args(args: &[String], cwd: &Path) -> Vec<Item> {
    let mut items = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-n" | "--new-window" => items.push(Item::NewWindow),
            a if a.starts_with("--") || a.is_empty() => {}
            a => {
                let request = Request::parse(a);
                if let Some(line) = request.line {
                    items.push(Item::Goto(line.max(1), request.col.unwrap_or(1).max(1)));
                }
                let path = if request.path.is_absolute() { request.path } else { cwd.join(request.path) };
                items.push(Item::Path(path));
            }
        }
    }
    items
}

fn encode(items: &[Item]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            Item::NewWindow => out.push_str("n\n"),
            Item::Goto(line, col) => out.push_str(&format!("g {line} {col}\n")),
            Item::Path(p) => out.push_str(&format!("p {}\n", p.to_string_lossy())),
        }
    }
    out
}

fn decode(line: &str) -> Option<Item> {
    match line.split_once(' ').unwrap_or((line, "")) {
        ("n", _) => Some(Item::NewWindow),
        ("g", rest) => {
            let (l, c) = rest.split_once(' ')?;
            Some(Item::Goto(l.parse().ok()?, c.parse().ok()?))
        }
        ("p", path) if !path.is_empty() => Some(Item::Path(PathBuf::from(path))),
        _ => None,
    }
}

/// Where the running copy says how to reach it: `<port> <secret>`.
fn address_file(dir: &Path) -> PathBuf {
    dir.join("instance")
}

/// Hand `items` to the QStar already running. True when it took them (this
/// copy should exit); false when none is running.
pub fn forward(dir: &Path, items: &[Item]) -> bool {
    let Ok(text) = std::fs::read_to_string(address_file(dir)) else { return false };
    let mut parts = text.split_whitespace();
    let (Some(port), Some(secret)) = (parts.next().and_then(|p| p.parse::<u16>().ok()), parts.next()) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(800)) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    allow_focus_steal();
    let message = format!("{secret}\n{}end\n", encode(items));
    if stream.write_all(message.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

/// Let the running copy bring its window to the front (Windows only lets
/// the program the user just started do that, unless it passes it on).
fn allow_focus_steal() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn AllowSetForegroundWindow(process_id: u32) -> i32;
        }
        const ASFW_ANY: u32 = u32::MAX;
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
}

fn secret() -> String {
    use ring::rand::{SecureRandom as _, SystemRandom};
    let mut bytes = [0u8; 16];
    if SystemRandom::new().fill(&mut bytes).is_err() {
        // No randomness: refuse every connection rather than use a guessable secret.
        return String::new();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Accept paths from later copies: each delivery is queued in `incoming`,
/// then `wake` is called. Runs on its own thread for the life of the app.
pub fn listen(dir: &Path, incoming: Incoming, wake: impl Fn() + Send + 'static) -> std::io::Result<()> {
    let secret = secret();
    if secret.is_empty() {
        return Err(std::io::Error::other("could not initialise the instance secret"));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    std::fs::create_dir_all(dir)?;
    // Readable only by this user: the secret is what lets a program hand
    // QStar files to open.
    crate::settings::write_private(&address_file(dir), format!("{} {secret}\n", addr.port()).as_bytes())?;
    std::thread::Builder::new().name("instance-listener".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let Ok(mut writer) = stream.try_clone() else { continue };
            let mut lines = BufReader::new(stream).lines();
            if lines.next().and_then(Result::ok).as_deref() != Some(secret.as_str()) {
                continue;
            }
            let mut items = Vec::new();
            let mut complete = false;
            for line in lines.by_ref().take(10_000) {
                let Ok(line) = line else { break };
                if line == "end" {
                    complete = true;
                    break;
                }
                items.extend(decode(&line));
            }
            if !complete {
                continue;
            }
            if let Ok(mut queue) = incoming.0.lock() {
                queue.extend(items);
            }
            let _ = writer.write_all(b"ok\n");
            wake();
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_become_items() {
        let cwd = std::env::temp_dir().join(format!("qstar-args-{}", std::process::id()));
        std::fs::create_dir_all(&cwd).unwrap();
        let args: Vec<String> = ["--selftest", "-n", "notes.md:12:5", "src", "", "--new-window"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            items_from_args(&args, &cwd),
            vec![
                Item::NewWindow,
                Item::Goto(12, 5),
                Item::Path(cwd.join("notes.md")),
                Item::Path(cwd.join("src")),
                Item::NewWindow,
            ]
        );
        let abs = cwd.join("a b.txt");
        assert_eq!(items_from_args(&[abs.to_string_lossy().to_string()], Path::new("/elsewhere")), vec![Item::Path(abs)]);
        let _ = std::fs::remove_dir_all(cwd);
    }

    #[test]
    fn handoff_round_trips_paths_and_positions_without_a_socket() {
        let items = vec![Item::NewWindow, Item::Goto(12, 5), Item::Path(PathBuf::from("dir x/ä.py"))];
        assert_eq!(encode(&items).lines().map(decode).collect::<Option<Vec<_>>>(), Some(items));
        for bad in ["", "p ", "g 1", "g 1 x", "end"] {
            assert!(decode(bad).is_none());
        }
    }

    #[test]
    fn later_copies_hand_their_paths_over() {
        let dir = std::env::temp_dir().join(format!("qstar-instance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let items = vec![Item::NewWindow, Item::Goto(3, 1), Item::Path(PathBuf::from("/tmp/x y/ä.txt"))];
        // Nothing running yet.
        assert!(!forward(&dir, &items));

        let incoming = Incoming::default();
        let (tx, rx) = std::sync::mpsc::channel();
        listen(&dir, incoming.clone(), move || {
            let _ = tx.send(());
        }).expect("start the loopback listener for instance handoff");
        assert!(forward(&dir, &items));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(incoming.take(), items);
        // Just starting QStar again brings it forward.
        assert!(forward(&dir, &[]));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(incoming.take().is_empty());

        // The wrong secret gets nothing in.
        let text = std::fs::read_to_string(address_file(&dir)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(address_file(&dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "the secret is only this user's");
        }
        let port = text.split_whitespace().next().unwrap().to_string();
        std::fs::write(address_file(&dir), format!("{port} wrong")).unwrap();
        assert!(!forward(&dir, &items));
        assert!(incoming.take().is_empty());

        // A copy that has quit leaves a stale address behind: start fresh.
        std::fs::write(address_file(&dir), "1 secret").unwrap();
        assert!(!forward(&dir, &items));
        let _ = std::fs::remove_dir_all(dir);
    }
}
