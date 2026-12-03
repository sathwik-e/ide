//! Automatic updates: look for a newer GitHub release shortly after launch
//! and every few hours, tell the user, and install it on request.
//!
//! A copy installed by Homebrew updates through `brew upgrade` (so Homebrew
//! keeps track of the version); any other QStar.app downloads the release,
//! checks it against the published SHA-256 and swaps the bundle in place.
//! A build that isn't in an app bundle (`cargo run`) only links to the
//! release page.

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    notification::Notification,
};
use gpui_kit::{App, AppContext as _, Global};
use serde_json::Value;

use crate::settings::Settings;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const FEED: &str = "https://api.github.com/repos/sathwik-e/ide/releases/latest";
const FIRST_CHECK: Duration = Duration::from_secs(10);
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub zip: String,
    pub sha: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing(Release),
    /// Installed; takes effect after a restart.
    Ready(Release),
}

pub struct Updater {
    pub state: State,
    /// The version the user was last told about (once per version per run).
    announced: Option<String>,
    /// Title of the last update notice shown (the self-test reads it).
    pub last_notice: Option<&'static str>,
}
impl Global for Updater {}

pub fn state(cx: &App) -> State {
    cx.try_global::<Updater>().map(|u| u.state.clone()).unwrap_or(State::Idle)
}

fn set_state(cx: &mut App, state: State) {
    cx.default_global::<Updater>().state = state;
    cx.refresh_windows();
}

impl Default for Updater {
    fn default() -> Self {
        Self { state: State::Idle, announced: None, last_notice: None }
    }
}

// ------------------------------------------------------------------ versions

fn parse(v: &str) -> Option<Vec<u64>> {
    v.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect()
}

/// Whether `latest` is a newer release than `current` ("0.5.10" > "0.5.9").
/// Anything that isn't plain dotted numbers (a pre-release) never is.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse(latest), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The parts of a GitHub release QStar needs.
pub fn release_from_json(v: &Value) -> Result<Release, String> {
    let tag = v["tag_name"].as_str().ok_or("The release has no version tag.")?;
    let version = tag.trim_start_matches('v').to_string();
    parse(&version).ok_or_else(|| format!("Unexpected release version {tag}"))?;
    let url = |name: &str| -> Option<String> {
        v["assets"]
            .as_array()?
            .iter()
            .find(|x| x["name"].as_str() == Some(name))?["browser_download_url"]
            .as_str()
            .map(String::from)
    };
    // Releases from 0.7.3 on are universal (Apple silicon and Intel); they
    // also carry the zip under its old arm64 name, for copies before 0.7.3.
    // Older releases only have the arm64 zip, which an Intel Mac can't run.
    let mut builds = vec!["universal"];
    if cfg!(target_arch = "aarch64") {
        builds.push("arm64");
    }
    for build in builds {
        let name = format!("QStar-{version}-macos-{build}.zip");
        if let (Some(zip), Some(sha)) = (url(&name), url(&format!("{name}.sha256"))) {
            return Ok(Release {
                page: v["html_url"].as_str().unwrap_or("https://github.com/sathwik-e/ide/releases/latest").to_string(),
                zip,
                sha,
                version,
            });
        }
    }
    Err(format!("The release has no QStar-{version}-macos-universal.zip."))
}

fn agent(secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(secs))).build().into()
}

fn user_agent() -> String {
    format!("QStar/{CURRENT}")
}

/// The newest published release. `QSTAR_UPDATE_FEED` points tests at a
/// local copy of the GitHub API response.
pub fn fetch_latest() -> Result<Release, String> {
    let feed = std::env::var("QSTAR_UPDATE_FEED").unwrap_or_else(|_| FEED.to_string());
    let json: Value = agent(20)
        .get(&feed)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Couldn't reach GitHub: {e}"))?
        .body_mut()
        .read_json()
        .map_err(|e| format!("Unexpected answer from GitHub: {e}"))?;
    release_from_json(&json)
}

// ------------------------------------------------------------- installation

#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    Homebrew { brew: PathBuf },
    Bundle(PathBuf),
    /// Not inside QStar.app (`cargo run`).
    Unbundled,
}

/// The QStar.app this process runs from. `QSTAR_UPDATE_APP` lets tests
/// name a stand-in bundle.
fn running_bundle() -> Option<PathBuf> {
    if let Some(app) = std::env::var_os("QSTAR_UPDATE_APP") {
        return Some(PathBuf::from(app));
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

pub fn install_kind() -> Install {
    let Some(app) = running_bundle() else { return Install::Unbundled };
    if std::env::var_os("QSTAR_UPDATE_APP").is_some() {
        return Install::Bundle(app);
    }
    install_kind_for(&app)
}

fn install_kind_for(app: &Path) -> Install {
    if app == Path::new("/Applications/QStar.app") {
        for prefix in ["/opt/homebrew", "/usr/local"] {
            let brew = Path::new(prefix).join("bin/brew");
            if Path::new(prefix).join("Caskroom/qstar").is_dir() && brew.is_file() {
                return Install::Homebrew { brew };
            }
        }
    }
    Install::Bundle(app.to_path_buf())
}

/// `CFBundleShortVersionString` of an app bundle.
pub fn bundle_version(app: &Path) -> Option<String> {
    let out = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Print CFBundleShortVersionString"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn sha256(path: &Path) -> Result<String, String> {
    let out = Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(path).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err("Couldn't checksum the download.".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or_default().to_lowercase())
}

fn download(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut body = agent(600)
        .get(url)
        .header("User-Agent", &user_agent())
        .call()
        .map_err(|e| format!("Download failed: {e}"))?
        .into_body();
    body.with_config().limit(limit).read_to_vec().map_err(|e| format!("Download failed: {e}"))
}

/// Download `release`, check it, and put it where `app` is. The old bundle
/// stays in place until the new one has been verified, and comes back if
/// the swap fails.
pub fn install_bundle(release: &Release, app: &Path) -> Result<(), String> {
    let parent = app.parent().ok_or("QStar.app has no folder.")?;
    let staging = parent.join(format!(".QStar-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir(&staging).map_err(|e| format!("QStar can't write to {}: {e}", parent.display()))?;
    let result = (|| {
        let expected = String::from_utf8_lossy(&download(&release.sha, 4096)?)
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_lowercase();
        if expected.len() != 64 {
            return Err("The release's checksum file is unreadable.".to_string());
        }
        let zip = staging.join("QStar.zip");
        std::fs::write(&zip, download(&release.zip, 500 * 1024 * 1024)?).map_err(|e| e.to_string())?;
        if sha256(&zip)? != expected {
            return Err("The download doesn't match the published checksum, so it wasn't installed.".into());
        }
        let ok = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&staging).status().is_ok_and(|s| s.success());
        let new_app = staging.join("QStar.app");
        if !ok || !new_app.is_dir() {
            return Err("The download didn't contain QStar.app.".into());
        }
        if bundle_version(&new_app).as_deref() != Some(release.version.as_str()) {
            return Err(format!("The download isn't QStar {}.", release.version));
        }
        let signed = Command::new("/usr/bin/codesign").args(["--verify", "--deep"]).arg(&new_app).status().is_ok_and(|s| s.success());
        if !signed {
            return Err("The downloaded app's signature is broken, so it wasn't installed.".into());
        }
        let old = parent.join(format!(".QStar-old-{}.app", std::process::id()));
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(app, &old).map_err(|e| format!("Couldn't replace {}: {e}", app.display()))?;
        if let Err(e) = std::fs::rename(&new_app, app) {
            let _ = std::fs::rename(&old, app);
            return Err(format!("Couldn't replace {}: {e}", app.display()));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// `brew upgrade --cask qstar`, then check the new version is in place.
fn install_homebrew(release: &Release, brew: &Path) -> Result<(), String> {
    let prefix = brew.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let run = |args: &[&str]| {
        Command::new(brew)
            .args(args)
            .env("PATH", format!("{prefix}:/usr/bin:/bin:/usr/sbin:/sbin"))
            .env("HOMEBREW_NO_AUTOREMOVE", "1")
            .env("HOMEBREW_NO_ENV_HINTS", "1")
            .env("NONINTERACTIVE", "1")
            .output()
            .map_err(|e| format!("Couldn't run Homebrew: {e}"))
    };
    // Homebrew only refreshes taps once a day on its own.
    let _ = run(&["update", "--quiet"]);
    let out = run(&["upgrade", "--cask", "qstar"])?;
    let installed = bundle_version(Path::new("/Applications/QStar.app"));
    if installed.as_deref() == Some(release.version.as_str()) {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect();
    Err(if tail.is_empty() {
        format!("Homebrew didn't install {} yet. Try again later, or run: brew upgrade --cask qstar", release.version)
    } else {
        format!("brew upgrade --cask qstar: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" · "))
    })
}

// ----------------------------------------------------------------------- UI

/// Show `note` in the front window. Deferred, because the caller may be
/// running inside that window's update (a click), where it can't be updated.
fn notify(cx: &mut App, title: &'static str, note: Notification) {
    let note = note.title(title).id::<UpdateNotice>();
    cx.default_global::<Updater>().last_notice = Some(title);
    cx.defer(move |cx| {
        if let Some((handle, _)) = crate::opener::Windows::front(cx) {
            let _ = handle.update(cx, |_, window, cx| window.push_notification(note, cx));
        }
    });
}

struct UpdateNotice;

fn button(id: &'static str, label: &'static str, f: fn(&mut App)) -> impl Fn(&mut Notification, &mut gpui_kit::Window, &mut gpui_kit::Context<Notification>) -> Button {
    move |_, _, _| Button::new(id).small().primary().label(label).on_click(move |_, _, cx| cx.defer(f))
}

/// Check now (manual: say so even when there's nothing new).
pub fn check(cx: &mut App, manual: bool) {
    if matches!(state(cx), State::Checking | State::Installing(_) | State::Ready(_)) {
        if manual && let State::Ready(r) = state(cx) {
            announce_ready(cx, &r);
        }
        return;
    }
    set_state(cx, State::Checking);
    let task = cx.background_spawn(async { fetch_latest() });
    cx.spawn(async move |cx| {
        let result = task.await;
        let _ = cx.update(|cx| match result {
            Ok(release) if is_newer(&release.version, CURRENT) => {
                log::info!("update: QStar {} is available (running {CURRENT})", release.version);
                set_state(cx, State::Available(release.clone()));
                let updater = cx.default_global::<Updater>();
                if manual || updater.announced.as_deref() != Some(release.version.as_str()) {
                    updater.announced = Some(release.version.clone());
                    announce_available(cx, &release);
                }
            }
            Ok(release) => {
                log::info!("update: up to date ({CURRENT}, latest {})", release.version);
                set_state(cx, State::UpToDate);
                if manual {
                    notify(cx, "No updates", Notification::success(format!("QStar {CURRENT} is the latest version.")));
                }
            }
            Err(err) => {
                log::info!("update: check failed: {err}");
                set_state(cx, State::Idle);
                if manual {
                    notify(cx, "Couldn't check for updates", Notification::warning(err));
                }
            }
        });
    })
    .detach();
}

fn announce_available(cx: &mut App, release: &Release) {
    let message = format!("QStar {} is out. You're running {CURRENT}.", release.version);
    let label = if install_kind() == Install::Unbundled { "View release" } else { "Update" };
    notify(cx, "Update available", Notification::info(message).action(button("update-install", label, install)));
}

fn announce_ready(cx: &mut App, release: &Release) {
    notify(
        cx,
        "Update ready",
        Notification::success(format!("QStar {} is installed. Restart to use it; your windows reopen as they are.", release.version))
            .action(button("update-restart", "Restart", restart)),
    );
}

/// Install the available update.
pub fn install(cx: &mut App) {
    let State::Available(release) = state(cx) else {
        if let State::Ready(r) = state(cx) {
            announce_ready(cx, &r);
        }
        return;
    };
    let kind = install_kind();
    if kind == Install::Unbundled {
        let _ = open::that(&release.page);
        return;
    }
    set_state(cx, State::Installing(release.clone()));
    notify(cx, "Updating", Notification::info(format!("Downloading QStar {}…", release.version)));
    let r = release.clone();
    let task = cx.background_spawn(async move {
        match &kind {
            Install::Homebrew { brew } => install_homebrew(&r, brew),
            Install::Bundle(app) => install_bundle(&r, app),
            Install::Unbundled => Ok(()),
        }
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        let _ = cx.update(|cx| match result {
            Ok(()) => {
                log::info!("update: installed {}", release.version);
                set_state(cx, State::Ready(release.clone()));
                announce_ready(cx, &release);
            }
            Err(err) => {
                log::warn!("update: install failed: {err}");
                set_state(cx, State::Available(release.clone()));
                notify(cx, "Update failed", Notification::warning(err));
            }
        });
    })
    .detach();
}

/// Quit and reopen the (updated) app. Refuses while files have unsaved
/// changes, since quitting doesn't ask about them. Call it outside any
/// window update (it reads every workspace).
pub fn restart(cx: &mut App) {
    let unsaved: usize = crate::opener::Windows::all(cx)
        .into_iter()
        .filter_map(|(_, ws)| ws.upgrade())
        .map(|ws| ws.read(cx).unsaved_count())
        .sum();
    if unsaved > 0 {
        let files = if unsaved == 1 { "1 file has".to_string() } else { format!("{unsaved} files have") };
        notify(cx, "Not restarted", Notification::warning(format!("{files} unsaved changes. Save them, then restart.")));
        return;
    }
    let Some(app) = running_bundle() else { return };
    // Wait (up to a minute) for this process to exit, then open the app.
    let script = r#"i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 300 ]; do sleep 0.2; i=$((i+1)); done; kill -0 "$1" 2>/dev/null || /usr/bin/open "$2""#;
    let spawned = Command::new("/bin/sh")
        .args(["-c", script, "qstar-relaunch", &std::process::id().to_string()])
        .arg(&app)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = spawned {
        notify(cx, "Update ready", Notification::warning(format!("Couldn't restart: {e}. Quit and reopen QStar.")));
        return;
    }
    cx.defer(|cx| cx.dispatch_action(&crate::workspace::Quit));
}

/// Check shortly after launch and every few hours while QStar runs.
pub fn start(cx: &mut App) {
    cx.set_global(Updater::default());
    if std::env::args().any(|a| a.starts_with("--selftest") || a == "--bench-tabs") {
        return;
    }
    cx.spawn(async move |cx| {
        smol::Timer::after(FIRST_CHECK).await;
        loop {
            let on = cx.update(|cx| Settings::get(cx).check_for_updates);
            if on {
                let _ = cx.update(|cx| check(cx, false));
            }
            smol::Timer::after(RECHECK).await;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the real `brew update` + `brew upgrade --cask qstar` against
    /// the installed cask; with the newest version already installed it
    /// must succeed without changing anything. `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn homebrew_upgrade_runs_from_the_app() {
        let Install::Homebrew { brew } = install_kind_for(Path::new("/Applications/QStar.app")) else {
            panic!("QStar isn't installed with Homebrew");
        };
        let version = bundle_version(Path::new("/Applications/QStar.app")).unwrap();
        let release = Release { version: version.clone(), page: String::new(), zip: String::new(), sha: String::new() };
        install_homebrew(&release, &brew).unwrap();
        assert_eq!(bundle_version(Path::new("/Applications/QStar.app")), Some(version));
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.5.2", "0.5.1"));
        assert!(is_newer("v0.5.10", "0.5.9"));
        assert!(is_newer("0.6", "0.5.1"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.5.1", "0.5.1"));
        assert!(!is_newer("0.5.0", "0.5.1"));
        assert!(!is_newer("0.6.0-beta.1", "0.5.1"));
        assert!(!is_newer("", "0.5.1"));
    }

    #[test]
    fn reads_a_github_release() {
        let v = serde_json::json!({
            "tag_name": "v0.6.0",
            "html_url": "https://github.com/sathwik-e/ide/releases/tag/v0.6.0",
            "assets": [
                {"name": "QStar-0.6.0-macos-arm64.zip.sha256", "browser_download_url": "https://x/sha"},
                {"name": "QStar-0.6.0-macos-arm64.zip", "browser_download_url": "https://x/zip"}
            ]
        });
        let r = release_from_json(&v).unwrap();
        assert_eq!(r, Release { version: "0.6.0".into(), page: "https://github.com/sathwik-e/ide/releases/tag/v0.6.0".into(), zip: "https://x/zip".into(), sha: "https://x/sha".into() });
        let missing = serde_json::json!({"tag_name": "v0.6.0", "assets": []});
        assert!(release_from_json(&missing).is_err());
    }

    #[test]
    fn prefers_the_universal_build() {
        // 0.7.3 on: a universal zip, plus the same zip under the old arm64 name.
        let v = serde_json::json!({
            "tag_name": "v0.7.3",
            "assets": [
                {"name": "QStar-0.7.3-macos-arm64.zip", "browser_download_url": "https://x/arm-zip"},
                {"name": "QStar-0.7.3-macos-arm64.zip.sha256", "browser_download_url": "https://x/arm-sha"},
                {"name": "QStar-0.7.3-macos-universal.zip", "browser_download_url": "https://x/uni-zip"},
                {"name": "QStar-0.7.3-macos-universal.zip.sha256", "browser_download_url": "https://x/uni-sha"}
            ]
        });
        let r = release_from_json(&v).unwrap();
        assert_eq!((r.zip.as_str(), r.sha.as_str()), ("https://x/uni-zip", "https://x/uni-sha"));
        // A zip without its checksum file doesn't count.
        let no_sum = serde_json::json!({
            "tag_name": "v0.7.3",
            "assets": [{"name": "QStar-0.7.3-macos-universal.zip", "browser_download_url": "https://x/uni-zip"}]
        });
        assert!(release_from_json(&no_sum).is_err());
    }

    /// A fake QStar.app at `dir` with the given version, ad-hoc signed.
    fn fake_app(dir: &Path, version: &str) -> PathBuf {
        let app = dir.join("QStar.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
                 <key>CFBundleExecutable</key><string>qstar</string>\
                 <key>CFBundleIdentifier</key><string>dev.qstar.test</string>\
                 <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>\n"
            ),
        )
        .unwrap();
        std::fs::write(app.join("Contents/MacOS/qstar"), "#!/bin/sh\necho qstar\n").unwrap();
        Command::new("/bin/chmod").arg("755").arg(app.join("Contents/MacOS/qstar")).status().unwrap();
        assert!(Command::new("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output().unwrap().status.success());
        app
    }

    /// Serve `files` (path → bytes) on a local port until the test ends.
    fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", server.server_addr().to_ip().unwrap());
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let body = files.iter().find(|(p, _)| *p == req.url()).map(|(_, b)| b.clone());
                let _ = match body {
                    Some(b) => req.respond(tiny_http::Response::from_data(b)),
                    None => req.respond(tiny_http::Response::empty(404)),
                };
            }
        });
        addr
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qstar-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zipped(app: &Path, out: &Path) -> Vec<u8> {
        assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(app).arg(out).status().unwrap().success());
        std::fs::read(out).unwrap()
    }

    #[test]
    fn installs_a_verified_bundle_in_place() {
        let dir = scratch("ok");
        let new_app = fake_app(&dir.join("build"), "9.9.9");
        let zip = zipped(&new_app, &dir.join("QStar.zip"));
        let sha = format!("{}  QStar-9.9.9-macos-arm64.zip\n", sha256(&dir.join("QStar.zip")).unwrap());
        let base = serve(vec![("/zip", zip), ("/sha", sha.into_bytes())]);
        let installed = fake_app(&dir.join("Applications"), "0.1.0");
        let release = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/zip"), sha: format!("{base}/sha") };
        install_bundle(&release, &installed).unwrap();
        assert_eq!(bundle_version(&installed).as_deref(), Some("9.9.9"));
        let left: Vec<_> = std::fs::read_dir(dir.join("Applications")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("QStar.app")], "no staging or backup left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_a_download_that_fails_the_checksum() {
        let dir = scratch("bad");
        let new_app = fake_app(&dir.join("build"), "9.9.9");
        let zip = zipped(&new_app, &dir.join("QStar.zip"));
        let base = serve(vec![("/zip", zip), ("/sha", format!("{}  x.zip\n", "0".repeat(64)).into_bytes())]);
        let installed = fake_app(&dir.join("Applications"), "0.1.0");
        let release = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/zip"), sha: format!("{base}/sha") };
        let err = install_bundle(&release, &installed).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert_eq!(bundle_version(&installed).as_deref(), Some("0.1.0"), "the installed app is untouched");
        let left: Vec<_> = std::fs::read_dir(dir.join("Applications")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("QStar.app")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_a_download_with_the_wrong_version() {
        let dir = scratch("ver");
        let new_app = fake_app(&dir.join("build"), "9.9.8");
        let zip = zipped(&new_app, &dir.join("QStar.zip"));
        let sha = format!("{}  x.zip\n", sha256(&dir.join("QStar.zip")).unwrap());
        let base = serve(vec![("/zip", zip), ("/sha", sha.into_bytes())]);
        let installed = fake_app(&dir.join("Applications"), "0.1.0");
        let release = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/zip"), sha: format!("{base}/sha") };
        assert!(install_bundle(&release, &installed).unwrap_err().contains("isn't QStar 9.9.9"));
        assert_eq!(bundle_version(&installed).as_deref(), Some("0.1.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
