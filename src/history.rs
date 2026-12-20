//! Local history: a copy of each saved version of a file, kept outside the
//! project so it survives without git. Laid out like VS Code's: one folder
//! per file (named by a hash of its path) holding the versions and an
//! `entries.json` that names the file and lists them.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// Versions kept per file; the oldest go first.
pub const MAX_ENTRIES: usize = 50;
/// Bigger files aren't copied (VS Code's default limit).
pub const MAX_FILE_SIZE: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The version's file name in the folder.
    pub id: String,
    /// Milliseconds since 1970.
    pub timestamp: u64,
    /// Why it was taken: "Saved", "Before restoring", …
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    resource: String,
    entries: Vec<Entry>,
}

/// Where local history lives.
pub fn root() -> PathBuf {
    crate::settings::Settings::dir().join("History")
}

/// FNV-1a: the same folder name for a path on every run and Rust version.
fn folder_name(path: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_string_lossy().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn folder(root: &Path, path: &Path) -> PathBuf {
    root.join(folder_name(path))
}

fn read_index(dir: &Path) -> Option<Index> {
    serde_json::from_str(&fs::read_to_string(dir.join("entries.json")).ok()?).ok()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Keep `text` as the newest version of `path`. Nothing is written when it
/// matches the newest version, is too big, or the file is history itself.
/// True when a version was added.
pub fn record(root: &Path, path: &Path, text: &str, source: &str) -> std::io::Result<bool> {
    if text.len() > MAX_FILE_SIZE || path.starts_with(root) {
        return Ok(false);
    }
    let dir = folder(root, path);
    let mut index = read_index(&dir).unwrap_or_default();
    if let Some(last) = index.entries.last()
        && fs::read_to_string(dir.join(&last.id)).is_ok_and(|t| t == text)
    {
        return Ok(false);
    }
    fs::create_dir_all(&dir)?;
    let mut timestamp = now_ms();
    // Two saves in the same millisecond still get their own names.
    if let Some(last) = index.entries.last() {
        timestamp = timestamp.max(last.timestamp + 1);
    }
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let id = format!("{timestamp:x}{ext}");
    fs::write(dir.join(&id), text)?;
    index.resource = path.to_string_lossy().to_string();
    index.entries.push(Entry { id, timestamp, source: source.to_string() });
    while index.entries.len() > MAX_ENTRIES {
        let old = index.entries.remove(0);
        let _ = fs::remove_file(dir.join(old.id));
    }
    let json = serde_json::to_string_pretty(&index).map_err(std::io::Error::other)?;
    // Written whole and swapped in, so a crash mid-write can't lose the list.
    let tmp = dir.join("entries.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(tmp, dir.join("entries.json"))?;
    Ok(true)
}

/// The versions of `path`, newest first.
pub fn entries(root: &Path, path: &Path) -> Vec<Entry> {
    let mut list = read_index(&folder(root, path)).map(|i| i.entries).unwrap_or_default();
    list.reverse();
    list
}

/// The text of one version.
pub fn read(root: &Path, path: &Path, entry: &Entry) -> Option<String> {
    fs::read_to_string(folder(root, path).join(&entry.id)).ok()
}

/// Every file with history, most recently saved first, with its newest
/// version's time.
pub fn files(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut out: Vec<(PathBuf, u64)> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| {
            let index = read_index(&d.path())?;
            let newest = index.entries.last()?.timestamp;
            Some((PathBuf::from(index.resource), newest))
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

/// Keep versions in the background, one at a time and in the order given
/// (two saves close together must not race on `entries.json`). `before` is
/// the file as it was on disk before this save; it's kept first unless it
/// matches the newest version (so a version from before your first save,
/// or one changed outside QStar, isn't lost).
pub fn record_later(root: PathBuf, path: PathBuf, before: Option<String>, text: String, source: &'static str) {
    use std::sync::{Mutex, OnceLock, mpsc};
    type Job = (PathBuf, PathBuf, Option<String>, String, &'static str);
    static QUEUE: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("local-history".into())
            .spawn(move || {
                for (root, path, before, text, source) in rx {
                    if let Some(before) = before {
                        let _ = record(&root, &path, &before, "Before saving");
                    }
                    let _ = record(&root, &path, &text, source);
                }
            })
            .ok();
        Mutex::new(tx)
    });
    let _ = queue.lock().unwrap_or_else(|e| e.into_inner()).send((root, path, before, text, source));
}

/// Delete the history of one file.
pub fn forget(root: &Path, path: &Path) {
    let _ = fs::remove_dir_all(folder(root, path));
}

/// "just now", "5 minutes ago", "yesterday", "3 days ago"…
pub fn ago(timestamp: u64) -> String {
    let secs = now_ms().saturating_sub(timestamp) / 1000;
    let (n, unit) = match secs {
        0..=44 => return crate::i18n::tr("just now").to_string(),
        45..=3599 => ((secs + 30) / 60, "minute"),
        3600..=86_399 => ((secs + 1800) / 3600, "hour"),
        _ => ((secs + 43_200) / 86_400, "day"),
    };
    let n = n.max(1);
    let template = match (unit, n == 1) {
        ("minute", true) => "1 minute ago",
        ("minute", false) => "{} minutes ago",
        ("hour", true) => "1 hour ago",
        ("hour", false) => "{} hours ago",
        (_, true) => "1 day ago",
        (_, false) => "{} days ago",
    };
    crate::i18n::tr(template).replacen("{}", &n.to_string(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qstar-history-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn keeps_versions_newest_first() {
        let root = temp("versions");
        let file = Path::new("/work/src/main.rs");
        assert!(record(&root, file, "one", "Saved").unwrap());
        assert!(record(&root, file, "two", "Saved").unwrap());
        assert!(!record(&root, file, "two", "Saved").unwrap(), "an unchanged save adds nothing");
        let list = entries(&root, file);
        assert_eq!(list.len(), 2);
        assert_eq!(read(&root, file, &list[0]).as_deref(), Some("two"));
        assert_eq!(read(&root, file, &list[1]).as_deref(), Some("one"));
        assert!(list[0].timestamp > list[1].timestamp);
        assert!(list[0].id.ends_with(".rs"));
        assert_eq!(files(&root), vec![(file.to_path_buf(), list[0].timestamp)]);
        assert!(entries(&root, Path::new("/work/other.rs")).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_only_the_newest_fifty() {
        let root = temp("cap");
        let file = Path::new("/work/a.txt");
        for i in 0..MAX_ENTRIES + 5 {
            record(&root, file, &format!("v{i}"), "Saved").unwrap();
        }
        let list = entries(&root, file);
        assert_eq!(list.len(), MAX_ENTRIES);
        assert_eq!(read(&root, file, &list[0]).as_deref(), Some(format!("v{}", MAX_ENTRIES + 4).as_str()));
        assert_eq!(read(&root, file, list.last().unwrap()).as_deref(), Some("v5"));
        let kept = fs::read_dir(folder(&root, file)).unwrap().count();
        assert_eq!(kept, MAX_ENTRIES + 1, "old versions are deleted, plus entries.json");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn skips_big_files_and_itself() {
        let root = temp("skip");
        assert!(!record(&root, Path::new("/w/big.log"), &"x".repeat(MAX_FILE_SIZE + 1), "Saved").unwrap());
        assert!(!record(&root, &root.join("abc").join("entries.json"), "{}", "Saved").unwrap());
        assert!(!root.exists());
    }

    #[test]
    fn queued_saves_keep_their_order() {
        let root = temp("queue");
        let file = PathBuf::from("/work/q.txt");
        record_later(root.clone(), file.clone(), Some("on disk".into()), "first".into(), "Saved");
        for i in 0..20 {
            record_later(root.clone(), file.clone(), None, format!("save {i}"), "Saved");
        }
        let started = std::time::Instant::now();
        while entries(&root, &file).len() < 22 && started.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let list = entries(&root, &file);
        let texts: Vec<String> = list.iter().filter_map(|e| read(&root, &file, e)).collect();
        assert_eq!(texts.len(), 22, "{texts:?}");
        assert_eq!(texts[0], "save 19");
        assert_eq!(texts[20], "first");
        assert_eq!(texts[21], "on disk");
        assert_eq!(list[21].source, "Before saving");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_names_are_stable() {
        assert_eq!(folder_name(Path::new("/a")), folder_name(Path::new("/a")));
        assert_ne!(folder_name(Path::new("/a")), folder_name(Path::new("/b")));
        assert_eq!(folder_name(Path::new("")), "cbf29ce484222325");
    }
}
