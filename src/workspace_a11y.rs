//! What screen readers see of QStar, and a self-test that reads it the way
//! VoiceOver does.

use super::*;

/// Every node of the window's last accessibility tree as (role, label),
/// empty until a screen reader (or [`wake_screen_reader_tree`]) has asked.
pub(super) fn a11y_nodes(window: &Window) -> Vec<(String, String, String)> {
    let Some(json) = window.debug_a11y_tree_json() else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return Vec::new() };
    let Some(nodes) = v.get("nodes").and_then(|n| n.as_object()) else { return Vec::new() };
    nodes
        .values()
        .filter_map(|n| {
            let aria = n.get("aria")?;
            let role = aria.get("role")?.as_str()?.to_string();
            let label = aria.get("label").and_then(|l| l.as_str()).unwrap_or("").to_string();
            let id = n.get("accesskit_id").and_then(|i| i.as_str()).unwrap_or("").to_string();
            Some((id, role, label))
        })
        .collect()
}

/// Asks the app's windows for their accessibility children, as VoiceOver
/// does when it starts, which turns the tree on.
#[cfg(target_os = "macos")]
fn wake_screen_reader_tree() {
    use objc2::{msg_send, runtime::AnyObject};
    let Some(mtm) = objc2_foundation::MainThreadMarker::new() else { return };
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    unsafe {
        let windows: *mut AnyObject = msg_send![&app, windows];
        if windows.is_null() {
            return;
        }
        let count: usize = msg_send![windows, count];
        for i in 0..count {
            let w: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            if w.is_null() {
                continue;
            }
            let view: *mut AnyObject = msg_send![w, contentView];
            if !view.is_null() {
                let _: *mut AnyObject = msg_send![view, accessibilityChildren];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn wake_screen_reader_tree() {}

impl Workspace {
    pub(super) fn a11y_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("qstar-a11y-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let dir = dir.canon().unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes\n").unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        let main = dir.join("src/main.rs");
        self.open_path(main, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            smol::Timer::after(Duration::from_millis(600)).await;
            let _ = this.update_in(cx, |_, window, cx| {
                wake_screen_reader_tree();
                window.refresh();
                cx.notify();
            });
            // Later frames may send only what changed, so keep every node seen.
            async fn collect(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64) -> Vec<(String, String)> {
                let started = Instant::now();
                let mut seen: std::collections::BTreeMap<String, (String, String)> = Default::default();
                while started.elapsed() < Duration::from_secs(secs) {
                    smol::Timer::after(Duration::from_millis(200)).await;
                    let _ = this.update_in(cx, |_, window, cx| {
                        window.refresh();
                        cx.notify();
                    });
                    if let Ok(Some(json)) = this.update_in(cx, |_, window, _| window.debug_a11y_tree_json()) {
                        let _ = std::fs::write(std::env::temp_dir().join("qstar-a11y-tree.json"), json);
                    }
                    for (id, role, label) in this.update_in(cx, |_, window, _| a11y_nodes(window)).unwrap_or_default() {
                        seen.insert(id, (role, label));
                    }
                }
                seen.into_values().collect()
            }
            let named = |nodes: &[(String, String)]| -> Vec<(String, String)> {
                nodes
                    .iter()
                    .filter(|(r, l)| l.is_empty() && matches!(r.as_str(), "Button" | "Tab" | "TreeItem" | "ListBoxOption" | "Link" | "CheckBox" | "Switch"))
                    .cloned()
                    .collect()
            };
            let nodes = collect(&this, cx, 4).await;
            report.push((nodes.len() > 5, format!("a screen reader gets the window's controls ({} nodes)", nodes.len())));
            let has = |role: &str, label: &str| nodes.iter().any(|(r, l)| r == role && l == label);
            let nameless = named(&nodes);
            report.push((nameless.is_empty(), format!("every button, tab and row has a name (nameless: {nameless:?})")));
            report.push((has("Button", "Explorer") && has("Button", "Search") && has("Button", "Split Editor"), "the side bar and title bar buttons are named".into()));
            report.push((nodes.iter().any(|(r, l)| r == "Tab" && l.starts_with("main.rs")), "the open file's tab is named".into()));
            report.push((has("TreeItem", "notes.md") && has("TreeItem", "src"), "explorer rows are named".into()));
            report.push((nodes.iter().any(|(r, l)| r == "MultilineTextInput" && l.contains("main.rs")), "the editor says which file it is".into()));
            report.push((has("Button", "Line 1, column 1. Go to line"), "the status bar reads the cursor position".into()));
            report.push((nodes.iter().any(|(r, l)| r == "Button" && l.ends_with("errors, 0 warnings. Show problems")), "the status bar reads the problem counts".into()));

            let _ = this.update_in(cx, |w, window, cx| w.open_palette(">", window, cx));
            let palette = collect(&this, cx, 2).await;
            let options: Vec<&String> = palette.iter().filter(|(r, _)| r == "ListBoxOption").map(|(_, l)| l).collect();
            let nameless = named(&palette);
            report.push((
                options.len() > 3 && nameless.is_empty() && options.iter().any(|l| l.contains(", Command ") || l.contains(", Ctrl ") || l.contains(", Control ")),
                format!("the command palette reads each command ({} rows, e.g. {:?})", options.len(), options.iter().take(3).collect::<Vec<_>>()),
            ));
            let nodes = [nodes, palette].concat();
            let dump: String = nodes.iter().map(|(r, l)| format!("  {r}: {l}\n")).collect();
            let passed = report.iter().filter(|r| r.0).count();
            let mut text: String = report.iter().map(|(ok, m)| format!("{} {m}\n", if *ok { "PASS" } else { "FAIL" })).collect();
            text.push_str(&format!("{passed} passed, {} failed\n\nTree:\n{dump}", report.len() - passed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-a11y-report.txt"), text);
            let _ = this.update(cx, |_, cx| cx.defer(|cx| cx.dispatch_action(&super::Quit)));
        })
        .detach();
    }
}
