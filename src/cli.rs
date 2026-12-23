//! The `qstar` terminal command: a small launcher script installed into
//! /usr/local/bin that hands paths to the running app (or starts it).

use std::path::{Path, PathBuf};

pub const TARGET: &str = "/usr/local/bin/qstar";
const MARKER: &str = "QStar command line launcher";

const SCRIPT: &str = r#"#!/bin/sh
# QStar command line launcher (installed by QStar; safe to delete).
APP=@APP@
if [ "$APP" = "@BUNDLE@" ]; then
  # Inside QStar.app/Contents/Resources (linked by Homebrew): find the app
  # from this script's real location.
  self="$0"
  while [ -L "$self" ]; do
    target="$(readlink "$self")"
    case "$target" in /*) self="$target" ;; *) self="$(dirname "$self")/$target" ;; esac
  done
  APP="$(cd "$(dirname "$self")/../.." 2>/dev/null && pwd -P)"
fi
if [ ! -d "$APP" ]; then
  APP="$(mdfind 'kMDItemCFBundleIdentifier == "dev.qstar.app"' 2>/dev/null | head -n 1)"
fi
if [ -z "$APP" ] || [ ! -d "$APP" ]; then
  echo "qstar: QStar.app not found" >&2
  exit 1
fi

usage() {
  cat <<'USAGE'
Usage: qstar [options] [paths...]

  qstar                 bring QStar to the front
  qstar .               open the current folder (new window unless the front one is empty)
  qstar file.py         open a file in the front window
  qstar file.py:12:5    open a file at line 12, column 5
  qstar new.md          open a tab for a file that doesn't exist yet

Options:
  -n, --new-window      open in a new window
  -v, --version         print the version
  -h, --help            show this help
USAGE
}

enc() {
  printf '%s' "$1" | sed -e 's/%/%25/g' -e 's/ /%20/g' -e 's/#/%23/g' -e 's/?/%3F/g' \
    -e 's/&/%26/g' -e 's/=/%3D/g' -e 's/+/%2B/g'
}

# Everything goes to QStar as one ordered request: qstar://open?n=1&g=12:5&p=/path
url="qstar://open?"

for arg do
  shift
  case "$arg" in
    -h|--help) usage; exit 0 ;;
    -v|--version) defaults read "$APP/Contents/Info" CFBundleShortVersionString 2>/dev/null || echo unknown; exit 0 ;;
    -n|--new-window) url="${url}n=1&"; continue ;;
    -?*) echo "qstar: unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
  path="$arg"; line=""; col=""
  if [ ! -e "$path" ]; then
    case "$path" in
      *:[0-9]*:[0-9]*) col="${path##*:}"; rest="${path%:*}"; line="${rest##*:}"; base="${rest%:*}" ;;
      *:[0-9]*) line="${path##*:}"; base="${path%:*}" ;;
    esac
    case "$line$col" in
      ''|*[!0-9]*) line=""; col="" ;;
      *) path="$base" ;;
    esac
  fi
  if [ -d "$path" ]; then
    abs="$(cd "$path" && pwd -P)"
  else
    dir="$(dirname "$path")"
    if [ ! -d "$dir" ]; then
      echo "qstar: $dir: no such folder" >&2
      continue
    fi
    abs="$(cd "$dir" && pwd -P)/$(basename "$path")"
  fi
  [ -n "$line" ] && url="${url}g=$line:${col:-1}&"
  url="${url}p=$(enc "$abs")&"
done

if [ "$url" = "qstar://open?" ]; then
  exec open -a "$APP"
fi
exec open -a "$APP" "${url%&}"
"#;

/// Windows: a batch file in a folder Windows puts on PATH, which starts
/// QStar.exe with the arguments (QStar hands them to the copy already
/// running). `start` returns at once, as `open` does on macOS.
const WINDOWS_SCRIPT: &str = "@echo off\r
rem QStar command line launcher (installed by QStar; safe to delete).\r
setlocal\r
set \"QSTAR=@EXE@\"\r
if not exist \"%QSTAR%\" (\r
  echo qstar: QStar.exe isn't at %QSTAR% any more. Install the command again from QStar. 1>&2\r
  exit /b 1\r
)\r
if /i \"%~1\"==\"-h\" goto usage\r
if /i \"%~1\"==\"--help\" goto usage\r
if /i \"%~1\"==\"-v\" goto version\r
if /i \"%~1\"==\"--version\" goto version\r
start \"\" \"%QSTAR%\" %*\r
exit /b 0\r
\r
:version\r
for /f \"usebackq delims=\" %%v in (`\"\"%QSTAR%\" --version\"`) do echo %%v\r
exit /b 0\r
\r
:usage\r
echo Usage: qstar [options] [paths...]\r
echo.\r
echo   qstar                 bring QStar to the front\r
echo   qstar .               open the current folder\r
echo   qstar file.py         open a file in the front window\r
echo   qstar file.py:12:5    open a file at line 12, column 5\r
echo.\r
echo Options:\r
echo   -n, --new-window      open in a new window\r
echo   -v, --version         print the version\r
echo   -h, --help            show this help\r
exit /b 0\r
";

/// Linux: a script in ~/.local/bin (which Linux Mint and Ubuntu put on
/// PATH) that starts QStar with the arguments, apart from the terminal so
/// it returns at once; QStar hands them to the copy already running.
const LINUX_SCRIPT: &str = r#"#!/bin/sh
# QStar command line launcher (installed by QStar; safe to delete).
QSTAR=@EXE@
if [ ! -x "$QSTAR" ]; then
  echo "qstar: QStar isn't at $QSTAR any more. Install it again: https://github.com/sathwik-e/qstar#linux" >&2
  exit 1
fi
case "$1" in
  -h|--help)
    cat <<'USAGE'
Usage: qstar [options] [paths...]

  qstar                 bring QStar to the front
  qstar .               open the current folder
  qstar file.py         open a file in the front window
  qstar file.py:12:5    open a file at line 12, column 5

Options:
  -n, --new-window      open in a new window
  -v, --version         print the version
  -h, --help            show this help
USAGE
    exit 0 ;;
  -v|--version) exec "$QSTAR" --version ;;
esac
for arg do
  case "$arg" in
    -n|--new-window) ;;
    -?*) echo "qstar: unknown option: $arg (qstar --help lists the options)" >&2; exit 2 ;;
  esac
done
if command -v setsid >/dev/null 2>&1; then
  setsid "$QSTAR" "$@" </dev/null >/dev/null 2>&1 &
else
  nohup "$QSTAR" "$@" </dev/null >/dev/null 2>&1 &
fi
"#;

/// The Linux launcher for `exe`.
pub fn linux_script(exe: &Path) -> String {
    LINUX_SCRIPT.replace("@EXE@", &sh_quote(&exe.to_string_lossy()))
}

/// The Windows launcher for `exe` (`%` doubled, as batch files need).
pub fn windows_script(exe: &Path) -> String {
    WINDOWS_SCRIPT.replace("@EXE@", &exe.to_string_lossy().replace('%', "%%"))
}

/// Where the launcher goes: /usr/local/bin on macOS; on Windows the
/// WindowsApps folder in the user's profile, which Windows keeps on PATH;
/// on Linux ~/.local/bin.
pub fn target() -> PathBuf {
    if cfg!(windows) {
        dirs::data_local_dir().unwrap_or_default().join("Microsoft").join("WindowsApps").join("qstar.cmd")
    } else if cfg!(target_os = "linux") {
        dirs::home_dir().unwrap_or_default().join(".local").join("bin").join("qstar")
    } else {
        PathBuf::from(TARGET)
    }
}

/// The script with the app's location filled in, single-quoted: inside
/// double quotes the shell would still run `$(…)` or backticks in the path.
pub fn script(app: &Path) -> String {
    SCRIPT.replace("@APP@", &sh_quote(&app.to_string_lossy()))
}

/// The copy shipped inside the app (Contents/Resources/qstar), which finds
/// the app from its own location, so a symlink to it works from anywhere.
pub fn bundled_script() -> String {
    SCRIPT.replace("@APP@", "'@BUNDLE@'")
}

/// The .app bundle we're running from, or the installed one.
pub fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
        .or_else(|| Some(PathBuf::from("/Applications/QStar.app")).filter(|p| p.is_dir()))
}

/// Whether `TARGET` is missing or a launcher we installed (never clobber
/// someone else's `qstar`).
fn ours_or_free(target: &Path) -> bool {
    match std::fs::read_to_string(target) {
        Ok(text) => text.contains(MARKER),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn applescript_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Run a shell command with an administrator password prompt (macOS shows
/// its own dialog; QStar never sees the password).
fn run_as_admin(command: &str, prompt: &str) -> Result<(), String> {
    let script = format!(
        "do shell script {} with prompt {} with administrator privileges",
        applescript_quote(command),
        applescript_quote(prompt)
    );
    let out = crate::util::cmd("osascript").args(["-e", &script]).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.contains("-128") { "Cancelled.".into() } else { err })
    }
}

/// Install the launcher. Returns where it went.
pub fn install() -> Result<PathBuf, String> {
    if cfg!(windows) {
        // The Store package brings its own `qstar` (an app execution alias,
        // qstar.exe in the same WindowsApps folder), which survives updates.
        if crate::package::is_store() {
            return Ok(target().with_file_name("qstar.exe"));
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        return install_windows(&target(), &exe);
    }
    if cfg!(target_os = "linux") {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        return install_script(&target(), &linux_script(&exe));
    }
    let app = app_bundle().ok_or("Couldn't find QStar.app. Move it to /Applications first.")?;
    install_to(Path::new(TARGET), &app, true)
}

pub fn install_windows(target: &Path, exe: &Path) -> Result<PathBuf, String> {
    install_script(target, &windows_script(exe))
}

/// Write the launcher `text` to `target` (runnable), unless something that
/// isn't QStar's is already there.
fn install_script(target: &Path, text: &str) -> Result<PathBuf, String> {
    if !ours_or_free(target) {
        return Err(format!("{} already exists and isn't QStar's; leaving it alone.", target.display()));
    }
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(target, text).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    Ok(target.to_path_buf())
}

pub fn install_to(target: &Path, app: &Path, allow_admin: bool) -> Result<PathBuf, String> {
    if !ours_or_free(target) {
        return Err(format!("{} already exists and isn't QStar's; leaving it alone.", target.display()));
    }
    let text = script(app);
    let direct = (|| -> std::io::Result<()> {
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(target, &text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    })();
    match direct {
        Ok(()) => Ok(target.to_path_buf()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && allow_admin => {
            let tmp = std::env::temp_dir().join(format!("qstar-cli-{}", std::process::id()));
            std::fs::write(&tmp, &text).map_err(|e| e.to_string())?;
            let dir = target.parent().unwrap_or(Path::new("/usr/local/bin"));
            let cmd = format!(
                "mkdir -p {} && cp {} {} && chmod 755 {}",
                sh_quote(&dir.to_string_lossy()),
                sh_quote(&tmp.to_string_lossy()),
                sh_quote(&target.to_string_lossy()),
                sh_quote(&target.to_string_lossy())
            );
            let result = run_as_admin(&cmd, "QStar wants to install the 'qstar' command.");
            let _ = std::fs::remove_file(&tmp);
            result.map(|_| target.to_path_buf())
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn uninstall() -> Result<(), String> {
    let target = &target();
    if !target.exists() {
        return Ok(());
    }
    if !ours_or_free(target) {
        return Err(format!("{} isn't QStar's; leaving it alone.", target.display()));
    }
    match std::fs::remove_file(target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            run_as_admin(&format!("rm -f {}", sh_quote(TARGET)), "QStar wants to remove the 'qstar' command.")
        }
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Linux launcher: version and help from the script, everything
    /// else to QStar, which it starts and doesn't wait for.
    #[core::prelude::v1::test]
    #[cfg(unix)]
    fn linux_launcher_starts_qstar_with_the_arguments() {
        let dir = std::env::temp_dir().join(format!("qstar-linux-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("it's here")).unwrap();
        // A stand-in QStar that records its arguments.
        let exe = dir.join("it's here").join("qstar");
        let log = dir.join("args.txt");
        std::fs::write(&exe, format!("#!/bin/sh\nif [ \"$1\" = --version ]; then echo 9.9.9; exit 0; fi\nprintf '%s\\n' \"$@\" > {}\n", sh_quote(&log.to_string_lossy()))).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let target = dir.join("bin").join("qstar");
        assert_eq!(install_script(&target, &linux_script(&exe)).unwrap(), target);
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        let run = |args: &[&str]| crate::util::cmd(&target).args(args).current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run(&["-v"]).stdout).trim(), "9.9.9");
        assert!(String::from_utf8_lossy(&run(&["--help"]).stdout).contains("Usage: qstar"));
        let bogus = run(&["--bogus-flag", "x.txt"]);
        assert_eq!(bogus.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&bogus.stderr).contains("unknown option: --bogus-flag"), "{bogus:?}");
        assert!(!log.exists(), "QStar isn't started for a mistyped option");
        assert!(run(&["-n", "a b.txt:3"]).status.success());
        let mut got = String::new();
        for _ in 0..50 {
            got = std::fs::read_to_string(&log).unwrap_or_default();
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(got, "-n\na b.txt:3\n");
        // Someone else's `qstar` is left alone; ours is replaced.
        assert!(install_script(&target, &linux_script(&exe)).is_ok());
        std::fs::write(&target, "#!/bin/sh\necho mine\n").unwrap();
        assert!(install_script(&target, &linux_script(&exe)).is_err());
        // QStar moved away: say so.
        std::fs::remove_file(&target).unwrap();
        install_script(&target, &linux_script(&dir.join("gone"))).unwrap();
        let out = run(&[]);
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("isn't at"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[cfg(unix)]
    use crate::util::Canonical as _;

    #[core::prelude::v1::test]
    #[cfg(unix)]
    fn installs_without_clobbering_and_parses_arguments() {
        let dir = std::env::temp_dir().join(format!("qstar-cli-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        // A fake app whose `open` we intercept with a stub on PATH.
        let app = dir.join("Fake QStar.app");
        std::fs::create_dir_all(&app).unwrap();
        let target = dir.join("bin/qstar");
        assert_eq!(install_to(&target, &app, false).unwrap(), target);
        assert!(std::fs::read_to_string(&target).unwrap().contains(&*app.to_string_lossy()));
        // Someone else's command is left alone.
        let other = dir.join("bin/other");
        std::fs::write(&other, "#!/bin/sh\necho mine\n").unwrap();
        assert!(install_to(&other, &app, false).is_err());

        let stub = dir.join("stub");
        std::fs::create_dir_all(&stub).unwrap();
        std::fs::write(stub.join("open"), "#!/bin/sh\nfor a; do printf '%s\\n' \"$a\"; done\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(stub.join("open"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let work = dir.join("my proj");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("main.rs"), "").unwrap();
        let run = |args: &[&str]| {
            let out = crate::util::cmd("/bin/sh")
                .arg(&target)
                .args(args)
                .current_dir(&work)
                .env("PATH", format!("{}:/usr/bin:/bin", stub.display()))
                .output()
                .unwrap();
            (String::from_utf8_lossy(&out.stdout).to_string(), out.status.code())
        };
        let w = work.canon().unwrap();
        let a = app.to_string_lossy().to_string();
        let e = w.display().to_string().replace(' ', "%20");
        assert_eq!(run(&[]).0, format!("-a\n{a}\n"));
        assert_eq!(run(&["."]).0, format!("-a\n{a}\nqstar://open?p={e}\n"));
        assert_eq!(run(&["-n"]).0, format!("-a\n{a}\nqstar://open?n=1\n"));
        assert_eq!(run(&["-n", "main.rs:12:5"]).0, format!("-a\n{a}\nqstar://open?n=1&g=12:5&p={e}/main.rs\n"));
        assert_eq!(run(&["main.rs:7", "new file&x=1.md"]).0, format!("-a\n{a}\nqstar://open?g=7:1&p={e}/main.rs&p={e}/new%20file%26x%3D1.md\n"));
        assert_eq!(run(&["--bogus"]).1, Some(2));
        assert!(run(&["--help"]).0.contains("Usage: qstar"));

        // The copy inside the bundle, run through a symlink (as Homebrew links it).
        let res = app.join("Contents/Resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(res.join("qstar"), bundled_script()).unwrap();
        std::fs::set_permissions(res.join("qstar"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = dir.join("bin/qstar-linked");
        std::os::unix::fs::symlink(res.join("qstar"), &link).unwrap();
        let out = crate::util::cmd(&link)
            .arg(".")
            .current_dir(&work)
            .env("PATH", format!("{}:/usr/bin:/bin", stub.display()))
            .output()
            .unwrap();
        let real_app = app.canon().unwrap().display().to_string();
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("-a\n{real_app}\nqstar://open?p={e}\n"));

        // An app path with shell syntax in it is only ever a path.
        let marker = dir.join("pwned");
        let odd = dir.join(format!("Q$(touch {m})`touch {m}`'\"\\.app", m = marker.display()));
        std::fs::create_dir_all(&odd).unwrap();
        let odd_target = dir.join("bin/qstar-odd");
        install_to(&odd_target, &odd, false).unwrap();
        let out = crate::util::cmd("/bin/sh")
            .arg(&odd_target)
            .current_dir(&work)
            .env("PATH", format!("{}:/usr/bin:/bin", stub.display()))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("-a\n{}\n", odd.display()));
        assert!(!marker.exists(), "the launcher ran code from the app's path");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows: the batch launcher prints help, asks QStar.exe for its
    /// version (here Python stands in, through a folder with a space), and
    /// says so when the program it points at is gone.
    #[test]
    #[cfg(windows)]
    fn windows_launcher_runs_in_cmd() {
        let dir = std::env::temp_dir().join(format!("qstar-cli-win-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let python = crate::formatter::find_tool("python").expect("python on the Windows runner");
        let link = dir.join("tools with space");
        let made = crate::util::cmd("cmd").arg("/c").arg("mklink").arg("/J").arg(&link).arg(python.parent().unwrap()).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
        let exe = link.join(python.file_name().unwrap());
        let target = dir.join("bin").join("qstar.cmd");
        assert_eq!(install_windows(&target, &exe).unwrap(), target);
        let run = |args: &[&str]| crate::util::cmd("cmd").arg("/c").arg(&target).args(args).output().unwrap();
        let help = run(&["--help"]);
        assert!(String::from_utf8_lossy(&help.stdout).contains("Usage: qstar"));
        let version = run(&["-v"]);
        assert!(String::from_utf8_lossy(&version.stdout).starts_with("Python 3"), "{:?}", version);
        // Someone else's qstar.cmd is left alone; ours is replaced.
        std::fs::write(dir.join("other.cmd"), "@echo mine\r\n").unwrap();
        assert!(install_windows(&dir.join("other.cmd"), &exe).is_err());
        assert!(install_windows(&target, &dir.join("gone").join("QStar.exe")).is_ok());
        let gone = run(&["."]);
        assert_eq!(gone.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&gone.stderr).contains("isn't at"), "{:?}", gone);
        let _ = crate::util::cmd("cmd").arg("/c").arg("rmdir").arg(&link).status();
        let _ = std::fs::remove_dir_all(dir);
    }
}
