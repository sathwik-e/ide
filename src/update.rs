//! Automatic updates: look for a newer GitHub release shortly after launch
//! and every few hours, tell the user, and install it on request.
//!
//! A copy installed by Homebrew updates through `brew upgrade` (so Homebrew
//! keeps track of the version); any other QStar.app downloads the release,
//! checks it against the published SHA-256 and swaps the bundle in place.
//! Windows swaps QStar.exe, and Linux the folder the installer put QStar in.
//! A build that isn't in an app bundle (`cargo run`) only links to the
//! release page.

use std::{
    path::{Path, PathBuf},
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
const FEED: &str = "https://api.github.com/repos/sathwik-e/qstar/releases/latest";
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
    /// The cask Homebrew won't load until it is trusted.
    untrusted: Option<String>,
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
        Self { state: State::Idle, announced: None, last_notice: None, untrusted: None }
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
    // Releases from 0.7.3 on are universal (Apple silicon and Intel); they
    // also carry the zip under its old arm64 name, for copies before 0.7.3.
    // Older releases only have the arm64 zip, which an Intel Mac can't run.
    // Windows and Linux builds are x64 only.
    let builds: &[&str] = if cfg!(windows) {
        &["windows-x64"]
    } else if cfg!(target_os = "linux") {
        &["linux-x64"]
    } else if cfg!(target_arch = "aarch64") {
        &["macos-universal", "macos-arm64"]
    } else {
        &["macos-universal"]
    };
    release_for(v, builds)
}

/// The file a release has for `build`: a zip, or for Linux a tarball (tar
/// is on every Linux; unzip often isn't).
pub fn asset_name(version: &str, build: &str) -> String {
    let ext = if build.starts_with("linux") { "tar.gz" } else { "zip" };
    format!("QStar-{version}-{build}.{ext}")
}

/// The release's zip for the first of `builds` it has, with its checksum.
fn release_for(v: &Value, builds: &[&str]) -> Result<Release, String> {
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
    for build in builds {
        let name = asset_name(&version, build);
        if let (Some(zip), Some(sha)) = (url(&name), url(&format!("{name}.sha256"))) {
            return Ok(Release {
                page: v["html_url"].as_str().unwrap_or("https://github.com/sathwik-e/qstar/releases/latest").to_string(),
                zip,
                sha,
                version,
            });
        }
    }
    Err(format!("The release has no {}.", asset_name(&version, builds[0])))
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
    /// Windows: the QStar.exe from a release zip.
    Exe(PathBuf),
    /// Linux: the folder the installer unpacked QStar into.
    LinuxDir(PathBuf),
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
    if cfg!(windows) {
        return match running_exe() {
            Some(exe) => Install::Exe(exe),
            None => Install::Unbundled,
        };
    }
    if cfg!(target_os = "linux") {
        return match running_linux_dir() {
            Some(dir) => Install::LinuxDir(dir),
            None => Install::Unbundled,
        };
    }
    let Some(app) = running_bundle() else { return Install::Unbundled };
    // Tests: a stand-in for Homebrew, too.
    if let (Some(_), Some(brew)) = (std::env::var_os("QSTAR_UPDATE_APP"), std::env::var_os("QSTAR_UPDATE_BREW")) {
        return Install::Homebrew { brew: brew.into() };
    }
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
    let out = crate::util::cmd("/usr/libexec/PlistBuddy")
        .args(["-c", "Print CFBundleShortVersionString"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn sha256(path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|e| format!("Couldn't checksum the download: {e}"))?;
    let digest = ring::digest::digest(&ring::digest::SHA256, &data);
    Ok(digest.as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// The release's published checksum.
fn expected_sha(release: &Release) -> Result<String, String> {
    let expected = String::from_utf8_lossy(&download(&release.sha, 4096)?)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_lowercase();
    if expected.len() != 64 {
        return Err("The release's checksum file is unreadable.".to_string());
    }
    Ok(expected)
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
        let expected = expected_sha(release)?;
        let zip = staging.join("QStar.zip");
        std::fs::write(&zip, download(&release.zip, 500 * 1024 * 1024)?).map_err(|e| e.to_string())?;
        if sha256(&zip)? != expected {
            return Err("The download doesn't match the published checksum, so it wasn't installed.".into());
        }
        let ok = crate::util::cmd("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&staging).status().is_ok_and(|s| s.success());
        let new_app = staging.join("QStar.app");
        if !ok || !new_app.is_dir() {
            return Err("The download didn't contain QStar.app.".into());
        }
        if bundle_version(&new_app).as_deref() != Some(release.version.as_str()) {
            return Err(format!("The download isn't QStar {}.", release.version));
        }
        let signed = crate::util::cmd("/usr/bin/codesign").args(["--verify", "--deep"]).arg(&new_app).status().is_ok_and(|s| s.success());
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

/// The QStar.exe this process runs from, when it's the one from a release
/// zip (`cargo` builds `qstar.exe`, which only links to the release page).
/// `QSTAR_UPDATE_EXE` lets tests name a stand-in.
fn running_exe() -> Option<PathBuf> {
    if let Some(exe) = std::env::var_os("QSTAR_UPDATE_EXE") {
        return Some(PathBuf::from(exe));
    }
    let exe = std::env::current_exe().ok()?;
    (exe.file_name()? == "QStar.exe").then_some(exe)
}

/// Where the copy an update replaced waits until QStar next starts: Windows
/// can't delete a program while it runs, only rename it.
fn replaced_exe(exe: &Path) -> PathBuf {
    exe.with_file_name("QStar.old.exe")
}

/// Delete the copy the last update replaced, now that it isn't running.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn remove_replaced() {
    if let Some(exe) = running_exe() {
        let _ = std::fs::remove_file(replaced_exe(&exe));
    }
}

/// The version a QStar.exe reports.
fn exe_version(exe: &Path) -> Option<String> {
    let out = crate::util::cmd(exe).arg("--version").stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Windows: download `release`, check it, and put its QStar.exe where `exe`
/// is. The running program is renamed out of the way (Windows allows that),
/// and comes back if the swap fails.
pub fn install_exe(release: &Release, exe: &Path) -> Result<(), String> {
    install_exe_with(release, exe, exe_version)?;
    note_installed_version(exe, &release.version);
    Ok(())
}

/// The Setup's uninstall entry (Settings → Apps) names a version; after an
/// update it names the new one. Only for the QStar the Setup put at `exe`.
#[cfg(windows)]
fn note_installed_version(exe: &Path, version: &str) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{C56906A2-AD7D-4008-B971-9F7E93DF22AD}_is1";
    let reg = || {
        let mut c = crate::util::cmd("reg");
        c.creation_flags(CREATE_NO_WINDOW).stdin(std::process::Stdio::null());
        c
    };
    let Ok(out) = reg().args(["query", KEY, "/v", "InstallLocation"]).output() else { return };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(location) = text.lines().find_map(|l| l.split_once("REG_SZ").map(|(_, v)| v.trim().trim_end_matches('\\').to_lowercase())) else { return };
    let here = exe.parent().map(|p| p.to_string_lossy().trim_end_matches('\\').to_lowercase());
    if out.status.success() && here.as_deref() == Some(location.as_str()) {
        let _ = reg().args(["add", KEY, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", version, "/f"]).output();
    }
}

#[cfg(not(windows))]
fn note_installed_version(_exe: &Path, _version: &str) {}

fn install_exe_with(release: &Release, exe: &Path, version_of: impl Fn(&Path) -> Option<String>) -> Result<(), String> {
    let parent = exe.parent().ok_or("QStar.exe has no folder.")?;
    let staging = parent.join(format!(".QStar-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir(&staging).map_err(|e| format!("QStar can't write to {}: {e}", parent.display()))?;
    let result = (|| {
        let expected = expected_sha(release)?;
        let zip = staging.join("QStar.zip");
        std::fs::write(&zip, download(&release.zip, 500 * 1024 * 1024)?).map_err(|e| e.to_string())?;
        if sha256(&zip)? != expected {
            return Err("The download doesn't match the published checksum, so it wasn't installed.".into());
        }
        // Windows 10 and later ship bsdtar, which reads zips.
        let tar = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("tar.exe"))
            .filter(|t| t.is_file())
            .unwrap_or_else(|| PathBuf::from("tar"));
        let ok = crate::util::cmd(tar).arg("-xf").arg(&zip).arg("-C").arg(&staging).status().is_ok_and(|s| s.success());
        let new_exe = staging.join("QStar.exe");
        if !ok || !new_exe.is_file() {
            return Err("The download didn't contain QStar.exe.".into());
        }
        if version_of(&new_exe).as_deref() != Some(release.version.as_str()) {
            return Err(format!("The download isn't QStar {}.", release.version));
        }
        let old = replaced_exe(exe);
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).map_err(|e| format!("Couldn't replace {}: {e}", exe.display()))?;
        if let Err(e) = std::fs::rename(&new_exe, exe) {
            let _ = std::fs::rename(&old, exe);
            return Err(format!("Couldn't replace {}: {e}", exe.display()));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// What marks a folder as a QStar release for Linux (the tarball has it; a
/// `cargo` build's folder doesn't).
pub const LINUX_MARKER: &str = ".qstar-release";

/// The folder of the QStar this process runs from, when it's one the
/// installer unpacked. `QSTAR_UPDATE_DIR` lets tests name a stand-in.
fn running_linux_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("QSTAR_UPDATE_DIR") {
        return Some(PathBuf::from(dir));
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    dir.join(LINUX_MARKER).is_file().then_some(dir)
}

/// Linux: download `release`, check it, and put its `qstar` folder where
/// `dir` is. Linux lets a running program's folder be renamed and deleted
/// (the program keeps running from memory), so the whole folder is swapped,
/// and the old one comes back if that fails.
pub fn install_linux(release: &Release, dir: &Path) -> Result<(), String> {
    install_linux_with(release, dir, exe_version)
}

fn install_linux_with(release: &Release, dir: &Path, version_of: impl Fn(&Path) -> Option<String>) -> Result<(), String> {
    let parent = dir.parent().ok_or("QStar's folder has no parent.")?;
    let staging = parent.join(format!(".qstar-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir(&staging).map_err(|e| format!("QStar can't write to {}: {e}", parent.display()))?;
    let result = (|| {
        let expected = expected_sha(release)?;
        let tarball = staging.join("qstar.tar.gz");
        std::fs::write(&tarball, download(&release.zip, 500 * 1024 * 1024)?).map_err(|e| e.to_string())?;
        if sha256(&tarball)? != expected {
            return Err("The download doesn't match the published checksum, so it wasn't installed.".into());
        }
        let ok = crate::util::cmd("tar").arg("-xzf").arg(&tarball).arg("-C").arg(&staging).status().is_ok_and(|s| s.success());
        let new_dir = staging.join("qstar");
        if !ok || !new_dir.join("qstar").is_file() || !new_dir.join(LINUX_MARKER).is_file() {
            return Err("The download didn't contain QStar for Linux.".into());
        }
        if version_of(&new_dir.join("qstar")).as_deref() != Some(release.version.as_str()) {
            return Err(format!("The download isn't QStar {}.", release.version));
        }
        let old = parent.join(format!(".qstar-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(dir, &old).map_err(|e| format!("Couldn't replace {}: {e}", dir.display()))?;
        if let Err(e) = std::fs::rename(&new_dir, dir) {
            let _ = std::fs::rename(&old, dir);
            return Err(format!("Couldn't replace {}: {e}", dir.display()));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Why an update couldn't be installed.
#[derive(Debug, PartialEq)]
enum Failure {
    /// Homebrew has to be told to trust this cask (its full name) first.
    Untrusted(String),
    Other(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure::Other(message)
    }
}

fn run_homebrew(brew: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let prefix = brew.parent().map(|p| p.display().to_string()).unwrap_or_default();
    crate::util::cmd(brew)
        .args(args)
        .env("PATH", format!("{prefix}:/usr/bin:/bin:/usr/sbin:/sbin"))
        .env("HOMEBREW_NO_AUTOREMOVE", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .env("NONINTERACTIVE", "1")
        .output()
        .map_err(|e| format!("Couldn't run Homebrew: {e}"))
}

/// The QStar cask Homebrew says it won't load, as `user/tap/qstar`. It keeps
/// trust by a source's address, and follows a repository that was renamed: whoever
/// trusted QStar at its old address (sathwik-e/ide) gets this at the new one.
fn refused_cask(output: &str) -> Option<&str> {
    let (_, rest) = output.split_once("Refusing to load cask ")?;
    let (name, _) = rest.split_once(" from untrusted tap ")?;
    let parts: Vec<&str> = name.split('/').collect();
    let plain = |part: &&str| !part.is_empty() && !part.starts_with('-') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    (parts.len() == 3 && parts[2] == "qstar" && parts.iter().all(plain)).then_some(name)
}

/// Whether `remote` is where QStar is published.
fn is_our_repository(remote: &str) -> bool {
    let remote = remote.trim().trim_end_matches('/').to_ascii_lowercase();
    remote.strip_suffix(".git").unwrap_or(&remote) == "https://github.com/sathwik-e/qstar"
}

/// Whether `cask` comes from QStar's own repository. Only that is offered to
/// be trusted.
fn is_our_cask(brew: &Path, cask: &str) -> bool {
    let Some((tap, _)) = cask.rsplit_once('/') else { return false };
    let Ok(out) = run_homebrew(brew, &["--repo", tap]) else { return false };
    let folder = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || folder.is_empty() {
        return false;
    }
    let remote = crate::util::cmd("/usr/bin/git").args(["-C", &folder, "remote", "get-url", "origin"]).output();
    remote.is_ok_and(|out| out.status.success() && is_our_repository(&String::from_utf8_lossy(&out.stdout)))
}

/// Let Homebrew load this one cask, not all of its source.
fn trust_cask(brew: &Path, cask: &str) -> Result<(), String> {
    if !is_our_cask(brew, cask) {
        return Err(format!("{cask} is not from QStar's repository."));
    }
    let out = run_homebrew(brew, &["trust", "--cask", cask])?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!("brew trust --cask {cask}: {}", String::from_utf8_lossy(&out.stderr).trim()))
}

/// `brew upgrade --cask qstar`, then check the new version is in place.
fn install_homebrew(release: &Release, brew: &Path) -> Result<(), Failure> {
    let run = |args: &[&str]| run_homebrew(brew, args);
    let app = std::env::var_os("QSTAR_UPDATE_APP").map_or_else(|| PathBuf::from("/Applications/QStar.app"), PathBuf::from);
    // Homebrew only refreshes taps once a day on its own.
    let _ = run(&["update", "--quiet"]);
    let out = run(&["upgrade", "--cask", "qstar"])?;
    let installed = bundle_version(&app);
    if installed.as_deref() == Some(release.version.as_str()) {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    if let Some(cask) = refused_cask(&text)
        && is_our_cask(brew, cask)
    {
        return Err(Failure::Untrusted(cask.to_string()));
    }
    let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect();
    Err(if tail.is_empty() {
        format!("Homebrew didn't install {} yet. Try again later, or run: brew upgrade --cask qstar", release.version)
    } else {
        format!("brew upgrade --cask qstar: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" · "))
    }
    .into())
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
    // The Store version updates through the Store (and may not update itself).
    if crate::package::is_store() {
        if manual {
            let _ = open::that("ms-windows-store://downloadsandupdates");
        }
        return;
    }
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
                if Settings::get(cx).auto_update && install_kind() != Install::Unbundled {
                    // Install it now, in the background; say so only
                    // once it's ready (or if it fails).
                    install_now(cx, !manual);
                    return;
                }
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

fn announce_untrusted(cx: &mut App, release: &Release) {
    notify(
        cx,
        "Homebrew needs your OK",
        Notification::warning(format!(
            "Homebrew only installs from pages you trust, and QStar's page on GitHub has a new name. This trusts QStar only, then installs {}.",
            release.version
        ))
        .action(button("update-trust", "Trust and Update", trust_and_install)),
    );
}

/// Trust QStar's cask in Homebrew, because the user said so, and go on with
/// the update.
pub fn trust_and_install(cx: &mut App) {
    let cask = cx.default_global::<Updater>().untrusted.take();
    let (Some(cask), Install::Homebrew { brew }) = (cask, install_kind()) else {
        return install(cx);
    };
    let State::Available(release) = state(cx) else { return };
    set_state(cx, State::Installing(release.clone()));
    let task = cx.background_spawn(async move { trust_cask(&brew, &cask) });
    cx.spawn(async move |cx| {
        let result = task.await;
        let _ = cx.update(|cx| {
            set_state(cx, State::Available(release));
            match result {
                Ok(()) => {
                    log::info!("update: Homebrew trusts QStar's cask now");
                    install(cx);
                }
                Err(err) => {
                    log::warn!("update: {err}");
                    notify(cx, "Update failed", Notification::warning(err).action(button("update-retry", "Try again", install)));
                }
            }
        });
    })
    .detach();
}

/// Install the available update.
pub fn install(cx: &mut App) {
    install_now(cx, false);
}

/// Install the available update. `quiet`: started on its own, so no
/// "Downloading" notice, and a failure is said once per version (it's
/// tried again at the next check).
fn install_now(cx: &mut App, quiet: bool) {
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
    if !quiet {
        notify(cx, "Updating", Notification::info(format!("Downloading QStar {}…", release.version)));
    }
    let r = release.clone();
    let task = cx.background_spawn(async move {
        match &kind {
            Install::Homebrew { brew } => install_homebrew(&r, brew),
            Install::Bundle(app) => install_bundle(&r, app).map_err(Failure::from),
            Install::Exe(exe) => install_exe(&r, exe).map_err(Failure::from),
            Install::LinuxDir(dir) => install_linux(&r, dir).map_err(Failure::from),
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
            Err(Failure::Untrusted(cask)) => {
                log::warn!("update: Homebrew doesn't trust {cask}");
                set_state(cx, State::Available(release.clone()));
                let updater = cx.default_global::<Updater>();
                // Told apart from "Update available", which may have been shown.
                let first = updater.untrusted.replace(cask).is_none();
                if !quiet || first {
                    updater.announced = Some(release.version.clone());
                    announce_untrusted(cx, &release);
                }
            }
            Err(Failure::Other(err)) => {
                log::warn!("update: install failed: {err}");
                set_state(cx, State::Available(release.clone()));
                let updater = cx.default_global::<Updater>();
                if !quiet || updater.announced.as_deref() != Some(release.version.as_str()) {
                    updater.announced = Some(release.version.clone());
                    notify(
                        cx,
                        "Update failed",
                        Notification::warning(format!("QStar {} couldn't be installed: {err}", release.version))
                            .action(button("update-retry", "Try again", install)),
                    );
                }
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
    let spawned = if cfg!(windows) {
        let Some(exe) = running_exe() else { return };
        relaunch_windows(&exe)
    } else if cfg!(target_os = "linux") {
        // The new `qstar` is at the same path (this process's own file was
        // swapped out from under it). Wait for this process to exit, then
        // start it in its own session, apart from this one.
        let Some(dir) = running_linux_dir() else { return };
        let script = r#"i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 300 ]; do sleep 0.2; i=$((i+1)); done; kill -0 "$1" 2>/dev/null || exec setsid "$2" </dev/null >/dev/null 2>&1"#;
        crate::util::cmd("/bin/sh")
            .args(["-c", script, "qstar-relaunch", &std::process::id().to_string()])
            .arg(dir.join("qstar"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    } else {
        let Some(app) = running_bundle() else { return };
        // Wait (up to a minute) for this process to exit, then open the app.
        let script = r#"i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 300 ]; do sleep 0.2; i=$((i+1)); done; kill -0 "$1" 2>/dev/null || /usr/bin/open "$2""#;
        crate::util::cmd("/bin/sh")
            .args(["-c", script, "qstar-relaunch", &std::process::id().to_string()])
            .arg(&app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    if let Err(e) = spawned {
        notify(cx, "Update ready", Notification::warning(format!("Couldn't restart: {e}. Quit and reopen QStar.")));
        return;
    }
    cx.defer(|cx| cx.dispatch_action(&crate::workspace::Quit));
}

/// Windows: wait (up to a minute) for this process to exit, then start
/// `exe` again, from a hidden PowerShell.
fn relaunch_windows(exe: &Path) -> std::io::Result<std::process::Child> {
    let script = format!(
        "Wait-Process -Id {} -Timeout 60 -ErrorAction SilentlyContinue; if (-not (Get-Process -Id {} -ErrorAction SilentlyContinue)) {{ Start-Process -FilePath {} }}",
        std::process::id(),
        std::process::id(),
        crate::runner::Shell::PowerShell.quote(&exe.to_string_lossy())
    );
    let mut cmd = crate::util::cmd("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
}

/// Check shortly after launch and every few hours while QStar runs.
pub fn start(cx: &mut App) {
    cx.set_global(Updater::default());
    if crate::package::is_store() || std::env::args().any(|a| a.starts_with("--selftest") || a == "--bench-tabs" || a == "--bench" || a == "--screenshots") {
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

    /// What the real Homebrew says, with nothing trusted. Run with an empty
    /// `XDG_CONFIG_HOME` of its own, so that nobody's settings change.
    #[test]
    #[ignore]
    fn homebrew_refuses_then_trusts_the_cask() {
        assert!(std::env::var_os("XDG_CONFIG_HOME").is_some(), "set XDG_CONFIG_HOME to an empty folder");
        let Install::Homebrew { brew } = install_kind_for(Path::new("/Applications/QStar.app")) else {
            panic!("QStar isn't installed with Homebrew");
        };
        let release = Release { version: "9.9.9".into(), page: String::new(), zip: String::new(), sha: String::new() };
        let Err(Failure::Untrusted(cask)) = install_homebrew(&release, &brew) else { panic!("Homebrew didn't refuse") };
        assert_eq!(cask, "sathwik-e/qstar/qstar");
        trust_cask(&brew, &cask).unwrap();
        // There is no 9.9.9, but nothing is refused.
        assert!(matches!(install_homebrew(&release, &brew), Err(Failure::Other(_))));
    }

    #[test]
    fn only_qstars_own_cask_is_offered_to_be_trusted() {
        let said = |name: &str| format!("==> Updating\nError: Refusing to load cask {name} from untrusted tap a/b.\nRun `brew trust --cask {name}` or `brew trust a/b` to trust it.");
        assert_eq!(refused_cask(&said("sathwik-e/qstar/qstar")), Some("sathwik-e/qstar/qstar"));
        assert_eq!(refused_cask(&said("sathwik-e/ide/qstar")), Some("sathwik-e/ide/qstar"));
        for name in ["sathwik-e/qstar/other", "qstar", "--all/x/qstar", "a b/c/qstar", "a//qstar", "a/b/c/qstar"] {
            assert_eq!(refused_cask(&said(name)), None, "{name}");
        }
        assert_eq!(refused_cask("Error: Cask 'qstar' is not installed."), None);
        assert!(is_our_repository("https://github.com/sathwik-e/qstar.git\n"));
        assert!(is_our_repository("https://github.com/Sathwik-E/qstar"));
        for other in ["https://github.com/someone/qstar", "https://github.com/sathwik-e/qstar-evil", "https://example.com/sathwik-e/qstar", ""] {
            assert!(!is_our_repository(other), "{other}");
        }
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
    #[cfg(target_os = "macos")]
    fn reads_a_github_release() {
        let v = serde_json::json!({
            "tag_name": "v0.6.0",
            "html_url": "https://github.com/sathwik-e/qstar/releases/tag/v0.6.0",
            "assets": [
                {"name": "QStar-0.6.0-macos-arm64.zip.sha256", "browser_download_url": "https://x/sha"},
                {"name": "QStar-0.6.0-macos-arm64.zip", "browser_download_url": "https://x/zip"}
            ]
        });
        let r = release_from_json(&v).unwrap();
        assert_eq!(r, Release { version: "0.6.0".into(), page: "https://github.com/sathwik-e/qstar/releases/tag/v0.6.0".into(), zip: "https://x/zip".into(), sha: "https://x/sha".into() });
        let missing = serde_json::json!({"tag_name": "v0.6.0", "assets": []});
        assert!(release_from_json(&missing).is_err());
    }

    #[test]
    fn picks_the_windows_zip_on_windows() {
        let v = serde_json::json!({
            "tag_name": "v0.7.9",
            "assets": [
                {"name": "QStar-0.7.9-macos-universal.zip", "browser_download_url": "https://x/mac-zip"},
                {"name": "QStar-0.7.9-macos-universal.zip.sha256", "browser_download_url": "https://x/mac-sha"},
                {"name": "QStar-0.7.9-windows-x64.zip", "browser_download_url": "https://x/win-zip"},
                {"name": "QStar-0.7.9-windows-x64.zip.sha256", "browser_download_url": "https://x/win-sha"}
            ]
        });
        let r = release_for(&v, &["windows-x64"]).unwrap();
        assert_eq!((r.zip.as_str(), r.sha.as_str()), ("https://x/win-zip", "https://x/win-sha"));
        // A release without a Windows build isn't offered to Windows.
        let mac_only = serde_json::json!({"tag_name": "v0.7.8", "assets": [
            {"name": "QStar-0.7.8-macos-universal.zip", "browser_download_url": "https://x/mac-zip"},
            {"name": "QStar-0.7.8-macos-universal.zip.sha256", "browser_download_url": "https://x/mac-sha"}
        ]});
        let err = release_for(&mac_only, &["windows-x64"]).unwrap_err();
        assert!(err.contains("QStar-0.7.8-windows-x64.zip"), "{err}");
    }

    #[test]
    #[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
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
        crate::util::cmd("/bin/chmod").arg("755").arg(app.join("Contents/MacOS/qstar")).status().unwrap();
        assert!(crate::util::cmd("/usr/bin/codesign").args(["--force", "--sign", "-"]).arg(&app).output().unwrap().status.success());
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

    #[cfg(target_os = "macos")]
    fn zipped(app: &Path, out: &Path) -> Vec<u8> {
        assert!(crate::util::cmd("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(app).arg(out).status().unwrap().success());
        std::fs::read(out).unwrap()
    }

    #[test]
    #[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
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
    #[cfg(target_os = "macos")]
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

    #[test]
    fn linux_releases_are_tarballs() {
        let v = serde_json::json!({
            "tag_name": "v0.8.1",
            "html_url": "https://x/page",
            "assets": [
                {"name": "QStar-0.8.1-macos-universal.zip", "browser_download_url": "https://x/mac-zip"},
                {"name": "QStar-0.8.1-macos-universal.zip.sha256", "browser_download_url": "https://x/mac-sha"},
                {"name": "QStar-0.8.1-linux-x64.tar.gz", "browser_download_url": "https://x/linux-tgz"},
                {"name": "QStar-0.8.1-linux-x64.tar.gz.sha256", "browser_download_url": "https://x/linux-sha"}
            ]
        });
        let r = release_for(&v, &["linux-x64"]).unwrap();
        assert_eq!((r.zip.as_str(), r.sha.as_str(), r.version.as_str()), ("https://x/linux-tgz", "https://x/linux-sha", "0.8.1"));
        // 0.8.0 and earlier have no Linux build: nothing is offered.
        let old = serde_json::json!({"tag_name": "v0.8.0", "assets": [
            {"name": "QStar-0.8.0-macos-universal.zip", "browser_download_url": "https://x/mac-zip"},
            {"name": "QStar-0.8.0-macos-universal.zip.sha256", "browser_download_url": "https://x/mac-sha"}
        ]});
        let err = release_for(&old, &["linux-x64"]).unwrap_err();
        assert!(err.contains("QStar-0.8.0-linux-x64.tar.gz"), "{err}");
        assert_eq!(asset_name("1.2.3", "windows-x64"), "QStar-1.2.3-windows-x64.zip");
    }

    /// Linux: a release tarball's `qstar` folder replaces the installed one,
    /// after its checksum and version are checked. "--version" is read from
    /// the stand-in program's contents.
    #[test]
    #[cfg(target_os = "linux")]
    fn replaces_the_installed_folder() {
        let dir = scratch("linux");
        let build = dir.join("build").join("qstar");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join("qstar"), b"new program").unwrap();
        std::fs::write(build.join(LINUX_MARKER), b"").unwrap();
        std::fs::write(build.join("qstar.png"), b"icon").unwrap();
        let tgz = dir.join("QStar-9.9.9-linux-x64.tar.gz");
        assert!(crate::util::cmd("tar").arg("-czf").arg(&tgz).arg("-C").arg(dir.join("build")).arg("qstar").status().unwrap().success());
        let sha = format!("{}  QStar-9.9.9-linux-x64.tar.gz\n", sha256(&tgz).unwrap());
        let base = serve(vec![("/tgz", std::fs::read(&tgz).unwrap()), ("/sha", sha.into_bytes()), ("/bad", format!("{}  x\n", "0".repeat(64)).into_bytes())]);

        let share = dir.join("share");
        let installed = share.join("qstar");
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join("qstar"), b"old program").unwrap();
        std::fs::write(installed.join(LINUX_MARKER), b"").unwrap();
        let version_of = |p: &Path| Some(if std::fs::read(p).ok()? == b"new program" { "9.9.9".to_string() } else { "0.1.0".to_string() });

        // A wrong checksum or version leaves the installed copy alone.
        let bad = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/tgz"), sha: format!("{base}/bad") };
        assert!(install_linux_with(&bad, &installed, version_of).unwrap_err().contains("checksum"));
        let wrong = Release { version: "9.9.8".into(), page: String::new(), zip: format!("{base}/tgz"), sha: format!("{base}/sha") };
        assert!(install_linux_with(&wrong, &installed, version_of).unwrap_err().contains("isn't QStar 9.9.8"));
        assert_eq!(std::fs::read(installed.join("qstar")).unwrap(), b"old program");

        let release = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/tgz"), sha: format!("{base}/sha") };
        install_linux_with(&release, &installed, version_of).unwrap();
        assert_eq!(std::fs::read(installed.join("qstar")).unwrap(), b"new program");
        assert_eq!(std::fs::read(installed.join("qstar.png")).unwrap(), b"icon");
        let left: Vec<_> = std::fs::read_dir(&share).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("qstar")], "no staging or backup left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows: a release zip's QStar.exe replaces the running one. A real
    /// running program stands in for QStar (Windows won't delete a running
    /// program, but lets it be renamed); "--version" is read from a file
    /// beside the stand-in.
    #[test]
    #[cfg(windows)]
    fn replaces_the_running_exe() {
        let dir = scratch("exe");
        let build = dir.join("build");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join("QStar.exe"), b"new program").unwrap();
        let zip_path = dir.join("QStar-9.9.9-windows-x64.zip");
        let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("tar.exe");
        assert!(crate::util::cmd(&tar).arg("-a").arg("-cf").arg(&zip_path).arg("-C").arg(&build).arg("QStar.exe").status().unwrap().success());
        let sha = format!("{}  QStar-9.9.9-windows-x64.zip\n", sha256(&zip_path).unwrap());
        let base = serve(vec![("/zip", std::fs::read(&zip_path).unwrap()), ("/sha", sha.into_bytes()), ("/bad", format!("{}  x\n", "0".repeat(64)).into_bytes())]);

        let installed = dir.join("app");
        std::fs::create_dir_all(&installed).unwrap();
        let exe = installed.join("QStar.exe");
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        std::fs::copy(system.join("PING.EXE"), &exe).unwrap();
        let mut running = crate::util::cmd(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let version_of = |p: &Path| Some(if std::fs::read(p).ok()? == b"new program" { "9.9.9".to_string() } else { "0.1.0".to_string() });

        // A wrong checksum or version leaves the program alone.
        let bad = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/zip"), sha: format!("{base}/bad") };
        assert!(install_exe_with(&bad, &exe, version_of).unwrap_err().contains("checksum"));
        let wrong = Release { version: "9.9.8".into(), page: String::new(), zip: format!("{base}/zip"), sha: format!("{base}/sha") };
        assert!(install_exe_with(&wrong, &exe, version_of).unwrap_err().contains("isn't QStar 9.9.8"));
        assert_ne!(std::fs::read(&exe).unwrap(), b"new program");

        let release = Release { version: "9.9.9".into(), page: String::new(), zip: format!("{base}/zip"), sha: format!("{base}/sha") };
        assert!(running.try_wait().unwrap().is_none(), "the stand-in should still be running");
        install_exe_with(&release, &exe, version_of).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new program");
        assert!(replaced_exe(&exe).is_file(), "the running copy was moved aside");
        let mut left: Vec<_> = std::fs::read_dir(&installed).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, vec![std::ffi::OsString::from("QStar.exe"), std::ffi::OsString::from("QStar.old.exe")]);
        let _ = running.kill();
        let _ = running.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
