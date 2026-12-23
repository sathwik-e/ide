//! Keeping unsaved tabs through a crash (see `recovery`): edited tabs are
//! backed up every two seconds, and the first window of the next QStar
//! opens what a QStar that died left behind, still unsaved.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::Workspace;
use crate::recovery::{self, Entry, Meta};

/// Tabs bigger than this are backed up at most this often.
const BIG: usize = 4 * 1024 * 1024;
const BIG_EVERY: Duration = Duration::from_secs(20);

enum Op {
    Write(String, Box<Entry>),
    Remove(String),
    Flush(mpsc::Sender<()>),
}

/// One thread does every write and removal, in order, so a removal can't
/// be overtaken by an older write.
fn worker() -> &'static mpsc::Sender<Op> {
    static TX: std::sync::OnceLock<mpsc::Sender<Op>> = std::sync::OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Op>();
        let dir = recovery::dir();
        std::thread::Builder::new()
            .name("qstar-recovery".into())
            .spawn(move || {
                for op in rx {
                    match op {
                        Op::Write(name, entry) => {
                            if let Err(err) = recovery::write_in(&dir, &name, &entry) {
                                log::warn!("couldn't back up an unsaved tab: {err}");
                            }
                        }
                        Op::Remove(name) => recovery::remove_in(&dir, &name),
                        Op::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
            .ok();
        tx
    })
}

/// Wait (briefly) until every write and removal asked for so far is done.
fn flush() {
    let (tx, rx) = mpsc::channel();
    if worker().send(Op::Flush(tx)).is_ok() {
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }
}

pub struct RecoveryState {
    window: u64,
    /// Tabs edited since their last backup.
    pub changed: HashSet<u64>,
    /// Tabs with a backup on disk, and when it was written.
    written: HashMap<u64, Instant>,
}

impl Default for RecoveryState {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        recovery::start();
        Self { window: NEXT.fetch_add(1, Ordering::Relaxed), changed: HashSet::new(), written: HashMap::new() }
    }
}

impl Workspace {
    /// Back up tabs edited since last time; drop backups of tabs that are
    /// saved or closed now.
    pub(super) fn recovery_tick(&mut self, cx: &mut Context<Self>) {
        if self.recovery.changed.is_empty() && self.recovery.written.is_empty() {
            return;
        }
        let root = self.root(cx);
        let dirty: HashSet<u64> = self.buffers.iter().filter(|b| b.dirty && b.editor().is_some()).map(|b| b.id).collect();
        let window = self.recovery.window;
        let stale: Vec<u64> = self.recovery.written.keys().copied().filter(|id| !dirty.contains(id)).collect();
        for id in stale {
            self.recovery.written.remove(&id);
            let _ = worker().send(Op::Remove(recovery::name(window, id)));
        }
        let mut later = HashSet::new();
        for id in std::mem::take(&mut self.recovery.changed) {
            if !dirty.contains(&id) {
                continue;
            }
            let Some(b) = self.buffers.iter().find(|b| b.id == id) else { continue };
            let Some(editor) = b.editor() else { continue };
            let text = editor.read(cx).text();
            if text.len() > recovery::MAX_BYTES {
                continue;
            }
            if text.len() > BIG && self.recovery.written.get(&id).is_some_and(|t| t.elapsed() < BIG_EVERY) {
                later.insert(id);
                continue;
            }
            let entry = Entry {
                meta: Meta { path: b.path.clone(), root: root.clone(), language: b.language.clone(), saved_at: recovery::now() },
                text: text.to_string(),
            };
            self.recovery.written.insert(id, Instant::now());
            let _ = worker().send(Op::Write(recovery::name(window, id), Box::new(entry)));
        }
        self.recovery.changed.extend(later);
    }

    /// Tab `id` was closed (its changes kept or thrown away on purpose).
    pub(super) fn recovery_forget(&mut self, id: u64) {
        self.recovery.changed.remove(&id);
        if self.recovery.written.remove(&id).is_some() {
            let _ = worker().send(Op::Remove(recovery::name(self.recovery.window, id)));
        }
    }

    /// The window is closing or QStar is quitting after the unsaved tabs
    /// were saved or deliberately not saved: nothing to bring back.
    pub fn recovery_discard_all(&mut self) {
        self.recovery.changed.clear();
        let window = self.recovery.window;
        for (id, _) in self.recovery.written.drain() {
            let _ = worker().send(Op::Remove(recovery::name(window, id)));
        }
        flush();
    }

    /// Back up every edited tab now (for the self-test).
    pub(super) fn recovery_flush(&mut self, cx: &mut Context<Self>) {
        self.recovery_tick(cx);
        flush();
    }

    /// Open what QStars that ended without saving left behind, each as an
    /// unsaved tab (one undo goes back to the file as it is on disk).
    pub(super) fn recovery_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        use crate::util::Canonical as _;
        let dir = recovery::dir();
        let claimed = recovery::claim_in(&dir);
        if claimed.is_empty() {
            return;
        }
        let mut names = Vec::new();
        for (file, entry) in claimed {
            let target = match &entry.meta.path {
                Some(path) => {
                    // Saved after all (the backup hadn't been tidied away yet).
                    if std::fs::read_to_string(path).is_ok_and(|disk| disk == entry.text) {
                        recovery::remove_in(&dir, &file);
                        continue;
                    }
                    if path.is_file() {
                        self.open_path(path.clone(), window, cx);
                    } else {
                        self.open_new_file_at(path.clone(), window, cx);
                    }
                    let canon: PathBuf = path.canon().unwrap_or_else(|_| path.clone());
                    self.buffers.iter().find(|b| b.path.as_ref() == Some(&canon) || b.path.as_ref() == Some(path)).and_then(|b| b.editor().cloned())
                }
                None => {
                    self.new_file(window, cx);
                    self.buffers.last().and_then(|b| b.editor().cloned())
                }
            };
            let Some(editor) = target else {
                log::warn!("couldn't reopen {:?} to restore its unsaved changes; the backup is kept in {}", entry.meta.path, dir.display());
                continue;
            };
            editor.update(cx, |e, cx| {
                let len = e.value().len();
                e.replace_text_in_ranges(&[(0..len, entry.text.clone().into())], window, cx);
            });
            if let Some(b) = self.buffers.iter_mut().find(|b| b.editor() == Some(&editor)) {
                b.dirty = true;
                self.recovery.changed.insert(b.id);
            }
            names.push(entry.meta.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| tr("Untitled").to_string()));
            recovery::remove_in(&dir, &file);
        }
        if names.is_empty() {
            return;
        }
        let message = if names.len() == 1 {
            tr("QStar didn't close properly last time. It brought back your unsaved changes to {}.").replacen("{}", &names[0], 1)
        } else {
            tr("QStar didn't close properly last time. It brought back your unsaved changes to {} files.").replacen("{}", &names.len().to_string(), 1)
        };
        window.push_notification(Notification::info(message).title(tr("Unsaved changes restored")), cx);
        log::info!("restored unsaved changes to {} tab(s)", names.len());
    }
}

/// The folder both halves of the crash self-test use.
fn crash_dir() -> PathBuf {
    std::env::temp_dir().join("qstar-recovery-test")
}

impl Workspace {
    /// `--selftest-recovery-crash`: edit a file and an untitled tab, wait
    /// for the backup, then signal readiness and wait to be killed.
    pub(super) fn recovery_crash_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = crash_dir();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "on disk\n").unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        self.open_path(dir.join("notes.txt"), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(Duration::from_millis(500)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(e) = this.active_editor() {
                    e.update(cx, |e, cx| e.replace_text_in_ranges(&[(0..0, "typed, never saved\n".into())], window, cx));
                }
                this.new_file(window, cx);
                if let Some(e) = this.active_editor() {
                    e.update(cx, |e, cx| e.replace_text_in_ranges(&[(0..0, "scratch idea".into())], window, cx));
                }
            });
            // The two-second backup, not a forced one.
            smol::Timer::after(Duration::from_millis(3000)).await;
            flush();
            let _ = std::fs::write(std::env::temp_dir().join("qstar-recovery-ready"), "ready");
        })
        .detach();
    }

    /// `--selftest-recovery`: after the crash half was killed, its unsaved
    /// work comes back.
    pub(super) fn recovery_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = crash_dir();
        let notes = dir.join("notes.txt");
        let mut report: Vec<(bool, String)> = Vec::new();
        let ours = format!("{}-", std::process::id());
        let backups = || -> Vec<String> {
            std::fs::read_dir(recovery::dir()).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".txt")).collect()).unwrap_or_default()
        };
        let before = backups();
        report.push((before.len() == 2, format!("the killed QStar left 2 backups ({before:?})")));
        self.recovery_restore(window, cx);
        let canon = notes.canonicalize().unwrap_or(notes.clone());
        let file = self.buffers.iter().find(|b| b.path.as_ref() == Some(&canon)).map(|b| (b.dirty, b.editor().map(|e| e.read(cx).value().to_string())));
        report.push((
            file == Some((true, Some("typed, never saved\non disk\n".into()))),
            format!("notes.txt is open again with the unsaved edit, still unsaved ({file:?})"),
        ));
        let untitled = self.buffers.iter().find(|b| b.path.is_none()).map(|b| (b.dirty, b.editor().map(|e| e.read(cx).value().to_string())));
        report.push((untitled == Some((true, Some("scratch idea".into()))), format!("the untitled tab is back too ({untitled:?})")));
        let disk = std::fs::read_to_string(&notes).unwrap_or_default();
        report.push((disk == "on disk\n", "the file on disk wasn't touched".into()));
        let left = backups();
        report.push((left.is_empty(), format!("the old backups are gone once reopened ({left:?})")));
        self.recovery_flush(cx);
        let mine = backups().into_iter().filter(|n| n.starts_with(&ours)).count();
        report.push((mine == 2, format!("the reopened tabs are backed up again by this QStar ({mine})")));
        if let Some(ix) = self.buffers.iter().position(|b| b.path.as_ref() == Some(&canon))
            && let Some(e) = self.buffers[ix].editor().cloned()
        {
            e.update(cx, |e, cx| e.perform_undo(window, cx));
            let text = e.read(cx).value().to_string();
            report.push((text == "on disk\n", format!("one undo goes back to the file on disk ({text:?})")));
        }
        self.recovery_discard_all();
        let mine = backups().into_iter().filter(|n| n.starts_with(&ours)).count();
        report.push((mine == 0, format!("closing without saving removes this QStar's backups ({mine})")));
        let failed = report.iter().filter(|(ok, _)| !ok).count();
        let mut out = String::new();
        for (ok, line) in &report {
            out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
        }
        out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
        let _ = std::fs::write(std::env::temp_dir().join("qstar-recovery-report.txt"), out);
        let _ = std::fs::remove_dir_all(&dir);
        window.dispatch_action(Box::new(super::Quit), cx);
    }
}
