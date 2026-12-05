use std::{process::Command, sync::OnceLock};

/// Apps launched from Finder/Dock get a minimal PATH. Resolve the user's
/// login-shell PATH once so formatters and runners find their tools.
pub fn login_path() -> String {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let from_shell = Command::new(&shell)
            .args(["-ilc", "printf '%s' \"$PATH\""])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|p| !p.is_empty());
        let current = std::env::var("PATH").unwrap_or_default();
        let mut path = from_shell.unwrap_or(current);
        for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            if !path.split(':').any(|p| p == extra) {
                path.push(':');
                path.push_str(extra);
            }
        }
        path
    })
    .clone()
}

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
pub fn owned_by_me(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(path).is_ok_and(|m| m.uid() == my_uid())
}

/// Like [`owned_by_me`], for what `path` finally points to (symlinks
/// followed): the program a `node_modules/.bin` link runs, say.
pub fn target_owned_by_me(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).is_ok_and(|m| m.uid() == my_uid())
}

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
