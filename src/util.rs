/// The PATH for programs QStar starts. Apps launched from Finder or the Dock
/// get a minimal one, so this is the login shell's, asked once and kept until
/// [`forget_tools`], plus the folders tools are commonly installed in.
///
/// Windows has no login shell to ask. A program keeps the PATH it started
/// with, so what an installer added since then is read from the registry.
#[cfg(windows)]
pub fn login_path() -> String {
    let mut path = std::env::var("PATH").unwrap_or_default();
    for added in [registry_path(true), registry_path(false)].into_iter().flatten() {
        for dir in added.split(';') {
            add_folder(&mut path, dir);
        }
    }
    with_kits(path)
}

/// The Machine (or User) PATH in the registry, its `%NAME%`s filled in.
#[cfg(windows)]
fn registry_path(machine: bool) -> Option<String> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(key: isize, subkey: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut u16, bytes: *mut u32) -> i32;
    }
    const REG_SZ: u32 = 0x2;
    const REG_EXPAND_SZ: u32 = 0x4;
    // HKEY_LOCAL_MACHINE and HKEY_CURRENT_USER.
    let (key, sub) = if machine {
        (0x8000_0002_u32 as i32 as isize, "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment")
    } else {
        (0x8000_0001_u32 as i32 as isize, "Environment")
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (sub, name) = (wide(sub), wide("Path"));
    // The longest value an environment variable can have.
    let mut buffer = vec![0u16; 32 * 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: both names end in 0, and `bytes` is the buffer's size.
    let status = unsafe { RegGetValueW(key, sub.as_ptr(), name.as_ptr(), REG_SZ | REG_EXPAND_SZ, std::ptr::null_mut(), buffer.as_mut_ptr(), &mut bytes) };
    if status != 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer[..bytes as usize / 2]);
    Some(text.trim_end_matches('\0').to_string())
}

/// `path` with the folders of the languages QStar set up, at the end: your
/// own tools always win. Only one that a stand-in would hide (macOS's
/// `python3` without Apple's tools, Windows' Store shortcuts) goes before it.
fn with_kits(path: String) -> String {
    let kits = crate::kits::folders();
    if kits.is_empty() {
        return path;
    }
    let real = |bin: &str| candidates_in(&path, bin).into_iter().any(|p| p.is_file() && !is_apple_stand_in(&p) && !(cfg!(windows) && crate::runner::is_store_python_stub(&p)));
    let kits: Vec<(String, bool)> = kits
        .into_iter()
        .map(|(name, dir)| {
            let hidden = match name {
                "python" if cfg!(windows) => !real("python"),
                "python" => MAC && !real("python3"),
                // Apple's /usr/bin/java only starts an installed JDK.
                "java" => MAC && !mac_has_java() && !candidates_in(&path, "java").iter().any(|p| p.is_file() && !p.starts_with("/usr/bin")),
                _ => false,
            };
            (dir.to_string_lossy().to_string(), hidden)
        })
        .collect();
    add_kits(&path, &kits)
}

/// Whether a JDK is installed where Apple's `java` looks.
fn mac_has_java() -> bool {
    let holds = |dir: std::path::PathBuf| std::fs::read_dir(dir.join("Library/Java/JavaVirtualMachines")).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().join("Contents/Home").is_dir())));
    holds("/".into()) || dirs::home_dir().is_some_and(holds)
}

/// `kits` (each with whether a stand-in would hide it) added to `path`.
fn add_kits(path: &str, kits: &[(String, bool)]) -> String {
    let separator = if cfg!(windows) { ";" } else { ":" };
    let stand_ins = |dir: &str| if cfg!(windows) { dir.trim_end_matches('\\').to_ascii_lowercase().ends_with("microsoft\\windowsapps") } else { MAC && dir == "/usr/bin" };
    let mut dirs: Vec<&str> = path.split(separator).filter(|d| !kits.iter().any(|(k, _)| k == d)).collect();
    let at = dirs.iter().position(|d| stand_ins(d)).unwrap_or(dirs.len());
    dirs.splice(at..at, kits.iter().filter(|(_, hidden)| *hidden).map(|(k, _)| k.as_str()));
    dirs.extend(kits.iter().filter(|(_, hidden)| !hidden).map(|(k, _)| k.as_str()));
    dirs.join(separator)
}

/// Add `dir` at the end of `path`, unless it's empty or there already.
fn add_folder(path: &mut String, dir: &str) {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let same = |p: &str| if cfg!(windows) { p.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\')) } else { p == dir };
    if dir.is_empty() || path.split(separator).any(same) {
        return;
    }
    if !path.is_empty() {
        path.push(separator);
    }
    path.push_str(dir);
}

/// Where the installed program `bin` is on [`login_path`]. A stand-in that
/// only offers to install it doesn't count.
pub fn find_program(bin: &str) -> Option<std::path::PathBuf> {
    path_candidates(bin).into_iter().find(|p| p.is_file() && !is_apple_stand_in(p))
}

/// macOS has `python3`, `git`, `cc` and more in /usr/bin from the start, but
/// until Apple's Command Line Tools are installed they only open a dialog
/// that offers them. Starting one from the background would show that
/// dialog out of nowhere.
pub fn is_apple_stand_in(program: &std::path::Path) -> bool {
    const TOOLS: &[&str] = &[
        "python3", "pip3", "cc", "c++", "gcc", "g++", "clang", "clang++", "clangd", "make", "git", "swift", "swiftc", "sourcekit-lsp", "lldb", "lldb-dap", "ld", "ar",
        "nm", "m4", "flex", "bison",
    ];
    cfg!(target_os = "macos")
        && program.parent() == Some(std::path::Path::new("/usr/bin"))
        && program.file_name().and_then(|n| n.to_str()).is_some_and(|n| TOOLS.contains(&n))
        && !apple_tools()
}

/// Whether Xcode or the Command Line Tools are there (what `xcode-select -p`
/// looks at, without starting a program for it).
pub fn apple_tools() -> bool {
    std::env::var_os("DEVELOPER_DIR").is_some()
        || ["/var/db/xcode_select_link", "/Applications/Xcode.app/Contents/Developer", "/Library/Developer/CommandLineTools/usr/bin"]
            .iter()
            .any(|p| std::path::Path::new(p).is_dir())
}

/// Look for tools afresh from now on: one may have just been installed.
/// Asks the login shell, which can take a second or more, so never call this
/// on the thread that draws. Until it answers, others keep the old PATH.
pub fn forget_tools() {
    #[cfg(not(windows))]
    {
        let fresh = shell_path();
        *SHELL_PATH.lock().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
    }
    crate::formatter::forget_tools();
    crate::lsp::forget_servers();
}

/// Where `bin` would be on `login_path()`: each folder in turn, and on
/// Windows also as `bin.exe`, `bin.cmd` and `bin.bat`.
pub fn path_candidates(bin: &str) -> Vec<std::path::PathBuf> {
    candidates_in(&login_path(), bin)
}

fn candidates_in(path: &str, bin: &str) -> Vec<std::path::PathBuf> {
    let names: Vec<String> = if cfg!(windows) && std::path::Path::new(bin).extension().is_none() {
        ["exe", "cmd", "bat"].iter().map(|e| format!("{bin}.{e}")).chain(std::iter::once(bin.to_string())).collect()
    } else {
        vec![bin.to_string()]
    };
    std::env::split_paths(path)
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)).collect::<Vec<_>>())
        .collect()
}

#[cfg(not(windows))]
static SHELL_PATH: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(not(windows))]
pub fn login_path() -> String {
    // Held while the shell is asked, so callers at the same time wait for
    // the one answer.
    let mut known = SHELL_PATH.lock().unwrap_or_else(|e| e.into_inner());
    let mut path = known.get_or_insert_with(shell_path).clone();
    drop(known);
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        add_folder(&mut path, dir);
    }
    // Where rustup, pip, npm, dotnet and go put programs, for shells whose
    // profile doesn't say so (fish, a login before the tool was installed).
    if let Some(home) = std::env::var_os("HOME") {
        for dir in [".cargo/bin", ".local/bin", ".dotnet/tools", "go/bin"] {
            let dir = std::path::Path::new(&home).join(dir);
            if dir.is_dir() {
                add_folder(&mut path, &dir.to_string_lossy());
            }
        }
    }
    if std::path::Path::new("/usr/local/go/bin").is_dir() {
        add_folder(&mut path, "/usr/local/go/bin");
    }
    with_kits(path)
}

/// The PATH your login shell sets up.
#[cfg(not(windows))]
fn shell_path() -> String {
    let shell = user_shell();
    crate::util::cmd(&shell)
        .args(["-ilc", "printf '%s' \"$PATH\""])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
}

/// The shell to use when `$SHELL` isn't set: zsh is the Mac's, bash is
/// what Linux Mint and Ubuntu give every user.
#[cfg(not(windows))]
pub fn default_shell() -> &'static str {
    if MAC { "/bin/zsh" } else { "/bin/bash" }
}

/// Your shell, `$SHELL`, unless it names a program that isn't there.
#[cfg(not(windows))]
pub fn user_shell() -> String {
    let there = |s: &String| !s.is_empty() && (!s.contains('/') || std::path::Path::new(s).is_file());
    std::env::var("SHELL").ok().filter(there).unwrap_or_else(|| default_shell().into())
}

/// Whether this is the Mac build. Everywhere else the Mac's ⌘ is Ctrl.
pub const MAC: bool = cfg!(target_os = "macos");

/// How messages name the computer QStar runs on.
pub const THIS_COMPUTER: &str = if MAC {
    "this Mac"
} else if cfg!(windows) {
    "this PC"
} else {
    "this computer"
};

/// Show `path` in the system's file manager, selected where it can be.
pub fn reveal(path: &std::path::Path) {
    let result = if MAC {
        crate::util::cmd("open").arg("-R").arg(path).spawn().map(drop)
    } else if cfg!(windows) {
        // `explorer /select,"C:\a b\c.txt"`: one argument, quoted as a whole.
        let mut cmd = crate::util::cmd("explorer.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            cmd.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        cmd.spawn().map(drop)
    } else {
        reveal_linux(path)
    };
    if let Err(e) = result {
        log::warn!("couldn't show {} in the file manager: {e}", path.display());
    }
}

/// Linux: ask the file manager (Nemo, Nautilus, Dolphin, Caja…) to select
/// the file through the freedesktop FileManager1 interface; without one,
/// open the folder it's in.
fn reveal_linux(path: &std::path::Path) -> std::io::Result<()> {
    let uri = format!("file://{}", percent_encode_path(&path.to_string_lossy()));
    let selected = crate::util::cmd("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{uri}"))
        .arg("string:")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if selected {
        return Ok(());
    }
    let folder = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
    crate::util::cmd("xdg-open").arg(folder).spawn().map(drop)
}

/// A path as it goes in a `file://` URI: everything but unreserved
/// characters and `/` percent-encoded (a comma would end dbus-send's array).
fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What the file manager is called here, for "Reveal in …" menus.
pub const FILE_MANAGER: &str = if MAC {
    "Reveal in Finder"
} else if cfg!(windows) {
    "Show in File Explorer"
} else {
    "Show in Files"
};

pub fn human_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / 1024. / 1024.)
    }
}

/// Whether `path` itself (a symlink is judged as the link, not its target)
/// belongs to the user running QStar. Used before running a tool found by
/// walking up from a file: on a shared Mac anyone can create `/tmp/...` or
/// `/Users/Shared/...`, and nothing another user put there may run as you.
#[cfg(unix)]
pub fn owned_by_me(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.uid() == my_uid())
}

/// Windows: ownership lives in ACLs, not a uid. Accept what's inside the
/// user's own profile folder, which other users can't write to.
#[cfg(not(unix))]
pub fn owned_by_me(path: &std::path::Path) -> bool {
    // Compared as real paths: `C:\Users\RUNNER~1\…` is the same folder as
    // `C:\Users\runneradmin\…`. The path itself isn't followed if it's a link.
    let real = |p: &std::path::Path| dunce::canonicalize(p).ok();
    let parent = path.parent().and_then(real).map(|p| path.file_name().map_or(p.clone(), |n| p.join(n)));
    std::fs::symlink_metadata(path).is_ok()
        && dirs::home_dir().and_then(|h| real(&h)).is_some_and(|home| parent.is_some_and(|p| p.starts_with(home)))
}

/// Like [`owned_by_me`], for what `path` finally points to (symlinks
/// followed): the program a `node_modules/.bin` link runs, say.
#[cfg(unix)]
pub fn target_owned_by_me(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).is_ok_and(|m| m.uid() == my_uid())
}

#[cfg(not(unix))]
pub fn target_owned_by_me(path: &std::path::Path) -> bool {
    dunce::canonicalize(path).is_ok_and(|p| owned_by_me(&p))
}

#[cfg(unix)]
fn my_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// Whether `url` is a web (`http`, `https`) or mail (`mailto`) link: the
/// only kinds QStar opens from text it displays. A `file://` link or another
/// app's URL scheme could launch a program or a script on this Mac, and that
/// text can come from an untrusted file, or from an AI model that a file
/// told what to write.
pub fn is_web_link(url: &str) -> bool {
    let Some((scheme, rest)) = url.trim().split_once(':') else { return false };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest.len() > 2 && rest.starts_with("//"),
        "mailto" => !rest.is_empty(),
        _ => false,
    }
}

/// Link clicks in AI answers and Markdown previews: like the default
/// handler (left or middle click, keyboard, a tap that isn't a long press),
/// but only web and mail links open.
pub fn on_link_click(url: &gpui_kit::SharedString, event: &gpui_kit::ClickEvent, _: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let activated = match event {
        gpui_kit::ClickEvent::Mouse(click) => {
            matches!(click.up.button, gpui_kit::MouseButton::Left | gpui_kit::MouseButton::Middle)
        }
        gpui_kit::ClickEvent::Keyboard(_) => true,
        gpui_kit::ClickEvent::Touch(click) => !click.long_press,
    };
    if activated && is_web_link(url) {
        cx.open_url(url.trim());
    } else if activated {
        log::warn!("not opening a non-web link: {}", url.chars().take(200).collect::<String>());
    }
}

#[cfg(test)]
mod tests {
    /// A program started from a thread that blocks signals (as QStar's
    /// background threads do) still gets them: SIGINT ends it.
    #[core::prelude::v1::test]
    #[cfg(unix)]
    fn children_start_with_signals_unblocked() {
        let out = std::thread::spawn(|| unsafe {
            let mut all: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, std::ptr::null_mut());
            let blocked = std::process::Command::new("/bin/sh").args(["-c", "kill -INT $$; echo survived"]).output().unwrap();
            let ours = super::cmd("/bin/sh").args(["-c", "kill -INT $$; echo survived"]).output().unwrap();
            (String::from_utf8_lossy(&blocked.stdout).to_string(), String::from_utf8_lossy(&ours.stdout).to_string())
        })
        .join()
        .unwrap();
        assert_eq!(out.0.trim(), "survived", "a plain spawn inherits the blocked mask (the bug this guards against)");
        assert_eq!(out.1.trim(), "", "cmd() unblocks signals, so SIGINT ends the shell");
    }

    /// Git and the language servers once came with black windows.
    #[core::prelude::v1::test]
    #[cfg(windows)]
    fn programs_open_no_console_window() {
        let script = "Add-Type -Namespace Check -Name Con -MemberDefinition '[DllImport(\"kernel32.dll\")] public static extern System.IntPtr GetConsoleWindow();'; [Check.Con]::GetConsoleWindow().ToInt64()";
        let out = super::cmd("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", script]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0", "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn kits_come_after_your_tools_unless_a_stand_in_hides_them() {
        let kits = [("/k/python/bin".to_string(), true), ("/k/go/bin".to_string(), false)];
        if cfg!(windows) {
            let path = r"C:\nodejs;C:\Users\me\AppData\Local\Microsoft\WindowsApps;C:\x";
            assert_eq!(super::add_kits(path, &kits), r"C:\nodejs;/k/python/bin;C:\Users\me\AppData\Local\Microsoft\WindowsApps;C:\x;/k/go/bin");
            return;
        }
        let path = "/opt/homebrew/bin:/usr/bin:/k/go/bin:/usr/local/go/bin";
        let want = if super::MAC { "/opt/homebrew/bin:/k/python/bin:/usr/bin:/usr/local/go/bin:/k/go/bin" } else { "/opt/homebrew/bin:/usr/bin:/usr/local/go/bin:/k/python/bin:/k/go/bin" };
        assert_eq!(super::add_kits(path, &kits), want);
        assert_eq!(super::add_kits(want, &kits), want, "twice is the same as once");
    }

    use super::is_web_link;

    #[test]
    fn only_web_and_mail_links_open() {
        for ok in ["https://example.com", "http://localhost:3000/x", "HTTPS://Example.com", " https://a.b ", "mailto:me@example.com"] {
            assert!(is_web_link(ok), "{ok}");
        }
        for bad in [
            "file:///Applications/Calculator.app",
            "file:///Users/me/repo/run.command",
            "javascript:alert(1)",
            "qstar://open?p=/tmp",
            "x-apple.systempreferences:com.apple.preference.security",
            "ssh://host",
            "vscode://file/x",
            "https:",
            "https:x",
            "mailto:",
            "docs/readme.md",
            "/etc/passwd",
            "\u{0}https://a.b",
            "",
        ] {
            assert!(!is_web_link(bad), "{bad:?}");
        }
    }
}

/// A key binding as written for the Mac (`cmd-s`), for this computer: on
/// Windows and Linux `cmd` (which GPUI reads as the Windows or Super key)
/// becomes `ctrl`. Each binding is converted once, so this is fine to call
/// while drawing.
pub fn shortcut(binding: &'static str) -> &'static str {
    if MAC {
        return binding;
    }
    use std::{collections::HashMap, sync::Mutex};
    static SEEN: std::sync::OnceLock<Mutex<HashMap<&'static str, &'static str>>> = std::sync::OnceLock::new();
    let mut seen = SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    seen.entry(binding).or_insert_with(|| Box::leak(binding.replace("cmd-", "ctrl-").into_boxed_str()))
}

/// A `Command` whose program opens no window on Windows, and elsewhere starts
/// with no signals blocked. QStar's
/// background threads (Grand Central Dispatch workers) block signals and a
/// child inherits that mask: a program that waits for its own children
/// (`dotnet build`, `make`…) never hears them exit and hangs, and Ctrl-C or
/// Stop (SIGINT, SIGTERM) can't reach it. A shell that starts QStar in the
/// background has it ignore Ctrl-C, which a child would inherit as well.
pub fn cmd(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);
    // QStar is not a console program, so Windows opens a console window for
    // every one it starts: black windows for git, and one that stays for each
    // language server, which goes when that is closed. (Another call of
    // `creation_flags` replaces this one: pass both there.)
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    // `pre_exec` makes std fork() instead of posix_spawn(). On macOS the
    // child side of fork() runs libnotify's fork handler, which needs
    // libnotify's per-process state set up (once, on first use). If another
    // thread is part way through setting it up at that moment, the child
    // finds it half done and aborts before exec ("crashed on child side of
    // fork pre-exec" in its crash report), which looks like the program
    // dying of SIGKILL before it ran. Set it up before the first fork, so
    // the set-up can never be caught half done.
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn notify_is_valid_token(token: libc::c_int) -> bool;
        }
        static NOTIFY_READY: std::sync::Once = std::sync::Once::new();
        // SAFETY: no preconditions; any token can be asked about.
        NOTIFY_READY.call_once(|| unsafe {
            notify_is_valid_token(0);
        });
    }
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt as _;
        // Only async-signal-safe calls between fork and exec.
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGQUIT, libc::SIG_DFL);
            Ok(())
        });
    }
    command
}

/// A string kept for the life of the app, once per distinct text (for APIs
/// that want `&'static str`, like key parsing of user-chosen shortcuts).
pub fn intern(text: &str) -> &'static str {
    use std::{collections::HashSet, sync::Mutex};
    static SEEN: std::sync::OnceLock<Mutex<HashSet<&'static str>>> = std::sync::OnceLock::new();
    let mut seen = SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = seen.get(text) {
        return s;
    }
    let s: &'static str = Box::leak(text.to_string().into_boxed_str());
    seen.insert(s);
    s
}

/// [`shortcut`] for a binding made at run time (an extension's).
pub fn shortcut_in(binding: &str) -> String {
    if MAC { binding.to_string() } else { binding.replace("cmd-", "ctrl-") }
}

/// Shortcut names in text (tooltips, hints) for this computer: the Mac's
/// `⇧⌘P` is `Ctrl+Shift+P` on Windows and Linux. Each text is converted once.
pub fn keys(text: &'static str) -> &'static str {
    if MAC {
        return text;
    }
    use std::{collections::HashMap, sync::Mutex};
    static SEEN: std::sync::OnceLock<Mutex<HashMap<&'static str, &'static str>>> = std::sync::OnceLock::new();
    let mut seen = SEEN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    seen.entry(text).or_insert_with(|| Box::leak(ctrl_keys(text).into_boxed_str()))
}

/// [`keys`] for text made at run time.
pub fn keys_in(text: &str) -> String {
    if MAC { text.to_string() } else { ctrl_keys(text) }
}

fn ctrl_keys(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    for c in text.chars() {
        match c {
            '⌘' | '⌃' => ctrl = true,
            '⌥' => alt = true,
            '⇧' => shift = true,
            _ => {
                for (on, name) in [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")] {
                    if on {
                        out.push_str(name);
                    }
                }
                let held = ctrl || alt || shift;
                (ctrl, alt, shift) = (false, false, false);
                match c {
                    '↩' if held => out.push_str("Enter"),
                    _ => out.push(c),
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod key_names {
    #[test]
    fn mac_shortcuts_read_as_windows_ones() {
        let w = super::ctrl_keys;
        assert_eq!(w("⇧⌘P"), "Ctrl+Shift+P");
        assert_eq!(w("Inspector  ⌥⌘I"), "Inspector  Ctrl+Alt+I");
        assert_eq!(w("Source Control  ⌃⇧G"), "Source Control  Ctrl+Shift+G");
        assert_eq!(w("Message (⌘↩ to commit)"), "Message (Ctrl+Enter to commit)");
        assert_eq!(w("⌘K ⌘\\"), "Ctrl+K Ctrl+\\");
        assert_eq!(w("⌥↑ ⌥↓"), "Alt+↑ Alt+↓");
        assert_eq!(w("Step Out (⇧F11)"), "Step Out (Shift+F11)");
        assert_eq!(w("Settings  ⌘,"), "Settings  Ctrl+,");
        assert_eq!(w("no keys here ↩"), "no keys here ↩");
        assert_eq!(super::shortcut("f5"), "f5");
    }

    #[test]
    fn bindings_use_ctrl_off_the_mac() {
        let want = if super::MAC { "cmd-alt-w" } else { "ctrl-alt-w" };
        assert_eq!(super::shortcut("cmd-alt-w"), want);
        assert_eq!(super::shortcut_in("cmd-alt-w"), want);
        assert_eq!(super::keys_in("⌘S"), if super::MAC { "⌘S" } else { "Ctrl+S" });
    }

    #[test]
    fn file_uris_for_the_file_manager() {
        assert_eq!(super::percent_encode_path("/home/me/My Code/a,b#1.rs"), "/home/me/My%20Code/a%2Cb%231.rs");
        assert_eq!(super::percent_encode_path("/tmp/café"), "/tmp/caf%C3%A9");
    }
}

/// `canonicalize`, without the `\\?\` prefix Windows' version adds (the
/// paths QStar keeps elsewhere, and many programs, don't have it). The same
/// as std's on other systems.
pub trait Canonical {
    fn canon(&self) -> std::io::Result<std::path::PathBuf>;
}

impl Canonical for std::path::Path {
    fn canon(&self) -> std::io::Result<std::path::PathBuf> {
        dunce::canonicalize(self)
    }
}

/// Bring QStar to the front. Linux has no such thing for an app (each
/// window is raised on its own), and GPUI logs that on every call there.
pub fn activate_app(cx: &mut gpui_kit::App) {
    if !cfg!(target_os = "linux") {
        cx.activate(true);
    }
}
