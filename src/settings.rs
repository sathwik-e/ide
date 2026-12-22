//! User settings, stored as JSON in the platform config directory.
//! The file is opened in the editor itself (Cmd+,), so there is no
//! separate settings UI to click through.

use std::{collections::BTreeMap, path::PathBuf};

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// The editor and terminal font size until it's changed (Reset Zoom goes back to it).
pub const DEFAULT_FONT_SIZE: f32 = 14.0;

/// The size of menus, panels, buttons and labels until it's changed: the
/// interface's base text size in points (gpui-component's own default is 16).
pub const DEFAULT_UI_SIZE: f32 = 17.0;

/// The interface size to use: the setting, or the default when the file holds
/// something unusable (a hand-edited 0, NaN or 400 shouldn't wreck the window).
pub fn ui_size(settings: &Settings) -> f32 {
    let size = settings.ui_size;
    if size.is_finite() { size.clamp(12., 24.) } else { DEFAULT_UI_SIZE }
}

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
    /// Base text size of the interface (menus, panels, buttons), in points.
    pub ui_size: f32,
    /// Interface language: "system" (the computer's, when QStar has it) or
    /// a code like "es", "ja" or "pt-BR".
    pub language: String,
    pub line_numbers: bool,
    /// "tags" (compact colored type tags) or "icons" (file icon artwork).
    pub file_icons: String,
    pub tab_size: usize,
    pub soft_wrap: bool,
    /// Vim keys in the code editor (Normal, Insert and Visual modes).
    pub vim_mode: bool,
    pub helix_mode: bool,
    /// The whole file in miniature beside the editor.
    pub minimap: bool,
    /// The lines that open the scopes around the top of the view, pinned there.
    pub sticky_scroll: bool,
    /// A single click in the Explorer opens a preview tab, which the next
    /// single click reuses until it's edited or kept.
    pub preview_tabs: bool,
    /// Color names by what the language server says they are (a parameter,
    /// a type, a macro), on top of the syntax colors.
    pub semantic_highlighting: bool,
    pub format_on_save: bool,
    pub auto_save: bool,
    pub trim_trailing_whitespace: bool,
    /// Free the memory of saved tabs you haven't looked at for a while.
    pub sleep_inactive_tabs: bool,
    /// Create a docked shell on launch instead of on first use.
    pub terminal_on_startup: bool,
    /// Minutes before an unused, saved tab goes to sleep.
    pub sleep_after_minutes: f32,
    pub insert_final_newline: bool,
    /// Line endings for new files: "auto" (the system's), "lf" or "crlf".
    /// Files that already exist keep their own.
    pub eol: String,
    /// Columns to draw a guide line at, like `[80, 120]`.
    pub rulers: Vec<usize>,
    /// Show spaces and tabs as faint dots and arrows.
    pub render_whitespace: bool,
    /// Keep a copy of each saved version (Local History).
    pub local_history: bool,
    pub rainbow_indent: bool,
    /// The file's folder path and the symbols around the cursor, above the
    /// editor.
    pub breadcrumbs: bool,
    /// Code colors: "full" (every kind of token) or "minimal" (only comments,
    /// strings and constants; the rest in the text color).
    pub syntax_colors: String,
    /// The welcome tour has been shown (it opens by itself only once).
    pub tour_seen: bool,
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
    /// Install a release found by that check right away, in the
    /// background. It takes effect at the next restart.
    pub auto_update: bool,
    /// Optional AI assistant. Off unless you enable it.
    pub ai: AiSettings,
    /// User extensions (by name) that are installed but switched off.
    pub disabled_user_extensions: Vec<String>,
    /// Folders left out when mirroring a remote SSH folder.
    pub remote_exclude: Vec<String>,
    /// Name shown to others in live collaboration (defaults to your login name).
    pub collab_name: String,
    /// Keys this version doesn't know (written by a newer QStar, or synced from
    /// a Mac running one), kept so that saving doesn't drop them.
    #[serde(flatten)]
    pub other: Map<String, Value>,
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
    /// Offer snippets (QStar's and your own) as completions.
    pub snippets: bool,
    /// Expand Emmet abbreviations in HTML, JSX and CSS.
    pub emmet: bool,
    /// Types the language server infers, shown at the end of the line.
    pub inlay_hints: bool,
    /// Highlight the other uses of the symbol under the cursor.
    pub symbol_highlight: bool,
    /// Keys this version doesn't know (written by a newer QStar, or synced from
    /// a Mac running one), kept so that saving doesn't drop them.
    #[serde(flatten)]
    pub other: Map<String, Value>,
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
            snippets: true,
            emmet: true,
            inlay_hints: true,
            symbol_highlight: true,
            other: Map::new(),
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
    /// Grey suggestions at the cursor as you type (Tab accepts). Off until
    /// turned on: each pause in typing sends the code around the cursor.
    pub inline_suggestions: bool,
    /// Model for inline suggestions; empty uses the provider's chat model.
    pub inline_model: String,
    /// Keys this version doesn't know (written by a newer QStar, or synced from
    /// a Mac running one), kept so that saving doesn't drop them.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    pub api_key: String,
    pub model: String,
    /// Keys this version doesn't know (written by a newer QStar, or synced from
    /// a Mac running one), kept so that saving doesn't drop them.
    #[serde(flatten)]
    pub other: Map<String, Value>,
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
            font_size: DEFAULT_FONT_SIZE,
            terminal_font_size: DEFAULT_FONT_SIZE,
            ui_size: DEFAULT_UI_SIZE,
            language: "system".into(),
            line_numbers: true,
            file_icons: "tags".into(),
            tab_size: 4,
            soft_wrap: false,
            vim_mode: false,
            helix_mode: false,
            minimap: true,
            sticky_scroll: true,
            preview_tabs: true,
            semantic_highlighting: true,
            format_on_save: false,
            auto_save: false,
            eol: "auto".into(),
            rulers: Vec::new(),
            render_whitespace: false,
            local_history: true,
            trim_trailing_whitespace: true,
            sleep_inactive_tabs: true,
            terminal_on_startup: false,
            sleep_after_minutes: 5.0,
            insert_final_newline: true,
            rainbow_indent: true,
            breadcrumbs: true,
            syntax_colors: "full".into(),
            tour_seen: false,
            live_server_port: 5500,
            live_server_browser: "built-in".into(),
            runner_clear_before_run: true,
            runner_save_before_run: true,
            runner_executor_map: BTreeMap::new(),
            extensions: Extensions::default(),
            sync: false,
            check_for_updates: true,
            auto_update: true,
            ai: AiSettings::default(),
            disabled_user_extensions: Vec::new(),
            remote_exclude: ["node_modules", "target", ".venv", "venv", "__pycache__", ".next", "dist", "build", ".cache"]
                .into_iter()
                .map(String::from)
                .collect(),
            collab_name: String::new(),
            other: Map::new(),
        }
    }
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            inline_suggestions: false,
            inline_model: String::new(),
            provider: "anthropic".into(),
            anthropic: ProviderSettings {
                api_key: String::new(),
                model: "claude-opus-5-5".into(),
                ..Default::default()
            },
            openai: ProviderSettings {
                api_key: String::new(),
                model: "gpt-5".into(),
                ..Default::default()
            },
            gemini: ProviderSettings {
                api_key: String::new(),
                model: "gemini-2.5-pro".into(),
                ..Default::default()
            },
            other: Map::new(),
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub fn dir() -> PathBuf {
        // A separate, explicit profile for reproducible launches on macOS,
        // where Launch Services may override HOME for a bundled app.
        if let Some(dir) = std::env::var_os("QSTAR_CONFIG_DIR").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return dir;
        }
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("qstar");
        // One-time migration from the app's earlier names, which were only
        // ever Mac builds. (Elsewhere a folder by those names is another
        // program's.)
        let old_names: &[&str] = if crate::util::MAC { &["orion", "eclipse", "ide"] } else { &[] };
        for old in old_names {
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
                crate::trace_startup("settings read");
                let (settings, problems) = Self::parse(&text);
                if !problems.is_empty() {
                    keep_broken_copy(&path, &text, &problems);
                }
                settings
            }
            Err(_) => {
                let settings = Self::default();
                settings.save();
                settings
            }
        }
    }

    /// Read settings.json text. Values that can't be read fall back to their
    /// defaults one by one (the rest of the file is kept); the problems found
    /// are returned so the caller can keep a copy of the original.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let (mut s, problems) = match serde_json::from_str::<Value>(text) {
            Ok(value) => lenient_from_value::<Settings>(value),
            Err(err) => (Self::default(), vec![format!("not valid JSON ({err})")]),
        };
        if let Some(name) = crate::themes::renamed_theme(&s.theme) {
            s.theme = name.into();
        }
        if s.helix_mode { s.vim_mode = false; }
        (s, problems)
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
            if let Err(e) = write_private(&path, text.as_bytes()) {
                log::warn!("couldn't save {}: {e}", path.display());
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

    /// Glass as it's shown: only where the desktop blurs what's behind it.
    pub fn glass_on(&self) -> bool {
        self.glass && glass_supported()
    }

    /// Opacity of the window tint behind glass chrome.
    pub fn glass_tint(&self) -> f32 {
        match self.glass_strength.as_str() {
            "clear" => 0.42,
            "tinted" => 0.86,
            _ => 0.68,
        }
    }

    pub fn minimal_syntax(&self) -> bool {
        self.syntax_colors == "minimal"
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

/// What a breakpoint does besides pausing: pause only when `condition` is
/// true or on the `hit`-th time, or log `log` instead of pausing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakpointMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

impl BreakpointMeta {
    /// A plain breakpoint.
    pub fn is_plain(&self) -> bool {
        self.condition.is_none() && self.hit.is_none() && self.log.is_none()
    }
}

/// Small persisted state that is not a preference: recent folders, layout.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub recent: Vec<PathBuf>,
    /// Folders added beside each opened folder (multi-folder workspaces).
    pub workspace_folders: std::collections::BTreeMap<String, Vec<PathBuf>>,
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
    /// Conditions, hit counts and log messages of those breakpoints, by
    /// file and line (plain breakpoints have none).
    #[serde(default)]
    pub breakpoint_meta: std::collections::BTreeMap<PathBuf, std::collections::BTreeMap<u32, BreakpointMeta>>,
    /// Debugger watch expressions.
    #[serde(default)]
    pub watches: Vec<String>,
    /// The launch.json configuration F5 starts, per folder ("" debugs the
    /// current file).
    #[serde(default)]
    pub launch_choice: std::collections::BTreeMap<String, String>,
    /// launch.json and tasks.json contents (hashed) the user agreed to run.
    #[serde(default)]
    pub trusted_launch: Vec<String>,
    /// Pinned tabs per folder.
    #[serde(default)]
    pub pinned: std::collections::BTreeMap<String, Vec<PathBuf>>,
    /// The windows open when QStar last quit, front window last.
    #[serde(default)]
    pub windows: Vec<SavedWindow>,
    /// Fingerprints of repositories whose own git filter settings the user
    /// allowed QStar's background git to use (see `git::held_back_filters`).
    #[serde(default)]
    pub git_filters_allowed: Vec<String>,
    /// Keys this version doesn't know (written by a newer QStar, or synced from
    /// a Mac running one), kept so that saving doesn't drop them.
    #[serde(flatten)]
    pub other: Map<String, Value>,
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
        let path = Self::path();
        let Ok(text) = std::fs::read_to_string(&path) else { return Self::default() };
        let (session, problems) = Self::parse(&text);
        if !problems.is_empty() {
            keep_broken_copy(&path, &text, &problems);
        }
        session
    }

    /// Read session.json text, keeping everything that can be read.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        match serde_json::from_str::<Value>(text) {
            Ok(value) => lenient_from_value::<Session>(value),
            Err(err) => (Self::default(), vec![format!("not valid JSON ({err})")]),
        }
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

/// Read `T` from JSON, keeping every value that can be read. When the whole
/// thing doesn't deserialize (a value of the wrong type, say), each leaf value
/// is tried on its own on top of the defaults, so one bad value costs only
/// itself, not its neighbours or the object around it. Returns the paths of
/// the values that were dropped.
/// Write `path` in one step: a private (0600, it can hold API keys) file
/// next to it, then renamed over it, so a crash mid-save never leaves a
/// half-written settings.json and the keys are never readable by others.
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.saving-{}", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut f = options.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn lenient_from_value<T: DeserializeOwned + Serialize + Default>(value: Value) -> (T, Vec<String>) {
    if let Ok(t) = serde_json::from_value::<T>(value.clone()) {
        return (t, Vec::new());
    }
    if !value.is_object() {
        return (T::default(), vec!["not a JSON object".into()]);
    }
    fn leaves(v: &Value, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Value)>) {
        match v {
            Value::Object(map) if !map.is_empty() => {
                for (k, child) in map {
                    path.push(k.clone());
                    leaves(child, path, out);
                    path.pop();
                }
            }
            _ => out.push((path.clone(), v.clone())),
        }
    }
    fn set(root: &mut Value, path: &[String], leaf: Value) {
        let mut cur = root;
        for key in &path[..path.len() - 1] {
            if !cur.is_object() {
                *cur = Value::Object(Map::new());
            }
            cur = cur.as_object_mut().unwrap().entry(key.clone()).or_insert(Value::Object(Map::new()));
        }
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        cur.as_object_mut().unwrap().insert(path[path.len() - 1].clone(), leaf);
    }
    let mut found = Vec::new();
    leaves(&value, &mut Vec::new(), &mut found);
    let mut base = serde_json::to_value(T::default()).unwrap_or_else(|_| Value::Object(Map::new()));
    let mut problems = Vec::new();
    for (path, leaf) in found {
        if path.is_empty() {
            continue;
        }
        let mut trial = base.clone();
        set(&mut trial, &path, leaf);
        if serde_json::from_value::<T>(trial.clone()).is_ok() {
            base = trial;
        } else {
            problems.push(format!("\"{}\" has a value this version can't read; using the default", path.join(".")));
        }
    }
    (serde_json::from_value(base).unwrap_or_default(), problems)
}

/// A file that couldn't be read in full, waiting to be shown to the user.
#[derive(Clone, Debug)]
pub struct LoadReport {
    pub file: PathBuf,
    pub problems: Vec<String>,
    /// Where the original was saved, if that worked.
    pub copy: Option<PathBuf>,
}

static LOAD_REPORTS: std::sync::Mutex<Vec<LoadReport>> = std::sync::Mutex::new(Vec::new());

/// Reports not yet shown; each is handed out once.
pub fn take_load_reports() -> Vec<LoadReport> {
    LOAD_REPORTS.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
}

/// Save the original of a file that couldn't be read in full, next to it, so
/// the next save (which writes only what was kept) can't lose it, and queue a
/// report for the user.
fn keep_broken_copy(path: &std::path::Path, text: &str, problems: &[String]) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    // The same broken file at every launch shouldn't leave a copy each time.
    let earlier = path.parent().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten().find(|e| {
        e.file_name().to_string_lossy().starts_with(&format!("{name}.unreadable-"))
            && std::fs::read(e.path()).is_ok_and(|bytes| bytes == text.as_bytes())
    });
    if let Some(earlier) = earlier {
        for p in problems {
            log::warn!("{name}: {p}");
        }
        if let Ok(mut reports) = LOAD_REPORTS.lock() {
            reports.push(LoadReport { file: path.to_path_buf(), problems: problems.to_vec(), copy: Some(earlier.path()) });
        }
        return;
    }
    let copy = path.with_file_name(format!("{name}.unreadable-{secs}"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A copy of settings.json can hold API keys: private from the start.
        options.mode(0o600);
    }
    let kept = match options.open(&copy).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())) {
        Ok(()) => {
            log::warn!("{name}: the original is kept at {}", copy.display());
            Some(copy)
        }
        Err(err) => {
            log::warn!("{name}: couldn't keep a copy of the original: {err}");
            None
        }
    };
    for p in problems {
        log::warn!("{name}: {p}");
    }
    if let Ok(mut reports) = LOAD_REPORTS.lock() {
        reports.push(LoadReport { file: path.to_path_buf(), problems: problems.to_vec(), copy: kept });
    }
}

/// What to tell the user about a report: (title, message).
pub fn describe(report: &LoadReport) -> (String, String) {
    let name = report.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    const SHOWN: usize = 3;
    let mut lines: Vec<String> = report.problems.iter().take(SHOWN).cloned().collect();
    if report.problems.len() > SHOWN {
        lines.push(format!("…and {} more", report.problems.len() - SHOWN));
    }
    let mut message = lines.join("\n");
    message.push_str("\n\nEverything else in the file was kept.");
    if let Some(copy) = &report.copy {
        let copy = copy.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        message.push_str(&format!(" The original is saved next to it as {copy}."));
    }
    (format!("Part of {name} couldn't be read"), message)
}

/// Whether the desktop blurs what's behind a translucent window. macOS and
/// Windows do; on Linux only Wayland compositors with a blur protocol do
/// (KDE Plasma). On X11, and on GNOME, Cinnamon or XFCE, "glass" would just
/// be see-through, other windows sharp and readable behind QStar's panels.
pub fn glass_supported() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let kde = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP"]
            .iter()
            .any(|k| std::env::var(k).is_ok_and(|d| d.to_ascii_uppercase().contains("KDE")));
        wayland && kde
    })
}

#[cfg(test)]
mod startup_preferences {
    use super::Settings;

    #[test]
    fn visual_defaults_stay_on_and_docked_shell_is_opt_in() {
        let (s, errors) = Settings::parse("{}");
        assert!(errors.is_empty());
        assert!(!s.terminal_on_startup && s.minimap && s.sticky_scroll && s.semantic_highlighting && s.glass);
        assert!(!s.helix_mode && !s.vim_mode);
        let (s, _) = Settings::parse(r#"{"vim_mode":true,"helix_mode":true,"terminal_on_startup":true}"#);
        assert!(s.helix_mode && !s.vim_mode && s.terminal_on_startup);
    }
}
