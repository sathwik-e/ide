//! Settings Sync: keep settings and custom themes the same on every
//! computer, through a QStar folder in a synced folder: iCloud Drive by
//! default on macOS and Windows, or one the user chooses (Dropbox,
//! Nextcloud, OneDrive, Google Drive, Syncthing…), which is how Linux syncs.
//! API keys never leave the computer they were entered on.
//!
//! Newest change wins. A Mac only writes when its settings differ from what
//! is in iCloud, so applying a change from another Mac doesn't bounce back.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui_kit::{App, AppContext as _};
use serde_json::{Value, json};

use crate::settings::Settings;

/// Whether Settings Sync exists here (everywhere: Linux uses a folder the
/// user chooses).
pub const AVAILABLE: bool = true;

/// iCloud Drive's folder on this computer, if iCloud Drive is on (on
/// Windows, through the iCloud app, in the user's folder).
pub fn icloud_drive() -> Option<PathBuf> {
    if !cfg!(any(target_os = "macos", windows)) {
        return None;
    }
    let home = dirs::home_dir()?;
    let dir = if cfg!(windows) { home.join("iCloudDrive") } else { home.join("Library/Mobile Documents/com~apple~CloudDocs") };
    dir.is_dir().then_some(dir)
}

/// What this computer is called in messages.
const THIS: &str = crate::util::THIS_COMPUTER;

/// The synced folder the user chose, kept in a file of its own beside
/// settings.json so it never travels to other computers.
fn chosen_file() -> PathBuf {
    Settings::dir().join("sync-folder.txt")
}

pub fn chosen_folder() -> Option<PathBuf> {
    read_chosen(&std::fs::read_to_string(chosen_file()).ok()?)
}

/// The folder sync-folder.txt names, if it still exists.
fn read_chosen(text: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(text.trim());
    (!text.trim().is_empty() && dir.is_dir()).then_some(dir)
}

/// Sync through `dir` (None: back to iCloud Drive).
pub fn set_chosen_folder(dir: Option<&Path>) {
    let _ = std::fs::create_dir_all(Settings::dir());
    match dir {
        Some(d) => {
            let _ = std::fs::write(chosen_file(), d.to_string_lossy().as_bytes());
        }
        None => {
            let _ = std::fs::remove_file(chosen_file());
        }
    }
    forget_status();
}

/// Synced folders found on this computer, to suggest.
pub fn suggestions() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else { return Vec::new() };
    let mut out: Vec<PathBuf> = ["Dropbox", "Nextcloud", "ownCloud", "OneDrive", "Google Drive", "Sync", "pCloudDrive", "MEGA", "Seafile", "Insync"]
        .iter()
        .map(|n| home.join(n))
        .collect();
    // macOS File Provider folders (Dropbox, Google Drive, OneDrive…).
    if let Ok(entries) = std::fs::read_dir(home.join("Library/CloudStorage")) {
        out.extend(entries.flatten().map(|e| e.path()));
    }
    out.retain(|p| p.is_dir());
    out
}

pub fn folder() -> Option<PathBuf> {
    // Tests point sync at a scratch folder instead of iCloud Drive.
    if let Some(dir) = std::env::var_os("QSTAR_SYNC_DIR") {
        return Some(PathBuf::from(dir));
    }
    chosen_folder().or_else(icloud_drive).map(|d| d.join("QStar"))
}

/// Where settings sync through, in words.
fn place() -> String {
    match chosen_folder() {
        Some(d) => d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| d.display().to_string()),
        None => "iCloud Drive".into(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn device() -> String {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if !crate::util::MAC {
        std::fs::read_to_string("/etc/hostname").ok().map(|n| n.trim().to_string())
    } else {
        crate::util::cmd("/usr/sbin/scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    name.filter(|n| !n.is_empty()).unwrap_or_else(|| THIS.into())
}

/// Settings that hold secrets, wherever they are: `api_key` today, and the
/// `*_api_key`, `*_token`, `*_secret` or `*password*` a newer QStar might
/// add. An older copy keeps settings it doesn't know as they are, so it
/// must recognise those by name to keep them off iCloud too.
fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(k.as_str(), "api_key" | "token" | "secret")
        || k.ends_with("_api_key")
        || k.ends_with("_token")
        || k.ends_with("_secret")
        || k.contains("password")
}

fn strip_secrets(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.retain(|k, _| !is_secret_key(k));
            map.values_mut().for_each(strip_secrets);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_secrets),
        _ => {}
    }
}

fn has_secret(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, v)| is_secret_key(k) || has_secret(v)),
        Value::Array(items) => items.iter().any(has_secret),
        _ => false,
    }
}

/// Copy this Mac's secrets from `local` into `shared`, at the same places,
/// creating any objects on the way that `shared` doesn't have. A list that
/// holds secrets can't be matched up item by item, so this Mac's whole list
/// stays.
fn restore_secrets(shared: &mut Value, local: &Value) {
    let (Some(dst), Some(src)) = (shared.as_object_mut(), local.as_object()) else { return };
    for (k, v) in src {
        if is_secret_key(k) || (v.is_array() && has_secret(v)) {
            dst.insert(k.clone(), v.clone());
        } else if has_secret(v) {
            let child = dst.entry(k.clone()).or_insert_with(|| json!({}));
            if !child.is_object() {
                *child = json!({});
            }
            restore_secrets(child, v);
        }
    }
}

/// The parts of the settings that travel: everything except secrets and
/// the sync switch itself.
pub fn shareable(settings: &Settings) -> Value {
    let mut v = serde_json::to_value(settings).unwrap_or(Value::Null);
    strip_secrets(&mut v);
    if let Some(o) = v.as_object_mut() {
        o.remove("sync");
    }
    v
}

/// Shared settings from another Mac applied over this Mac's own: local
/// secrets (API keys) and the sync switch stay.
pub fn merge(local: &Settings, shared: &Value) -> Option<Settings> {
    let mut value = shared.clone();
    // Whatever another Mac (or a file in iCloud) says, its secrets don't count.
    strip_secrets(&mut value);
    restore_secrets(&mut value, &serde_json::to_value(local).ok()?);
    if let Some(o) = value.as_object_mut() {
        o.insert("sync".into(), json!(local.sync));
    }
    let (merged, problems) = crate::settings::lenient_from_value::<Settings>(value);
    for p in problems {
        log::warn!("sync: shared settings: {p}");
    }
    Some(merged)
}

/// What iCloud holds: shared settings plus when and where they changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub settings: Value,
    pub modified: u64,
    pub device: String,
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

/// Read the shared file, asking iCloud to download it if only a placeholder
/// is on this Mac.
pub fn read_remote(dir: &Path) -> Option<Remote> {
    let file = settings_file(dir);
    if !file.is_file() {
        let placeholder = dir.join(".settings.json.icloud");
        if placeholder.exists() {
            let _ = crate::util::cmd("/usr/bin/brctl").arg("download").arg(&file).status();
        }
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;
    Some(Remote {
        settings: v.get("settings")?.clone(),
        modified: v["modified"].as_u64().unwrap_or(0),
        device: v["device"].as_str().unwrap_or_default().to_string(),
    })
}

fn write_remote(dir: &Path, settings: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let doc = json!({
        "about": "QStar settings shared between your computers. API keys are not included.",
        "modified": now_ms(),
        "device": device(),
        "settings": settings,
    });
    let tmp = dir.join(".settings.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&doc).unwrap_or_default())?;
    std::fs::rename(tmp, settings_file(dir))
}

/// Copy theme files whichever way is newer.
fn sync_themes(dir: &Path) {
    let local = crate::themes::themes_dir();
    let remote = dir.join("themes");
    let _ = std::fs::create_dir_all(&local);
    let _ = std::fs::create_dir_all(&remote);
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let copy_newer = |from: &Path, to: &Path| {
        let Ok(entries) = std::fs::read_dir(from) else { return };
        for e in entries.flatten() {
            let src = e.path();
            if src.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let dst = to.join(e.file_name());
            let newer = match (modified(&src), modified(&dst)) {
                (Some(a), Some(b)) => a > b + Duration::from_secs(1),
                (Some(_), None) => true,
                _ => false,
            };
            if newer {
                let _ = std::fs::copy(&src, &dst);
            }
        }
    };
    copy_newer(&local, &remote);
    copy_newer(&remote, &local);
}

/// Send this Mac's settings to iCloud if they differ from what's there.
pub fn push(settings: &Settings) {
    if !settings.sync {
        return;
    }
    let Some(dir) = folder() else { return };
    let mine = shareable(settings);
    if read_remote(&dir).is_some_and(|r| r.settings == mine) {
        return;
    }
    match write_remote(&dir, &mine) {
        Ok(()) => log::info!("sync: settings sent to {}", place()),
        Err(err) => log::warn!("sync: couldn't write to {}: {err}", place()),
    }
    sync_themes(&dir);
}

/// Settings from another Mac that differ from ours, if there are any.
pub fn pull(local: &Settings) -> Option<Settings> {
    if !local.sync {
        return None;
    }
    let dir = folder()?;
    sync_themes(&dir);
    let remote = read_remote(&dir)?;
    if remote.settings == shareable(local) {
        return None;
    }
    let merged = merge(local, &remote.settings)?;
    log::info!("sync: settings from {} applied", remote.device);
    Some(merged)
}

/// Check iCloud now and then (and right away), applying changes from other
/// Macs. The first time sync is on, a Mac with no shared file yet sends its
/// own settings instead.
pub fn start(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut first = true;
        loop {
            if !first {
                smol::Timer::after(Duration::from_secs(20)).await;
            }
            first = false;
            let local = cx.update(|cx| Settings::get(cx).clone());
            if !local.sync {
                continue;
            }
            let has_remote = folder().is_some_and(|d| settings_file(&d).is_file() || d.join(".settings.json.icloud").exists());
            if !has_remote {
                let l = local.clone();
                cx.background_executor().spawn(async move { push(&l) }).await;
                continue;
            }
            let pulled = cx.background_executor().spawn(async move { pull(&local) }).await;
            if let Some(settings) = pulled {
                let _ = cx.update(|cx| apply(settings, cx));
            }
        }
    })
    .detach();
}

/// Use settings that came from iCloud (without sending them back).
fn apply(settings: Settings, cx: &mut App) {
    settings.save_local();
    crate::apply_theme(&settings, cx);
    cx.set_global(settings);
}

/// When the switch is turned on: if iCloud already has settings from
/// another Mac, use them; otherwise share ours.
pub fn enable(cx: &mut App) {
    let local = Settings::get(cx).clone();
    let task = cx.background_spawn(async move {
        let remote = folder().and_then(|d| read_remote(&d));
        match remote {
            Some(r) if r.settings != shareable(&local) => merge(&local, &r.settings),
            _ => {
                push(&local);
                None
            }
        }
    });
    cx.spawn(async move |cx| {
        if let Some(settings) = task.await {
            let _ = cx.update(|cx| apply(settings, cx));
        }
    })
    .detach();
}

/// "Last change …" for the Settings page (re-read at most every few seconds).
static STATUS: std::sync::Mutex<Option<(std::time::Instant, String)>> = std::sync::Mutex::new(None);

fn forget_status() {
    if let Ok(mut c) = STATUS.lock() {
        *c = None;
    }
}

pub fn status() -> String {
    let cache = &STATUS;
    if let Ok(c) = cache.lock()
        && let Some((at, text)) = c.as_ref()
        && at.elapsed() < Duration::from_secs(5)
    {
        return text.clone();
    }
    let text = status_now();
    if let Ok(mut c) = cache.lock() {
        *c = Some((std::time::Instant::now(), text.clone()));
    }
    text
}

fn status_now() -> String {
    let Some(dir) = folder() else {
        return if cfg!(windows) {
            "iCloud Drive isn't set up on this PC. Install iCloud for Windows and turn on iCloud Drive, or choose a synced folder (Dropbox, OneDrive…).".into()
        } else if cfg!(target_os = "linux") {
            "Choose a folder your computers keep in sync (Dropbox, Nextcloud, OneDrive, Google Drive, Syncthing…) and QStar keeps its settings there.".into()
        } else {
            "iCloud Drive is off on this Mac. Turn it on in System Settings → Apple Account → iCloud, or choose a synced folder (Dropbox, Google Drive…).".into()
        };
    };
    match read_remote(&dir) {
        Some(r) => {
            let ago = crate::ext::git_lines::relative_time((r.modified / 1000) as i64, (now_ms() / 1000) as i64);
            format!("Syncing through {}. Last change {ago} on {}. API keys stay on each computer.", place(), r.device)
        }
        None => format!("Settings and custom themes sync through {}. API keys stay on each computer.", place()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn keys_stay_local_and_changes_merge() {
        let mut a = Settings::default();
        a.sync = true;
        a.ai.anthropic.api_key = "sk-secret".into();
        a.font_size = 15.0;
        let shared = shareable(&a);
        assert!(!serde_json::to_string(&shared).unwrap().contains("sk-secret"));
        assert!(shared.get("sync").is_none());

        // Another Mac with its own key and a different font size.
        let mut b = Settings::default();
        b.sync = true;
        b.ai.anthropic.api_key = "sk-other".into();
        let merged = merge(&b, &shared).unwrap();
        assert_eq!(merged.font_size, 15.0);
        assert_eq!(merged.ai.anthropic.api_key, "sk-other");
        assert!(merged.sync);
        // Once merged, the two agree, so nothing is sent back.
        assert_eq!(shareable(&merged), shared);
    }

    #[core::prelude::v1::test]
    fn secrets_from_newer_versions_stay_local_too() {
        // Settings a newer QStar wrote, kept as they are by this one.
        let mut a: Settings = serde_json::from_value(json!({
            "ai": {
                "newprovider": { "api_key": "sk-new", "model": "m1", "max_tokens": 900 },
                "openai": { "api_key": "sk-openai" },
                "github_token": "ghp-secret",
                "proxy_password": "hunter2"
            },
            "future": { "deep": { "client_secret": "cs" }, "keep": 1 }
        }))
        .unwrap();
        a.sync = true;
        let shared = shareable(&a);
        let text = serde_json::to_string(&shared).unwrap();
        for secret in ["sk-new", "sk-openai", "ghp-secret", "hunter2", "\"cs\""] {
            assert!(!text.contains(secret), "{secret} would go to iCloud: {text}");
        }
        // Ordinary settings that merely mention tokens still travel.
        assert_eq!(shared["ai"]["newprovider"]["max_tokens"], 900);
        assert_eq!(shared["ai"]["newprovider"]["model"], "m1");
        assert_eq!(shared["future"]["keep"], 1);

        // Applying shared settings keeps this Mac's secrets, even where the
        // shared copy has no such section at all, and ignores any it carries.
        let mut incoming = shared.clone();
        incoming["ai"].as_object_mut().unwrap().remove("newprovider");
        incoming["ai"]["openai"]["api_key"] = json!("sk-attacker");
        let merged = merge(&a, &incoming).unwrap();
        let merged_v = serde_json::to_value(&merged).unwrap();
        assert_eq!(merged_v["ai"]["newprovider"]["api_key"], "sk-new");
        assert_eq!(merged.ai.openai.api_key, "sk-openai");
        assert_eq!(merged_v["ai"]["github_token"], "ghp-secret");
        assert_eq!(merged_v["future"]["deep"]["client_secret"], "cs");

        // A list with secrets in it: never sent, and this Mac's copy stays.
        let mut c: Settings = serde_json::from_value(json!({
            "servers": [{"name": "x", "token": "abc"}, {"name": "y"}]
        }))
        .unwrap();
        c.sync = true;
        let shared = shareable(&c);
        assert!(!serde_json::to_string(&shared).unwrap().contains("abc"));
        let merged = serde_json::to_value(merge(&c, &shared).unwrap()).unwrap();
        assert_eq!(merged["servers"][0]["token"], "abc");
    }

    #[core::prelude::v1::test]
    fn remote_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("qstar-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Settings::default();
        s.theme = "Nebula".into();
        write_remote(&dir, &shareable(&s)).unwrap();
        let r = read_remote(&dir).unwrap();
        assert_eq!(r.settings["theme"], "Nebula");
        assert!(r.modified > 0 && !r.device.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Ask for a synced folder and sync through it from now on.
pub fn choose_folder(cx: &mut App) {
    let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Sync Here".into()) });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = rx.await
            && let Some(dir) = paths.into_iter().next()
        {
            let _ = cx.update(|cx| use_folder(Some(&dir), cx));
        }
    })
    .detach();
}

/// Sync through `dir` (None: iCloud Drive), right away if sync is on.
pub fn use_folder(dir: Option<&Path>, cx: &mut App) {
    set_chosen_folder(dir);
    if Settings::get(cx).sync {
        enable(cx);
    }
    cx.refresh_windows();
}

/// `--selftest-sync` (run with a scratch HOME): sync through a chosen
/// folder, as on Linux.
pub fn selftest(scratch: &Path) -> Vec<(bool, String)> {
    let mut report = Vec::new();
    let dropbox = scratch.join("Dropbox");
    let _ = std::fs::create_dir_all(&dropbox);
    set_chosen_folder(Some(&dropbox));
    report.push((folder() == Some(dropbox.join("QStar")), format!("a chosen folder is used ({:?})", folder())));
    let mut mine = Settings::default();
    mine.sync = true;
    mine.font_size = 15.0;
    mine.ai.anthropic.api_key = "sk-never-leaves".into();
    push(&mine);
    let text = std::fs::read_to_string(dropbox.join("QStar/settings.json")).unwrap_or_default();
    report.push((text.contains("\"font_size\": 15.0"), "turning sync on writes the settings there".into()));
    report.push((!text.contains("sk-never-leaves"), "API keys stay off the synced folder".into()));
    // Another computer changes the font size.
    let mut theirs = shareable(&mine);
    theirs["font_size"] = json!(19.0);
    let _ = write_remote(&dropbox.join("QStar"), &theirs);
    let pulled = pull(&mine);
    report.push((
        pulled.as_ref().is_some_and(|p| p.font_size == 19.0 && p.ai.anthropic.api_key == "sk-never-leaves" && p.sync),
        format!("a change from another computer arrives, keeping this one's key ({:?})", pulled.as_ref().map(|p| p.font_size)),
    ));
    forget_status();
    let st = status();
    report.push((st.starts_with("Syncing through Dropbox."), format!("Settings shows where it syncs ({st})")));
    report.push((suggestions().is_empty() || suggestions().iter().all(|p| p.is_dir()), "suggested folders exist".into()));
    set_chosen_folder(None);
    report.push((chosen_folder().is_none() && !chosen_file().exists(), "Use iCloud Drive again forgets the folder".into()));
    report
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reads_the_chosen_folder() {
        let dir = std::env::temp_dir().join(format!("qstar-syncfolder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Dropbox")).unwrap();
        assert_eq!(read_chosen(&format!("{}\n", dir.join("Dropbox").display())), Some(dir.join("Dropbox")));
        assert_eq!(read_chosen("  \n"), None);
        assert_eq!(read_chosen(&dir.join("gone").to_string_lossy()), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
