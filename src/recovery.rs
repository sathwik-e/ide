//! Unsaved work that survives a crash: every few seconds each window writes
//! its edited, unsaved tabs to the recovery folder, and the next QStar
//! brings back what a QStar that died without saving left there.
//!
//! Each running QStar holds a lock on `<pid>.lock`, so a backup whose
//! process no longer holds its lock is from one that's gone.

use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const MAGIC: &str = "QSTAR-RECOVERY 1";
/// Bigger tabs aren't backed up: writing them every few seconds would cost
/// more than it's worth.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    /// The file the tab is for; None for an untitled one.
    pub path: Option<PathBuf>,
    /// The folder open in the window.
    pub root: Option<PathBuf>,
    pub language: String,
    /// Seconds since 1970.
    pub saved_at: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub meta: Meta,
    pub text: String,
}

pub fn dir() -> PathBuf {
    crate::settings::Settings::dir().join("recovery")
}

fn pid() -> u32 {
    std::process::id()
}

/// Hold this process's lock for as long as it runs (once).
pub fn start() {
    static LOCK: OnceLock<Option<File>> = OnceLock::new();
    LOCK.get_or_init(|| {
        let dir = dir();
        private_dir(&dir).ok()?;
        let file = private_file(&dir.join(format!("{}.lock", pid()))).ok()?;
        file.try_lock().ok()?;
        Some(file)
    });
}

/// The file name of window `window`'s backup of tab `tab`.
pub fn name(window: u64, tab: u64) -> String {
    format!("{}-{window}-{tab}.txt", pid())
}

pub fn encode(entry: &Entry) -> Vec<u8> {
    let meta = serde_json::to_string(&entry.meta).unwrap_or_default();
    let mut out = Vec::with_capacity(MAGIC.len() + meta.len() + entry.text.len() + 2);
    out.extend_from_slice(MAGIC.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(meta.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(entry.text.as_bytes());
    out
}

pub fn decode(bytes: &[u8]) -> Option<Entry> {
    let text = std::str::from_utf8(bytes).ok()?;
    let rest = text.strip_prefix(MAGIC)?.strip_prefix('\n')?;
    let (meta, body) = rest.split_once('\n')?;
    Some(Entry { meta: serde_json::from_str(meta).ok()?, text: body.to_string() })
}

/// The recovery folder, readable by this user only: backups hold whatever
/// was typed, passwords in a .env included.
fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// A new file only this user can read.
fn private_file(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Write a backup in `dir` (whole or not at all).
pub fn write_in(dir: &Path, name: &str, entry: &Entry) -> io::Result<()> {
    private_dir(dir)?;
    let tmp = dir.join(format!("{name}.tmp"));
    let mut f = private_file(&tmp)?;
    f.write_all(&encode(entry))?;
    f.sync_data()?;
    drop(f);
    std::fs::rename(&tmp, dir.join(name))
}

pub fn remove_in(dir: &Path, name: &str) {
    let _ = std::fs::remove_file(dir.join(name));
}

/// Whether the QStar with process id `pid` is still running.
fn alive(dir: &Path, pid: u32) -> bool {
    if pid == self::pid() {
        return true;
    }
    match File::open(dir.join(format!("{pid}.lock"))) {
        Ok(f) => match f.try_lock() {
            // Let go of it explicitly: closing our copy isn't enough when a
            // program another thread is starting was forked in the
            // meantime. Its copy shares the lock until it execs, and a
            // second look would then take the gone QStar for a running one.
            Ok(()) => {
                let _ = f.unlock();
                false
            }
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// Take the backups that QStars no longer running left in `dir`, each
/// with its time. They're renamed to this process first, so two QStars
/// starting at once don't both take one; `forget` them once they're open
/// again.
pub fn claim_in(dir: &Path) -> Vec<(String, Entry)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    let mut dead_locks = Vec::new();
    for e in entries.flatten() {
        let file = e.file_name().to_string_lossy().to_string();
        if let Some(stem) = file.strip_suffix(".lock") {
            if let Ok(p) = stem.parse::<u32>()
                && !alive(dir, p)
            {
                dead_locks.push(file);
            }
            continue;
        }
        if !file.ends_with(".txt") {
            // A half-written backup from a QStar that died mid-write.
            if file.ends_with(".tmp")
                && let Some(p) = file.split('-').next().and_then(|p| p.parse::<u32>().ok())
                && !alive(dir, p)
            {
                let _ = std::fs::remove_file(e.path());
            }
            continue;
        }
        let Some(owner) = file.split('-').next().and_then(|p| p.parse::<u32>().ok()) else { continue };
        if alive(dir, owner) {
            continue;
        }
        let claimed = format!("{}-claimed-{file}", pid());
        if std::fs::rename(e.path(), dir.join(&claimed)).is_err() {
            continue;
        }
        match std::fs::read(dir.join(&claimed)).ok().and_then(|b| decode(&b)) {
            Some(entry) => out.push((claimed, entry)),
            None => {
                let _ = std::fs::remove_file(dir.join(&claimed));
            }
        }
    }
    for lock in dead_locks {
        let _ = std::fs::remove_file(dir.join(lock));
    }
    out.sort_by_key(|(_, e)| e.meta.saved_at);
    out
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, text: &str) -> Entry {
        Entry { meta: Meta { path: Some(path.into()), root: None, language: "rust".into(), saved_at: 5 }, text: text.into() }
    }

    #[test]
    fn round_trips_any_text() {
        for text in ["", "one line", "a\nb\r\nc\n", "{\"looks\": \"like json\"}\nQSTAR-RECOVERY 1\n", "emoji 🧪 and ünïcode"] {
            let e = entry("/w/a.rs", text);
            assert_eq!(decode(&encode(&e)), Some(e));
        }
        let untitled = Entry { meta: Meta::default(), text: "x".into() };
        assert_eq!(decode(&encode(&untitled)), Some(untitled));
        assert_eq!(decode(b"not a backup"), None);
    }

    #[test]
    fn only_backups_of_finished_qstars_are_claimed() {
        let dir = std::env::temp_dir().join(format!("qstar-recovery-{}", pid()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A process that's gone (no lock held), one still running (lock
        // held here), and this process's own.
        let gone = 999_999_001u32;
        let running = 999_999_002u32;
        std::fs::write(dir.join(format!("{gone}.lock")), "").unwrap();
        let held = File::create(dir.join(format!("{running}.lock"))).unwrap();
        held.lock().unwrap();
        write_in(&dir, &format!("{gone}-1-1.txt"), &entry("/w/lost.rs", "unsaved")).unwrap();
        write_in(&dir, &format!("{running}-1-1.txt"), &entry("/w/other.rs", "theirs")).unwrap();
        write_in(&dir, &name(1, 1), &entry("/w/mine.rs", "mine")).unwrap();
        std::fs::write(dir.join(format!("{gone}-1-2.txt.tmp")), "half").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir.join(name(1, 1))), 0o600, "only this user can read a backup");
            assert_eq!(mode(&dir), 0o700);
        }
        let claimed = claim_in(&dir);
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].1.text, "unsaved");
        assert!(dir.join(&claimed[0].0).exists(), "kept until it's open again");
        assert!(!dir.join(format!("{gone}.lock")).exists(), "a finished QStar's lock is tidied away");
        assert!(!dir.join(format!("{gone}-1-2.txt.tmp")).exists());
        assert!(dir.join(format!("{running}-1-1.txt")).exists());
        assert!(dir.join(name(1, 1)).exists());
        assert!(claim_in(&dir).is_empty(), "nothing is claimed twice");
        remove_in(&dir, &claimed[0].0);
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
