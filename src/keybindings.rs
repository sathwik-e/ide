//! Custom keyboard shortcuts: `keybindings.json` in the settings folder.
//!
//! Each entry adds a shortcut for a command; a `-` before the command takes
//! one of its shortcuts away. Commands are named as in the Command Palette
//! (or by action name, `workspace::Save`). The file is read at start and
//! again whenever it is saved, so changes apply at once.

use std::{collections::HashMap, path::PathBuf, rc::Rc};

use gpui_kit::*;

use crate::settings::Settings;

/// Marks the bindings that came from the file, so a reload can replace them.
const USER: KeyBindingMetaIndex = KeyBindingMetaIndex(0x5153_4b42);

/// Key context for the code editor (`"when": "editor"`).
pub const EDITOR_CONTEXT: &str = "Input && mode == editor";

pub fn path() -> PathBuf {
    Settings::dir().join("keybindings.json")
}

pub const STARTER: &str = r#"// QStar keyboard shortcuts.
//
// Each entry adds a shortcut. Put a "-" before the command to take one of
// its shortcuts away. Commands are named as in the Command Palette (⇧⌘P).
// Keys are written the Mac way, like "cmd-shift-d" or "cmd-k cmd-c" for a
// two-key chord; on Windows and Linux "cmd" means Ctrl.
// "when" is optional: "editor", "terminal", or leave it out for anywhere.
//
// Save this file and the shortcuts work at once.
[
  // { "key": "cmd-shift-d", "command": "Duplicate Line" },
  // { "key": "cmd-r", "command": "-Run File" },
  // { "key": "f8", "command": "Format Document", "when": "editor" }
]
"#;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub key: String,
    pub command: String,
    pub remove: bool,
    pub when: Option<String>,
}

/// The entries in the file, or what's wrong with it.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let clean = crate::snippets::strip_trailing_commas(&crate::devcontainer::strip_jsonc(text));
    if clean.trim().is_empty() {
        return Ok(Vec::new());
    }
    let value: serde_json::Value = serde_json::from_str(&clean).map_err(|e| format!("keybindings.json isn't valid JSON: {e}"))?;
    let list = value.as_array().ok_or("keybindings.json should be a list: [ { \"key\": …, \"command\": … } ]")?;
    let mut out = Vec::new();
    for (i, item) in list.iter().enumerate() {
        let n = i + 1;
        let key = item.get("key").and_then(|k| k.as_str()).map(str::trim).unwrap_or("");
        let command = item.get("command").and_then(|c| c.as_str()).map(str::trim).unwrap_or("");
        if key.is_empty() || command.is_empty() {
            return Err(format!("entry {n} needs both \"key\" and \"command\""));
        }
        let (remove, command) = match command.strip_prefix('-') {
            Some(rest) => (true, rest.trim()),
            None => (false, command),
        };
        let when = item.get("when").and_then(|w| w.as_str()).map(str::trim).filter(|w| !w.is_empty()).map(String::from);
        out.push(Entry { key: key.to_lowercase(), command: command.to_string(), remove, when });
    }
    Ok(out)
}

/// A palette name made comparable: case, spaces and a trailing "…" ignored.
fn normal(label: &str) -> String {
    label.trim().trim_end_matches('…').trim_end_matches("...").trim().to_lowercase()
}

/// The key context for a `when`.
fn context(when: &str) -> Option<String> {
    match when.to_lowercase().as_str() {
        "editor" | "editortextfocus" => Some(EDITOR_CONTEXT.to_string()),
        "terminal" | "terminalfocus" => Some("Terminal".to_string()),
        "anywhere" | "global" | "always" => None,
        _ => Some(when.to_string()),
    }
}

/// What the palette shows for each command: the shortcut from the file.
#[derive(Default)]
pub struct UserKeys(pub HashMap<String, Option<String>>);
impl Global for UserKeys {}

impl UserKeys {
    /// The shortcut to show for a palette command: `None` to keep its own,
    /// `Some(None)` when the file took it away.
    pub fn for_label(cx: &App, label: &str) -> Option<Option<String>> {
        cx.try_global::<UserKeys>().and_then(|k| k.0.get(&normal(label)).cloned())
    }
}

/// Replace the file's shortcuts with `entries`. `commands` are the palette's
/// (name, action). Returns what couldn't be applied.
pub fn apply(entries: &[Entry], commands: &[(String, Box<dyn Action>)], cx: &mut App) -> Vec<String> {
    let keymap = cx.key_bindings();
    let keep: Vec<KeyBinding> = keymap.borrow().bindings().filter(|b| b.meta() != Some(USER)).cloned().collect();
    let mut added: Vec<KeyBinding> = Vec::new();
    let mut shown: HashMap<String, Option<String>> = HashMap::new();
    let mut errors = Vec::new();
    for e in entries {
        // By palette name, else by action name.
        let found = commands.iter().find(|(label, _)| normal(label) == normal(&e.command));
        let (label, action) = match found {
            Some((label, action)) => (Some(label.clone()), action.boxed_clone()),
            None => match cx.build_action(&e.command, None) {
                Ok(action) => {
                    let label = commands.iter().find(|(_, a)| a.partial_eq(&*action)).map(|(l, _)| l.clone());
                    (label, action)
                }
                Err(_) => {
                    errors.push(format!("\u{201c}{}\u{201d} isn't a command (use a name from the Command Palette)", e.command));
                    continue;
                }
            },
        };
        let key = crate::util::shortcut_in(&e.key);
        let predicate = match &e.when {
            Some(when) => match context(when) {
                Some(c) => match KeyBindingContextPredicate::parse(&c) {
                    Ok(p) => Some(Rc::new(p)),
                    Err(_) => {
                        errors.push(format!("\u{201c}{when}\u{201d} isn't a place a shortcut can apply"));
                        continue;
                    }
                },
                None => None,
            },
            // Where the command's own shortcut works (the editor's commands
            // stay in the editor, so its keys keep winning over defaults).
            None => keep.iter().find(|b| b.action().partial_eq(&*action)).and_then(|b| b.predicate()),
        };
        let binding = if e.remove {
            let unbind: Box<dyn Action> = Box::new(Unbind(action.name().into()));
            KeyBinding::load(&key, unbind, None, false, None, cx)
        } else {
            KeyBinding::load(&key, action, predicate, false, None, cx)
        };
        match binding {
            Ok(b) => {
                added.push(b.with_meta(USER));
                if let Some(label) = label {
                    let slot = shown.entry(normal(&label)).or_insert(None);
                    if !e.remove {
                        *slot = Some(e.key.clone());
                    } else if slot.as_deref() == Some(e.key.as_str()) {
                        *slot = None;
                    }
                }
            }
            Err(_) => errors.push(format!("\u{201c}{}\u{201d} isn't a key (try something like cmd-shift-d)", e.key)),
        }
    }
    // Commands whose shortcut was only taken away show no key.
    for e in entries.iter().filter(|e| e.remove) {
        if let Some((label, _)) = commands.iter().find(|(l, _)| normal(l) == normal(&e.command)) {
            shown.entry(normal(label)).or_insert(None);
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(keep);
    cx.bind_keys(added);
    cx.set_global(UserKeys(shown));
    errors
}

/// Read the file and apply it; the errors, if any.
pub fn load(commands: &[(String, Box<dyn Action>)], cx: &mut App) -> Vec<String> {
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    match parse(&text) {
        Ok(entries) => apply(&entries, commands, cx),
        Err(err) => {
            // Leave the last good shortcuts in place.
            vec![err]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reads_the_file() {
        let text = r#"// comment
        [
          { "key": "CMD-Shift-D", "command": "Duplicate Line" },
          { "key": "cmd-r", "command": "-Run File" }, // trailing comma next
          { "key": "f8", "command": "Format Document", "when": "editor" },
        ]"#;
        let e = parse(text).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!(e[0], Entry { key: "cmd-shift-d".into(), command: "Duplicate Line".into(), remove: false, when: None });
        assert!(e[1].remove && e[1].command == "Run File");
        assert_eq!(e[2].when.as_deref(), Some("editor"));
        assert!(parse(STARTER).unwrap().is_empty());
        assert!(parse("").unwrap().is_empty());
        assert!(parse("{}").is_err());
        assert!(parse(r#"[{"key": "f1"}]"#).unwrap_err().contains("entry 1"));
    }

    #[core::prelude::v1::test]
    fn names_compare_loosely() {
        assert_eq!(normal("Go to Symbol in Workspace…"), normal("go to symbol in workspace"));
        assert_eq!(context("editor").as_deref(), Some(EDITOR_CONTEXT));
        assert_eq!(context("anywhere"), None);
    }
}
