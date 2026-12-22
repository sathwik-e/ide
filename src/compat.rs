//! Compatibility check: files written by earlier releases still load.
//!
//! `compat/<version>/` holds what that release wrote: settings, session, an
//! extension manifest, the extension stdin/stdout protocol, a theme set and the
//! built-in theme names. These tests read every such folder. A fixture is
//! frozen once its release ships: never edit it to make a test pass. A test
//! failing here means a user's file from that release would lose something.
//!
//! "It still parses" proves little, because every struct falls back to
//! defaults: a renamed field parses fine and silently resets. So each test
//! reads the old file, writes the result back out, and checks that every key
//! the old file had is still there with the same value.
//!
//! New fixtures for a release (from the code as it is now):
//!
//! ```sh
//! QSTAR_COMPAT_OUT=compat/v0.7.0 cargo test write_compat_fixtures -- --ignored
//! ```

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::plugins::{self, Action, Request, Selection};
use crate::settings::{Session, Settings};
use crate::themes;

/// Every compat/<version> folder.
fn releases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("compat");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("compat/ folder")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty(), "no fixtures in compat/");
    dirs
}

/// `name` from every release that has it, as (release, text).
fn fixtures(name: &str) -> Vec<(String, String)> {
    let out: Vec<(String, String)> = releases()
        .into_iter()
        .filter_map(|dir| {
            let text = std::fs::read_to_string(dir.join(name)).ok()?;
            Some((dir.file_name()?.to_string_lossy().to_string(), text))
        })
        .collect();
    assert!(!out.is_empty(), "no release has a {name} fixture");
    out
}

/// "#rrggbb" and "#rrggbbff" are the same color; theme loading writes the latter.
fn same_color(a: &Value, b: &Value) -> bool {
    let norm = |v: &Value| {
        let s = v.as_str()?.to_ascii_lowercase();
        let hex = s.strip_prefix('#')?;
        match hex.len() {
            6 => Some(format!("{hex}ff")),
            8 => Some(hex.to_string()),
            _ => None,
        }
    };
    norm(a).is_some() && norm(a) == norm(b)
}

fn same_number(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => false,
    }
}

/// Every key in `old` must still be in `now`, with the same value (or, with
/// `keys_only`, at least present). Collects the paths that aren't.
fn kept(old: &Value, now: &Value, keys_only: bool, path: &str, lost: &mut Vec<String>) {
    match (old, now) {
        (Value::Object(o), Value::Object(n)) => {
            for (k, v) in o {
                let p = format!("{path}/{k}");
                match n.get(k) {
                    Some(nv) => kept(v, nv, keys_only, &p, lost),
                    None => lost.push(format!("{p} is gone")),
                }
            }
        }
        (Value::Object(_), _) => lost.push(format!("{path} is no longer an object")),
        _ if keys_only => {}
        (a, b) if a == b || same_number(a, b) || same_color(a, b) => {}
        (a, b) => lost.push(format!("{path} was {a} and is now {b}")),
    }
}

fn assert_kept(release: &str, file: &str, old: &Value, now: &Value, keys_only: bool) {
    let mut lost = Vec::new();
    kept(old, now, keys_only, "", &mut lost);
    assert!(lost.is_empty(), "{release}/{file} doesn't survive a load and save:\n  {}", lost.join("\n  "));
}

/// Keys a loaded settings file put aside as unknown. For a file from an
/// earlier release this must be empty: keys are kept for newer versions'
/// sake, so a renamed field would otherwise look like a pass.
fn unknown_settings_keys(s: &Settings) -> Vec<String> {
    let groups = [
        ("", &s.other),
        ("extensions.", &s.extensions.other),
        ("ai.", &s.ai.other),
        ("ai.anthropic.", &s.ai.anthropic.other),
        ("ai.openai.", &s.ai.openai.other),
        ("ai.gemini.", &s.ai.gemini.other),
        ("custom_theme.", &s.custom_theme.other),
    ];
    groups.iter().flat_map(|(at, map)| map.keys().map(move |k| format!("{at}{k}"))).collect()
}

fn json(release: &str, file: &str, text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{release}/{file} isn't JSON: {e}"))
}

#[test]
fn settings_from_every_release_load_without_losing_anything() {
    for (release, text) in fixtures("settings.json") {
        let (settings, problems) = Settings::parse(&text);
        assert!(problems.is_empty(), "{release}/settings.json: {problems:?}");
        let unknown = unknown_settings_keys(&settings);
        assert!(unknown.is_empty(), "{release}/settings.json: no longer understood (renamed or removed?): {unknown:?}");
        let now = serde_json::to_value(&settings).unwrap();
        assert_kept(&release, "settings.json", &json(&release, "settings.json", &text), &now, false);
    }
}

#[test]
fn session_from_every_release_loads_without_losing_anything() {
    for (release, text) in fixtures("session.json") {
        let (session, problems) = Session::parse(&text);
        assert!(problems.is_empty(), "{release}/session.json: {problems:?}");
        let unknown: Vec<&String> = session.other.keys().collect();
        assert!(unknown.is_empty(), "{release}/session.json: no longer understood (renamed or removed?): {unknown:?}");
        let now = serde_json::to_value(&session).unwrap();
        assert_kept(&release, "session.json", &json(&release, "session.json", &text), &now, false);
    }
}

#[test]
fn extension_manifests_from_every_release_load() {
    for (release, text) in fixtures("extension.json") {
        let manifest = plugins::parse_manifest(&text, "fixture")
            .unwrap_or_else(|e| panic!("{release}/extension.json: {e}"));
        let now = serde_json::to_value(&manifest).unwrap();
        assert_kept(&release, "extension.json", &json(&release, "extension.json", &text), &now, false);
    }
}

#[test]
fn extension_replies_from_every_release_are_understood() {
    for (release, text) in fixtures("extension-reply.json") {
        let old = json(&release, "extension-reply.json", &text);
        let sent = old["actions"].as_array().expect("actions").len();
        let actions = plugins::parse_output(&text).unwrap_or_else(|e| panic!("{release}/extension-reply.json: {e}"));
        // An unknown type is skipped rather than failing, so a renamed one
        // would show up only as a missing action.
        assert_eq!(actions.len(), sent, "{release}/extension-reply.json: an action type was dropped");
        let now = json!({ "actions": serde_json::to_value(&actions).unwrap() });
        assert_kept(&release, "extension-reply.json", &old, &now, false);
    }
}

#[test]
fn extensions_still_get_every_request_field() {
    // Extensions read these keys from stdin; renaming one breaks them all.
    let now = serde_json::to_value(sample_request()).unwrap();
    for (release, text) in fixtures("extension-request.json") {
        assert_kept(&release, "extension-request.json", &json(&release, "extension-request.json", &text), &now, true);
    }
}

#[test]
fn theme_sets_from_every_release_load() {
    for (release, text) in fixtures("themes.json") {
        let old = json(&release, "themes.json", &text);
        let configs = themes::theme_set(&old);
        let sent = old["themes"].as_array().expect("themes");
        assert_eq!(configs.len(), sent.len(), "{release}/themes.json: a theme couldn't be read");
        for (theme, config) in sent.iter().zip(&configs) {
            let now = serde_json::to_value(config).unwrap();
            assert_kept(&release, "themes.json", theme, &now, false);
        }
    }
}

#[test]
fn every_theme_name_a_release_offered_still_exists() {
    let current: Vec<String> = themes::builtin().into_iter().map(|p| p.name).collect();
    for (release, text) in fixtures("theme-names.json") {
        let names: Vec<String> = serde_json::from_str(&text).unwrap();
        for name in names {
            let found = current.contains(&name)
                || themes::renamed_theme(&name).is_some_and(|n| current.iter().any(|c| c == n));
            assert!(found, "{release}: theme \"{name}\" is gone (add it to themes::renamed_theme)");
        }
    }
}

// ------------------------------------------------------- lenient loading

#[test]
fn one_bad_setting_costs_only_itself() {
    let (s, problems) = Settings::parse(
        r#"{"theme": "Quasar", "tab_size": "two",
            "ai": {"enabled": "yes", "provider": "gemini",
                   "gemini": {"api_key": "kept-key", "model": 5}}}"#,
    );
    assert_eq!(s.theme, "Quasar");
    assert_eq!(s.tab_size, Settings::default().tab_size);
    assert_eq!(s.ai.provider, "gemini");
    assert_eq!(s.ai.gemini.api_key, "kept-key", "a bad neighbour must not cost the API key");
    assert!(!s.ai.enabled);
    assert_eq!(problems.len(), 3, "{problems:?}");
}

#[test]
fn settings_that_arent_json_fall_back_to_defaults_and_say_so() {
    let (s, problems) = Settings::parse("{ not json");
    assert_eq!(s.theme, Settings::default().theme);
    assert_eq!(problems.len(), 1);
}

#[test]
fn settings_from_a_newer_version_survive_a_save() {
    let text = r##"{"theme": "Quasar", "a_future_setting": {"x": 1},
                  "extensions": {"future_ext": true}, "ai": {"future": "y", "gemini": {"future": 2}},
                  "custom_theme": {"future_color": "#123456"}}"##;
    let (s, problems) = Settings::parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    let now = serde_json::to_value(&s).unwrap();
    assert_kept("newer", "settings.json", &serde_json::from_str(text).unwrap(), &now, false);
}

#[test]
fn renamed_themes_are_migrated() {
    assert_eq!(Settings::parse(r#"{"theme": "Daylight"}"#).0.theme, "Lunar");
}

#[test]
fn one_bad_session_entry_costs_only_itself() {
    let (s, problems) = Session::parse(
        r#"{"recent": ["/a", "/b"], "bookmarks": {"/a/x.rs": [3, 9], "/a/y.rs": "nope"}}"#,
    );
    assert_eq!(s.recent.len(), 2);
    assert_eq!(s.bookmarks.get(Path::new("/a/x.rs")), Some(&vec![3, 9]));
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn unknown_extension_actions_are_skipped_but_broken_known_ones_are_errors() {
    let out = r#"{"actions": [{"type": "teleport", "to": "mars"}, {"type": "copy", "text": "hi"}]}"#;
    assert_eq!(plugins::parse_output(out).unwrap(), vec![Action::Copy { text: "hi".into() }]);
    assert!(plugins::parse_output(r#"{"actions": [{"type": "copy"}]}"#).is_err());
}

// ---------------------------------------------------------------- fixtures

fn sample_request() -> Request {
    Request {
        event: "command".into(),
        command: Some("count".into()),
        root: Some("/Users/me/project".into()),
        file: Some("/Users/me/project/main.py".into()),
        language: Some("python".into()),
        text: Some("print('hi')\n".into()),
        selection: Some(Selection { start: 0, end: 5, text: "print".into() }),
        line: Some(1),
        column: Some(6),
    }
}

/// Settings with as many values as possible changed from the defaults, so a
/// field silently falling back to its default can't look like a pass.
fn sample_settings() -> Value {
    let mut s = Settings::default();
    s.theme = "Quasar".into();
    s.glass = false;
    s.glass_strength = "tinted".into();
    s.custom_theme = themes::palette_for("Quasar Light", &s).renamed("Custom");
    s.accent = "#f2b36d".into();
    s.editor_font = "Menlo".into();
    s.font_size = 14.5;
    s.terminal_font_size = 12.0;
    s.line_numbers = false;
    s.file_icons = "icons".into();
    s.tab_size = 2;
    s.soft_wrap = true;
    s.format_on_save = true;
    s.auto_save = true;
    s.trim_trailing_whitespace = false;
    s.sleep_inactive_tabs = false;
    s.sleep_after_minutes = 12.0;
    s.insert_final_newline = false;
    s.rainbow_indent = false;
    s.syntax_colors = "minimal".into();
    s.tour_seen = true;
    s.live_server_port = 5600;
    s.live_server_browser = "external".into();
    s.runner_clear_before_run = false;
    s.runner_save_before_run = false;
    s.runner_executor_map.insert("py".into(), "python3.12 -u $file".into());
    let e = &mut s.extensions;
    (e.error_lens, e.git_blame, e.git_gutter, e.todo_highlight, e.color_highlight) = (false, false, false, false, false);
    (e.bracket_colors, e.auto_rename_tag, e.auto_close_tag, e.path_intellisense, e.editorconfig) = (false, false, false, false, false);
    s.sync = true;
    s.check_for_updates = false;
    s.auto_update = false;
    s.ai.enabled = true;
    s.ai.provider = "gemini".into();
    s.ai.anthropic.api_key = "test-anthropic-key".into();
    s.ai.anthropic.model = "test-anthropic-model".into();
    s.ai.openai.api_key = "test-openai-key".into();
    s.ai.openai.model = "test-openai-model".into();
    s.ai.gemini.api_key = "test-gemini-key".into();
    s.ai.gemini.model = "test-gemini-model".into();
    s.disabled_user_extensions = vec!["word-count".into()];
    s.remote_exclude = vec!["node_modules".into(), "vendor".into()];
    s.collab_name = "Test User".into();
    serde_json::to_value(&s).unwrap()
}

fn sample_session() -> Value {
    serde_json::from_value::<Session>(json!({
        "recent": ["/Users/me/project", "/Users/me/other"],
        "last_folder": "/Users/me/project",
        "tabs": {"/Users/me/project": ["/Users/me/project/a.rs", "/Users/me/project/b.py"]},
        "active_tab": {"/Users/me/project": "/Users/me/project/b.py"},
        "bookmarks": {"/Users/me/project/a.rs": [3, 40]},
        "breakpoints": {"/Users/me/project/b.py": [7]},
        "windows": [{"folder": "/Users/me/project", "bounds": [10.0, 20.0, 1200.0, 800.0], "maximized": false, "fullscreen": true}],
        "git_filters_allowed": ["4f6c7e1b9a0d2c3e5f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6"]
    }))
    .map(|s| serde_json::to_value(s).unwrap())
    .unwrap()
}

fn sample_manifest() -> Value {
    json!({
        "name": "word-count",
        "display_name": "Word Count",
        "version": "1.2.0",
        "description": "Counts words",
        "author": "Test User",
        "commands": [
            {"id": "count", "title": "Word Count: Count Words", "run": "python3 count.py", "key": "cmd-alt-w"},
            {"id": "plain", "title": "Word Count: Plain", "run": "./plain.sh", "key": null}
        ],
        "hooks": {"on_save": "python3 on_save.py", "on_open": "./on_open.sh"},
        "languages": ["python", "markdown"]
    })
}

fn sample_reply() -> Value {
    json!({"actions": [
        {"type": "replace_selection", "text": "A"},
        {"type": "insert", "text": "B"},
        {"type": "replace_document", "text": "C"},
        {"type": "notify", "message": "Done", "level": "warning", "title": "Word Count"},
        {"type": "open_file", "path": "src/main.rs", "line": 12},
        {"type": "show_output", "text": "D", "language": "markdown"},
        {"type": "run_in_terminal", "command": "ls -la"},
        {"type": "open_url", "url": "https://example.com", "external": true},
        {"type": "copy", "text": "E"}
    ]})
}

/// Writes fixtures for the current version into $QSTAR_COMPAT_OUT.
#[test]
#[ignore]
fn write_compat_fixtures() {
    let out = PathBuf::from(std::env::var("QSTAR_COMPAT_OUT").expect("set QSTAR_COMPAT_OUT=compat/v<version>"));
    let out = if out.is_absolute() { out } else { Path::new(env!("CARGO_MANIFEST_DIR")).join(out) };
    assert!(!out.exists(), "{} already exists: shipped fixtures are frozen", out.display());
    std::fs::create_dir_all(&out).unwrap();
    // Every action type must be in the reply fixture.
    let reply = sample_reply();
    let kinds: Vec<&str> = reply["actions"].as_array().unwrap().iter().map(|a| a["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, plugins::ACTION_TYPES, "sample_reply() must list every action type");
    let palettes: Vec<_> = themes::builtin().into_iter().filter(|p| p.name.starts_with("Quasar")).collect();
    let theme_set = json!({
        "name": "Fixture themes",
        "themes": palettes.iter().map(|p| themes::build(p, 0.68, false)).collect::<Vec<_>>(),
    });
    let names: Vec<String> = themes::builtin().into_iter().map(|p| p.name).collect();
    let files = [
        ("settings.json", sample_settings()),
        ("session.json", sample_session()),
        ("extension.json", sample_manifest()),
        ("extension-reply.json", reply),
        ("extension-request.json", serde_json::to_value(sample_request()).unwrap()),
        ("themes.json", theme_set),
        ("theme-names.json", json!(names)),
    ];
    for (name, value) in files {
        std::fs::write(out.join(name), serde_json::to_string_pretty(&value).unwrap() + "\n").unwrap();
    }
}

#[test]
fn the_user_is_told_what_was_dropped_and_where_the_original_is() {
    let report = crate::settings::LoadReport {
        file: "/x/settings.json".into(),
        problems: (1..=5).map(|i| format!("problem {i}")).collect(),
        copy: Some("/x/settings.json.unreadable-7".into()),
    };
    let (title, message) = crate::settings::describe(&report);
    assert_eq!(title, "Part of settings.json couldn't be read");
    assert!(message.starts_with("problem 1\nproblem 2\nproblem 3\n…and 2 more"), "{message}");
    assert!(message.contains("Everything else in the file was kept."));
    assert!(message.contains("settings.json.unreadable-7"));
}
