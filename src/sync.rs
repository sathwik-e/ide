//! Settings Sync: keep settings and custom themes the same on every Mac
//! signed in to the same iCloud account, through a QStar folder in iCloud
//! Drive. API keys never leave the Mac they were entered on.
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

/// iCloud Drive's folder on this Mac, if iCloud Drive is on.
pub fn icloud_drive() -> Option<PathBuf> {
    let dir = dirs::home_dir()?.join("Library/Mobile Documents/com~apple~CloudDocs");
    dir.is_dir().then_some(dir)
}

pub fn folder() -> Option<PathBuf> {
    // Tests point sync at a scratch folder instead of iCloud Drive.
    if let Some(dir) = std::env::var_os("QSTAR_SYNC_DIR") {
        return Some(PathBuf::from(dir));
    }
    icloud_drive().map(|d| d.join("QStar"))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn device() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "this Mac".into())
}

/// The parts of the settings that travel: everything except API keys and
/// the sync switch itself.
pub fn shareable(settings: &Settings) -> Value {
    let mut v = serde_json::to_value(settings).unwrap_or(Value::Null);
    for provider in ["anthropic", "openai", "gemini"] {
        if let Some(p) = v.pointer_mut(&format!("/ai/{provider}")).and_then(Value::as_object_mut) {
            p.remove("api_key");
        }
    }
    if let Some(o) = v.as_object_mut() {
        o.remove("sync");
    }
    v
}

/// Shared settings from another Mac applied over this Mac's own: local API
/// keys and the sync switch stay.
pub fn merge(local: &Settings, shared: &Value) -> Option<Settings> {
    let mut value = shared.clone();
    let keys = serde_json::to_value(local).ok()?;
    for provider in ["anthropic", "openai", "gemini"] {
        let key = keys.pointer(&format!("/ai/{provider}/api_key")).cloned().unwrap_or(json!(""));
        if let Some(p) = value.pointer_mut(&format!("/ai/{provider}")).and_then(Value::as_object_mut) {
            p.insert("api_key".into(), key);
        }
    }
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
            let _ = std::process::Command::new("/usr/bin/brctl").arg("download").arg(&file).status();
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
        "about": "QStar settings shared between your Macs. API keys are not included.",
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
        Ok(()) => log::info!("sync: settings sent to iCloud Drive"),
        Err(err) => log::warn!("sync: couldn't write to iCloud Drive: {err}"),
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
pub fn status() -> String {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Option<(std::time::Instant, String)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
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
        return "iCloud Drive is off on this Mac. Turn it on in System Settings → Apple Account → iCloud.".into();
    };
    match read_remote(&dir) {
        Some(r) => {
            let ago = crate::ext::git_lines::relative_time((r.modified / 1000) as i64, (now_ms() / 1000) as i64);
            format!("Last change {ago} on {}. API keys stay on each Mac.", r.device)
        }
        None => "Settings and custom themes sync through iCloud Drive. API keys stay on each Mac.".into(),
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
