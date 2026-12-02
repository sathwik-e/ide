//! User settings, stored as JSON in the platform config directory.
//! The file is opened in the editor itself (Cmd+,), so there is no
//! separate settings UI to click through.

use std::{collections::BTreeMap, path::PathBuf};

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Orion, Nebula, Aurora, Midnight, Supernova (dark) or Lunar (light).
    pub theme: String,
    /// Translucent, blurred window chrome (true) or solid (false).
    pub glass: bool,
    /// How much the glass is tinted: "clear", "frosted" or "tinted".
    pub glass_strength: String,
    /// The user's own theme, edited in Settings and selectable as "Custom".
    pub custom_theme: crate::themes::Palette,
    /// Accent color as hex ("#f2b36d"); empty uses the theme's own accent.
    pub accent: String,
    /// Editor and terminal font family.
    pub editor_font: String,
    pub font_size: f32,
    pub terminal_font_size: f32,
    pub line_numbers: bool,
    /// "tags" (compact colored type tags) or "icons" (file icon artwork).
    pub file_icons: String,
    pub tab_size: usize,
    pub soft_wrap: bool,
    pub format_on_save: bool,
    pub auto_save: bool,
    pub trim_trailing_whitespace: bool,
    /// Free the memory of saved tabs you haven't looked at for a while.
    pub sleep_inactive_tabs: bool,
    /// Minutes before an unused, saved tab goes to sleep.
    pub sleep_after_minutes: f32,
    pub insert_final_newline: bool,
    pub rainbow_indent: bool,
    /// Port Live Server listens on (falls back to the next free port).
    pub live_server_port: u16,
    /// Where Live Server opens pages: "built-in" (QStar's browser) or "external".
    pub live_server_browser: String,
    /// Clear the terminal before each Code Runner run.
    pub runner_clear_before_run: bool,
    /// Save the file before Code Runner runs it.
    pub runner_save_before_run: bool,
    /// Per-extension override for Code Runner, e.g. {"py": "python3.12 -u $file"}.
    pub runner_executor_map: BTreeMap<String, String>,
    /// Built-in extensions, each on by default.
    pub extensions: Extensions,
    /// Share settings and custom themes with your other Macs through iCloud Drive.
    pub sync: bool,
    /// Look for a newer QStar release shortly after launch and every few hours.
    pub check_for_updates: bool,
    /// Optional AI assistant. Off unless you enable it.
    pub ai: AiSettings,
    /// User extensions (by name) that are installed but switched off.
    pub disabled_user_extensions: Vec<String>,
    /// Folders left out when mirroring a remote SSH folder.
    pub remote_exclude: Vec<String>,
    /// Name shown to others in live collaboration (defaults to your login name).
    pub collab_name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extensions {
    /// Error Lens: show diagnostics at the end of their line.
    pub error_lens: bool,
    /// GitLens-style blame for the line the cursor is on.
    pub git_blame: bool,
    /// Added / modified / deleted markers in the gutter.
    pub git_gutter: bool,
    /// Highlight TODO, FIXME, HACK, NOTE… and list them in the TODOs panel.
    pub todo_highlight: bool,
    /// Paint color literals (#hex, rgb(), hsl()) in their own color.
    pub color_highlight: bool,
    /// Color matching brackets by depth.
    pub bracket_colors: bool,
    /// Rename the paired HTML/XML/JSX tag as you type.
    pub auto_rename_tag: bool,
    /// Insert the closing tag when you type `>`.
    pub auto_close_tag: bool,
    /// Complete file paths in strings.
    pub path_intellisense: bool,
    /// Follow .editorconfig files.
    pub editorconfig: bool,
}

impl Default for Extensions {
    fn default() -> Self {
        Self {
            error_lens: true,
            git_blame: true,
            git_gutter: true,
            todo_highlight: true,
            color_highlight: true,
            bracket_colors: true,
            auto_rename_tag: true,
            auto_close_tag: true,
            path_intellisense: true,
            editorconfig: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    pub enabled: bool,
    /// "anthropic", "openai" or "gemini".
    pub provider: String,
    pub anthropic: ProviderSettings,
    pub openai: ProviderSettings,
    pub gemini: ProviderSettings,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    pub api_key: String,
    pub model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "Orion".into(),
            glass: true,
            glass_strength: "frosted".into(),
            custom_theme: crate::themes::Palette::default(),
            accent: String::new(),
            editor_font: "JetBrains Mono".into(),
            font_size: 13.0,
            terminal_font_size: 13.0,
            line_numbers: true,
            file_icons: "tags".into(),
            tab_size: 4,
            soft_wrap: false,
            format_on_save: false,
            auto_save: false,
            trim_trailing_whitespace: true,
            sleep_inactive_tabs: true,
            sleep_after_minutes: 5.0,
            insert_final_newline: true,
            rainbow_indent: true,
            live_server_port: 5500,
            live_server_browser: "built-in".into(),
            runner_clear_before_run: true,
            runner_save_before_run: true,
            runner_executor_map: BTreeMap::new(),
            extensions: Extensions::default(),
            sync: false,
            check_for_updates: true,
            ai: AiSettings::default(),
            disabled_user_extensions: Vec::new(),
            remote_exclude: ["node_modules", "target", ".venv", "venv", "__pycache__", ".next", "dist", "build", ".cache"]
                .into_iter()
                .map(String::from)
                .collect(),
            collab_name: String::new(),
        }
    }
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "anthropic".into(),
            anthropic: ProviderSettings {
                api_key: String::new(),
                model: "claude-opus-5-5".into(),
            },
            openai: ProviderSettings {
                api_key: String::new(),
                model: "gpt-5".into(),
            },
            gemini: ProviderSettings {
                api_key: String::new(),
                model: "gemini-2.5-pro".into(),
            },
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub fn dir() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("qstar");
        // One-time migration from the app's earlier names.
        for old in ["orion", "eclipse", "ide"] {
            let old = base.join(old);
            if !dir.exists() && old.is_dir() {
                let _ = std::fs::rename(&old, &dir);
            }
        }
        dir
    }

    pub fn path() -> PathBuf {
        Self::dir().join("settings.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut s: Settings = serde_json::from_str(&text).unwrap_or_else(|err| {
                    log::warn!("settings.json is invalid, using defaults: {err}");
                    Self::default()
                });
                match s.theme.as_str() {
                    "Daylight" => s.theme = "Lunar".into(),
                    "Eclipse" => s.theme = "Orion".into(),
                    _ => {}
                }
                s
            }
            Err(_) => {
                let settings = Self::default();
                settings.save();
                settings
            }
        }
    }

    /// Write settings.json, and share the change with other Macs when sync is on.
    pub fn save(&self) {
        self.save_local();
        crate::sync::push(self);
    }

    /// Write settings.json only.
    pub fn save_local(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, text);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // The file can hold API keys: keep it private to the user.
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }

    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    /// Change settings: applies the theme, stores the global (which notifies
    /// every observer) and writes the file.
    pub fn update(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        let mut settings = Self::get(cx).clone();
        f(&mut settings);
        settings.save();
        crate::apply_theme(&settings, cx);
        cx.set_global(settings);
    }

    /// Opacity of the window tint behind glass chrome.
    pub fn glass_tint(&self) -> f32 {
        match self.glass_strength.as_str() {
            "clear" => 0.42,
            "tinted" => 0.86,
            _ => 0.68,
        }
    }

    pub fn ai_ready(&self) -> bool {
        self.ai.enabled && !self.ai.active().api_key.trim().is_empty()
    }
}

impl AiSettings {
    pub fn active(&self) -> &ProviderSettings {
        match self.provider.as_str() {
            "openai" => &self.openai,
            "gemini" => &self.gemini,
            _ => &self.anthropic,
        }
    }
}

/// The one session shared by every window, so windows don't overwrite each
/// other's recent folders, tabs and bookmarks.
#[derive(Clone)]
pub struct SharedSession(pub std::rc::Rc<std::cell::RefCell<Session>>);
impl Global for SharedSession {}

impl SharedSession {
    pub fn get(cx: &mut App) -> std::rc::Rc<std::cell::RefCell<Session>> {
        if !cx.has_global::<SharedSession>() {
            cx.set_global(SharedSession(std::rc::Rc::new(std::cell::RefCell::new(Session::load()))));
        }
        cx.global::<SharedSession>().0.clone()
    }
}

/// Small persisted state that is not a preference: recent folders, layout.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub recent: Vec<PathBuf>,
    pub last_folder: Option<PathBuf>,
    /// Open tabs per folder, restored when the folder is opened again.
    pub tabs: std::collections::BTreeMap<String, Vec<PathBuf>>,
    pub active_tab: std::collections::BTreeMap<String, PathBuf>,
    /// Bookmarked lines (1-based) per file.
    #[serde(default)]
    pub bookmarks: std::collections::BTreeMap<PathBuf, Vec<u32>>,
    /// Debugger breakpoints (1-based lines) per file.
    #[serde(default)]
    pub breakpoints: std::collections::BTreeMap<PathBuf, Vec<u32>>,
    /// The windows open when QStar last quit, front window last.
    #[serde(default)]
    pub windows: Vec<SavedWindow>,
}

/// One window to reopen at launch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    pub folder: Option<PathBuf>,
    /// x, y, width, height in points.
    pub bounds: Option<[f32; 4]>,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl Session {
    fn path() -> PathBuf {
        Settings::dir().join("session.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(Settings::dir());
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(), text);
        }
    }

    pub fn push_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(8);
        self.last_folder = Some(path);
        self.save();
    }
}
