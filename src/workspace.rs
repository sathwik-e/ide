//! The window: title bar, explorer/search sidebar, tabbed editors, terminal
//! panel, a right-hand tool panel (browser, HTTP client, optional AI) and a
//! status bar. Every command is reachable from the keyboard and the palette.

use crate::util::Canonical as _;
use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, Theme, ThemeMode, ThemeRegistry, TitleBar,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    diff::{Diff, DiffFile, DiffState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
    input::{Editor, EditorState, InputEvent, Position, TabSize},
    text::TextView,
    notification::Notification,
    resizable::{h_resizable, resizable_panel, v_resizable},
    v_flex,
};
use gpui_kit::component::RopeExt as _;
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{collections::{BTreeMap, HashMap}, rc::Rc, sync::Arc, time::SystemTime};

#[path = "workspace_tools.rs"]
mod tool_review;
#[path = "workspace_kits.rs"]
mod kits_glue;
#[path = "workspace_ext.rs"]
mod ext_glue;
#[path = "workspace_multibuffer.rs"]
mod results_glue;
#[path = "workspace_peek.rs"]
mod peek_glue;
#[path = "workspace_split.rs"]
mod split_glue;
#[path = "workspace_debug.rs"]
mod debug_glue;
#[path = "workspace_selftest.rs"]
mod selftest_glue;
#[path = "workspace_quit.rs"]
mod quit_glue;
pub use quit_glue::{request_quit, should_close};
#[path = "workspace_prompt.rs"]
mod prompt_glue;
#[path = "workspace_git.rs"]
mod git_glue;
#[path = "workspace_tests.rs"]
mod tests_glue;
#[path = "workspace_snippets.rs"]
mod snippets_glue;
#[path = "workspace_nav.rs"]
mod nav_glue;
#[path = "workspace_vim.rs"]
mod vim_glue;
#[path = "workspace_cursor.rs"]
mod cursor_glue;
#[path = "workspace_minimap.rs"]
mod minimap_glue;
#[path = "workspace_files.rs"]
mod files_glue;
#[path = "workspace_editor.rs"]
mod editor_glue;
#[path = "workspace_compare.rs"]
mod compare_glue;
#[path = "workspace_replace.rs"]
mod replace_glue;
#[path = "workspace_outline.rs"]
mod outline_glue;
#[path = "workspace_recovery.rs"]
mod recovery_glue;
#[path = "workspace_memory.rs"]
mod memory_glue;
#[path = "workspace_reportfix.rs"]
mod reportfix_glue;
#[path = "workspace_termfind.rs"]
mod termfind_glue;
#[path = "workspace_stagetest.rs"]
mod stagetest_glue;
#[path = "workspace_tabs.rs"]
mod tabs_glue;
#[path = "workspace_tabtest.rs"]
mod tabtest_glue;
#[path = "workspace_rename.rs"]
mod rename_glue;
#[path = "workspace_lsptest.rs"]
mod lsptest_glue;
#[path = "workspace_bench.rs"]
mod bench_glue;
#[path = "workspace_shots.rs"]
mod shots_glue;
#[path = "workspace_terms.rs"]
mod terms_glue;
#[path = "workspace_notebook.rs"]
mod notebook_glue;
#[path = "workspace_dbgmore.rs"]
mod dbgmore_glue;
#[path = "workspace_dbgtest.rs"]
mod dbgtest_glue;
#[path = "workspace_github.rs"]
mod github_glue;
#[path = "workspace_folders.rs"]
mod folders_glue;
#[path = "workspace_a11y.rs"]
mod a11y_glue;
#[path = "workspace_i18n.rs"]
mod i18n_glue;
#[path = "workspace_code.rs"]
mod code_glue;
#[path = "workspace_plugins.rs"]
mod plugins_glue;
#[path = "workspace_remote.rs"]
mod remote_glue;
#[path = "workspace_collab.rs"]
mod collab_glue;
#[path = "workspace_unreal.rs"]
mod unreal_glue;
use gpui_kit::base::Selectable as _;

use crate::{
    ai::{AiPanel, EditorContext},
    browser::BrowserPanel,
    editing,
    explorer::{Explorer, ExplorerEvent},
    formatter,
    git::{GitEvent, GitPanel},
    lsp,
    http_client::HttpPanel,
    icons,
    live_server::LiveServer,
    palette::{CommandEntry, Palette, PaletteEvent},
    runner,
    search::{SearchEvent, SearchPanel},
    symbols,
    settings::{Session, Settings},
    settings_view::SettingsView,
    terminal::{TerminalEvent, TerminalView},
};

actions!(
    ide,
    [
        NewWindow,
        ReviewDevelopmentTools,
        SetUpLanguages,
        InstallShellCommand,
        UninstallShellCommand,
        OpenFolder,
        OpenFile,
        NewFile,
        Save,
        SaveAll,
        CloseTab,
        QuickOpen,
        CommandPalette,
        GoToLine,
        ToggleSidebar,
        ShowExplorer,
        FindInFiles,
        JumpToResultSource,
        EditSearchResults,
        EditProblems,
        ToggleTerminal,
        NewTerminal,
        SplitTerminal,
        ToggleBrowser,
        ToggleHttp,
        ToggleAi,
        RunFile,
        RunTestAtCursor,
        RunTestsInFile,
        FormatDocument,
        ToggleLiveServer,
        OpenSettings,
        OpenSettingsJson,
        NextTab,
        PrevTab,
        ToggleTheme,
        ToggleSoftWrap,
        ToggleRainbowIndent,
        ToggleMinimalSyntax,
        SetupAi,
        CloseFolder,
        Quit,
        CheckForUpdates,
        ToggleComment,
        MoveLineUp,
        MoveLineDown,
        DuplicateLineUp,
        DuplicateLineDown,
        DeleteLine,
        SelectNextOccurrence,
        ReopenClosedTab,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleMarkdownPreview,
        RunTask,
        GoToSymbol,
        ShowShortcuts,
        ShowWelcomeTour,
        ToggleZenMode,
        ShowSourceControl,
        ShowProblems,
        RestartLanguageServers,
        LiveOpenExternal,
        ToggleInspector,
    ]
);

const EDITOR_CTX: &str = "Input && mode == editor";

/// Identity for formatter notifications, so a new one replaces the last.
struct FormatterNotice;
/// Identity for Live Server notifications.
struct LiveNotice;
/// Identity for Run notifications.
struct RunNotice;

pub fn bind_keys(cx: &mut App) {
    crate::tour::bind_keys(cx);
    cx.bind_keys(key_bindings());
}

fn key_bindings() -> Vec<KeyBinding> {
    let mut keys = Vec::new();
    keys.extend(ext_glue::key_bindings());
    keys.extend(peek_glue::key_bindings());
    keys.extend(tabs_glue::key_bindings());
    keys.extend(code_glue::key_bindings());
    keys.extend(nav_glue::key_bindings());
    keys.extend(split_glue::key_bindings());
    keys.extend(debug_glue::key_bindings());
    keys.extend(editor_glue::key_bindings());
    keys.extend(compare_glue::key_bindings());
    keys.extend(replace_glue::key_bindings());
    keys.extend([
        KeyBinding::new(crate::util::shortcut("cmd-shift-n"), NewWindow, None),
        KeyBinding::new(crate::util::shortcut("cmd-o"), OpenFolder, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-o"), GoToSymbol, None),
        KeyBinding::new(crate::util::shortcut("cmd-n"), NewFile, None),
        KeyBinding::new(crate::util::shortcut("cmd-s"), Save, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-s"), SaveAll, None),
        KeyBinding::new(crate::util::shortcut("cmd-w"), CloseTab, None),
        KeyBinding::new(crate::util::shortcut("cmd-p"), QuickOpen, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-p"), CommandPalette, None),
        KeyBinding::new("alt-enter", JumpToResultSource, Some(EDITOR_CTX)),
        KeyBinding::new("ctrl-g", GoToLine, None),
        KeyBinding::new(crate::util::shortcut("cmd-b"), ToggleSidebar, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-e"), ShowExplorer, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-f"), FindInFiles, None),
        KeyBinding::new(crate::util::shortcut("cmd-j"), ToggleTerminal, None),
        KeyBinding::new("ctrl-`", ToggleTerminal, None),
        KeyBinding::new("ctrl-shift-`", NewTerminal, None),
        KeyBinding::new(crate::util::shortcut("cmd-\\"), SplitTerminal, Some("Terminal")),
        KeyBinding::new(crate::util::shortcut("cmd-shift-b"), ToggleBrowser, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-h"), ToggleHttp, None),
        KeyBinding::new(crate::util::shortcut("cmd-i"), ToggleAi, None),
        KeyBinding::new("ctrl-alt-n", RunFile, None),
        KeyBinding::new(crate::util::shortcut("cmd-r"), RunFile, None),
        // ⌥⌘T on a Mac; Ctrl+Alt+T opens a terminal on Linux desktops.
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-alt-t" } else { "ctrl-alt-shift-t" }, RunTestAtCursor, None),
        KeyBinding::new("shift-alt-f", FormatDocument, None),
        KeyBinding::new("alt-l", ToggleLiveServer, None),
        KeyBinding::new(crate::util::shortcut("cmd-,"), OpenSettings, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-right"), NextTab, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-left"), PrevTab, None),
        KeyBinding::new("alt-z", ToggleSoftWrap, None),
        KeyBinding::new(crate::util::shortcut("cmd-q"), Quit, None),
        KeyBinding::new(crate::util::shortcut("cmd-enter"), crate::http_client::SendRequest, Some("HttpPanel")),
        KeyBinding::new(crate::util::shortcut("cmd-shift-t"), ReopenClosedTab, None),
        KeyBinding::new(crate::util::shortcut("cmd-="), ZoomIn, None),
        KeyBinding::new(crate::util::shortcut("cmd-+"), ZoomIn, None),
        KeyBinding::new(crate::util::shortcut("cmd--"), ZoomOut, None),
        KeyBinding::new(crate::util::shortcut("cmd-0"), ZoomReset, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-v"), ToggleMarkdownPreview, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-r"), RunTask, None),
        KeyBinding::new(crate::util::shortcut("cmd-k cmd-s"), ShowShortcuts, None),
        KeyBinding::new(crate::util::shortcut("cmd-k z"), ToggleZenMode, None),
        KeyBinding::new("ctrl-shift-g", ShowSourceControl, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-m"), ShowProblems, None),
        KeyBinding::new(crate::util::shortcut("cmd-alt-i"), ToggleInspector, None),
        // Editor commands, bound in the code editor's context so they win over
        // the engine's defaults where they overlap.
        KeyBinding::new(crate::util::shortcut("cmd-/"), ToggleComment, Some(EDITOR_CTX)),
        KeyBinding::new("alt-up", MoveLineUp, Some(EDITOR_CTX)),
        KeyBinding::new("alt-down", MoveLineDown, Some(EDITOR_CTX)),
        KeyBinding::new("shift-alt-up", DuplicateLineUp, Some(EDITOR_CTX)),
        KeyBinding::new("shift-alt-down", DuplicateLineDown, Some(EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-shift-k"), DeleteLine, Some(EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-d"), SelectNextOccurrence, Some(EDITOR_CTX)),
        KeyBinding::new("f12", gpui_kit::component::input::GoToDefinition, Some(EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-alt-f"), gpui_kit::component::input::Replace, Some(EDITOR_CTX)),
        KeyBinding::new(crate::util::shortcut("cmd-shift-f"), FindInFiles, Some(EDITOR_CTX)),
    ]);
    // Last: a key bound everywhere goes before those of the terminal that were
    // bound earlier, and Ctrl+Shift+F is Find in Files elsewhere.
    keys.extend(crate::terminal::key_bindings());
    keys
}

#[cfg(test)]
mod key_tests {
    use super::*;

    /// What the terminal's keys do where it is in front, whatever they do elsewhere.
    #[core::prelude::v1::test]
    fn the_terminal_goes_first_in_the_terminal() {
        let keymap = Keymap::new(key_bindings());
        let contexts = ["Workspace", "Terminal"].map(|name| KeyContext::parse(name).unwrap());
        for binding in crate::terminal::key_bindings() {
            if !binding.predicate().is_some_and(|p| p.eval(&contexts)) {
                continue;
            }
            let typed: Vec<Keystroke> = binding.keystrokes().iter().map(|k| k.inner().clone()).collect();
            let (found, _) = keymap.bindings_for_input(&typed, &contexts);
            assert!(found[0].action().partial_eq(binding.action()), "{typed:?} does {:?}", found[0].action());
        }
        let find = if crate::util::MAC { "cmd-shift-f" } else { "ctrl-shift-f" };
        let (found, _) = keymap.bindings_for_input(&[Keystroke::parse(find).unwrap()], &contexts[..1]);
        assert!(found[0].action().partial_eq(&FindInFiles));
    }
}

pub fn set_menus(cx: &mut App) {
    use crate::i18n::tr;
    cx.set_menus(vec![
        Menu {
            name: "QStar".into(),
            items: vec![
                MenuItem::action(tr("Check for Updates…"), CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action(tr("Settings…"), OpenSettings),
                MenuItem::action(tr("Toggle Light/Dark"), ToggleTheme),
                MenuItem::action(tr("Edit settings.json"), OpenSettingsJson),
                MenuItem::separator(),
                MenuItem::action(tr("Set Up Languages…"), SetUpLanguages),
                MenuItem::action(tr("Review Development Tools"), ReviewDevelopmentTools),
                MenuItem::action(tr("Install 'qstar' Command in PATH"), InstallShellCommand),
                MenuItem::separator(),
                MenuItem::action(tr("Quit QStar"), Quit),
            ],
            disabled: false,
        },
        Menu {
            name: tr("File").into(),
            items: vec![
                MenuItem::action(tr("New File"), NewFile),
                MenuItem::action(tr("New Window"), NewWindow),
                MenuItem::action(tr("Open…"), OpenFolder),
                MenuItem::action(tr("Open File…"), OpenFile),
                MenuItem::separator(),
                MenuItem::action(tr("Save"), Save),
                MenuItem::action(tr("Save All"), SaveAll),
                MenuItem::separator(),
                MenuItem::action(tr("Close Tab"), CloseTab),
                MenuItem::action(tr("Reopen Closed Tab"), ReopenClosedTab),
                MenuItem::action(tr("Close Folder"), CloseFolder),
            ],
            disabled: false,
        },
        Menu {
            name: tr("Edit").into(),
            items: vec![
                MenuItem::os_action(tr("Undo"), gpui_kit::component::input::Undo, OsAction::Undo),
                MenuItem::os_action(tr("Redo"), gpui_kit::component::input::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action(tr("Cut"), gpui_kit::component::input::Cut, OsAction::Cut),
                MenuItem::os_action(tr("Copy"), gpui_kit::component::input::Copy, OsAction::Copy),
                MenuItem::os_action(tr("Paste"), gpui_kit::component::input::Paste, OsAction::Paste),
                MenuItem::os_action(
                    tr("Select All"),
                    gpui_kit::component::input::SelectAll,
                    OsAction::SelectAll,
                ),
                MenuItem::separator(),
                MenuItem::action(tr("Format Document"), FormatDocument),
                MenuItem::separator(),
                MenuItem::action(tr("Go to Definition"), gpui_kit::component::input::GoToDefinition),
                MenuItem::action(tr("Find All References"), code_glue::FindReferences),
                MenuItem::action(tr("Rename Symbol"), code_glue::RenameSymbol),
                MenuItem::action(tr("Quick Fix…"), gpui_kit::component::input::ToggleCodeActions),
                MenuItem::action(tr("Show Parameter Hints"), code_glue::ShowSignatureHelp),
                MenuItem::separator(),
                MenuItem::action(tr("Toggle Comment"), ToggleComment),
                MenuItem::action(tr("Move Line Up"), MoveLineUp),
                MenuItem::action(tr("Move Line Down"), MoveLineDown),
                MenuItem::action(tr("Duplicate Line"), DuplicateLineDown),
                MenuItem::action(tr("Delete Line"), DeleteLine),
                MenuItem::action(tr("Select Next Occurrence"), SelectNextOccurrence),
                MenuItem::separator(),
                MenuItem::action(tr("Toggle Bookmark"), ext_glue::ToggleBookmark),
                MenuItem::action(tr("Next Bookmark"), ext_glue::NextBookmark),
                MenuItem::action(tr("Previous Bookmark"), ext_glue::PrevBookmark),
                MenuItem::separator(),
                MenuItem::action(tr("Sort Lines Ascending"), ext_glue::SortLinesAscending),
                MenuItem::action(tr("Transform to UPPERCASE"), ext_glue::UpperCase),
                MenuItem::action(tr("Transform to lowercase"), ext_glue::LowerCase),
            ],
            disabled: false,
        },
        Menu {
            name: tr("View").into(),
            items: vec![
                MenuItem::action(tr("Command Palette"), CommandPalette),
                MenuItem::action(tr("Quick Open"), QuickOpen),
                MenuItem::separator(),
                MenuItem::action(tr("Explorer"), ShowExplorer),
                MenuItem::action(tr("Find in Files"), FindInFiles),
                MenuItem::action(tr("Replace in Files"), replace_glue::ReplaceInFiles),
                MenuItem::action(tr("Toggle Sidebar"), ToggleSidebar),
                MenuItem::action(tr("Toggle Terminal"), ToggleTerminal),
                MenuItem::action(tr("Browser"), ToggleBrowser),
                MenuItem::action(tr("HTTP Client"), ToggleHttp),
                MenuItem::action(tr("AI Assistant"), ToggleAi),
                MenuItem::separator(),
                MenuItem::action(tr("Source Control"), ShowSourceControl),
                MenuItem::action(tr("Problems"), ShowProblems),
                MenuItem::action(tr("Inspector"), ToggleInspector),
                MenuItem::action(tr("TODOs"), ext_glue::ShowTodos),
                MenuItem::action(tr("Markdown Preview"), ToggleMarkdownPreview),
                MenuItem::separator(),
                MenuItem::action(tr("Zoom In"), ZoomIn),
                MenuItem::action(tr("Zoom Out"), ZoomOut),
                MenuItem::action(tr("Reset Zoom"), ZoomReset),
                MenuItem::action(tr("Zen Mode"), ToggleZenMode),
                MenuItem::action(tr("Split Editor"), split_glue::SplitEditor),
                MenuItem::action(tr("Close Split"), split_glue::CloseSplit),
                MenuItem::separator(),
                MenuItem::action(tr("Toggle Word Wrap"), ToggleSoftWrap),
                MenuItem::action(tr("Toggle Rainbow Indent"), ToggleRainbowIndent),
                MenuItem::action(tr("Toggle Minimal Code Colors"), ToggleMinimalSyntax),
            ],
            disabled: false,
        },
        Menu {
            name: tr("Run").into(),
            items: vec![
                MenuItem::action(tr("Run File"), RunFile),
                MenuItem::action(tr("Run Test at Cursor"), RunTestAtCursor),
                MenuItem::action(tr("Run Tests in File"), RunTestsInFile),
                MenuItem::action(tr("Run Task…"), RunTask),
                MenuItem::separator(),
                MenuItem::action(tr("Start Debugging / Continue"), debug_glue::StartDebugging),
                MenuItem::action(tr("Stop Debugging"), debug_glue::StopDebugging),
                MenuItem::action(tr("Restart Debugging"), debug_glue::RestartDebugging),
                MenuItem::action(tr("Step Over"), debug_glue::StepOver),
                MenuItem::action(tr("Step Into"), debug_glue::StepInto),
                MenuItem::action(tr("Step Out"), debug_glue::StepOut),
                MenuItem::action(tr("Toggle Breakpoint"), debug_glue::ToggleBreakpoint),
                MenuItem::separator(),
                MenuItem::action(tr("Go Live / Stop Live Server"), ToggleLiveServer),
                MenuItem::action(tr("Open Live Page in Default Browser"), LiveOpenExternal),
                MenuItem::action(tr("Live Server"), ToggleLiveServer),
                MenuItem::action(tr("New Terminal"), NewTerminal),
            ],
            disabled: false,
        },
        Menu {
            name: tr("Help").into(),
            items: vec![
                MenuItem::action(tr("Welcome Tour"), ShowWelcomeTour),
                MenuItem::action(tr("Keyboard Shortcuts"), ShowShortcuts),
                MenuItem::separator(),
                MenuItem::action(tr("Check for Updates…"), CheckForUpdates),
            ],
            disabled: false,
        },
    ]);
}

enum BufferKind {
    Text(Entity<EditorState>),
    Settings(Entity<SettingsView>),
    Diff(Entity<DiffState>, String),
    Image,
    /// A rendered document (PDF, media, notebook, table, Office…).
    Doc(Entity<gpui_webview::WebView>, crate::viewer::DocKind),
    /// A saved text tab whose editor was released to save memory; it wakes
    /// (reloads from disk) at the same cursor when shown.
    Sleeping(Position),
    /// A restored tab whose file has not been read yet.
    Deferred,
    /// First bytes of a non-text file (for the hex view) and its full size.
    Binary(Rc<Vec<u8>>, u64),
}

/// The corner of the tabs, editor and terminal beside the sidebar.
const CARD_RADIUS: Pixels = px(10.);

/// Below this many bytes a file's symbols are found on the spot.
const SMALL_CRUMBS: usize = 32 * 1024;

/// All edits in one timer interval share a single wake-up.
#[derive(Default)]
struct PendingSync(std::collections::HashSet<u64>);

impl PendingSync {
    fn queue(&mut self, id: u64) -> bool {
        let first = self.0.is_empty();
        self.0.insert(id);
        first
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pending_sync_coalesces_edits_by_tab_not_position() {
    let mut pending = PendingSync::default();
    assert!(pending.queue(9));
    assert!(!pending.queue(9));
    assert!(!pending.queue(4));
    let tabs = [4, 12, 9, 20];
    assert_eq!(tabs.into_iter().filter(|id| pending.0.contains(id)).collect::<Vec<_>>(), [4, 9]);
    pending.0.clear();
    assert!(pending.queue(4));
}

struct Buffer {
    id: u64,
    /// Which side of a split editor the tab is on (0 left, 1 right).
    pane: usize,
    path: Option<PathBuf>,
    results: Option<Box<results_glue::ResultTab>>,
    kind: BufferKind,
    language: String,
    dirty: bool,
    tab: TabSize,
    doc: Option<Rc<lsp::Document>>,
    mtime: Option<SystemTime>,
    last_shown: std::time::Instant,
    /// The file's encoding and line endings, kept when it's saved.
    format: TextFormat,
    _subscription: Option<Subscription>,
}

/// How a text file is stored: written back the same way it was read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TextFormat {
    pub encoding: crate::textfile::Encoding,
    pub eol: crate::textfile::Eol,
}

impl Buffer {
    fn title(&self) -> String {
        if let Some(tab) = &self.results { return tab.model.title.clone(); }
        if matches!(self.kind, BufferKind::Settings(_)) {
            return "Settings".into();
        }
        if let BufferKind::Diff(_, title) = &self.kind {
            return title.clone();
        }
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".into())
    }

    fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.kind {
            BufferKind::Text(e) => Some(e),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SidebarMode {
    Files,
    Search,
    Git,
    Outline,
}

#[derive(Clone, Copy, PartialEq)]
enum BottomTab {
    Terminal,
    Problems,
    Todos,
    Debug,
}

enum LspEntry {
    Starting(Vec<u64>),
    Ready(Arc<lsp::LspClient>),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Browser,
    Http,
    Ai,
    Preview,
    Inspector,
}

pub struct Workspace {
    focus_handle: FocusHandle,
    explorer: Entity<Explorer>,
    search: Entity<SearchPanel>,
    sidebar_mode: SidebarMode,
    sidebar_visible: bool,
    buffers: Vec<Buffer>,
    /// The focused tab (an index into `buffers`), in the focused pane.
    active: Option<usize>,
    /// Two editor groups side by side.
    split: bool,
    focused_pane: usize,
    /// The tab each pane shows.
    pane_active: [Option<u64>; 2],
    /// The git change shown inline (see `peek_glue`).
    peek: Option<peek_glue::ChangePeek>,
    /// The debugger (see `debug_glue`).
    debug: debug_glue::DebugState,
    next_id: u64,
    terminals: Vec<Entity<TerminalView>>,
    active_terminal: usize,
    /// Two terminals shown side by side (left, right), while both are open.
    term_split: Option<(EntityId, EntityId)>,
    terminal_visible: bool,
    /// The docked terminal is showing but its shell starts after the first
    /// frame, so the window is not kept waiting for it.
    terminal_starting: bool,
    runner_terminal: Option<EntityId>,
    /// Kits this window waits for, and what goes on once each is there.
    kit_waiting: Vec<(&'static crate::kits::Kit, Option<kits_glue::Waiting>)>,
    /// Package installs you chose to run without: not asked again.
    packages_skipped: std::collections::HashSet<String>,
    tool: Option<Tool>,
    browser: Option<Entity<BrowserPanel>>,
    http: Option<Entity<HttpPanel>>,
    ai: Option<Entity<AiPanel>>,
    palette: Option<Entity<Palette>>,
    files_index: Rc<Vec<String>>,
    live: Option<LiveServer>,
    branch: Option<String>,
    git: Entity<GitPanel>,
    git_changes: usize,
    bottom_tab: BottomTab,
    lsp: HashMap<&'static str, LspEntry>,
    lsp_tx: smol::channel::Sender<lsp::ServerEvent>,
    diagnostics: BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>>,
    closed: Vec<PathBuf>,
    zen: Option<(bool, bool, Option<Tool>)>,
    sync_pending: PendingSync,
    /// Signature help: the tab showing it, and the latest request's number
    /// (older answers are dropped). See `code_glue`.
    signature: Option<u64>,
    signature_seq: u64,
    auto_save_gen: u64,
    format_error: Option<String>,
    _live_task: Option<Task<()>>,
    /// Markdown preview source: (buffer id, text), refreshed on edits only.
    preview: Option<(u64, SharedString)>,
    /// Inspector data for the active file: (buffer id, line count, symbols).
    inspector: Option<(u64, usize, Vec<symbols::Symbol>)>,
    /// The active file's symbols and where each ends, for the breadcrumbs.
    crumb_task: Option<Task<()>>,
    /// How many lines the file had then, and how long finding them took.
    crumb_scan: (usize, std::time::Duration),
    crumbs: Option<(u64, Vec<symbols::Symbol>, Vec<u32>, Vec<crate::testing::Test>)>,
    /// Each tab's caret (line, offset), kept by an observer so drawing needn't
    /// read the editors (see workspace_cursor.rs).
    cursors: HashMap<u64, (u32, usize)>,
    /// What the caret's line decides on screen (breadcrumbs, the outline's
    /// highlight), per shown tab, as last drawn.
    line_views: HashMap<u64, cursor_glue::LineView>,
    /// The status bar's caret position, a view of its own.
    cursor_status: Entity<cursor_glue::CursorStatus>,
    /// Each text tab's editor view (see workspace_cursor.rs).
    editor_views: std::cell::RefCell<HashMap<u64, Entity<cursor_glue::EditorPane>>>,
    /// And the breadcrumbs above it.
    crumb_views: std::cell::RefCell<HashMap<u64, Entity<cursor_glue::Crumbs>>>,
    session: Rc<std::cell::RefCell<Session>>,
    /// Built-in extension state per text buffer id.
    ext: HashMap<u64, crate::ext::BufferExt>,
    ext_settings: crate::settings::Extensions,
    ext_theme_key: String,
    demand_frame: Option<(&'static str, std::time::Instant)>,
    /// How many times the whole window was built, for a self-test: moving
    /// around in a file mustn't.
    builds: usize,
    cursor_idle: Option<Task<()>>,
    unused_servers: HashMap<&'static str, std::time::Instant>,
    /// Servers that said their colors (`true`) or type hints changed, and when.
    server_refreshes: Vec<(std::sync::Weak<lsp::LspClient>, bool, std::time::Instant)>,
    server_refresh_wait: Option<Task<()>>,
    todo_list: ext_glue::TodoList,
    /// HEAD commit last seen, to refresh git gutters after commits.
    last_head: Option<String>,
    /// A picker/prompt to show on the next `open_palette("!task")`, and what
    /// to do with the answer (see `prompt_glue`).
    prompt_items: Option<prompt_glue::PendingPrompt>,
    prompt_answer: Option<prompt_glue::OnAnswer>,
    /// User extensions (see `plugins_glue`).
    plugins: plugins_glue::PluginState,
    /// Where Run and new terminals execute: here, over SSH or in a dev container.
    remote: remote_glue::RemoteState,
    /// The Unreal project open here, if any (see `unreal_glue`).
    unreal: unreal_glue::UnrealState,
    /// Live collaboration session (see `collab_glue`).
    collab: collab_glue::CollabState,
    vim: vim_glue::VimState,
    editor_extra: editor_glue::EditorExtras,
    outline: outline_glue::OutlineState,
    recovery: recovery_glue::RecoveryState,
    tabs: tabs_glue::TabState,
    notebooks: notebook_glue::NotebookState,
    gh: github_glue::GitHubState,
    /// Minimap and sticky scroll views, by buffer id.
    /// Each text tab's minimap and sticky scroll, with the editor they were
    /// made for: drawing checks that without reading the minimap, which
    /// changes on every keystroke.
    chrome: std::cell::RefCell<HashMap<u64, (Entity<crate::minimap::Minimap>, Entity<crate::minimap::StickyScroll>, EntityId)>>,
    _index_task: Option<Task<()>>,
    _layout_save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

fn detect_indent(text: &str, default: usize) -> TabSize {
    let mut tabs = 0;
    let mut spaces: [usize; 9] = [0; 9];
    for line in text.lines().take(2000) {
        if line.starts_with('\t') {
            tabs += 1;
        } else {
            let n = line.chars().take_while(|c| *c == ' ').count();
            if n > 0 && n <= 8 && line.len() > n {
                spaces[n] += 1;
            }
        }
    }
    let space_lines: usize = spaces.iter().sum();
    if tabs > space_lines && tabs > 0 {
        return TabSize {
            tab_size: default,
            hard_tabs: true,
        };
    }
    let size = if spaces[2] > 0 && spaces[2] >= spaces[4] / 2 && spaces[2] >= spaces[3] {
        2
    } else if spaces[4] > 0 {
        4
    } else if space_lines == 0 {
        default
    } else {
        default
    };
    TabSize {
        tab_size: size,
        hard_tabs: false,
    }
}

fn walk_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(".git" | ".DS_Store" | ".localized" | ".Spotlight-V100" | ".Trashes" | ".fseventsd")
            )
        })
        .build()
        .flatten()
    {
        if entry.file_type().is_some_and(|t| t.is_file()) {
            if let Ok(rel) = entry.path().strip_prefix(root) {
                out.push(rel.to_string_lossy().to_string());
            }
            if out.len() >= 100_000 {
                break;
            }
        }
    }
    out.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
    out
}

fn read_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git/HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => branch.to_string(),
        None => head.chars().take(7).collect(),
    })
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

fn hex(c: Hsla) -> String {
    let c = c.to_rgb();
    let b = |x: f32| (x * 255.).round().clamp(0., 255.) as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// What a new window starts with.
pub enum Start {
    /// The front window at launch: command-line paths and Finder requests,
    /// else this folder (the one it showed last time).
    Restore(Option<PathBuf>),
    /// Another window from last time, reopened with its folder and tabs.
    Saved(Option<PathBuf>),
    /// A fresh window on the welcome page (⇧⌘N).
    Empty,
    /// Files and folders handed to a new window.
    Paths(Vec<crate::opener::Request>),
}

impl Workspace {
    pub fn new(start: Start, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let explorer = cx.new(Explorer::new);
        let search = cx.new(|cx| SearchPanel::new(window, cx));
        let mut subs = vec![
            cx.observe_global_in::<Settings>(window, |this, window, cx| this.apply_semantic_setting(window, cx)),
            cx.subscribe_in(&explorer, window, |this, _, event, window, cx| match event {
                ExplorerEvent::Open(path) => {
                    this.open_path(path.clone(), window, cx);
                    // A double click keeps a previewed file open.
                    if let Some(id) = this.buffers.iter().find(|b| b.path.as_ref() == Some(path)).map(|b| b.id) {
                        this.keep_tab(id, cx);
                    }
                }
                ExplorerEvent::Preview(path) => this.open_preview(path.clone(), window, cx),
                ExplorerEvent::RenameRequested(from, to) => this.rename_path(from.clone(), to.clone(), window, cx),
                ExplorerEvent::OpenTerminalAt(dir) => {
                    this.new_terminal(Some(dir.clone()), window, cx);
                }
                ExplorerEvent::OpenLive(path) => this.start_live(Some(path.clone()), window, cx),
                ExplorerEvent::Compare(first, second) => this.compare_files(first.clone(), second.clone(), window, cx),
                ExplorerEvent::RemoveFolder(path) => this.remove_folder(path.clone(), cx),
                ExplorerEvent::FilesChanged(paths) => {
                    this.branch = this.root(cx).as_deref().and_then(read_branch);
                    this.reindex(cx);
                    this.reload_changed(paths.clone(), window, cx);
                    this.git.update(cx, |g, cx| g.refresh(cx));
                    this.ext_schedule_todo_scan(cx);
                }
                ExplorerEvent::Created(..) => this.remote_mirror_change(event.clone(), cx),
                ExplorerEvent::Deleted(path) => {
                    this.remote_mirror_change(event.clone(), cx);
                    let gone: Vec<usize> = this
                        .buffers
                        .iter()
                        .enumerate()
                        .filter(|(_, b)| b.path.as_ref().is_some_and(|p| p.starts_with(path)))
                        .map(|(i, _)| i)
                        .collect();
                    for ix in gone.into_iter().rev() {
                        this.remove_buffer(ix, window, cx);
                    }
                }
                ExplorerEvent::Renamed(from, to) => {
                    this.remote_mirror_change(event.clone(), cx);
                    for b in this.buffers.iter_mut() {
                        if let Some(p) = &b.path {
                            if let Ok(rest) = p.strip_prefix(from) {
                                b.path = Some(if rest.as_os_str().is_empty() {
                                    to.clone()
                                } else {
                                    to.join(rest)
                                });
                            }
                        }
                    }
                    let ids: Vec<u64> = this.buffers.iter().map(|b| b.id).collect();
                    for id in ids {
                        this.ext_set_completions(id, cx);
                    }
                    // The path decides whether a file has tests.
                    this.refresh_crumbs(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                SearchEvent::Open(path, line) => {
                    this.open_path(path.clone(), window, cx);
                    this.go_to(*line, 1, window, cx);
                }
                SearchEvent::EditResults => this.edit_search_results(window, cx),
                SearchEvent::ReplaceAll(request) => this.replace_in_files(request.clone(), window, cx),
            }),
        ];
        subs.push(cx.observe_global_in::<Settings>(window, |this, window, cx| this.apply_settings(window, cx)));
        // Don't leave a debugged program (or its adapter) running after quit.
        subs.push(cx.on_app_quit(|this, _| {
            this.dbg_shutdown();
            async {}
        }));
        // Files from Finder or `qstar` go to the window you used last.
        subs.push(cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                crate::opener::Windows::touch(cx, window.window_handle());
                cx.defer(crate::opener::Windows::save_layout);
            }
        }));
        // Remember where the window is, a moment after it stops moving.
        subs.push(cx.observe_window_bounds(window, |this, _, cx| {
            this._layout_save = Some(cx.spawn(async move |_, cx| {
                smol::Timer::after(std::time::Duration::from_millis(600)).await;
                let _ = cx.update(crate::opener::Windows::save_layout);
            }));
        }));
        let git = cx.new(|cx| GitPanel::new(window, cx));
        subs.push(cx.subscribe_in(&git, window, |this, _, event, window, cx| match event {
            GitEvent::OpenDiff { path, staged, untracked } => {
                this.open_diff(path.clone(), *staged, *untracked, window, cx)
            }
            GitEvent::OpenConflict(path) => this.open_conflict(path.clone(), window, cx),
            GitEvent::Changed(n) => {
                this.git_changes = *n;
                this.ext_head_check(window, cx);
                cx.notify();
            }
        }));

        // Diagnostics from every language server arrive on one channel.
        let (lsp_tx, lsp_rx) = smol::channel::unbounded::<lsp::ServerEvent>();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = lsp_rx.recv().await {
                let ok = match event {
                    lsp::ServerEvent::Diagnostics { uri, diagnostics } => {
                        this.update_in(cx, |this, _, cx| this.set_diagnostics(&uri, diagnostics, cx))
                    }
                    lsp::ServerEvent::ApplyEdit(edit) => this.update_in(cx, |this, window, cx| {
                        this.apply_workspace_edit(&edit, "Quick Fix", window, cx);
                    }),
                    lsp::ServerEvent::Refresh { client, colors } => {
                        this.update_in(cx, |this, window, cx| this.ext_server_refresh(client, colors, window, cx))
                    }
                };
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        let session = crate::settings::SharedSession::get(cx);
        let this = Self {
            focus_handle: cx.focus_handle(),
            explorer,
            search,
            sidebar_mode: SidebarMode::Files,
            sidebar_visible: true,
            buffers: Vec::new(),
            active: None,
            split: false,
            focused_pane: 0,
            pane_active: [None, None],
            peek: None,
            debug: debug_glue::DebugState::default(),
            next_id: 1,
            terminals: Vec::new(),
            active_terminal: 0,
            term_split: None,
            terminal_visible: false,
            terminal_starting: false,
            runner_terminal: None,
            kit_waiting: Vec::new(),
            packages_skipped: Default::default(),
            tool: None,
            browser: None,
            http: None,
            ai: None,
            palette: None,
            files_index: Rc::default(),
            live: None,
            branch: None,
            git,
            git_changes: 0,
            bottom_tab: BottomTab::Terminal,
            lsp: HashMap::new(),
            lsp_tx,
            diagnostics: BTreeMap::new(),
            closed: Vec::new(),
            zen: None,
            sync_pending: PendingSync::default(),
            signature: None,
            signature_seq: 0,
            auto_save_gen: 0,
            format_error: None,
            _live_task: None,
            preview: None,
            inspector: None,
            crumb_task: None,
            crumb_scan: Default::default(),
            crumbs: None,
            cursors: HashMap::new(),
            line_views: HashMap::new(),
            editor_views: Default::default(),
            crumb_views: Default::default(),
            cursor_status: {
                let workspace = cx.entity().downgrade();
                cx.new(|_| cursor_glue::CursorStatus { workspace })
            },
            ext: HashMap::new(),
            ext_settings: Settings::get(cx).extensions.clone(),
            ext_theme_key: String::new(),
            demand_frame: None,
            builds: 0,
            cursor_idle: None,
            unused_servers: HashMap::new(),
            server_refreshes: Vec::new(),
            server_refresh_wait: None,
            todo_list: ext_glue::TodoList::default(),
            prompt_items: None,
            prompt_answer: None,
            plugins: plugins_glue::PluginState::default(),
            remote: remote_glue::RemoteState::default(),
            unreal: unreal_glue::UnrealState::default(),
            collab: collab_glue::CollabState::default(),
            vim: vim_glue::VimState::default(),
            editor_extra: editor_glue::EditorExtras::default(),
            outline: outline_glue::OutlineState::default(),
            recovery: recovery_glue::RecoveryState::default(),
            tabs: tabs_glue::TabState::default(),
            notebooks: notebook_glue::NotebookState::default(),
            gh: github_glue::GitHubState::default(),
            chrome: Default::default(),
            last_head: None,
            session,
            _layout_save: None,
            _index_task: None,
            _subscriptions: subs,
        };

        if crate::demand_start().is_some() && let Some(start) = crate::STARTED.get().copied() {
            window.on_next_frame(move |_, _| crate::demand_elapsed("main-to-callback", start));
        }

        // Open the project after the first frame, so the window appears even
        // while macOS asks for folder access.
        cx.defer_in(window, move |this, window, cx| {
            this.show_load_reports(window, cx);
            // Custom shortcuts (the keymap is shared: once is enough).
            if !cx.has_global::<crate::keybindings::UserKeys>() {
                this.keybindings_load(false, window, cx);
            }
            this.vim_start(window, cx);
            this.nb_start(window, cx);
            // First launch: introduce QStar (once, in the first window only).
            // (Never during self-tests, benchmarks and screenshots, which drive the window.)
            let scripted = std::env::args().any(|a| a.starts_with("--selftest") || a.starts_with("--bench") || a == "--screenshots");
            if !scripted && crate::opener::Windows::count(cx) <= 1 {
                let first = !Settings::get(cx).tour_seen;
                if first {
                    crate::tour::Tour::open(cx.entity().downgrade(), window, cx);
                }
                if first || std::env::args().any(|a| a == "--review-tools") {
                    this.review_tools(first, window, cx);
                }
            }
            // Back up unsaved tabs, in case QStar doesn't get to close.
            cx.spawn(async move |this, cx| loop {
                smol::Timer::after(std::time::Duration::from_secs(2)).await;
                if this.update(cx, |this, cx| this.recovery_tick(cx)).is_err() {
                    break;
                }
            })
            .detach();
            let restore = matches!(start, Start::Restore(_));
            let (mut requested, folder): (Vec<crate::opener::Request>, Option<PathBuf>) = match start {
                Start::Restore(folder) => (
                    std::env::args()
                        .skip(1)
                        .filter(|a| !a.starts_with("-psn_") && !a.starts_with('-'))
                        .map(|a| crate::opener::Request::parse(&a))
                        .collect(),
                    folder,
                ),
                Start::Saved(folder) => (Vec::new(), folder),
                Start::Paths(paths) => (paths, None),
                Start::Empty => (Vec::new(), None),
            };
            if restore && let Some(incoming) = cx.try_global::<crate::opener::Incoming>().cloned() {
                // Files macOS sent before this window existed (e.g. the
                // double-click that launched QStar).
                for batch in crate::opener::batches(incoming.take_leading()) {
                    requested.extend(batch.requests);
                }
            }
            if restore && std::env::args().any(|a| a == "--selftest-new-window") {
                // Dispatch ⇧⌘N's action through this window, as the key would.
                window.dispatch_action(Box::new(NewWindow), cx);
            }
            if restore && std::env::args().any(|a| a == "--selftest-features") {
                this.ext_start(cx);
                this.spawn_terminal(None, false, window, cx);
                this.features_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-collab-host" || a == "--selftest-collab-guest") {
                this.collab_selftest(std::env::args().any(|a| a == "--selftest-collab-host"), window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-remote") {
                this.remote_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-unreal") {
                this.unreal_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-tests") {
                this.tests_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-git") {
                this.git_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-github") {
                this.github_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-i18n") {
                this.i18n_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-a11y") {
                this.a11y_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-sync") {
                this.sync_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-folders") {
                this.folders_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-java") {
                this.java_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-tabs") {
                this.tabs_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--screenshots") {
                this.screenshots(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--bench") {
                Self::bench_mark_first_frame(window);
                this.bench(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-lsp-extras") {
                this.lsp_extras_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-stage") {
                this.stage_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-terminal") {
                this.terminal_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-rough-edges") {
                this.rough_edges_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-memory") {
                this.memory_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-recovery-crash") {
                this.recovery_crash_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-recovery") {
                this.recovery_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-debugger") {
                this.debugger_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-csharp") {
                this.csharp_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-notebook") {
                this.nb_start(window, cx);
                this.notebook_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-terms") {
                this.terms_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-kits") {
                this.kits_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-outline") {
                this.outline_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-replace") {
                this.replace_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-compare") {
                this.compare_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-editor") {
                this.editor_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-files") {
                this.files_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-minimap") {
                this.minimap_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-vim") {
                this.vim_start(window, cx);
                this.vim_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-keys") {
                this.keys_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-nav") {
                this.ext_start(cx);
                this.nav_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-snippets") {
                this.snippets_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-code") {
                this.code_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-misc") {
                this.misc_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-update") {
                this.update_selftest(window, cx);
                return;
            }
            if restore && std::env::args().any(|a| a == "--selftest-ext") {
                this.ext_start(cx);
                this.ext_selftest(window, cx);
                return;
            }
            let go_live = restore && std::env::args().any(|a| a == "--live");
            let opens_folder = requested.iter().any(|r| r.path.is_dir());
            if !opens_folder && let Some(folder) = folder.filter(|p| p.is_dir()) {
                this.set_root(Some(folder), window, cx);
                this.restore_tabs(window, cx);
            }
            let live_target = requested
                .iter()
                .find(|r| !r.path.is_dir())
                .or(requested.first())
                .map(|r| r.path.clone());
            this.open_requests(requested, window, cx);
            // Unsaved tabs from a QStar that didn't close properly.
            if restore {
                this.recovery_restore(window, cx);
            }
            if go_live {
                // `qstar --live [file.html | folder]`
                this.start_live(live_target, window, cx);
            }
            // The panel is there from the first frame; the shell starts right
            // after it, so the window doesn't wait for a process.
            if Settings::get(cx).terminal_on_startup && this.terminals.is_empty() {
                this.terminal_starting = true;
                this.terminal_visible = true;
                cx.on_next_frame(window, |_, window, cx| {
                    cx.defer_in(window, |this, window, cx| {
                        this.terminal_starting = false;
                        if this.terminals.is_empty() {
                            let visible = this.terminal_visible;
                            this.spawn_terminal(None, false, window, cx);
                            this.terminal_visible = visible;
                        }
                        cx.notify();
                    });
                });
            }
            // Benchmark mode: show every open tab once, as if browsing them.
            if restore && std::env::args().any(|a| a == "--bench-tabs") {
                cx.spawn_in(window, async move |this, cx| {
                    let count = this.update(cx, |this, _| this.buffers.len()).unwrap_or(0);
                    for ix in 0..count {
                        smol::Timer::after(std::time::Duration::from_millis(500)).await;
                        let _ = this.update_in(cx, |this, window, cx| this.activate(ix, window, cx));
                    }
                    log::info!("bench: viewed {count} tabs");
                })
                .detach();
            }
            // Put idle tabs to sleep now and then.
            cx.spawn(async move |this, cx| loop {
                smol::Timer::after(std::time::Duration::from_secs(20)).await;
                if this.update(cx, |this, cx| this.sleep_idle_tabs(cx)).is_err() {
                    break;
                }
            })
            .detach();
            this.ext_start(cx);
            this.plugins_reload(false, cx);
            // Anything else queued during startup (e.g. `qstar -n`).
            if restore {
                cx.defer(|cx| crate::opener::deliver(cx));
            }
        });
        this
    }

    fn root(&self, cx: &App) -> Option<PathBuf> {
        self.explorer.read(cx).root().cloned()
    }

    fn set_root(&mut self, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let root = root.map(|p| p.canon().unwrap_or(p));
        self.explorer
            .update(cx, |e, cx| e.set_root(root.clone(), cx));
        self.search.update(cx, |s, cx| s.set_root(root.clone(), cx));
        self.folders_restore(cx);
        self.live = None;
        if let Some(r) = &root {
            self.session.borrow_mut().push_recent(r.clone());
            window.set_window_title(&r.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        } else {
            let mut session = self.session.borrow_mut();
            session.last_folder = None;
            session.save();
            window.set_window_title(crate::APP_NAME);
        }
        self.files_index = Rc::default();
        self._index_task = None;
        if let (Some(r), Some(term)) = (root.as_ref(), self.terminals.first().cloned()) {
            let cd = runner::Shell::LOCAL.cd(r);
            term.update(cx, |t, _| t.run(&cd, true));
        }
        self.branch = root.as_deref().and_then(read_branch);
        let git_root = root.clone().filter(|r| !self.is_collab_copy(r));
        self.git.update(cx, |g, cx| g.set_root(git_root, cx));
        // Language servers are per project.
        self.lsp.clear();
        self.diagnostics.clear();
        for b in self.buffers.iter_mut() {
            b.doc = None;
        }
        // An Unreal project changes how clangd starts.
        self.unreal_on_root_changed(window, cx);
        let ids: Vec<u64> = self.buffers.iter().map(|b| b.id).collect();
        for id in ids {
            self.attach_lsp(id, window, cx);
        }
        self.reindex(cx);
        self.todo_list.items.clear();
        self.ext_scan_todos(cx);
        self.remote_on_root_changed(window, cx);
        cx.defer(crate::opener::Windows::save_layout);
        cx.notify();
    }

    fn reindex(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let aliases = self.folder_aliases(cx);
        let task = cx.background_spawn(async move {
            let mut files = walk_files(&root);
            // Added folders' files are listed as "folder/…".
            for (name, folder) in aliases {
                files.extend(walk_files(&folder).into_iter().map(|rel| format!("{name}/{rel}")));
            }
            files.truncate(150_000);
            files
        });
        self._index_task = Some(cx.spawn(async move |this, cx| {
            let files = task.await;
            let _ = this.update(cx, |this, _| {
                this.files_index = Rc::new(files);
                this.collab_files_changed();
            });
        }));
    }

    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::get(cx).clone();
        // Vim mode turned on or off (from Settings or settings.json).
        self.vim_sync_caret(cx);
        if settings.breadcrumbs != self.crumbs.is_some() {
            self.refresh_crumbs(cx);
        }
        let theme_key = format!("{}|{}|{}", settings.theme, settings.accent, cx.theme().is_dark());
        if settings.extensions != self.ext_settings || theme_key != self.ext_theme_key {
            self.ext_settings = settings.extensions.clone();
            self.ext_theme_key = theme_key;
            self.ext_settings_changed(window, cx);
        }
        for b in &self.buffers {
            if let Some(editor) = b.editor() {
                editor.update(cx, |e, cx| {
                    e.set_indent_guides(settings.rainbow_indent, window, cx);
                    e.set_soft_wrap(settings.soft_wrap, window, cx);
                    e.set_line_number(settings.line_numbers, window, cx);
                    e.set_show_whitespaces(settings.render_whitespace, window, cx);
                    e.set_rulers(settings.rulers.clone(), cx);
                });
            }
        }
        if settings.ai_ready() && self.ai.is_none() && self.tool == Some(Tool::Ai) {
            cx.notify();
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- files

    fn make_editor(
        &mut self,
        text: String,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        let tab = detect_indent(&text, Settings::get(cx).tab_size);
        self.make_editor_with_tab(text, language, tab, window, cx)
    }

    fn make_editor_with_tab(
        &mut self,
        text: String,
        language: &str,
        tab: TabSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditorState> {
        let settings = Settings::get(cx).clone();
        let ws = cx.weak_entity();
        let language = language.to_string();
        cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(language)
                .line_number(settings.line_numbers)
                .indent_guides(settings.rainbow_indent)
                .tab_size(tab)
                .soft_wrap(settings.soft_wrap)
                .show_whitespaces(settings.render_whitespace)
                .default_value(text);
            state.set_rulers(settings.rulers.clone(), cx);
            // ⌘. in a merge conflict, with or without a language server.
            state.lsp_mut().code_action_providers.push(git_glue::ConflictFixes::new());
            // ⌘. in a test: run it, or the file's tests.
            state.lsp_mut().code_action_providers.push(tests_glue::TestActions::new(ws.clone()));
            state
        })
    }

    /// Add a tab after the focused one, in the focused pane.
    fn push_buffer(&mut self, mut buffer: Buffer, window: &mut Window, cx: &mut Context<Self>) {
        let pane = if self.split { self.focused_pane } else { 0 };
        buffer.pane = pane;
        let ix = match self.active.filter(|a| self.buffers.get(*a).is_some_and(|b| b.pane == pane)) {
            Some(a) => a + 1,
            None => self
                .buffers
                .iter()
                .rposition(|b| b.pane == pane)
                .map(|i| i + 1)
                .unwrap_or(self.buffers.len()),
        };
        let mut ix = ix.min(self.buffers.len());
        // Not in among the side's pinned tabs: after them.
        while self.buffers.get(ix).is_some_and(|b| b.pane == pane && self.is_pinned(b.id)) {
            ix += 1;
        }
        self.buffers.insert(ix, buffer);
        self.activate(ix, window, cx);
    }

    /// Whether tab `id` is on screen (the shown tab of a visible pane).
    fn is_showing(&self, id: u64) -> bool {
        self.pane_active[0] == Some(id) || (self.split && self.pane_active[1] == Some(id))
    }

    fn subscribe_editor(&mut self, id: u64, editor: &Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        self.ext_attach(id, editor, window, cx);
        let cursor = self.observe_cursor(id, editor, window, cx);
        let events = cx.subscribe_in(editor, window, move |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                if this.active.and_then(|ix| this.buffers.get(ix)).is_some_and(|b| b.id == id) {
                    this.crumb_task = None;
                }
                this.collab_on_change(id, cx);
                this.ext_on_change(id, window, cx);
                this.peek_on_change(id, cx);
                this.recovery.changed.insert(id);
                this.keep_tab(id, cx);
                if let Some(b) = this.buffers.iter_mut().find(|b| b.id == id) {
                    if !b.dirty {
                        b.dirty = true;
                        cx.notify();
                    }
                }
                if Settings::get(cx).auto_save {
                    this.schedule_auto_save(id, window, cx);
                }
                this.schedule_lsp_sync(id, window, cx);
                this.signature_on_change(id, window, cx);
                if this.tool == Some(Tool::Preview) {
                    this.refresh_preview(cx);
                }
            }
        });
        Subscription::join(cursor, events)
    }

    /// Push edited documents to their language servers, debounced.
    fn schedule_lsp_sync(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sync_pending.queue(id) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(std::time::Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, cx| {
                // IDs survive tab moves. Closed tabs simply have no match.
                for b in this.buffers.iter().filter(|b| this.sync_pending.0.contains(&b.id)) {
                    if let (Some(doc), Some(editor)) = (&b.doc, b.editor()) {
                        doc.sync(&editor.read(cx).value());
                    }
                }
                let refresh = this.active.and_then(|ix| this.buffers.get(ix))
                    .is_some_and(|b| this.sync_pending.0.contains(&b.id));
                this.sync_pending.0.clear();
                if this.tool == Some(Tool::Inspector) {
                    this.refresh_inspector(cx);
                }
                if refresh { this.refresh_crumbs_after_edit(cx); }
            });
        })
        .detach();
    }

    /// Start (or reuse) the language server for a buffer and wire it up.
    fn attach_lsp(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        if self.is_collab_copy(&root) {
            return;
        }
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let (Some(path), Some(_)) = (b.path.clone(), b.editor()) else { return };
        if b.doc.is_some() || !self.in_workspace(&path, cx) {
            return;
        }
        let language = b.language.clone();
        if lsp::cached(&language).is_none() {
            let lookup = cx.background_spawn(async move { lsp::resolve(&language) });
            cx.spawn_in(window, async move |this, cx| {
                if lookup.await.is_none() { return; }
                let _ = this.update_in(cx, |this, window, cx| {
                    // Recheck the root, path, editor and language after the lookup.
                    this.attach_lsp(id, window, cx);
                });
            }).detach();
            return;
        }
        let Some((spec, bin)) = lsp::resolve(&language) else { return };
        let extra = if spec.name == "clangd" { self.unreal_clangd_args() } else { Vec::new() };
        match self.lsp.get_mut(spec.name) {
            Some(LspEntry::Ready(client)) => {
                let client = client.clone();
                self.open_document(id, client, window, cx);
            }
            Some(LspEntry::Starting(waiting)) => {
                if !waiting.contains(&id) { waiting.push(id); }
            }
            Some(LspEntry::Failed) => {}
            None => {
                if spec.name == "clangd" {
                    self.unreal.clangd_with_database = !extra.is_empty();
                }
                self.lsp.insert(spec.name, LspEntry::Starting(vec![id]));
                let tx = self.lsp_tx.clone();
                let name = spec.name;
                let task = cx.background_spawn(async move { lsp::LspClient::start(spec, &bin, &root, &extra, tx) });
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        let waiting = match this.lsp.remove(name) {
                            Some(LspEntry::Starting(w)) => w,
                            _ => Vec::new(),
                        };
                        match result {
                            Ok(client) => {
                                this.folders_tell_server(&client, cx);
                                this.lsp.insert(name, LspEntry::Ready(client.clone()));
                                for id in waiting {
                                    this.open_document(id, client.clone(), window, cx);
                                }
                            }
                            Err(err) => {
                                log::warn!("language server {name} failed: {err}");
                                this.lsp.insert(name, LspEntry::Failed);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Turn semantic highlighting on or off in open files, when the setting
    /// changes.
    fn apply_semantic_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = Settings::get(cx).semantic_highlighting;
        for b in &self.buffers {
            let (Some(doc), Some(editor)) = (b.doc.clone(), b.editor().cloned()) else { continue };
            let has = editor.read(cx).lsp().semantic_tokens_provider.is_some();
            if on == has {
                continue;
            }
            let provider = if on { lsp::SemanticTokens::for_doc(doc) } else { None };
            if on && provider.is_none() {
                continue;
            }
            editor.update(cx, |e, cx| {
                e.lsp_mut().semantic_tokens_provider =
                    provider.map(|p| Rc::new(p) as Rc<dyn gpui_kit::component::input::DocumentRangeSemanticTokensProvider>);
                if on {
                    e.refresh_lsp_decorations(window, cx);
                } else {
                    e.clear_semantic_tokens();
                }
                cx.notify();
            });
        }
    }

    fn open_document(&mut self, id: u64, client: Arc<lsp::LspClient>, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.weak_entity();
        self.unused_servers.retain(|name, _| !matches!(self.lsp.get(name), Some(LspEntry::Ready(c)) if Arc::ptr_eq(c, &client)));
        let Some(b) = self.buffers.iter_mut().find(|b| b.id == id) else { return };
        let (Some(path), Some(editor)) = (b.path.clone(), b.editor().cloned()) else { return };
        let text = editor.read(cx).text().to_string();
        let doc = lsp::Document::open(client, &path, &lsp::language_id(&b.language, &path), &text);
        b.doc = Some(doc.clone());
        if let Some(diags) = self.diagnostics.get(&path) {
            doc.set_diagnostics(diags);
        }
        let apply_ws = ws.clone();
        let quick_fixes = Rc::new(lsp::QuickFixes {
            doc: doc.clone(),
            apply: Rc::new(move |edit, window, cx| {
                if let Some(ws) = apply_ws.upgrade() {
                    ws.update(cx, |this, cx| {
                        this.apply_workspace_edit(&edit, "Quick Fix", window, cx);
                    });
                }
            }),
        });
        let semantic = Settings::get(cx).semantic_highlighting.then(|| lsp::SemanticTokens::for_doc(doc.clone())).flatten();
        let has_semantic = semantic.is_some();
        let provider = Rc::new(lsp::Provider(doc));
        editor.update(cx, |e, cx| {
            let l = e.lsp_mut();
            l.hover_provider = Some(provider.clone());
            l.definition_provider = Some(provider);
            l.semantic_tokens_provider = semantic.map(|s| Rc::new(s) as Rc<dyn gpui_kit::component::input::DocumentRangeSemanticTokensProvider>);
            l.code_action_providers.retain(|p| p.id() != "lsp");
            l.code_action_providers.push(quick_fixes);
            // Definitions in other files open in a tab.
            l.show_document = Some(Rc::new(move |params, window, cx| {
                let Some(target) = lsp::uri_to_path(params.uri.as_str()) else { return false };
                let Some(ws) = ws.upgrade() else { return false };
                let line = params.selection.map(|r| r.start.line + 1).unwrap_or(1);
                let col = params.selection.map(|r| r.start.character + 1).unwrap_or(1);
                ws.update(cx, |this, cx| {
                    this.open_path(target, window, cx);
                    this.go_to(line, col, window, cx);
                });
                true
            }));
            if has_semantic {
                e.refresh_lsp_decorations(window, cx);
            }
            cx.notify();
        });
        self.ext_set_completions(id, cx);
        self.ext_cursor_changed(id, cx);
        if let Some(diags) = self.diagnostics.get(&path).cloned() {
            self.apply_diagnostics(&path, &diags, cx);
        }
    }

    fn set_diagnostics(&mut self, uri: &str, diagnostics: Vec<lsp_types::Diagnostic>, cx: &mut Context<Self>) {
        let Some(path) = lsp::uri_to_path(uri) else { return };
        let path = path.canon().unwrap_or(path);
        if let Some(doc) = self.buffers.iter().find(|b| b.path.as_deref() == Some(path.as_path())).and_then(|b| b.doc.as_ref()) {
            doc.set_diagnostics(&diagnostics);
        }
        self.apply_diagnostics(&path, &diagnostics, cx);
        let counts = self.diagnostic_counts();
        if diagnostics.is_empty() {
            self.diagnostics.remove(&path);
        } else {
            self.diagnostics.insert(path, diagnostics);
        }
        // A server publishes after nearly every edit, for each file it
        // checks. The window shows diagnostics only as the error and warning
        // counts, the Problems list and the Inspector, so it is drawn again
        // only when one of those can change; the editor draws its own.
        let listed = (self.terminal_visible && self.bottom_tab == BottomTab::Problems) || self.tool == Some(Tool::Inspector);
        if listed || self.diagnostic_counts() != counts {
            cx.notify();
        }
    }

    fn apply_diagnostics(&mut self, path: &Path, diagnostics: &[lsp_types::Diagnostic], cx: &mut Context<Self>) {
        use gpui_kit::component::highlighter::Diagnostic;
        let Some((id, editor)) = self
            .buffers
            .iter()
            .find(|b| b.path.as_deref() == Some(path))
            .and_then(|b| b.editor().cloned().map(|e| (b.id, e)))
        else {
            return;
        };
        self.ext_diagnostics(id, diagnostics, cx);
        let items: Vec<Diagnostic> = diagnostics
            .iter()
            .map(|d| {
                let mut diag = Diagnostic::new(d.range.start..d.range.end, d.message.clone());
                if let Some(sev) = d.severity {
                    diag = diag.with_severity(sev);
                }
                diag
            })
            .collect();
        editor.update(cx, |e, cx| {
            if let Some(set) = e.diagnostics_mut() {
                set.clear();
                set.extend(items);
            }
            cx.notify();
        });
    }

    fn diagnostic_counts(&self) -> (usize, usize) {
        let mut errors = 0;
        let mut warnings = 0;
        for d in self.diagnostics.values().chain(self.unreal.problems.values()).flatten() {
            match d.severity {
                Some(lsp_types::DiagnosticSeverity::ERROR) => errors += 1,
                Some(lsp_types::DiagnosticSeverity::WARNING) => warnings += 1,
                _ => {}
            }
        }
        (errors, warnings)
    }

    /// Reload open, unmodified files that changed on disk.
    fn reload_changed(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            let path = path.canon().unwrap_or(path);
            let Some(b) = self.buffers.iter_mut().find(|b| b.path.as_ref() == Some(&path)) else { continue };
            if b.dirty {
                continue;
            }
            let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            if mtime.is_none() || mtime == b.mtime {
                continue;
            }
            b.mtime = mtime;
            let Some(editor) = b.editor().cloned() else { continue };
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let text = b.format.encoding.decode(&bytes);
            if editor.read(cx).value().as_ref() == text {
                continue;
            }
            let id = b.id;
            let _ = editor;
            self.ext_replace_text(id, text, window, cx);
            if let Some(b) = self.buffers.iter_mut().find(|b| b.id == id) {
                b.dirty = false;
            }
        }
    }

    fn save_tabs(&mut self, cx: &App) {
        let Some(root) = self.root(cx) else { return };
        let key = root.to_string_lossy().to_string();
        let tabs: Vec<PathBuf> = self
            .buffers
            .iter()
            .filter(|b| matches!(b.kind, BufferKind::Text(_) | BufferKind::Image | BufferKind::Sleeping(_) | BufferKind::Deferred))
            .filter_map(|b| b.path.clone())
            .filter(|p| p.starts_with(&root))
            .collect();
        let active = self.active_path();
        let mut session = self.session.borrow_mut();
        if session.tabs.get(&key) == Some(&tabs) && session.active_tab.get(&key) == active.as_ref() {
            return;
        }
        session.tabs.insert(key.clone(), tabs);
        match active {
            Some(p) => {
                session.active_tab.insert(key, p);
            }
            None => {
                session.active_tab.remove(&key);
            }
        }
        session.save();
    }

    fn restore_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let key = root.to_string_lossy().to_string();
        let tabs = self.session.borrow().tabs.get(&key).cloned().unwrap_or_default();
        let active = self.session.borrow().active_tab.get(&key).cloned();
        // Construct the tab strip in one pass. A hidden tab needs neither
        // an editor nor a language-server document until it is displayed.
        let mut seen = std::collections::HashSet::new();
        for p in tabs.into_iter().filter(|p| p.is_file()) {
            let path = p.canon().unwrap_or(p);
            if !seen.insert(path.clone()) { continue; }
            let id = self.next_id;
            self.next_id += 1;
            self.buffers.push(Buffer {
                id, pane: 0, language: self.language_of(&path), path: Some(path),
                results: None, kind: BufferKind::Deferred, dirty: false, tab: TabSize::default(),
                doc: None, mtime: None, last_shown: std::time::Instant::now(),
                format: TextFormat::default(), _subscription: None,
            });
        }
        self.restore_pinned(cx);
        let chosen = active.and_then(|p| {
            let path = p.canon().unwrap_or(p);
            self.buffers.iter().position(|b| b.path.as_ref() == Some(&path))
        });
        let candidates = chosen.into_iter().chain((0..self.buffers.len()).rev().filter(|i| Some(*i) != chosen));
        for ix in candidates {
            if self.ensure_loaded(ix, window, cx) {
                self.activate(ix, window, cx);
                break;
            }
        }
    }

    fn open_diff(&mut self, rel: String, staged: bool, untracked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let title = format!(
            "{} ({})",
            Path::new(&rel).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(rel.clone()),
            if staged { "staged" } else { "changes" }
        );
        let patch = match crate::git::diff(&root, &rel, staged, untracked) {
            Ok(p) => p,
            Err(err) => {
                window.push_notification(Notification::error(err).title("git diff"), cx);
                return;
            }
        };
        if !self.open_patch(title, &patch, Some(root.join(&rel)), window, cx) {
            self.open_path(root.join(&rel), window, cx);
        }
    }

    /// Show a unified diff (one file or many) in a tab called `title`,
    /// replacing a tab of that name. False when the patch has no files.
    pub(super) fn open_patch(&mut self, title: String, patch: &str, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(ix) = self.buffers.iter().position(|b| matches!(&b.kind, BufferKind::Diff(_, t) if *t == title)) {
            self.remove_buffer(ix, window, cx);
        }
        let files: Vec<DiffFile> = DiffFile::parse(patch)
            .unwrap_or_default()
            .into_iter()
            .map(|f| {
                let language = icons::language_for(Path::new(f.path().as_ref()));
                f.with_language(language)
            })
            .collect();
        if files.is_empty() {
            return false;
        }
        let language = path.as_deref().map(icons::language_for).unwrap_or_default();
        let state = cx.new(|cx| DiffState::new(files, cx));
        let id = self.next_id;
        self.next_id += 1;
        self.push_buffer(
            Buffer {
                id,
                results: None,
                pane: 0,
                path,
                kind: BufferKind::Diff(state, title),
                language,
                dirty: false,
                tab: TabSize::default(),
                doc: None,
                mtime: None,
                last_shown: std::time::Instant::now(),
                format: TextFormat::default(),

                _subscription: None,
            },
            window,
            cx,
        );
        true
    }

    /// Run an editing command against the active code editor.
    fn edit_active(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut EditorState, &str, &mut Window, &mut Context<EditorState>),
    ) {
        let Some(ix) = self.active else { return };
        let language = self.buffers[ix].language.clone();
        if let Some(editor) = self.buffers[ix].editor().cloned() {
            editor.update(cx, |e, cx| f(e, &language, window, cx));
        }
    }

    /// The keyboard shortcuts sheet: groups of (command, its built-in keys).
    /// Commands are named as in the palette, so the sheet is translated with
    /// it and shows keys changed in keybindings.json.
    pub(super) const SHORTCUT_SHEET: &'static [(&'static str, &'static [(&'static str, &'static str)])] = &[
        ("Files", &[("Go to File", "cmd-p"), ("Go to Symbol in File", "cmd-shift-o"), ("Go to Line", "ctrl-g"), ("New File", "cmd-n"), ("Open File or Folder…", "cmd-o"), ("Save", "cmd-s"), ("Close Tab", "cmd-w"), ("Reopen Closed Tab", "cmd-shift-t"), ("File: Compare Active File with Saved", "cmd-k d")]),
        ("Editing", &[("Toggle Comment", "cmd-/"), ("Move Line Up", "alt-up"), ("Move Line Down", "alt-down"), ("Duplicate Line", "shift-alt-down"), ("Delete Line", "cmd-shift-k"), ("Select Next Occurrence", "cmd-d"), ("Add Cursor Above / Below", "cmd-alt-up cmd-alt-down"), ("Find / Replace", "cmd-f cmd-alt-f"), ("Format Document", "shift-alt-f")]),
        ("Selection & Folding", &[("Select All Occurrences", "cmd-shift-l"), ("Add Cursors to Line Ends", "shift-alt-i"), ("Expand Selection", if cfg!(target_os = "macos") { "ctrl-shift-cmd-right" } else { "shift-alt-right" }), ("Shrink Selection", if cfg!(target_os = "macos") { "ctrl-shift-cmd-left" } else { "shift-alt-left" }), ("Go to Bracket", "cmd-shift-\\"), ("Fold", "cmd-alt-["), ("Unfold", "cmd-alt-]"), ("Fold All", "cmd-k cmd-0"), ("Unfold All", "cmd-k cmd-j"), ("Go Back", if cfg!(target_os = "macos") { "ctrl--" } else { "alt-left" }), ("Go Forward", if cfg!(target_os = "macos") { "ctrl-shift--" } else { "alt-right" })]),
        ("Code", &[("Go to Definition", "f12"), ("Go to Implementation", "cmd-f12"), ("Find All References", "shift-f12"), ("Rename Symbol", "f2"), ("Quick Fix…", "cmd-."), ("Show Parameter Hints", "cmd-shift-space"), ("Go to Symbol in Workspace…", "cmd-t"), ("Show Call Hierarchy (Incoming Calls)", "shift-alt-h"), ("Format Selection", "cmd-k cmd-f")]),
        ("Workspace", &[("Command Palette", "cmd-shift-p"), ("Find in Files", "cmd-shift-f"), ("Replace in Files", "cmd-shift-h"), ("Source Control", "ctrl-shift-g"), ("Problems", "cmd-shift-m"), ("Toggle Sidebar", "cmd-b"), ("Terminal: Toggle", "cmd-j"), ("Zen Mode", "cmd-k z"), ("Zoom In", "cmd-="), ("Zoom Out", "cmd--"), ("Reset Zoom", "cmd-0")]),
        ("Run & Tools", &[("Run File", "cmd-r"), ("Run Test at Cursor", if cfg!(target_os = "macos") { "cmd-alt-t" } else { "ctrl-alt-shift-t" }), ("Run Task…", "cmd-alt-r"), ("Live Server: Go Live / Stop", "alt-l"), ("Browser", "cmd-shift-b"), ("HTTP Client", "cmd-alt-h"), ("Markdown: Open Preview", "cmd-shift-v"), ("AI Assistant", "cmd-i"), ("Settings", "cmd-,")]),
        ("Debug", &[("Debug: Start / Continue", "f5"), ("Debug: Toggle Breakpoint", "f9"), ("Debug: Step Over", "f10"), ("Debug: Step Into", "f11"), ("Debug: Step Out", "shift-f11"), ("Debug: Pause", "f6"), ("Debug: Stop", "shift-f5"), ("Debug: Restart", "cmd-shift-f5")]),
        ("Windows & Views", &[("New Window", "cmd-shift-n"), ("View: Split Editor", "cmd-\\"), ("View: Focus Left Editor", "cmd-1"), ("View: Focus Right Editor", "cmd-2"), ("View: Close Split", "cmd-k cmd-\\"), ("Next Tab", "ctrl-tab"), ("Git: Show Next Change", "alt-f5"), ("Git: Show Previous Change", "shift-alt-f5"), ("Terminal: Split Terminal", "cmd-\\")]),
    ];

    /// The sheet's rows as they show now: (group, [(name, keys)]). A shortcut
    /// from keybindings.json wins over the palette's, which wins over the
    /// built-in one; a command whose shortcut was taken away is left out.
    pub(super) fn shortcut_rows(&self, cx: &App) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
        let commands = self.commands(cx);
        Self::SHORTCUT_SHEET
            .iter()
            .map(|(group, rows)| {
                let rows = rows
                    .iter()
                    .filter_map(|(label, builtin)| {
                        let keys = match crate::keybindings::UserKeys::for_label(cx, label) {
                            Some(user) => user?,
                            None => commands
                                .iter()
                                .find(|c| c.label.as_ref() == *label)
                                .and_then(|c| c.keys.as_ref().map(|k| k.to_string()))
                                .unwrap_or_else(|| builtin.to_string()),
                        };
                        Some((*label, keys))
                    })
                    .collect();
                (*group, rows)
            })
            .collect()
    }

    fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        let groups = self.shortcut_rows(cx);
        // Three columns, grouped so they come out about the same height.
        const COLUMNS: [&[usize]; 3] = [&[0, 3, 6], &[1, 2], &[4, 5, 7]];
        window.open_dialog(cx, move |dialog, window, cx| {
            let theme = cx.theme().clone();
            let viewport = window.viewport_size();
            let group = |ix: usize| {
                let (title, rows) = &groups[ix];
                v_flex()
                    .gap_1()
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child(tr(title)))
                    .children(rows.iter().map(|(label, keys)| {
                        h_flex()
                            .justify_between()
                            .gap_4()
                            .text_sm()
                            .child(div().min_w_0().truncate().child(tr(label)))
                            .child(
                                h_flex().flex_none().gap_1().children(
                                    keys.split_whitespace()
                                        .map(crate::util::shortcut_in)
                                        .filter_map(|k| Keystroke::parse(crate::util::intern(&k)).ok())
                                        .map(gpui_kit::component::kbd::Kbd::new),
                                ),
                            )
                    }))
            };
            dialog.title(tr("Keyboard Shortcuts")).w((viewport.width - px(64.)).min(px(1080.))).child(
                div()
                    .id("shortcuts-sheet")
                    .max_h((viewport.height - px(220.)).max(px(240.)))
                    .overflow_y_scroll()
                    .child(
                        h_flex().items_start().gap_8().children(COLUMNS.iter().map(|ixs| {
                            v_flex().flex_1().min_w_0().gap_5().children(ixs.iter().filter(|ix| **ix < groups.len()).map(|ix| group(*ix)))
                        })),
                    ),
            )
            .child(
                h_flex()
                    .mt_4()
                    .justify_between()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr("Add, change or remove shortcuts in keybindings.json."))
                    .child(Button::new("shortcuts-customize").small().label(tr("Customize…")).on_click(|_, window, cx| {
                        window.close_dialog(cx);
                        window.dispatch_action(Box::new(snippets_glue::OpenKeybindings), cx);
                    })),
            )
        });
    }

    fn toggle_zen(&mut self, cx: &mut Context<Self>) {
        match self.zen.take() {
            Some((sidebar, terminal, tool)) => {
                self.sidebar_visible = sidebar;
                self.terminal_visible = terminal;
                self.tool = tool;
            }
            None => {
                self.zen = Some((self.sidebar_visible, self.terminal_visible, self.tool));
                self.sidebar_visible = false;
                self.terminal_visible = false;
                self.tool = None;
            }
        }
        self.sync_browser(cx);
        cx.notify();
    }

    /// Auto-save once typing pauses. It writes the text exactly as it is and
    /// never edits the buffer (no formatting, no whitespace cleanup), so it
    /// can't move the cursor or fight what you're typing.
    fn schedule_auto_save(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.auto_save_gen += 1;
        let generation = self.auto_save_gen;
        cx.spawn_in(window, async move |this, cx| {
            smol::Timer::after(std::time::Duration::from_millis(1000)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.auto_save_gen != generation {
                    return; // still typing
                }
                let Some(b) = this.buffers.iter().find(|b| b.id == id && b.dirty) else { return };
                let (Some(path), Some(editor)) = (b.path.clone(), b.editor().cloned()) else { return };
                let text = editor.read(cx).text().to_string();
                this.write_file(id, &path, &text, window, cx);
            });
        })
        .detach();
    }

    /// Tell the user about settings or session files that couldn't be read
    /// in full (each report is shown once, in whichever window asks first).
    fn show_load_reports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for report in crate::settings::take_load_reports() {
            let (title, message) = crate::settings::describe(&report);
            let mut note = Notification::warning(message).title(title).autohide(false);
            if report.file == Settings::path() {
                let this = cx.entity().downgrade();
                let file = report.file.clone();
                note = note.action(move |_, _, _| {
                    let (this, file) = (this.clone(), file.clone());
                    Button::new("load-report-open").small().primary().label("Open settings.json").on_click(
                        move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| this.open_path(file.clone(), window, cx));
                        },
                    )
                });
            }
            window.push_notification(note, cx);
        }
    }

    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let trace = crate::demand_start();
        let path = path.canon().unwrap_or(path);
        if path.is_dir() {
            self.set_root(Some(path), window, cx);
            return;
        }
        if let Some(ix) = self.buffers.iter().position(|b| b.path.as_ref() == Some(&path)) {
            self.activate(ix, window, cx);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let Some(buffer) = self.load_buffer(id, path, window, cx) else { return };
        let text = matches!(buffer.kind, BufferKind::Text(_));
        self.push_buffer(buffer, window, cx);
        self.finish_open(id, text, window, cx);
        self.demand_frame = trace.map(|t| ("open-file", t));
    }

    fn load_buffer(&mut self, id: u64, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Option<Buffer> {
        let started = std::time::Instant::now();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let language = self.language_of(&path);
        let buffer = if let Some(kind) = crate::viewer::classify(&path) {
            let theme = cx.theme().clone();
            let palette = crate::viewer::Palette {
                bg: hex(theme.background),
                fg: hex(theme.foreground),
                muted: hex(theme.muted_foreground),
                accent: hex(theme.primary),
                line: hex(theme.border.opacity(1.0).blend(theme.background.opacity(0.6))),
                mono: theme.mono_font_family.to_string(),
            };
            let url = crate::viewer::view_url(&path);
            let (keys_tx, keys_rx) = smol::channel::unbounded::<String>();
            let view = cx.new(|cx| {
                let builder = wry::WebViewBuilder::new()
                    .with_custom_protocol("qstar".into(), move |_, request| crate::viewer::handle(request, &palette))
                    .with_initialization_script(crate::viewer::KEYS_SCRIPT)
                    .with_ipc_handler(move |request| {
                        let _ = keys_tx.try_send(request.body().clone());
                    })
                    .with_url(url);
                gpui_webview::WebView::build(builder, window, cx).expect("failed to create document view")
            });
            // Tab shortcuts pressed while the viewer has the keyboard.
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(stroke) = keys_rx.recv().await {
                    let Some(stroke) = crate::viewer::passed_key(&stroke) else { continue };
                    let Ok(keystroke) = Keystroke::parse(stroke) else { continue };
                    let Ok(handle) = this.update(cx, |this, _| this.focus_handle.clone()) else { break };
                    // Outside the workspace's update: the shortcut's handler
                    // updates the workspace itself.
                    let _ = cx.update(|window, cx| {
                        handle.focus(window, cx);
                        window.dispatch_keystroke(keystroke, cx);
                    });
                }
            })
            .detach();
            Buffer {
                id,
                results: None,
                pane: 0,
                path: Some(path),
                kind: BufferKind::Doc(view, kind),
                language,
                dirty: false,
                tab: TabSize::default(),
                doc: None,
                mtime: None,
                last_shown: std::time::Instant::now(),
                format: TextFormat::default(),

                _subscription: None,
            }
        } else if IMAGE_EXTS.contains(&ext.as_str()) {
            Buffer {
                id,
                results: None,
                pane: 0,
                path: Some(path),
                kind: BufferKind::Image,
                language,
                dirty: false,
                tab: TabSize::default(),
                doc: None,
                mtime: None,
                last_shown: std::time::Instant::now(),
                format: TextFormat::default(),

                _subscription: None,
            }
        } else {
            let bytes = match std::fs::read(&path) {
                Ok(b) => b,
                Err(err) => {
                    window.push_notification(
                        Notification::error(format!("Can't open {}: {err}", path.display())),
                        cx,
                    );
                    return None;
                }
            };
            let total = bytes.len() as u64;
            let decoded = crate::textfile::decode_owned(bytes);
            if let Err(mut head) = decoded {
                head.truncate(256 * 1024);
                head.shrink_to_fit();
                Buffer {
                    id,
                    results: None,
                    pane: 0,
                    path: Some(path),
                    kind: BufferKind::Binary(Rc::new(head), total),
                    language,
                    dirty: false,
                    tab: TabSize::default(),
                    doc: None,
                    mtime: None,
                    last_shown: std::time::Instant::now(),
                    format: TextFormat::default(),

                    _subscription: None,
                }
            } else {
                let (text, encoding) = decoded.unwrap_or_default();
                let new_files = crate::textfile::Eol::from_setting(&Settings::get(cx).eol);
                let format = TextFormat { encoding, eol: crate::textfile::Eol::detect(&text, new_files) };
                let tab = detect_indent(&text, Settings::get(cx).tab_size);
                let editor = self.make_editor_with_tab(text, &language, tab, window, cx);
                let sub = self.subscribe_editor(id, &editor, window, cx);
                Buffer {
                    id,
                    results: None,
                    pane: 0,
                    mtime: std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
                    last_shown: std::time::Instant::now(),
                    path: Some(path),
                    kind: BufferKind::Text(editor),
                    language,
                    dirty: false,
                    tab,
                    doc: None,
                    format,

                    _subscription: Some(sub),
                }
            }
        };
        log::info!(
            "opened {} as {} in {:.1}ms",
            buffer.path.as_deref().map(|p| p.display().to_string()).unwrap_or_default(),
            match &buffer.kind {
                BufferKind::Text(_) => "text",
                BufferKind::Image => "image",
                BufferKind::Doc(_, k) => k.label(),
                BufferKind::Binary(..) => "binary",
                _ => "other",
            },
            started.elapsed().as_secs_f64() * 1000.0
        );
        Some(buffer)
    }

    fn finish_open(&mut self, id: u64, is_text: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.attach_lsp(id, window, cx);
        if is_text {
            self.plugins_hook(id, "open", window, cx);
            self.collab_on_open(id, window, cx);
        }
    }

    fn new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let editor = self.make_editor(String::new(), "text", window, cx);
        let sub = self.subscribe_editor(id, &editor, window, cx);
        self.push_buffer(
            Buffer {
                id,
                results: None,
                pane: 0,
                path: None,
                kind: BufferKind::Text(editor),
                language: "text".into(),
                dirty: false,
                tab: detect_indent("", Settings::get(cx).tab_size),
                doc: None,
                mtime: None,
                last_shown: std::time::Instant::now(),
                format: TextFormat { eol: crate::textfile::Eol::from_setting(&Settings::get(cx).eol), ..Default::default() },

                _subscription: Some(sub),
            },
            window,
            cx,
        );
    }

    /// A tab for a file that doesn't exist yet (`qstar notes.md`); it's
    /// written on first save.
    fn open_new_file_at(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.buffers.iter().position(|b| b.path.as_ref() == Some(&path)) {
            self.activate(ix, window, cx);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let language = self.language_of(&path);
        let editor = self.make_editor(String::new(), &language, window, cx);
        let sub = self.subscribe_editor(id, &editor, window, cx);
        self.push_buffer(
            Buffer {
                id,
                results: None,
                pane: 0,
                path: Some(path),
                kind: BufferKind::Text(editor),
                language,
                dirty: false,
                tab: detect_indent("", Settings::get(cx).tab_size),
                doc: None,
                mtime: None,
                last_shown: std::time::Instant::now(),
                format: TextFormat::default(),

                _subscription: Some(sub),
            },
            window,
            cx,
        );
    }

    // A split can expose a tab without giving it keyboard focus.
    fn ensure_loaded(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(b) = self.buffers.get(ix) else { return false };
        if matches!(b.kind, BufferKind::Deferred) {
            let (id, pane) = (b.id, b.pane);
            let Some(path) = b.path.clone() else { return false };
            let Some(mut buffer) = self.load_buffer(id, path, window, cx) else { return false };
            buffer.pane = pane;
            let text = matches!(buffer.kind, BufferKind::Text(_));
            self.buffers[ix] = buffer;
            self.finish_open(id, text, window, cx);
        } else if matches!(b.kind, BufferKind::Sleeping(_)) {
            self.wake(ix, window, cx);
        }
        true
    }

    pub(super) fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let trace = crate::demand_start().map(|t| {
            let event = match self.buffers.get(ix).map(|b| &b.kind) {
                Some(BufferKind::Sleeping(_)) => "wake-tab",
                Some(BufferKind::Deferred) => "deferred-tab",
                _ => "activate-tab",
            };
            (event, t)
        });
        if !self.ensure_loaded(ix, window, cx) { return; }
        if let Some((_, start)) = trace { crate::demand_elapsed("load-tab", start); }
        self.demand_frame = trace;
        if let Some(prev) = self.active.and_then(|a| self.buffers.get_mut(a)) {
            prev.last_shown = std::time::Instant::now();
        }
        self.buffers[ix].last_shown = std::time::Instant::now();
        self.active = Some(ix);
        self.nb_start(window, cx);
        self.ext_start(cx);
        self.vim_sync_caret(cx);
        let pane = if self.split { self.buffers[ix].pane } else { 0 };
        self.focused_pane = pane;
        self.pane_active[pane] = Some(self.buffers[ix].id);
        let path = self.buffers[ix].path.clone();
        self.explorer.update(cx, |e, cx| e.set_active_file(path, cx));
        if let Some(editor) = self.buffers[ix].editor().cloned() {
            window.defer(cx, move |window, cx| {
                editor.update(cx, |e, cx| e.focus(window, cx));
            });
        } else {
            // A viewer or image tab: the window's shortcuts (⌘W, ⌃Tab) still
            // need somewhere focused to start from.
            let handle = self.focus_handle.clone();
            window.defer(cx, move |window, cx| handle.focus(window, cx));
        }
        self.save_tabs(cx);
        if self.tool == Some(Tool::Preview) {
            self.refresh_preview(cx);
        }
        if self.tool == Some(Tool::Inspector) {
            self.refresh_inspector(cx);
        }
        self.refresh_crumbs(cx);
        if let Some((_, start)) = trace { crate::demand_elapsed("prepare-tab", start); }
        cx.notify();
    }

    /// Drop the minimap and sticky scroll of tabs that are closed or asleep
    /// (they keep the editor, and all its memory, alive).
    fn prune_chrome(&self) {
        self.chrome.borrow_mut().retain(|k, (_, _, editor)| {
            self.buffers.iter().any(|b| b.id == *k && b.editor().map(|e| e.entity_id()) == Some(*editor))
        });
    }

    fn remove_buffer(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.buffers.len() {
            return;
        }
        let removed_id = self.buffers[ix].id;
        self.cursors.remove(&removed_id);
        self.recovery_forget(removed_id);
        let was_pinned = self.is_pinned(removed_id);
        self.tabs_forget(removed_id);
        self.ext_persist_bookmarks(removed_id, cx);
        self.dbg_detach(removed_id, cx);
        self.ext_detach(removed_id);
        let removed = self.buffers.remove(ix);
        // Keep the index valid even if a deferred neighbour cannot be read.
        self.active = self.active.filter(|&a| a != ix).map(|a| if a > ix { a - 1 } else { a });
        if let Some(doc) = &removed.doc {
            doc.close();
        }
        self.prune_chrome();
        memory_glue::release_freed_memory_soon(cx);
        if let (Some(p), BufferKind::Text(_) | BufferKind::Deferred | BufferKind::Sleeping(_)) = (&removed.path, &removed.kind) {
            self.closed.retain(|c| c != p);
            self.closed.push(p.clone());
        }
        // The pane the tab was in shows its neighbour; an emptied pane closes.
        let pane = removed.pane;
        if self.pane_active[pane] == Some(removed_id) {
            let same: Vec<usize> = (0..self.buffers.len()).filter(|i| self.buffers[*i].pane == pane).collect();
            let next = same.iter().copied().filter(|i| *i >= ix)
                .chain(same.iter().rev().copied().filter(|i| *i < ix))
                .find(|&i| self.ensure_loaded(i, window, cx));
            self.pane_active[pane] = next.map(|i| self.buffers[i].id);
        }
        if self.split && !self.buffers.iter().any(|b| b.pane == pane) {
            self.unsplit();
        }
        let focus_id = self.pane_active[self.focused_pane].or(self.pane_active[0]);
        match focus_id.and_then(|id| self.buffers.iter().position(|b| b.id == id)) {
            Some(next) => self.activate(next, window, cx),
            None => {
                self.active = None;
                self.explorer.update(cx, |e, cx| e.set_active_file(None, cx));
                self.focus_handle.focus(window, cx);
            }
        }
        self.save_tabs(cx);
        if was_pinned {
            self.save_pinned(cx);
        }
        cx.notify();
    }

    fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get(ix) else { return };
        if !buffer.dirty {
            self.remove_buffer(ix, window, cx);
            return;
        }
        let id = buffer.id;
        let name = buffer.title();
        let ws = cx.entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let ws = ws.clone();
            let ws2 = ws.clone();
            dialog
                .title(format!("Save changes to “{name}”?"))
                .description("Your changes will be lost if you don't save them.")
                .confirm()
                .ok_text("Save")
                .cancel_text("Don't Save")
                .on_ok(move |_, window, cx| {
                    ws.update(cx, |this, cx| {
                        if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                            if this.save_buffer(ix, false, window, cx) {
                                if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                                    this.remove_buffer(ix, window, cx);
                                }
                            }
                        }
                    });
                    true
                })
                .on_cancel(move |_, window, cx| {
                    ws2.update(cx, |this, cx| {
                        if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                            this.remove_buffer(ix, window, cx);
                        }
                    });
                    true
                })
        });
    }

    /// Save buffer `ix`. Returns false if it needed a path and the user was
    /// prompted (the save then completes asynchronously).
    pub(super) fn save_buffer(&mut self, ix: usize, format: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let save_start = crate::demand_start();
        let Some(buffer) = self.buffers.get(ix) else { return false };
        let Some(editor) = buffer.editor().cloned() else { return true };
        if buffer.results.is_some() {
            return self.save_results(ix, window, cx);
        }
        let id = buffer.id;
        let Some(path) = buffer.path.clone() else {
            let dir = self.root(cx).unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
            let rx = cx.prompt_for_new_path(&dir, Some("untitled.txt"));
            cx.spawn_in(window, async move |this, cx| {
                if let Ok(Ok(Some(path))) = rx.await {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Some(ix) = this.buffers.iter().position(|b| b.id == id) {
                            let language = this.language_of(&path);
                            if let Some(editor) = this.buffers[ix].editor() {
                                let lang = language.clone();
                                editor.update(cx, |e, cx| e.set_highlighter(lang, cx));
                            }
                            this.buffers[ix].path = Some(path.clone());
                            this.buffers[ix].language = language;
                            this.ext_setup(id, window, cx);
                            this.refresh_crumbs(cx);
                            this.save_buffer(ix, false, window, cx);
                            this.explorer.update(cx, |e, cx| e.set_active_file(Some(path), cx));
                        }
                    });
                }
            })
            .detach();
            return false;
        };

        self.ext_persist_bookmarks(id, cx);
        let (trim, final_nl) = {
            let s = Settings::get(cx);
            self.ext_save_options(id, s.trim_trailing_whitespace, s.insert_final_newline, cx)
        };
        let mut text = editor.read(cx).text().to_string();
        if trim || final_nl {
            let edits = editing::tidy_edits(&text, trim, final_nl);
            if !edits.is_empty() {
                editor.update(cx, |e, cx| {
                    // Keep the cursor/selection where it was relative to the text.
                    let sel = e.selected_range();
                    e.replace_text_in_ranges(&edits, window, cx);
                    let start = editing::shift_offset(sel.start, &edits);
                    let end = editing::shift_offset(sel.end, &edits);
                    e.set_selected_range(start..end, cx);
                });
                text = editor.read(cx).text().to_string();
            }
        }
        let format_on_save = Settings::get(cx).format_on_save;
        if (format || format_on_save) && formatter::can_format(&path) {
            let path2 = path.clone();
            let task = cx.background_spawn(async move { formatter::format(&path2, &text).map(|t| (t, text)) });
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let result_ok = result.is_ok();
                let _ = this.update_in(cx, |this, window, cx| {
                    let final_text = match result {
                        Ok((formatted, original)) => {
                            if formatted != original {
                                this.ext_replace_text(id, formatted.clone(), window, cx);
                            }
                            formatted
                        }
                        Err(err) => {
                            // Explicit "Format Document" explains itself; format-on-save
                            // stays quiet and flags the status line instead, so autosave
                            // can't stack up warnings.
                            if format {
                                window.push_notification(
                                    Notification::warning(err.clone()).title("Formatter").id::<FormatterNotice>(),
                                    cx,
                                );
                            }
                            this.format_error = Some(err);
                            editor.read(cx).text().to_string()
                        }
                    };
                    if result_ok {
                        this.format_error = None;
                    }
                    this.write_file(id, &path, &final_text, window, cx);
                });
            })
            .detach();
            return true;
        }
        if let Some(start) = save_start { crate::demand_elapsed("prepare-save", start); }
        self.write_file(id, &path, &text, window, cx);
        true
    }

    fn write_file(&mut self, id: u64, path: &Path, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let write_start = crate::demand_start();
        // Written back in the file's own encoding and line endings.
        let format = self.buffers.iter().find(|b| b.id == id).map(|b| b.format).unwrap_or_default();
        let bytes = match format.encoding.save_bytes(format.eol, text) {
            Ok(bytes) => bytes,
            Err(ch) => {
                window.push_notification(
                    Notification::warning(crate::i18n::tr("\u{201c}{}\u{201d} can't be stored in {}. Click the encoding in the status bar and choose Save with Encoding (UTF-8 can store everything).").replacen("{}", &ch.to_string(), 1).replacen("{}", &format.encoding.label(), 1))
                        .title(crate::i18n::tr("Not saved")),
                    cx,
                );
                return;
            }
        };
        let before = self.history_before(path, format.encoding, cx);
        match std::fs::write(path, &bytes) {
            Ok(()) => {
                if let Some(start) = write_start { crate::demand_elapsed("write-file", start); }
                if let Some(b) = self.buffers.iter_mut().find(|b| b.id == id) {
                    b.dirty = false;
                    b.mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
                    if let Some(doc) = &b.doc {
                        doc.sync(text);
                        doc.saved();
                    }
                }
                self.history_saved(path, before, text, cx);
                self.git.update(cx, |g, cx| g.refresh(cx));
                self.dbg_saved(id, cx);
                self.remote_on_saved(path, cx);
                self.collab_on_saved(path);
                self.snippets_saved(path, cx);
                if path == crate::keybindings::path() {
                    self.keybindings_load(true, window, cx);
                }
                self.plugins_hook(id, "save", window, cx);
                if path == Settings::path() {
                    let settings = Settings::load();
                    crate::apply_theme(&settings, cx);
                    crate::sync::push(&settings);
                    cx.set_global(settings);
                    self.show_load_reports(window, cx);
                }
                cx.notify();
            }
            Err(err) => window.push_notification(
                Notification::error(format!("Couldn't save {}: {err}", path.display())),
                cx,
            ),
        }
    }

    /// Release the editor of saved tabs that haven't been shown for a while.
    fn sleep_idle_tabs(&mut self, cx: &mut Context<Self>) {
        // Keep servers warm across short tab switches. Only retire a client
        // when this map holds the sole reference (no documents or requests).
        let now = std::time::Instant::now();
        self.unused_servers.retain(|name, _| self.lsp.contains_key(name));
        self.lsp.retain(|name, entry| {
            if matches!(entry, LspEntry::Ready(client) if Arc::strong_count(client) == 1) {
                let since = self.unused_servers.entry(*name).or_insert(now);
                if now.duration_since(*since).as_secs() >= 60 {
                    self.unused_servers.remove(name);
                    return false;
                }
            } else {
                self.unused_servers.remove(name);
            }
            true
        });
        let settings = Settings::get(cx);
        if !settings.sleep_inactive_tabs {
            return;
        }
        let after = std::time::Duration::from_secs_f32((settings.sleep_after_minutes.max(0.1)) * 60.0);
        let showing: Vec<u64> = self.buffers.iter().map(|b| b.id).filter(|id| self.is_showing(*id)).collect();
        let sleepy: Vec<u64> = self
            .buffers
            .iter()
            .filter(|b| !showing.contains(&b.id) && !b.dirty && b.path.is_some() && b.last_shown.elapsed() >= after && b.editor().is_some())
            .map(|b| b.id)
            .collect();
        for id in &sleepy {
            self.ext_persist_bookmarks(*id, cx);
            self.dbg_detach(*id, cx);
            self.ext_detach(*id);
        }
        let mut slept = 0;
        let mut released: Vec<WeakEntity<EditorState>> = Vec::new();
        for b in self.buffers.iter_mut() {
            if !sleepy.contains(&b.id) {
                continue;
            }
            let Some(editor) = b.editor() else { continue };
            let cursor = editor.read(cx).cursor_position();
            released.push(editor.downgrade());
            if let Some(doc) = b.doc.take() {
                doc.close();
            }
            b._subscription = None;
            b.kind = BufferKind::Sleeping(cursor);
            slept += 1;
        }
        if slept > 0 {
            log::info!("slept {slept} idle tab(s)");
            self.prune_chrome();
            memory_glue::release_freed_memory_soon(cx);
            // Confirm the editors were actually freed, not just hidden.
            cx.spawn(async move |_, _| {
                smol::Timer::after(std::time::Duration::from_secs(2)).await;
                let alive = released.iter().filter(|w| w.upgrade().is_some()).count();
                if alive > 0 {
                    log::warn!("sleep: {alive} editor(s) still referenced after sleeping");
                } else {
                    log::debug!("sleep: all {} editor(s) released", released.len());
                }
            })
            .detach();
            cx.notify();
        }
    }

    /// Bring a sleeping tab back: reload from disk, restore the cursor.
    fn wake(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (BufferKind::Sleeping(cursor), Some(path)) = (&self.buffers[ix].kind, self.buffers[ix].path.clone()) else {
            return;
        };
        let cursor = *cursor;
        let encoding = self.buffers[ix].format.encoding;
        let text = std::fs::read(&path).ok().map(|b| encoding.decode(&b)).unwrap_or_default();
        let language = self.buffers[ix].language.clone();
        let id = self.buffers[ix].id;
        let editor = self.make_editor(text, &language, window, cx);
        editor.update(cx, |e, cx| e.set_cursor_position(cursor, window, cx));
        let sub = self.subscribe_editor(id, &editor, window, cx);
        let b = &mut self.buffers[ix];
        b.kind = BufferKind::Text(editor);
        b._subscription = Some(sub);
        b.mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        log::info!("woke {}", path.display());
        self.attach_lsp(id, window, cx);
        if let Some(diags) = self.diagnostics.get(&path).cloned() {
            self.apply_diagnostics(&path, &diags, cx);
        }
    }

    /// Re-open a binary buffer as (lossy) text in the editor.
    fn open_as_text(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.buffers.get(ix).and_then(|b| b.path.clone()) else { return };
        let Ok(bytes) = std::fs::read(&path) else { return };
        let (text, encoding) = crate::textfile::decode(&bytes)
            .unwrap_or_else(|| (String::from_utf8_lossy(&bytes).replace('\0', "\u{2400}"), crate::textfile::Encoding::Utf8));
        self.buffers[ix].format = TextFormat { encoding, eol: crate::textfile::Eol::detect(&text, crate::textfile::Eol::from_setting(&Settings::get(cx).eol)) };
        let id = self.buffers[ix].id;
        let language = if matches!(self.buffers[ix].kind, BufferKind::Binary(..)) {
            "text".to_string()
        } else {
            self.language_of(&path)
        };
        let editor = self.make_editor(text, &language, window, cx);
        let sub = self.subscribe_editor(id, &editor, window, cx);
        let b = &mut self.buffers[ix];
        b.kind = BufferKind::Text(editor);
        b.language = language;
        b._subscription = Some(sub);
        self.activate(ix, window, cx);
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self
            .buffers
            .iter()
            .position(|b| matches!(b.kind, BufferKind::Settings(_)))
        {
            self.activate(ix, window, cx);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let view = cx.new(|cx| SettingsView::new(window, cx));
        self.push_buffer(
            Buffer {
                id,
                results: None,
                pane: 0,
                path: None,
                kind: BufferKind::Settings(view),
                language: "settings".into(),
                dirty: false,
                tab: TabSize::default(),
                doc: None,
                mtime: None,
                last_shown: std::time::Instant::now(),
                format: TextFormat::default(),

                _subscription: None,
            },
            window,
            cx,
        );
    }

    fn active_editor(&self) -> Option<Entity<EditorState>> {
        self.active
            .and_then(|ix| self.buffers.get(ix))
            .and_then(|b| b.editor().cloned())
    }

    fn active_path(&self) -> Option<PathBuf> {
        self.active
            .and_then(|ix| self.buffers.get(ix))
            .and_then(|b| b.path.clone())
    }

    fn go_to(&mut self, line: u32, col: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor() {
            window.defer(cx, move |window, cx| {
                editor.update(cx, |e, cx| {
                    e.set_cursor_position(
                        Position::new(line.saturating_sub(1), col.saturating_sub(1)),
                        window,
                        cx,
                    );
                    e.focus(window, cx);
                });
            });
        }
    }

    pub fn editor_context(&self, cx: &App) -> EditorContext {
        let Some(ix) = self.active else { return EditorContext::default() };
        let b = &self.buffers[ix];
        let Some(editor) = b.editor() else { return EditorContext::default() };
        let state = editor.read(cx);
        let text = state.text();
        let content: String = text.chars().take(200_000).collect();
        EditorContext {
            result_id: b.results.as_ref().filter(|_| text.len() <= 200_000).map(|_| b.id),
            propose: false,
            file_name: Some(b.title()),
            language: Some(b.language.clone()),
            content: Some(content),
            selection: Some(state.selected_text().to_string()).filter(|s| !s.is_empty()),
        }
    }

    // ------------------------------------------------------------- terminal

    /// A new terminal; on an SSH host or in a dev container it opens a shell there.
    fn new_terminal(&mut self, cwd: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        self.bottom_tab = BottomTab::Terminal;
        let t = self.spawn_terminal(cwd, true, window, cx);
        if let Some(line) = self.remote_shell_line() {
            t.update(cx, |t, _| t.run(&line, false));
        }
        t
    }

    fn spawn_terminal(
        &mut self,
        cwd: Option<PathBuf>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        self.spawn_local_terminal(cwd.or_else(|| self.root(cx)), focus, None, window, cx)
    }

    // Setup always runs locally and outside the open project, including in SSH windows.
    fn spawn_local_terminal(&mut self, cwd: Option<PathBuf>, focus: bool, setup: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let term = cx.new(|cx| TerminalView::new(cwd, setup, window, cx));
        let sub = cx.subscribe_in(&term, window, |this, term, event, window, cx| match event {
            TerminalEvent::Exited => {
                if let Some(ix) = this.terminals.iter().position(|t| t == term) {
                    this.close_terminal(ix, window, cx);
                }
            }
            TerminalEvent::TitleChanged => cx.notify(),
            TerminalEvent::OpenUrl(url) => {
                let _ = open::that(url);
            }
            TerminalEvent::OpenFile { path, line, col } => {
                this.open_path(path.clone(), window, cx);
                if this.active_path().as_ref() == Some(path) {
                    this.go_to(line.unwrap_or(1), col.unwrap_or(1), window, cx);
                }
            }
        });
        self._subscriptions.push(sub);
        self.terminals.push(term.clone());
        self.active_terminal = self.terminals.len() - 1;
        self.terminal_visible = true;
        if focus {
            let handle = term.focus_handle(cx);
            window.defer(cx, move |window, cx| handle.focus(window, cx));
        }
        cx.notify();
        term
    }

    /// Open a second terminal beside the one in front.
    pub(super) fn split_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(left) = self.terminals.get(self.active_terminal).map(|t| t.entity_id()) else {
            self.new_terminal(None, window, cx);
            return;
        };
        self.bottom_tab = BottomTab::Terminal;
        let right = self.new_terminal(None, window, cx).entity_id();
        self.term_split = Some((left, right));
        cx.notify();
    }

    /// The terminals the panel shows: the one in front, beside its partner
    /// when split.
    fn shown_terminals(&self) -> Vec<Entity<TerminalView>> {
        let Some(front) = self.terminals.get(self.active_terminal) else { return Vec::new() };
        if let Some((l, r)) = self.term_split
            && (front.entity_id() == l || front.entity_id() == r)
        {
            let left = self.terminals.iter().find(|t| t.entity_id() == l).cloned();
            let right = self.terminals.iter().find(|t| t.entity_id() == r).cloned();
            if let (Some(left), Some(right)) = (left, right) {
                return vec![left, right];
            }
        }
        vec![front.clone()]
    }

    fn render_terminals(&self, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shown_terminals();
        if shown.len() < 2 {
            return div().size_full().children(shown).into_any_element();
        }
        let theme = cx.theme().clone();
        let front = self.terminals.get(self.active_terminal).map(|t| t.entity_id());
        let side = |t: Entity<TerminalView>, cx: &mut Context<Self>| {
            let id = t.entity_id();
            div()
                .size_full()
                .border_t_2()
                .border_color(if Some(id) == front { theme.primary.opacity(0.5) } else { gpui_kit::transparent_black() })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(ix) = this.terminals.iter().position(|t| t.entity_id() == id)
                            && this.active_terminal != ix
                        {
                            this.active_terminal = ix;
                            cx.notify();
                        }
                    }),
                )
                .child(t)
        };
        let mut shown = shown.into_iter();
        let (left, right) = (shown.next().unwrap(), shown.next().unwrap());
        h_resizable("term-split")
            .child(resizable_panel().size_range(px(160.)..Pixels::MAX).child(side(left, cx)))
            .child(resizable_panel().size_range(px(160.)..Pixels::MAX).child(side(right, cx)))
            .into_any_element()
    }

    fn close_terminal(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.terminals.len() {
            return;
        }
        let removed = self.terminals.remove(ix);
        if self.term_split.is_some_and(|(l, r)| l == removed.entity_id() || r == removed.entity_id()) {
            self.term_split = None;
        }
        if Some(removed.entity_id()) == self.runner_terminal {
            self.runner_terminal = None;
        }
        if self.terminals.is_empty() {
            if self.bottom_tab == BottomTab::Terminal {
                self.terminal_visible = false;
            }
            self.active_terminal = 0;
            if let Some(editor) = self.active_editor() {
                editor.update(cx, |e, cx| e.focus(window, cx));
            }
        } else {
            self.active_terminal = self.active_terminal.min(self.terminals.len() - 1);
        }
        cx.notify();
    }

    fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.demand_frame = crate::demand_start().map(|t| (if self.terminals.is_empty() { "first-terminal" } else { "toggle-terminal" }, t));
        self.bottom_tab = BottomTab::Terminal;
        if self.terminals.is_empty() {
            self.new_terminal(None, window, cx);
            return;
        }
        let term = self.terminals[self.active_terminal].clone();
        let focused = term.focus_handle(cx).is_focused(window);
        if self.terminal_visible && !focused {
            term.focus_handle(cx).focus(window, cx);
        } else {
            self.terminal_visible = !self.terminal_visible;
            if self.terminal_visible {
                term.focus_handle(cx).focus(window, cx);
            } else if let Some(editor) = self.active_editor() {
                editor.update(cx, |e, cx| e.focus(window, cx));
            }
        }
        cx.notify();
    }

    fn run_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else {
            window.push_notification("Open a file to run it", cx);
            return;
        };
        let Some(path) = self.buffers[ix].path.clone() else {
            self.save_buffer(ix, false, window, cx);
            return;
        };
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if self.buffers[ix].dirty && Settings::get(cx).runner_save_before_run {
            self.save_buffer(ix, false, window, cx);
        }
        let settings = Settings::get(cx).clone();
        // On an SSH server or in a container the command is for its shell,
        // with the file's path there; here, for the project the file is in.
        let root = self.root(cx).filter(|r| path.starts_with(r));
        let planned = match self.remote_run_path(&path) {
            Some(there) => runner::plan_remote(&path, &there, &settings.runner_executor_map)
                .map(|plan| runner::Planned { plan, dir: None, tool: None, prepare: None }),
            None => runner::plan_here(&path, root.as_deref(), &settings.runner_executor_map),
        };
        let Some(planned) = planned else {
            let what = if ext.is_empty() { "this file".to_string() } else { format!(".{ext} files") };
            window.push_notification(
                Notification::info(format!(
                    "QStar doesn't know how to run {what} yet. Add a command under \"runner_executor_map\" in settings.json, or give the file a #! line."
                ))
                .title("Run")
                .id::<RunNotice>(),
                cx,
            );
            return;
        };
        let command = match planned.plan {
            runner::RunPlan::Live => return self.start_live(Some(path), window, cx),
            runner::RunPlan::Preview => {
                if self.tool != Some(Tool::Preview) {
                    self.show_tool(Tool::Preview, window, cx);
                }
                return;
            }
            runner::RunPlan::OpenExternally => {
                let _ = open::that(&path);
                return;
            }
            runner::RunPlan::Command(c) => c,
        };
        if self.remote_run(&path, &command, window, cx) {
            return;
        }
        let cwd = planned.dir.or(root).or_else(|| path.parent().map(Path::to_path_buf));
        let prepare = planned.prepare;
        self.with_tool(planned.tool, path, window, cx, move |this, window, cx| match prepare {
            Some(prepare) if !this.packages_skipped.contains(&prepare.command) => this.offer_packages(prepare, cwd, command, window, cx),
            _ => this.run_in_runner_terminal(cwd, command, window, cx),
        });
    }

    /// Do `then` if `tool` is installed, else say how to get it. `path` is
    /// the file it's for. One that seems missing is looked for afresh first:
    /// it may have been installed a moment ago.
    pub(super) fn with_tool(
        &mut self,
        tool: Option<&'static str>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(tool) = tool else { return then(self, window, cx) };
        if runner::missing_tool(tool, &path, crate::formatter::find_tool).is_none() {
            return then(self, window, cx);
        }
        let look = cx.background_spawn(async move {
            crate::util::forget_tools();
            runner::missing_tool(tool, &path, crate::formatter::find_tool)
        });
        cx.spawn_in(window, async move |this, cx| {
            let missing = look.await;
            let _ = this.update_in(cx, |this, window, cx| match missing {
                Some(missing) => match crate::kits::for_tool(missing.tool).filter(|k| {
                    // With npm there, pnpm and yarn are one small install.
                    let npm = matches!(missing.tool, "pnpm" | "yarn") && crate::formatter::find_tool("npm").is_some() && (!crate::util::MAC || crate::formatter::find_tool("brew").is_some());
                    !npm && !k.installed()
                }) {
                    Some(kit) => this.offer_kit(kit, Some(Box::new(then)), window, cx),
                    None => this.tool_missing(missing, window, cx),
                },
                None => {
                    this.tools_changed(window, cx);
                    then(this, window, cx);
                }
            });
        })
        .detach();
    }

    /// Something was installed: open terminals don't know it, and language
    /// servers that were missing or failed may start now.
    pub(super) fn tools_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.runner_terminal = None;
        self.lsp.retain(|_, entry| !matches!(entry, LspEntry::Failed));
        let ids: Vec<u64> = self.buffers.iter().filter(|b| b.doc.is_none()).map(|b| b.id).collect();
        for id in ids {
            self.attach_lsp(id, window, cx);
        }
    }

    fn tool_missing(&mut self, missing: runner::MissingTool, window: &mut Window, cx: &mut Context<Self>) {
        let runner::MissingTool { tool, install } = missing;
        // A Mac has no Homebrew until someone installs it.
        let no_brew = install.starts_with("brew ") && crate::formatter::find_tool("brew").is_none();
        let page = if no_brew { runner::download_page("brew") } else { runner::download_page(tool).filter(|_| install.is_empty()) };
        let text = if no_brew {
            format!("{tool} isn't installed. It comes with Homebrew ({install}), which isn't on this Mac yet.")
        } else if install.is_empty() {
            format!("{tool} isn't installed.")
        } else {
            format!("{tool} isn't installed. Install it with: {install}")
        };
        let ws = cx.weak_entity();
        let mut note = Notification::warning(text).title("Can't run yet").id::<RunNotice>();
        if let Some(page) = page {
            let label = if no_brew { "Get Homebrew" } else { "Open Download Page" };
            note = note.action(move |_, _, _| Button::new("run-install").small().primary().label(label).on_click(move |_, _, cx| cx.open_url(page)));
        } else if !install.is_empty() {
            note = note.action(move |_, _, _| {
                let ws = ws.clone();
                Button::new("run-install").small().primary().label("Install").on_click(move |_, window, cx| {
                    let _ = ws.update(cx, |this, cx| {
                        // The next Run opens a terminal that knows the new tool.
                        this.runner_terminal = None;
                        let t = this.new_terminal(None, window, cx);
                        t.update(cx, |t, _| t.run(install, false));
                    });
                })
            });
        }
        window.push_notification(note, cx);
    }

    /// The project lists packages that aren't there: get them and run, or
    /// run without them.
    fn offer_packages(&mut self, prepare: crate::project::Prepare, cwd: Option<PathBuf>, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.weak_entity();
        let install_line = prepare.command.clone();
        let run = move |line: String, window: &mut Window, cx: &mut App| {
            window.close_dialog(cx);
            let _ = ws.update(cx, |this, cx| {
                if line != install_line {
                    this.packages_skipped.insert(install_line.clone());
                }
                this.run_in_runner_terminal(cwd.clone(), line, window, cx)
            });
        };
        let run = Rc::new(run);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (enter, install, plain) = (run.clone(), run.clone(), run.clone());
            let (line, line2, alone) = (prepare.command.clone(), prepare.command.clone(), command.clone());
            dialog
                .title("Install this project's packages?")
                .description(format!("It needs {}, which aren't installed yet. They are downloaded from the internet into the project's own folder.", prepare.what))
                .close_button(true)
                .on_ok(move |_, window, cx| {
                    enter(line.clone(), window, cx);
                    false
                })
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(Button::new("packages-skip").label("Run Without Them").on_click(move |_, window, cx| plain(alone.clone(), window, cx)))
                        .child(div().flex_1())
                        .child(Button::new("packages-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("packages-install").primary().label("Install and Run").on_click(move |_, window, cx| install(line2.clone(), window, cx))),
                )
        });
    }

    /// Run `command` in `cwd` in Run's terminal (made if needed), keeping
    /// typing focus there so programs can read input.
    pub(super) fn run_in_runner_terminal(&mut self, cwd: Option<PathBuf>, command: String, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::get(cx).clone();
        let existing = self
            .runner_terminal
            .and_then(|id| self.terminals.iter().position(|t| t.entity_id() == id));
        let term = match existing {
            Some(tix) => {
                self.active_terminal = tix;
                self.terminal_visible = true;
                self.bottom_tab = BottomTab::Terminal;
                self.terminals[tix].clone()
            }
            None => {
                let t = self.new_terminal(cwd.clone(), window, cx);
                self.runner_terminal = Some(t.entity_id());
                t
            }
        };
        let line = match cwd {
            Some(dir) => runner::Shell::LOCAL.in_dir(&dir, &command),
            None => command,
        };
        term.update(cx, |t, _| t.run(&line, settings.runner_clear_before_run));
        // Keep typing focus in the terminal so programs can read input.
        term.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------- tools

    fn show_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tool == Some(tool) {
            self.tool = None;
        } else {
            self.tool = Some(tool);
            match tool {
                Tool::Browser => {
                    if self.browser.is_none() {
                        self.browser = Some(cx.new(|cx| BrowserPanel::new(window, cx)));
                    }
                }
                Tool::Preview => self.refresh_preview(cx),
                Tool::Inspector => self.refresh_inspector(cx),
                Tool::Http => {
                    if self.http.is_none() {
                        self.http = Some(cx.new(|cx| HttpPanel::new(window, cx)));
                    }
                }
                Tool::Ai => {
                    if self.ai.is_none() {
                        let ws = cx.weak_entity();
                        let ai = cx.new(|cx| {
                            let mut panel = AiPanel::new(window, cx);
                            let target = ws.clone();
                            panel.set_stage(move |id, original, answer, window, cx| {
                                if let Some(ws) = target.upgrade() {
                                    ws.update(cx, |ws, cx| ws.stage_proposal(id, original, answer, window, cx));
                                }
                            });
                            panel.set_context_source(move |cx| {
                                ws.upgrade()
                                    .map(|w| w.read(cx).editor_context(cx))
                                    .unwrap_or_default()
                            });
                            panel
                        });
                        self.ai = Some(ai);
                    }
                    if let Some(ai) = &self.ai {
                        let ai = ai.clone();
                        window.defer(cx, move |window, cx| { let p = ai.read(cx).prompt(); p.update(cx, |s, cx| s.focus(window, cx)); });
                    }
                }
            }
        }
        self.sync_browser(cx);
        cx.notify();
    }

    /// Native document views paint above everything, so only the active
    /// tab's view is shown, and none while the palette is open.
    fn sync_doc_views(&mut self, cx: &mut Context<Self>) {
        let palette_open = self.palette.is_some();
        for b in self.buffers.iter() {
            if let BufferKind::Doc(view, _) = &b.kind {
                let want = self.is_showing(b.id) && !palette_open;
                view.update(cx, |w, _| {
                    if w.visible() != want {
                        if want { w.show() } else { w.hide() }
                    }
                });
            }
        }
    }

    fn sync_browser(&mut self, cx: &mut Context<Self>) {
        let visible = self.tool == Some(Tool::Browser) && self.palette.is_none();
        if let Some(b) = &self.browser {
            b.update(cx, |b, cx| b.set_visible(visible, cx));
        }
    }

    /// Start Live Server (or reuse it) and open `file`, the active HTML file,
    /// or the folder's index in the browser the user chose.
    fn start_live(&mut self, file: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let external = Settings::get(cx).live_server_browser == "external";
        self.start_live_in(file, external, window, cx);
    }

    fn start_live_in(&mut self, file: Option<PathBuf>, external: bool, window: &mut Window, cx: &mut Context<Self>) {
        let is_html = |p: &Path| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "html" | "htm"))
        };
        // What to show: an explicit file/folder, else the open HTML file.
        let target = file.or_else(|| self.active_path().filter(|p| is_html(p)));
        let project = self.root(cx);
        // Serve the project when the target is inside it; otherwise the
        // target's own folder, so pages and their assets resolve.
        let serve_root = match (&target, &project) {
            (Some(t), Some(r)) if t.starts_with(r) => Some(r.clone()),
            (Some(t), _) if t.is_dir() => Some(t.clone()),
            (Some(t), _) => t.parent().map(Path::to_path_buf),
            (None, Some(r)) => Some(r.clone()),
            (None, None) => None,
        };
        let Some(serve_root) = serve_root else {
            window.push_notification(
                Notification::info("Open a folder or an HTML file to go live.").title("Live Server"),
                cx,
            );
            return;
        };
        if self.live.as_ref().is_some_and(|l| l.root != serve_root) {
            self.live = None; // restart on the right folder
        }
        let fresh = self.live.is_none();
        if fresh {
            match LiveServer::start(serve_root, Settings::get(cx).live_server_port) {
                Ok(server) => {
                    let changes = server.changes();
                    let origin = server.url();
                    // Push each change into the built-in browser at once; the
                    // burst of events from one save is coalesced into one push.
                    self._live_task = Some(cx.spawn(async move |this, cx| {
                        while let Ok(mut latest) = changes.recv().await {
                            smol::Timer::after(std::time::Duration::from_millis(80)).await;
                            while let Ok(more) = changes.try_recv() {
                                latest = more;
                            }
                            let ok = this.update(cx, |this, cx| {
                                if let Some(b) = &this.browser {
                                    b.update(cx, |b, cx| b.live_push(latest.0, latest.1, &origin, cx));
                                }
                            });
                            if ok.is_err() {
                                break;
                            }
                        }
                    }));
                    self.live = Some(server);
                }
                Err(err) => {
                    window.push_notification(Notification::error(format!("{err}")).title("Live Server"), cx);
                    return;
                }
            }
        }
        let Some(live) = &self.live else { return };
        let url = match &target {
            Some(t) if !t.is_dir() => live.url_for(t),
            Some(t) if *t != live.root => format!("{}/", live.url_for(t).trim_end_matches('/')),
            _ => live.url(),
        };
        log::info!("live: serving {} at {url}", live.root.display());
        if fresh {
            window.push_notification(
                Notification::success(format!("{url} · reloads when you save")).title("Live Server").id::<LiveNotice>(),
                cx,
            );
        }
        if external {
            let _ = open::that(&url);
        } else {
            if self.tool != Some(Tool::Browser) {
                self.show_tool(Tool::Browser, window, cx);
            }
            if let Some(b) = &self.browser {
                b.update(cx, |b, cx| b.navigate(&url, window, cx));
            }
        }
        cx.notify();
    }

    fn live_open_external(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live.is_none() {
            self.start_live_in(None, true, window, cx);
        } else if let Some(live) = &self.live {
            let url = self
                .active_path()
                .filter(|p| p.starts_with(&live.root))
                .map(|p| live.url_for(&p))
                .unwrap_or_else(|| live.url());
            let _ = open::that(url);
        }
    }

    fn toggle_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live.take().is_some() {
            window.push_notification(Notification::info("Stopped").title("Live Server").id::<LiveNotice>(), cx);
            cx.notify();
        } else {
            self.start_live(None, window, cx);
        }
    }

    // -------------------------------------------------------------- palette

    pub(super) fn commands(&self, cx: &App) -> Vec<CommandEntry> {
        let ai_enabled = Settings::get(cx).ai.enabled;
        let mut c = vec![
            ("Run File", Some("cmd-r"), Box::new(RunFile) as Box<dyn Action>),
            ("Run Test at Cursor", Some(if cfg!(target_os = "macos") { "cmd-alt-t" } else { "ctrl-alt-shift-t" }), Box::new(RunTestAtCursor)),
            ("Run Tests in File", None, Box::new(RunTestsInFile)),
            ("Format Document", Some("shift-alt-f"), Box::new(FormatDocument)),
            ("Live Server: Go Live / Stop", Some("alt-l"), Box::new(ToggleLiveServer)),
            ("Live Server: Open in Default Browser", None, Box::new(LiveOpenExternal)),
            ("Browser", Some("cmd-shift-b"), Box::new(ToggleBrowser)),
            ("HTTP Client", Some("cmd-alt-h"), Box::new(ToggleHttp)),
            ("Terminal: Toggle", Some("cmd-j"), Box::new(ToggleTerminal)),
            ("Terminal: New", Some("ctrl-shift-`"), Box::new(NewTerminal)),
            ("Terminal: Split Terminal", Some("cmd-\\"), Box::new(SplitTerminal)),
            ("Search: Edit Results in One Tab", None, Box::new(EditSearchResults)),
            ("Problems: Edit in One Tab", None, Box::new(EditProblems)),
            ("Results: Jump to Source", Some("alt-enter"), Box::new(JumpToResultSource)),
            ("Find in Files", Some("cmd-shift-f"), Box::new(FindInFiles)),
            ("Go to Line", Some("ctrl-g"), Box::new(GoToLine)),
            ("Go to File", Some("cmd-p"), Box::new(QuickOpen)),
            ("Move Line Up", Some("alt-up"), Box::new(MoveLineUp)),
            ("Move Line Down", Some("alt-down"), Box::new(MoveLineDown)),
            ("Select Next Occurrence", Some("cmd-d"), Box::new(SelectNextOccurrence)),
            ("Open File or Folder…", Some("cmd-o"), Box::new(OpenFolder)),
            ("Open File…", None, Box::new(OpenFile)),
            ("New File", Some("cmd-n"), Box::new(NewFile)),
            ("Save", Some("cmd-s"), Box::new(Save)),
            ("Save All", Some("cmd-alt-s"), Box::new(SaveAll)),
            ("Close Tab", Some("cmd-w"), Box::new(CloseTab)),
            ("Close Folder", None, Box::new(CloseFolder)),
            ("Toggle Sidebar", Some("cmd-b"), Box::new(ToggleSidebar)),
            ("Toggle Word Wrap", Some("alt-z"), Box::new(ToggleSoftWrap)),
            ("Toggle Rainbow Indent", None, Box::new(ToggleRainbowIndent)),
            ("Toggle Minimal Code Colors", None, Box::new(ToggleMinimalSyntax)),
            ("Theme: Toggle Light / Dark", None, Box::new(ToggleTheme)),
            ("Run Task…", Some("cmd-alt-r"), Box::new(RunTask)),
            ("Go to Symbol in File", Some("cmd-shift-o"), Box::new(GoToSymbol)),
            ("Source Control", Some("ctrl-shift-g"), Box::new(ShowSourceControl)),
            ("Problems", Some("cmd-shift-m"), Box::new(ShowProblems)),
            ("Inspector", Some("cmd-alt-i"), Box::new(ToggleInspector)),
            ("Markdown: Open Preview", Some("cmd-shift-v"), Box::new(ToggleMarkdownPreview)),
            ("Reopen Closed Tab", Some("cmd-shift-t"), Box::new(ReopenClosedTab)),
            ("Toggle Comment", Some("cmd-/"), Box::new(ToggleComment)),
            ("Duplicate Line", Some("shift-alt-down"), Box::new(DuplicateLineDown)),
            ("Delete Line", Some("cmd-shift-k"), Box::new(DeleteLine)),
            ("Zen Mode", None, Box::new(ToggleZenMode)),
            ("Zoom In", Some("cmd-="), Box::new(ZoomIn)),
            ("Zoom Out", Some("cmd--"), Box::new(ZoomOut)),
            ("Reset Zoom", Some("cmd-0"), Box::new(ZoomReset)),
            ("Keyboard Shortcuts", None, Box::new(ShowShortcuts)),
            ("Help: Welcome Tour", None, Box::new(ShowWelcomeTour)),
            ("Restart Language Servers", None, Box::new(RestartLanguageServers)),
            ("Settings", Some("cmd-,"), Box::new(OpenSettings)),
            ("Settings: Edit settings.json", None, Box::new(OpenSettingsJson)),
        ];
        if ai_enabled {
            c.push(("AI Assistant", Some("cmd-i"), Box::new(ToggleAi)));
        }
        c.push(("AI: Set Up Assistant (Claude, ChatGPT, Gemini)", None, Box::new(SetupAi)));
        c.push(("New Window", Some("cmd-shift-n"), Box::new(NewWindow)));
        c.push(("Setup: Set Up Languages…", None, Box::new(SetUpLanguages)));
        c.push(("Setup: Review Development Tools", None, Box::new(ReviewDevelopmentTools)));
        c.push(("Shell Command: Install 'qstar' Command in PATH", None, Box::new(InstallShellCommand)));
        c.push(("Shell Command: Uninstall 'qstar' Command from PATH", None, Box::new(UninstallShellCommand)));
        c.extend(ext_glue::commands());
        c.extend(peek_glue::commands());
        c.extend(tabs_glue::commands());
        c.push(("Terminal: Find", Some(if crate::util::MAC { "cmd-f" } else { "ctrl-shift-f" }), Box::new(crate::terminal::FindInTerminal)));
        c.extend(code_glue::commands());
        c.extend(git_glue::commands());
        c.extend(snippets_glue::commands());
        c.extend(nav_glue::commands());
        c.extend(vim_glue::commands());
        c.extend(minimap_glue::commands());
        c.extend(files_glue::commands());
        c.extend(editor_glue::commands());
        c.extend(compare_glue::commands());
        c.extend(replace_glue::commands());
        c.extend(outline_glue::commands());
        c.extend(notebook_glue::commands());
        c.extend(github_glue::commands());
        c.extend(folders_glue::commands());
        c.extend(split_glue::commands());
        c.extend(debug_glue::commands());
        c.extend(plugins_glue::commands());
        c.extend(remote_glue::commands());
        c.extend(collab_glue::commands());
        c.extend(unreal_glue::commands(self.unreal.project.is_some()));
        let mut entries: Vec<CommandEntry> = c
            .into_iter()
            .map(|(label, keys, action)| CommandEntry {
                // A shortcut from keybindings.json replaces the built-in one.
                keys: match crate::keybindings::UserKeys::for_label(cx, label) {
                    Some(user) => user.map(SharedString::from),
                    None => keys.map(SharedString::from),
                },
                label: label.into(),
                action,
            })
            .collect();
        entries.extend(self.plugin_commands(cx));
        entries
    }

    fn open_palette(&mut self, initial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root(cx);
        self.demand_frame = crate::demand_start().map(|t| ("palette", t));
        let files = self.files_index.clone();
        let aliases = self.folder_aliases(cx);
        let commands = self.commands(cx);
        let symbols = self
            .active
            .and_then(|ix| self.buffers.get(ix))
            .and_then(|b| {
                let snapshot = b.editor()?.read(cx).text().clone();
                let language = b.language.clone();
                Some(Box::new(move || symbols::extract(&snapshot.to_string(), &language)) as crate::palette::SymbolLoader)
            });
        let pending = if initial == "!task" { self.prompt_items.take() } else { None };
        if pending.is_none() {
            self.prompt_answer = None;
        }
        let (task_list, prompt) = match pending {
            Some(p) => (Some(p.items), Some(p.prompt)),
            None => ((initial == "!task").then(|| root.as_deref().map(|r| self.all_tasks(r, cx)).unwrap_or_default()), None),
        };
        let initial = if task_list.is_some() { String::new() } else { initial.to_string() };
        let palette = cx.new(|cx| {
            let mut p = Palette::new(&initial, root, files, commands, symbols, task_list, window, cx);
            p.set_folders(aliases);
            if let Some(prompt) = prompt {
                p.set_prompt(prompt, window, cx);
            }
            p
        });
        let sub = cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            match event {
                PaletteEvent::OpenFile(path, at) => {
                    let (path, at) = (path.clone(), *at);
                    this.close_palette(window, cx);
                    this.open_path(path, window, cx);
                    if let Some((line, col)) = at {
                        this.go_to(line, col, window, cx);
                    }
                }
                PaletteEvent::Run(action) => {
                    let action = action.boxed_clone();
                    this.close_palette(window, cx);
                    window.dispatch_action(action, cx);
                }
                PaletteEvent::GoToLine(line, col) => {
                    let (line, col) = (*line, *col);
                    this.close_palette(window, cx);
                    this.go_to(line, col, window, cx);
                }
                PaletteEvent::RunTask(command) => {
                    let command = command.clone();
                    if let Some(answer) = this.prompt_answer.take() {
                        this.close_palette(window, cx);
                        answer(this, prompt_glue::Answer::Picked(command), window, cx);
                        return;
                    }
                    this.close_palette(window, cx);
                    // A task's first word is its program, unless it's more
                    // than a plain name (a path, a `cd`, a quoted word).
                    let tool = command.split(' ').next().map(crate::util::intern).filter(|t| runner::install_hint(t).is_some());
                    let tool = tool.filter(|_| this.remote_shell_line().is_none());
                    let path = this.root(cx).unwrap_or_default();
                    this.with_tool(tool, path, window, cx, move |this, window, cx| {
                        let t = this.new_terminal(None, window, cx);
                        t.update(cx, |t, _| t.run(&command, false));
                        this.bottom_tab = BottomTab::Terminal;
                    });
                }
                PaletteEvent::Submit(text) => {
                    let text = text.clone();
                    if let Some(answer) = this.prompt_answer.take() {
                        this.close_palette(window, cx);
                        answer(this, prompt_glue::Answer::Typed(text), window, cx);
                    }
                }
                PaletteEvent::Dismiss => {
                    this.prompt_answer = None;
                    this.close_palette(window, cx);
                }
            }
        });
        self._subscriptions.push(sub);
        let p = palette.clone();
        window.defer(cx, move |window, cx| { let i = p.read(cx).input(); i.update(cx, |s, cx| s.focus(window, cx)); });
        self.palette = Some(palette);
        self.sync_browser(cx);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            if let Some(editor) = self.active_editor() {
                editor.update(cx, |e, cx| e.focus(window, cx));
            } else {
                self.focus_handle.focus(window, cx);
            }
            self.sync_browser(cx);
            cx.notify();
        }
    }

    /// ⌘O: pick any files and/or a folder.
    fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open(true, true, window, cx);
    }

    fn open_file_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open(true, false, window, cx);
    }

    fn prompt_open(&mut self, files: bool, directories: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories,
            multiple: true,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update_in(cx, |this, window, cx| this.open_paths(paths, window, cx));
            }
        })
        .detach();
    }

    /// No folder and no tabs: a window a new folder can take over.
    /// End this window's debug session, if any (QStar is quitting).
    pub fn end_debugging(&mut self) {
        self.dbg_shutdown();
    }

    /// Open tabs with changes that aren't saved.
    pub fn unsaved_count(&self) -> usize {
        self.buffers.iter().filter(|b| b.dirty).count()
    }

    /// The project folder this window shows.
    pub fn folder(&self, cx: &App) -> Option<PathBuf> {
        self.root(cx)
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.root(cx).is_none() && self.buffers.is_empty()
    }

    /// Open files and folders, jumping to a line/column where one is given.
    pub fn open_requests(&mut self, requests: Vec<crate::opener::Request>, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = requests.iter().map(|r| r.path.clone()).collect();
        self.open_paths(paths, window, cx);
        if let Some(r) = requests.iter().rev().find(|r| r.line.is_some() && r.path.is_file()) {
            self.open_path(r.path.clone(), window, cx);
            self.go_to(r.line.unwrap_or(1), r.col.unwrap_or(1), window, cx);
        }
    }

    /// Open whatever was asked for: a folder becomes the project, files open
    /// as tabs. Works with or without a folder open.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_dir());
        if let Some(dir) = dirs.into_iter().next() {
            self.set_root(Some(dir), window, cx);
        }
        for file in files {
            if file.exists() {
                self.open_path(file, window, cx);
            } else if file.parent().is_some_and(|p| p.is_dir()) {
                self.open_new_file_at(file, window, cx);
            } else {
                window.push_notification(
                    Notification::warning(format!("{} doesn't exist", file.display())),
                    cx,
                );
            }
        }
    }

    // --------------------------------------------------------------- render

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (chrome_fill, chrome_line) = chrome(&theme);
        let root_name = self
            .root(cx)
            .and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string()));
        let settings = Settings::get(cx).clone();
        let runnable = self.active_path().is_some_and(|p| runner::can_run(&p, &settings.runner_executor_map));
        let ai_on = settings.ai.enabled;
        let can_go_live = self.root(cx).is_some()
            || self.active_path().is_some_and(|p| {
                p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "html" | "htm"))
            });
        let settings_open = self
            .active
            .and_then(|ix| self.buffers.get(ix))
            .is_some_and(|b| matches!(b.kind, BufferKind::Settings(_)));

        let tool = |id: &'static str, icon: Lucide, active: bool, tip: &'static str| {
            Button::new(id).ghost().small().icon(icon).selected(active).tooltip(tip)
        };
        let capsule = || {
            h_flex()
                .h(px(30.))
                .px(px(3.))
                .gap(px(2.))
                .rounded(px(9.))
                .bg(chrome_fill)
                .border_1()
                .border_color(chrome_line)
        };
        let ws = cx.entity();

        TitleBar::new()
            .h(px(44.))
            .bg(transparent_black())
            .border_color(transparent_black())
            // left: sidebar + project switcher
            .child(
                h_flex()
                    .gap_2()
                    .child(capsule().child(
                        tool("tb-sidebar", Lucide::PanelLeft, self.sidebar_visible, crate::util::keys("Sidebar  ⌘B")).on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_visible = !this.sidebar_visible;
                            cx.notify();
                        })),
                    ))
                    .child(
                        Button::new("tb-project")
                            .ghost()
                            .small()
                            .accessibility_label(format!("{}, switch folder", root_name.clone().unwrap_or_else(|| crate::APP_NAME.to_string())))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(svg().path("brand/qstar.svg").size(px(14.)).flex_none().text_color(theme.foreground))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(root_name.clone().unwrap_or_else(|| crate::APP_NAME.to_string())),
                                    )
                                    .child(gpui_kit::component::Icon::new(IconName::ChevronDown).size(px(11.)).text_color(theme.muted_foreground)),
                            )
                            .dropdown_menu(move |mut menu, _, cx| {
                                // Looked up as the menu opens: a folder can be
                                // on a disk that takes long to answer.
                                let recent = ws.read(cx).session.borrow().recent.clone();
                                let recent: Vec<PathBuf> = recent.into_iter().filter(|p| p.is_dir()).take(8).collect();
                                for path in &recent {
                                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                    let p = path.clone();
                                    let ws = ws.clone();
                                    menu = menu.item(PopupMenuItem::new(name).on_click(move |_, window, cx| {
                                        ws.update(cx, |this, cx| this.set_root(Some(p.clone()), window, cx));
                                    }));
                                }
                                if !recent.is_empty() {
                                    menu = menu.separator();
                                }
                                let ws2 = ws.clone();
                                menu = menu.item(PopupMenuItem::new(crate::i18n::tr("Open…")).on_click(move |_, window, cx| {
                                    ws2.update(cx, |this, cx| this.open_folder_dialog(window, cx));
                                }));
                                let ws3 = ws.clone();
                                menu.item(PopupMenuItem::new(crate::i18n::tr("Close Folder")).on_click(move |_, window, cx| {
                                    ws3.update(cx, |this, cx| this.set_root(None, window, cx));
                                }))
                            }),
                    ),
            )
            // center: labeled actions
            .child(
                h_flex().flex_1().justify_center().child(
                    capsule()
                        .when(runnable, |d| {
                            d.child(
                                Button::new("tb-run")
                                    .ghost()
                                    .small()
                                    .icon(Lucide::Play)
                                    .label("Run")
                                    .tooltip(crate::util::keys("Run File  ⌘R"))
                                    .on_click(cx.listener(|this, _, window, cx| this.run_file(window, cx))),
                            )
                        })
                        .when(can_go_live || self.live.is_some(), |d| {
                            d.child(
                                Button::new("tb-preview")
                                    .ghost()
                                    .small()
                                    .icon(Lucide::RadioTower)
                                    .selected(self.live.is_some())
                                    .label(match &self.live {
                                        Some(l) => format!("Live :{}", l.port),
                                        None => "Preview".to_string(),
                                    })
                                    .tooltip(if self.live.is_some() { crate::util::keys("Stop Live Server  ⌥L") } else { crate::util::keys("Go Live  ⌥L") })
                                    .on_click(cx.listener(|this, _, window, cx| this.toggle_live(window, cx))),
                            )
                        })
                        .when_some(self.branch.clone(), |d, branch| {
                            let label = if self.git_changes > 0 { format!("{branch} · {}", self.git_changes) } else { branch };
                            d.child(
                                Button::new("tb-branch")
                                    .ghost()
                                    .small()
                                    .icon(Lucide::GitBranch)
                                    .label(label)
                                    .selected(self.sidebar_mode == SidebarMode::Git && self.sidebar_visible)
                                    .tooltip(crate::util::keys("Source Control  ⌃⇧G"))
                                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowSourceControl), cx)),
                            )
                        })
                        .when(!runnable && !(can_go_live || self.live.is_some()) && self.branch.is_none(), |d| {
                            d.child(
                                Button::new("tb-open")
                                    .ghost()
                                    .small()
                                    .icon(Lucide::FolderOpen)
                                    .label("Open")
                                    .on_click(cx.listener(|this, _, window, cx| this.open_folder_dialog(window, cx))),
                            )
                        }),
                ),
            )
            // right: panels and tools
            .child(
                h_flex()
                    .gap_2()
                    .pr_3()
                    .child(
                        capsule()
                            .child(tool("tb-term", Lucide::SquareTerminal, self.terminal_visible, crate::util::keys("Terminal  ⌘J")).on_click(cx.listener(|this, _, window, cx| this.toggle_terminal(window, cx))))
                            .child(tool("tb-inspector", Lucide::PanelRight, self.tool == Some(Tool::Inspector), crate::util::keys("Inspector  ⌥⌘I")).on_click(cx.listener(|this, _, window, cx| this.show_tool(Tool::Inspector, window, cx))))
                            .child(tool("tb-browser", Lucide::Globe, self.tool == Some(Tool::Browser), crate::util::keys("Browser  ⇧⌘B")).on_click(cx.listener(|this, _, window, cx| this.show_tool(Tool::Browser, window, cx))))
                            .child(tool("tb-http", Lucide::Send, self.tool == Some(Tool::Http), crate::util::keys("HTTP Client  ⌥⌘H")).on_click(cx.listener(|this, _, window, cx| this.show_tool(Tool::Http, window, cx))))
                            .when(ai_on, |d| {
                                d.child(tool("tb-ai", Lucide::Sparkles, self.tool == Some(Tool::Ai), crate::util::keys("Assistant  ⌘I")).on_click(cx.listener(|this, _, window, cx| this.show_tool(Tool::Ai, window, cx))))
                            }),
                    )
                    .child(capsule().child(
                        tool("tb-settings", Lucide::Settings, settings_open, crate::util::keys("Settings  ⌘,")).on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
                    )),
            )
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (chrome_fill, chrome_line) = chrome(&theme);
        let mode = self.sidebar_mode;
        let title = match mode {
            SidebarMode::Files => self
                .root(cx)
                .and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_else(|| "Explorer".into()),
            SidebarMode::Search => "Search".into(),
            SidebarMode::Git => "Source Control".into(),
            SidebarMode::Outline => crate::i18n::tr("Outline").into(),
        };
        let outline = (mode == SidebarMode::Outline).then(|| self.render_outline(cx));
        let git_changes = self.git_changes;
        let has_root = self.root(cx).is_some();
        let icon_btn = |id: &'static str, icon: Lucide, tip: &'static str| {
            Button::new(id).ghost().xsmall().icon(icon).tooltip(tip)
        };
        let _ = (chrome_fill, chrome_line);
        v_flex()
            .size_full()
            .overflow_hidden()
            .child(
                h_flex()
                    .group("sidebar-head")
                    .h(px(38.))
                    .pl_3()
                    .pr_1p5()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground.opacity(0.85))
                            .child(title),
                    )
                    .when(has_root && mode == SidebarMode::Files, |d| {
                        d.child(
                            h_flex()
                                .invisible()
                                .group_hover("sidebar-head", |s| s.visible())
                                .child(icon_btn("sb-new-file", Lucide::FilePlus, "New File").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.explorer.update(cx, |e, cx| e.prompt_new(false, None, window, cx))
                                    }),
                                ))
                                .child(icon_btn("sb-new-folder", Lucide::FolderPlus, "New Folder").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.explorer.update(cx, |e, cx| e.prompt_new(true, None, window, cx))
                                    }),
                                ))
                                .child(icon_btn("sb-collapse", Lucide::ChevronsDownUp, "Collapse All").on_click(
                                    cx.listener(|this, _, _, cx| this.explorer.update(cx, |e, cx| e.collapse_all(cx))),
                                )),
                        )
                    })
                    .when(has_root, |d| {
                        let mode_btn = |id: &'static str, icon: Lucide, m: SidebarMode, tip: &'static str| {
                            Button::new(id).ghost().xsmall().icon(icon).selected(mode == m).tooltip(tip)
                        };
                        d.child(
                            h_flex()
                                .gap(px(1.))
                                .child(mode_btn("sb-mode-files", Lucide::Files, SidebarMode::Files, crate::util::keys("Explorer  ⇧⌘E")).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.sidebar_mode = SidebarMode::Files;
                                        cx.notify();
                                    }),
                                ))
                                .child(mode_btn("sb-mode-search", Lucide::Search, SidebarMode::Search, crate::util::keys("Search  ⇧⌘F")).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.sidebar_mode = SidebarMode::Search;
                                        let q = this.search.read(cx).input();
                                        q.update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    }),
                                ))
                                .child(mode_btn("sb-mode-outline", Lucide::ListTree, SidebarMode::Outline, crate::i18n::tr("Outline")).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.sidebar_mode = SidebarMode::Outline;
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    div()
                                        .relative()
                                        .child(mode_btn("sb-mode-git", Lucide::GitBranch, SidebarMode::Git, crate::util::keys("Source Control  ⌃⇧G")).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.sidebar_mode = SidebarMode::Git;
                                                this.git.update(cx, |g, cx| g.refresh(cx));
                                                cx.notify();
                                            }),
                                        ))
                                        .when(git_changes > 0, |d| {
                                            d.child(
                                                div()
                                                    .absolute()
                                                    .top(px(-2.))
                                                    .right(px(-3.))
                                                    .min_w(px(14.))
                                                    .h(px(14.))
                                                    .px(px(3.))
                                                    .rounded_full()
                                                    .bg(theme.primary)
                                                    .text_color(theme.primary_foreground)
                                                    .text_size(px(9.))
                                                    .font_weight(FontWeight::BOLD)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(if git_changes > 99 { "99+".to_string() } else { git_changes.to_string() }),
                                            )
                                        }),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(mode == SidebarMode::Files, |d| d.child(self.explorer.clone()))
                    .when(mode == SidebarMode::Search, |d| d.child(self.search.clone()))
                    .when(mode == SidebarMode::Git, |d| d.child(self.git.clone()))
                    .children(outline),
            )
    }

    fn render_tabs(&self, pane: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dark = theme.is_dark();
        let active_fill = if dark { white().opacity(0.075) } else { black().opacity(0.055) };
        let hover_fill = if dark { white().opacity(0.04) } else { black().opacity(0.03) };
        let focused = !self.split || self.focused_pane == pane;
        let active_fill = if focused { active_fill } else { active_fill.opacity(0.55) };
        let tabs = h_flex()
            .id(("tabs", pane))
            .role(gpui_kit::Role::TabList)
            .aria_label(if self.split { format!("Open files, pane {}", pane + 1) } else { "Open files".to_string() })
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_1()
            .overflow_x_scroll()
            .children(self.buffers.iter().enumerate().filter(|(_, b)| b.pane == pane).map(|(ix, b)| {
                let active = self.pane_active[pane] == Some(b.id);
                let tab_id = b.id;
                let title = b.title();
                let icon = b
                    .path
                    .as_ref()
                    .map(|p| icons::file_icon(p))
                    .unwrap_or_else(|| "icons/files/default_file.svg".to_string());
                let dirty = b.dirty;
                let pinned = self.is_pinned(b.id);
                let preview = self.is_preview(b.id);
                let group = SharedString::from(format!("tab-{}", b.id));
                h_flex()
                    .id(("tab", b.id))
                    .role(gpui_kit::Role::Tab)
                    .aria_label(if dirty { format!("{title}, modified") } else { title.to_string() })
                    .aria_selected(active)
                    .group(group.clone())
                    .h(px(30.))
                    .pl_2p5()
                    .pr_1()
                    .gap_1p5()
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .text_sm()
                    .cursor_pointer()
                    .when(active, |d| d.bg(active_fill).text_color(theme.foreground))
                    .when(!active, |d| {
                        d.text_color(theme.muted_foreground)
                            .hover(|d| d.bg(hover_fill).text_color(theme.foreground))
                    })
                    // A preview tab: outlined, dashed, until it's kept.
                    .border_1()
                    .border_color(transparent_black())
                    .when(preview, |d| d.border_dashed().border_color(theme.muted_foreground.opacity(0.55)))
                    .map(|d| match &b.kind {
                        BufferKind::Settings(_) => d.child(
                            gpui_kit::component::Icon::new(IconName::Settings)
                                .size(px(14.))
                                .text_color(theme.muted_foreground),
                        ),
                        _ => d.child(b.path.as_deref().map(|p| crate::ui::file_badge(p, 15., cx)).unwrap_or_else(|| img(icon.clone()).size(px(15.)).into_any_element())),
                    })
                    .child(
                        div()
                            .when(matches!(b.kind, BufferKind::Sleeping(_)), |d| d.opacity(0.6))
                            .child(b.title()),
                    )
                    .child(
                        div()
                            .id(("tab-close", b.id))
                            .role(gpui_kit::Role::Button)
                            .aria_label(format!("Close {title}"))
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .hover(|d| d.bg(hover_fill))
                            .when(dirty, |d| {
                                d.child(
                                    div()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme.foreground.opacity(0.6))
                                        .group_hover(group.clone(), |s| s.invisible()),
                                )
                            })
                            .when(pinned && !dirty, |d| {
                                d.child(
                                    div().group_hover(group.clone(), |s| s.invisible()).child(
                                        gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Pin)
                                            .size(px(11.))
                                            .text_color(theme.muted_foreground),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .absolute()
                                    .invisible()
                                    .group_hover(group.clone(), |s| s.visible())
                                    .child(
                                        (if pinned { gpui_kit::component::Icon::new(gpui_kit::assets::IconName::PinOff) } else { gpui_kit::component::Icon::new(IconName::Close) })
                                            .size(px(11.))
                                            .text_color(theme.muted_foreground),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                // A pinned tab's button unpins it.
                                if this.is_pinned(tab_id) {
                                    this.toggle_pin(tab_id, cx);
                                } else {
                                    this.close_tab(ix, window, cx);
                                }
                            })),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| this.close_tab(ix, window, cx)),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.activate(ix, window, cx);
                        if event.click_count() >= 2 {
                            this.keep_tab(tab_id, cx);
                        }
                    }))
                    .on_drag(split_glue::DraggedTab { id: tab_id, title: title.clone().into() }, |tab, _, _, cx| {
                        cx.new(|_| tab.clone())
                    })
                    .drag_over::<split_glue::DraggedTab>(move |d, tab, _, cx| {
                        if tab.id == tab_id { d } else { d.border_l_2().border_color(cx.theme().primary) }
                    })
                    .on_drop(cx.listener(move |this, tab: &split_glue::DraggedTab, window, cx| {
                        this.move_tab(tab.id, pane, Some(tab_id), window, cx);
                    }))
                    .context_menu({
                        let ws = cx.entity().downgrade();
                        move |menu, _, cx| match ws.upgrade() {
                            Some(w) => w.read(cx).tab_menu(menu, tab_id, ws.clone(), cx),
                            None => menu,
                        }
                    })
            }));
        h_flex()
            .h(px(40.))
            .flex_shrink_0()
            .px_1p5()
            .gap_1()
            .border_b_1()
            .border_color(theme.border.opacity(0.6))
            .child(tabs)
            .child(self.render_split_buttons(pane, cx))
            .when(pane == 0 && self.sidebar_visible, |d| d.rounded_tl(CARD_RADIUS - px(1.)))
            .drag_over::<split_glue::DraggedTab>(|d, _, _, cx| d.bg(cx.theme().primary.opacity(0.06)))
            .on_drop(cx.listener(move |this, tab: &split_glue::DraggedTab, window, cx| {
                this.move_tab(tab.id, pane, None, window, cx);
            }))
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let has_root = self.root(cx).is_some();
        let hint = |keys: &'static str, label: &'static str| {
            h_flex()
                .w(px(240.))
                .justify_between()
                .text_sm()
                .child(div().text_color(theme.muted_foreground).child(crate::i18n::tr(label)))
                .child(div().text_color(theme.muted_foreground.opacity(0.65)).child(keys))
        };
        let recent: Vec<PathBuf> = self
            .session
            .borrow()
            .recent
            .iter()
            .filter(|p| p.is_dir())
            .take(6)
            .cloned()
            .collect();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_6()
            .child(svg().path("brand/qstar.svg").size(px(64.)).text_color(theme.foreground.opacity(0.22)))
            .when(!has_root, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("welcome-open-folder")
                                .primary()
                                .icon(Lucide::FolderOpen)
                                .label(crate::i18n::tr("Open Folder…"))
                                .on_click(cx.listener(|this, _, window, cx| this.prompt_open(false, true, window, cx))),
                        )
                        .child(
                            Button::new("welcome-open-file")
                                .outline()
                                .icon(Lucide::File)
                                .label(crate::i18n::tr("Open File…"))
                                .on_click(cx.listener(|this, _, window, cx| this.prompt_open(true, false, window, cx))),
                        ),
                )
            })
            .child(
                v_flex()
                    .gap_2p5()
                    .child(hint(crate::util::keys("⌘P"), "Go to File"))
                    .child(hint(crate::util::keys("⇧⌘P"), "Commands"))
                    .child(hint(crate::util::keys("⌘N"), "New File"))
                    .child(hint(crate::util::keys("⇧⌘N"), "New Window"))
                    .child(hint(crate::util::keys("⌘J"), "Terminal")),
            )
            .when(!has_root && !recent.is_empty(), |d| {
                d.child(
                    v_flex()
                        .w(px(240.))
                        .gap_0p5()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme.border)
                        .children(recent.into_iter().enumerate().map(|(i, p)| {
                            let name = p
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            h_flex()
                                .id(("recent", i))
                                .role(gpui_kit::Role::Button)
                                .aria_label(format!("{} {name}", crate::i18n::tr("Open recent folder")))
                                .px_2()
                                .mx(px(-8.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .text_sm()
                                .text_color(theme.foreground.opacity(0.85))
                                .cursor_pointer()
                                .hover(|d| d.bg(theme.list_hover))
                                .child(div().truncate().child(name))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_root(Some(p.clone()), window, cx)
                                }))
                        })),
                )
            })
    }

    /// What tab `ix` shows (below its pane's tab bar).
    fn render_pane_content(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let buffer = &self.buffers[ix];
        let font_size = Settings::get(cx).font_size;
        let content: AnyElement = match &buffer.kind {
            BufferKind::Text(_) => self.editor_pane(buffer.id, cx).into_any_element(),

            BufferKind::Settings(view) => view.clone().into_any_element(),
            BufferKind::Sleeping(_) | BufferKind::Deferred => div().into_any_element(),
            BufferKind::Doc(view, kind) => {
                let kind = *kind;
                let path = buffer.path.clone();
                let size = path
                    .as_ref()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| crate::util::human_size(m.len() as usize))
                    .unwrap_or_default();
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .h(px(36.))
                            .px_3()
                            .gap_2()
                            .text_xs()
                            .border_b_1()
                            .border_color(theme.border.opacity(0.6))
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded(px(4.))
                                    .bg(theme.primary.opacity(0.15))
                                    .text_color(theme.primary)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(kind.label()),
                            )
                            .child(div().text_color(theme.muted_foreground).child(size))
                            .child(div().flex_1())
                            .when_some(path.clone().filter(|_| kind == crate::viewer::DocKind::Notebook), |d, p| d.child(self.nb_header(&p, cx)))
                            .when(kind.editable_as_text(), |d| {
                                d.child(
                                    Button::new("doc-as-text")
                                        .xsmall()
                                        .ghost()
                                        .icon(Lucide::FileCode)
                                        .label("Edit as Text")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_as_text(ix, window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("doc-default-app")
                                    .xsmall()
                                    .ghost()
                                    .icon(Lucide::ExternalLink)
                                    .label("Open with Default App")
                                    .on_click(move |_, _, _| {
                                        if let Some(p) = &path {
                                            let _ = open::that(p);
                                        }
                                    }),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(view.clone()))
                    .into_any_element()
            }
            BufferKind::Diff(state, _) => Diff::new(state)
                .line_number(true)
                .syntax_highlight(true)
                .font_family(theme.mono_font_family.clone())
                .text_size(px(font_size - 0.5))
                .into_any_element(),
            BufferKind::Image => {
                let path = buffer.path.clone().unwrap_or_default();
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .p_8()
                    .child(img(path).max_w_full().max_h_full().object_fit(ObjectFit::Contain))
                    .into_any_element()
            }
            BufferKind::Binary(bytes, total) => {
                let bytes = bytes.clone();
                let rows = bytes.len().div_ceil(16);
                let shown_all = bytes.len() as u64 >= *total;
                let path = buffer.path.clone();
                let mono = theme.mono_font_family.clone();
                let muted = theme.muted_foreground;
                let fg = theme.foreground;
                v_flex()
                    .size_full()
                    .child(
                        h_flex()
                            .h(px(40.))
                            .px_3()
                            .gap_2()
                            .border_b_1()
                            .border_color(theme.border.opacity(0.6))
                            .text_sm()
                            .child(div().text_color(muted).child(format!(
                                "Binary file · {}{}",
                                crate::util::human_size(*total as usize),
                                if shown_all { String::new() } else { " · showing the first 256 KB".into() }
                            )))
                            .child(div().flex_1())
                            .child(
                                Button::new("bin-as-text")
                                    .small()
                                    .ghost()
                                    .icon(Lucide::FileText)
                                    .label("Open as Text")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_as_text(ix, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("bin-default-app")
                                    .small()
                                    .ghost()
                                    .icon(Lucide::ExternalLink)
                                    .label("Open with Default App")
                                    .on_click(move |_, _, _| {
                                        if let Some(p) = &path {
                                            let _ = open::that(p);
                                        }
                                    }),
                            ),
                    )
                    .child(
                        uniform_list("hex-view", rows, move |range, _, _| {
                            range
                                .map(|row| {
                                    let (off, hex, ascii) = crate::opener::hex_row(&bytes, row);
                                    h_flex()
                                        .h(px(20.))
                                        .px_4()
                                        .gap_4()
                                        .font_family(mono.clone())
                                        .text_xs()
                                        .child(div().w(px(70.)).text_color(muted).child(off))
                                        .child(div().w(px(380.)).text_color(fg).child(hex))
                                        .child(div().text_color(muted).child(ascii))
                                })
                                .collect()
                        })
                        .flex_1()
                        .py_2(),
                    )
                    .into_any_element()
            }
        };
        let BufferKind::Text(editor) = &buffer.kind else { return content };
        let settings = Settings::get(cx);
        let (map, sticky) = (settings.minimap, settings.sticky_scroll);
        if !(map || sticky) {
            return content;
        }
        let id = buffer.id;
        let (minimap, pinned) = {
            self.prune_chrome();
            let mut chrome = self.chrome.borrow_mut();
            let entry = chrome.entry(id).or_insert_with(|| {
                (
                    cx.new(|cx| crate::minimap::Minimap::new(editor.clone(), cx)),
                    cx.new(|cx| crate::minimap::StickyScroll::new(editor.clone(), cx)),
                    editor.entity_id(),
                )
            });
            (entry.0.clone(), entry.1.clone())
        };
        h_flex()
            .size_full()
            .child(div().relative().flex_1().min_w_0().h_full().child(content).when(sticky, |d| d.child(pinned)))
            .when(map, |d| d.child(minimap))
            .into_any_element()
    }

    fn render_terminal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dark = theme.is_dark();
        let active_fill = if dark { white().opacity(0.075) } else { black().opacity(0.055) };
        let tab = self.bottom_tab;
        let (errors, warnings) = self.diagnostic_counts();
        let panel_tab = |id: &'static str, label: &'static str, t: BottomTab| {
            let active = tab == t;
            h_flex()
                .id(id)
                .h(px(24.))
                .px_2()
                .gap_1p5()
                .rounded(px(6.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(active, |d| d.text_color(theme.foreground))
                .when(!active, |d| d.text_color(theme.muted_foreground).hover(|d| d.text_color(theme.foreground)))
                .child(crate::i18n::tr(label))
        };
        v_flex()
            .size_full()
            .border_t_1()
            .border_color(theme.border.opacity(0.7))
            .child(
                h_flex()
                    .h(px(32.))
                    .px_1p5()
                    .gap_1()
                    .child(panel_tab("ptab-term", "Terminal", BottomTab::Terminal).on_click(cx.listener(|this, _, window, cx| {
                        this.bottom_tab = BottomTab::Terminal;
                        if this.terminals.is_empty() {
                            this.new_terminal(None, window, cx);
                        }
                        cx.notify();
                    })))
                    .child(
                        panel_tab("ptab-problems", "Problems", BottomTab::Problems)
                            .when(errors + warnings > 0, |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(if errors > 0 { theme.danger.opacity(0.18) } else { theme.warning.opacity(0.18) })
                                        .text_color(if errors > 0 { theme.danger } else { theme.warning })
                                        .child((errors + warnings).to_string()),
                                )
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bottom_tab = BottomTab::Problems;
                                cx.notify();
                            })),
                    )
                    .child(
                        panel_tab("ptab-todos", "TODOs", BottomTab::Todos)
                            .when(!self.todo_list.items.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(theme.secondary)
                                        .text_color(theme.muted_foreground)
                                        .child(self.todo_list.items.len().to_string()),
                                )
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bottom_tab = BottomTab::Todos;
                                if this.todo_list.items.is_empty() && !this.todo_list.scanning {
                                    this.ext_scan_todos(cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        panel_tab("ptab-debug", "Debug", BottomTab::Debug)
                            .when(self.debug.session.is_some(), |d| {
                                d.child(div().size(px(6.)).rounded_full().bg(if self.dbg_status_label().is_some_and(|(_, p)| p) {
                                    gpui_kit::rgb(0xf5a524).into()
                                } else {
                                    theme.success
                                }))
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.dbg_show_panel(window, cx))),
                    )
                    .child(div().w(px(1.)).h(px(14.)).mx_1().bg(theme.border))
                    .when(tab == BottomTab::Terminal, |d| d.children(self.terminals.iter().enumerate().map(|(ix, t)| {
                        let active = ix == self.active_terminal;
                        let title = t.read(cx).title.clone();
                        let group = SharedString::from(format!("term-tab-{ix}"));
                        h_flex()
                            .id(("term-tab", ix))
                            .group(group.clone())
                            .h(px(24.))
                            .pl_2()
                            .pr_1()
                            .gap_1()
                            .rounded(px(6.))
                            .text_xs()
                            .cursor_pointer()
                            .when(active, |d| d.bg(active_fill).text_color(theme.foreground))
                            .when(!active, |d| {
                                d.text_color(theme.muted_foreground)
                                    .hover(|d| d.text_color(theme.foreground))
                            })
                            .when(self.term_split.is_some_and(|(l, r)| l == t.entity_id() || r == t.entity_id()), |d| {
                                d.child(gpui_kit::component::Icon::new(Lucide::Columns2).size(px(10.)).text_color(theme.muted_foreground))
                            })
                            .child(div().max_w(px(160.)).truncate().child(title))
                            .child(
                                div()
                                    .id(("term-close", ix))
                                    .invisible()
                                    .group_hover(group, |s| s.visible())
                                    .rounded(px(4.))
                                    .child(gpui_kit::component::Icon::new(IconName::Close).size(px(10.)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_terminal(ix, window, cx);
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.active_terminal = ix;
                                let f = this.terminals[ix].focus_handle(cx);
                                f.focus(window, cx);
                                cx.notify();
                            }))
                    }).collect::<Vec<_>>()))
                    .when(tab == BottomTab::Terminal, |d| d.child(
                        Button::new("term-new")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip(crate::util::keys("New Terminal  ⌃⇧`"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.new_terminal(None, window, cx);
                            })),
                    ))
                    .when(tab == BottomTab::Terminal, |d| d.child(
                        Button::new("term-split")
                            .ghost()
                            .xsmall()
                            .icon(Lucide::Columns2)
                            .tooltip(crate::util::keys("Split Terminal  ⌘\\"))
                            .on_click(cx.listener(|this, _, window, cx| this.split_terminal(window, cx))),
                    ))
                    .child(div().flex_1())
                    .child(
                        Button::new("term-hide")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronDown)
                            .tooltip(crate::util::keys("Hide  ⌘J"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.terminal_visible = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(tab == BottomTab::Terminal, |d| d.child(self.render_terminals(cx)))
                    .when(tab == BottomTab::Problems, |d| d.child(self.render_problems(cx)))
                    .when(tab == BottomTab::Todos, |d| d.child(self.render_todos(cx)))
                    .when(tab == BottomTab::Debug, |d| d.child(self.render_debug(cx))),
            )
    }

    /// Copy the active Markdown buffer's text for the preview. Called on
    /// edits and tab switches, never per frame.
    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        self.preview = self
            .active
            .and_then(|ix| self.buffers.get(ix))
            .filter(|b| b.language == "markdown")
            .and_then(|b| b.editor().map(|e| (b.id, e.read(cx).value())));
        cx.notify();
    }

    /// Recompute the inspector's outline for the active file (on tab switch
    /// and after edits settle — never per frame).
    fn refresh_inspector(&mut self, cx: &mut Context<Self>) {
        self.inspector = self.active.and_then(|ix| self.buffers.get(ix)).and_then(|b| {
            b.editor().map(|e| {
                let text = e.read(cx).value();
                (b.id, text.lines().count(), symbols::extract(&text, &b.language))
            })
        });
        cx.notify();
    }

    /// After an edit. In a large file that waits for a pause in the typing,
    /// unless its lines moved: each symbol is known by its line.
    fn refresh_crumbs_after_edit(&mut self, cx: &mut Context<Self>) {
        let Some((id, editor)) = self.active.and_then(|ix| self.buffers.get(ix)).and_then(|b| Some((b.id, b.editor()?))) else { return };
        let text = editor.read(cx).text();
        let (lines, cost) = self.crumb_scan;
        let known = self.crumbs.as_ref().is_some_and(|c| c.0 == id);
        let rest = (cost * 50).clamp(std::time::Duration::from_millis(400), std::time::Duration::from_secs(2));
        let wait = self.ext_until_rest(id, rest).filter(|_| known && text.len() >= SMALL_CRUMBS && text.lines_len() == lines);
        let Some(wait) = wait else { return self.refresh_crumbs(cx) };
        // The next edit drops this, and comes back here.
        self.crumb_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.refresh_crumbs(cx));
        }));
    }

    /// Recompute the breadcrumbs' symbols for the active file (on tab switch
    /// and after edits settle).
    pub(super) fn refresh_crumbs(&mut self, cx: &mut Context<Self>) {
        self.crumb_task = None;
        let active = self.active.and_then(|ix| self.buffers.get(ix));
        let Some((b, editor)) = active.filter(|_| Settings::get(cx).breadcrumbs)
            .and_then(|b| Some((b, b.editor()?))) else {
            self.crumbs = None;
            return;
        };
        let (id, path, lang) = (b.id, b.path.clone(), b.language.clone());
        // A Rope clone shares its backing storage. Flatten it off the UI
        // thread for large files, and cancel the receiver on edits/switches.
        let rope = editor.read(cx).text().clone();
        let small = rope.len() < SMALL_CRUMBS;
        let lines = rope.lines_len();
        let compute = move || {
            let text = rope.to_string();
            let syms = symbols::extract(&text, &lang);
            let ends = symbols::ends(&text, &syms);
            let tests = path.as_deref().map(|p| crate::testing::find(&text, &lang, p)).unwrap_or_default();
            (id, syms, ends, tests)
        };
        if small {
            self.crumbs = Some(compute());
            self.redraw_line_view(id, cx);
            return;
        }
        if self.crumbs.as_ref().is_some_and(|c| c.0 != id) { self.crumbs = None; }
        let scan = cx.background_spawn(async move {
            let started = std::time::Instant::now();
            (compute(), started.elapsed())
        });
        self.crumb_task = Some(cx.spawn(async move |this, cx| {
            let (result, cost) = scan.await;
            let _ = this.update(cx, |this, cx| {
                this.crumb_scan = (lines, cost);
                if this.active.and_then(|ix| this.buffers.get(ix)).is_some_and(|b| b.id == id)
                    && Settings::get(cx).breadcrumbs && this.crumbs.as_ref() != Some(&result)
                {
                    // Keep the full index for later cursor moves.
                    this.crumbs = Some(result);
                    this.redraw_line_view(id, cx);
                }
            });
        }));
    }

    /// Above the editor: the file's folders (each opens Go to File in that
    /// folder), its name and the symbols around the cursor (Go to Symbol).
    pub(super) fn render_crumbs(&self, ix: usize, workspace: &WeakEntity<Self>, cx: &App) -> Option<AnyElement> {
        if !Settings::get(cx).breadcrumbs {
            return None;
        }
        let b = self.buffers.get(ix)?;
        b.editor()?;
        let path = b.path.as_ref()?;
        let theme = cx.theme().clone();
        let root = self.root(cx);
        let inside = root.as_ref().and_then(|r| path.strip_prefix(r).ok());
        // Outside the project: from the home folder, as ~.
        let (rel, home) = match inside {
            Some(rel) => (rel.to_path_buf(), false),
            None => match dirs::home_dir().and_then(|h| path.strip_prefix(&h).ok().map(Path::to_path_buf)) {
                Some(rel) => (rel, true),
                None => (path.clone(), false),
            },
        };
        let mut parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().to_string()).filter(|p| p != "/").collect();
        if home {
            parts.insert(0, "~".into());
        }
        // Long paths keep their last three folders.
        let hidden = parts.len().saturating_sub(4);
        let clickable = inside.is_some();
        let line = self.cursor_line(b.id) + 1;
        let (around, test): (Vec<symbols::Symbol>, Option<String>) = match &self.crumbs {
            Some((id, syms, ends, tests)) if *id == b.id => (
                symbols::path_at(syms, ends, line).into_iter().cloned().collect(),
                crate::testing::at(tests, line).map(|t| t.name.rsplit("::").next().unwrap_or(&t.name).to_string()),
            ),
            _ => (Vec::new(), None),
        };
        type Click = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);
        let on_click = |click: Click| {
            let workspace = workspace.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = workspace.update(cx, |this, cx| click(this, window, cx));
            }
        };
        let sep = || gpui_kit::component::Icon::new(IconName::ChevronRight).size(px(11.)).text_color(theme.muted_foreground.opacity(0.5));
        let crumb = |id: SharedString, label: String, strong: bool| {
            div()
                .id(id)
                .px_1()
                .rounded(px(4.))
                .whitespace_nowrap()
                .cursor_pointer()
                .text_color(if strong { theme.foreground.opacity(0.9) } else { theme.muted_foreground })
                .hover(|d| d.bg(theme.muted.opacity(0.6)).text_color(theme.foreground))
                .child(label)
        };
        let mut row = h_flex().id(("crumbs", ix)).h(px(24.)).px_2().gap_0p5().text_xs().overflow_x_hidden().flex_shrink_0();
        let dirs = parts.len().saturating_sub(1);
        if hidden > 0 {
            row = row.child(div().px_1().text_color(theme.muted_foreground).child("…"));
        }
        for (i, name) in parts.iter().enumerate().skip(hidden) {
            if i > hidden || hidden > 0 {
                row = row.child(sep());
            }
            if i < dirs && !clickable {
                row = row.child(div().px_1().whitespace_nowrap().text_color(theme.muted_foreground).child(name.clone()));
            } else if i < dirs {
                let folder = parts[..=i].join("/");
                let workspace = workspace.clone();
                row = row.child(crumb(SharedString::from(format!("crumb-dir-{i}")), name.clone(), false).on_click(move |_, window, cx| {
                    let _ = workspace.update(cx, |this, cx| this.open_palette(&format!("{folder}/"), window, cx));
                }));
            } else {
                row = row.child(
                    crumb("crumb-file".into(), name.clone(), around.is_empty())
                        .on_click(on_click(|this, window, cx| this.open_palette("@", window, cx))),
                );
            }
        }
        let last = around.len();
        for (i, s) in around.iter().enumerate() {
            let name = s.name.trim_start_matches('#').trim().to_string();
            row = row.child(sep()).child(
                crumb(SharedString::from(format!("crumb-sym-{i}")), name, i + 1 == last)
                    .on_click(on_click(|this, window, cx| this.open_palette("@", window, cx))),
            );
        }
        if let Some(name) = test {
            let key = if cfg!(target_os = "macos") { "⌥⌘T" } else { "Ctrl+Alt+Shift+T" };
            row = row.child(div().flex_1()).child(
                Button::new(("crumb-run-test", ix))
                    .ghost()
                    .xsmall()
                    .icon(Lucide::Play)
                    .label("Run test")
                    .tooltip(format!("Run {name}  {key}"))
                    .on_click(on_click(|this, window, cx| this.run_tests(false, window, cx))),
            );
        }
        Some(row.into_any_element())
    }

    fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(b) = self.active.and_then(|ix| self.buffers.get(ix)) else {
            return div().p_4().text_sm().text_color(theme.muted_foreground).child("Open a file to inspect it.").into_any_element();
        };
        let root = self.root(cx);
        let rel = b
            .path
            .as_ref()
            .map(|p| root.as_ref().and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p).to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".into());
        let size = b
            .path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| crate::util::human_size(m.len() as usize))
            .unwrap_or_default();
        let data = self.inspector.as_ref().filter(|(id, _, _)| *id == b.id);
        let lines = data.map(|(_, l, _)| *l).unwrap_or(0);
        let symbols: Vec<symbols::Symbol> = data.map(|(_, _, s)| s.clone()).unwrap_or_default();
        let git = b.path.as_ref().and_then(|p| {
            let r = root.as_ref()?;
            let rel = p.strip_prefix(r).ok()?.to_string_lossy().to_string();
            self.git.read(cx).status.changes.iter().find(|c| c.path == rel).map(|c| {
                let letter = if c.staged == '?' { 'U' } else if c.worktree != ' ' { c.worktree } else { c.staged };
                match letter {
                    'M' => "Modified",
                    'A' => "Added",
                    'D' => "Deleted",
                    'U' => "Untracked",
                    'R' => "Renamed",
                    _ => "Changed",
                }
            })
        });
        let diags: Vec<lsp_types::Diagnostic> = b.path.as_ref().and_then(|p| self.diagnostics.get(p).cloned()).unwrap_or_default();
        let section = |title: &'static str| {
            div()
                .px_3()
                .pt_4()
                .pb_1p5()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title)
        };
        let fact = |k: &'static str, v: String| {
            h_flex()
                .px_3()
                .h(px(22.))
                .justify_between()
                .text_xs()
                .child(div().text_color(theme.muted_foreground).child(k))
                .child(div().truncate().child(v))
        };
        let lang = icons::language_label(&b.language);
        let indent = if b.tab.hard_tabs { "Tabs".to_string() } else { format!("{} spaces", b.tab.tab_size) };
        v_flex()
            .id("inspector")
            .size_full()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .px_3()
                    .pt_3()
                    .gap_2()
                    .when_some(b.path.clone(), |d, p| d.child(crate::ui::file_badge(&p, 16., cx)))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(b.title())),
            )
            .child(div().px_3().pt_0p5().text_xs().text_color(theme.muted_foreground).truncate().child(rel))
            .child(section("Details"))
            .child(fact("Language", lang))
            .when(lines > 0, |d| d.child(fact("Lines", lines.to_string())))
            .when(!size.is_empty(), |d| d.child(fact("Size", size)))
            .child(fact("Indentation", indent))
            .child(fact("Encoding", "UTF-8".into()))
            .when_some(git, |d, g| d.child(fact("Git", g.to_string())))
            .children(self.render_bookmarks_section(b.id, cx))
            .child(section("Outline"))
            .when(symbols.is_empty(), |d| {
                d.child(div().px_3().text_xs().text_color(theme.muted_foreground).child("No symbols found"))
            })
            .children(symbols.into_iter().take(400).enumerate().map(|(i, sym)| {
                let line = sym.line;
                h_flex()
                    .id(("insp-sym", i))
                    .mx_1p5()
                    .px_1p5()
                    .h(px(24.))
                    .gap_2()
                    .rounded(px(6.))
                    .text_xs()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.list_hover))
                    .child(div().w(px(46.)).flex_shrink_0().text_color(theme.primary.opacity(0.85)).child(sym.kind))
                    .child(div().flex_1().truncate().child(sym.name))
                    .child(div().text_color(theme.muted_foreground).child(line.to_string()))
                    .on_click(cx.listener(move |this, _, window, cx| this.go_to(line, 1, window, cx)))
            }))
            .child(section("Problems"))
            .when(diags.is_empty(), |d| d.child(div().px_3().pb_4().text_xs().text_color(theme.muted_foreground).child("None")))
            .children(diags.into_iter().take(200).enumerate().map(|(i, d)| {
                let (icon, color) = match d.severity {
                    Some(lsp_types::DiagnosticSeverity::ERROR) => (IconName::CircleX, theme.danger),
                    Some(lsp_types::DiagnosticSeverity::WARNING) => (IconName::TriangleAlert, theme.warning),
                    _ => (IconName::Info, theme.info),
                };
                let line = d.range.start.line + 1;
                let col = d.range.start.character + 1;
                h_flex()
                    .id(("insp-diag", i))
                    .mx_1p5()
                    .px_1p5()
                    .py_1()
                    .gap_2()
                    .items_start()
                    .rounded(px(6.))
                    .text_xs()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.list_hover))
                    .child(gpui_kit::component::Icon::new(icon).size(px(12.)).text_color(color))
                    .child(div().flex_1().child(d.message.lines().next().unwrap_or("").to_string()))
                    .child(div().text_color(theme.muted_foreground).child(format!("{line}")))
                    .on_click(cx.listener(move |this, _, window, cx| this.go_to(line, col, window, cx)))
            }))
            .into_any_element()
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let source = self
            .active
            .and_then(|ix| self.buffers.get(ix))
            .filter(|b| b.language == "markdown")
            .and_then(|b| {
                self.preview
                    .as_ref()
                    .filter(|(id, _)| *id == b.id)
                    .map(|(_, text)| (b.title(), text.clone()))
            });
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_sm()
                    .child(gpui_kit::component::Icon::new(Lucide::BookOpen).size(px(14.)).text_color(theme.muted_foreground))
                    .child(div().font_weight(FontWeight::MEDIUM).child(
                        source.as_ref().map(|(t, _)| format!("Preview — {t}")).unwrap_or_else(|| "Markdown Preview".into()),
                    )),
            )
            .child(match source {
                Some((_, text)) => div()
                    .id("md-preview-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .py_5()
                    .child(TextView::markdown("md-preview", text).selectable(true).on_link_click(crate::util::on_link_click))
                    .into_any_element(),
                None => div()
                    .p_4()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Open a Markdown file to see its live preview.")
                    .into_any_element(),
            })
    }

    fn render_problems(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let root = self.root(cx);
        let problems = self.all_problems();
        if problems.is_empty() {
            let servers: Vec<&str> = self
                .lsp
                .iter()
                .filter(|(_, e)| matches!(e, LspEntry::Ready(_)))
                .map(|(n, _)| *n)
                .collect();
            return div()
                .p_3()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(match self.kit_to_offer() {
                    Some(kit) => format!("QStar isn't checking this file: {} isn't set up on {}.", kit.name, crate::util::THIS_COMPUTER),
                    None if servers.is_empty() => "Errors and warnings show here once a file with a language server is open.".to_string(),
                    None => format!("No problems detected ({})", servers.join(", ")),
                })
                .children(self.kit_to_offer().map(|kit| {
                    div().mt_2().child(
                        Button::new("problems-kit").small().primary().label(format!("Set Up {}", kit.name))
                            .on_click(cx.listener(move |this, _, window, cx| this.offer_kit(kit, None, window, cx))),
                    )
                }))
                .into_any_element();
        }
        div()
            .id("problems")
            .size_full()
            .overflow_y_scroll()
            .py_1()
            .child(Button::new("edit-problems").small().ghost().label("Edit in one tab")
                .on_click(cx.listener(|this, _, window, cx| this.edit_problems(window, cx))))
            .children(problems.iter().map(|(path, diags)| {
                let rel = root
                    .as_ref()
                    .and_then(|r| path.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                v_flex()
                    .child(
                        h_flex()
                            .h(px(24.))
                            .px_3()
                            .gap_1p5()
                            .text_sm()
                            .child(crate::ui::file_badge(path, 14., cx))
                            .child(rel)
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_full()
                                    .bg(theme.secondary)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(diags.len().to_string()),
                            ),
                    )
                    .children(diags.iter().enumerate().map(|(i, d)| {
                        let (icon, color) = match d.severity {
                            Some(lsp_types::DiagnosticSeverity::ERROR) => (IconName::CircleX, theme.danger),
                            Some(lsp_types::DiagnosticSeverity::WARNING) => (IconName::TriangleAlert, theme.warning),
                            _ => (IconName::Info, theme.info),
                        };
                        let path = path.clone();
                        let line = d.range.start.line + 1;
                        let col = d.range.start.character + 1;
                        let msg = d.message.lines().next().unwrap_or("").to_string();
                        h_flex()
                            .id(SharedString::from(format!("diag-{}-{i}", path.display())))
                            .h(px(24.))
                            .pl(px(30.))
                            .pr_3()
                            .gap_2()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.list_hover))
                            .child(gpui_kit::component::Icon::new(icon).size(px(13.)).text_color(color))
                            .child(div().flex_1().truncate().child(msg))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{}{}:{}",
                                        d.source.as_ref().map(|s| format!("{s}  ")).unwrap_or_default(),
                                        line,
                                        col
                                    )),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_path(path.clone(), window, cx);
                                this.go_to(line, col, window, cx);
                            }))
                    }))
            }))
            .into_any_element()
    }

    fn render_tool_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (_, chrome_line) = chrome(&theme);
        let content: Option<AnyElement> = match self.tool {
            Some(Tool::Browser) => self.browser.clone().map(|b| b.into_any_element()),
            Some(Tool::Http) => self.http.clone().map(|b| b.into_any_element()),
            Some(Tool::Ai) => self.ai.clone().map(|b| b.into_any_element()),
            Some(Tool::Preview) => Some(self.render_preview(cx).into_any_element()),
            Some(Tool::Inspector) => Some(self.render_inspector(cx).into_any_element()),
            None => None,
        };
        div()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .border_l_1()
            .border_t_1()
            .border_color(chrome_line)
            .children(content)
    }

    /// The status line at the foot of the editor card.
    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let settings = Settings::get(cx).clone();
        let mut right: Vec<AnyElement> = Vec::new();
        // Each item is a button to a screen reader, named by what it says.
        let item = |id: &'static str, label: String| {
            h_flex()
                .id(id)
                .role(gpui_kit::Role::Button)
                .aria_label(label)
                .gap_1()
                .px_1p5()
                .h(px(20.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|d| d.bg(theme.list_hover).text_color(theme.foreground))
        };
        if let Some((label, paused)) = self.dbg_status_label() {
            right.push(
                item("sb-debug", format!("Debugger: {label}"))
                    .text_color(if paused { gpui_kit::rgb(0xf5a524).into() } else { theme.foreground })
                    .child(gpui_kit::component::Icon::new(Lucide::Bug).size(px(12.)))
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| this.dbg_show_panel(window, cx)))
                    .into_any_element(),
            );
        }
        if let Some((label, offer)) = self.kit_status() {
            right.push(
                item("sb-kit", label.clone())
                    .child(gpui_kit::component::Icon::new(Lucide::Download).size(px(11.)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| match offer {
                        Some(kit) => this.offer_kit(kit, None, window, cx),
                        None => this.show_languages(window, cx),
                    }))
                    .into_any_element(),
            );
        }
        for (id, label, icon, action) in self.remote_status().into_iter().chain(self.collab_status()) {
            right.push(
                item(id, if label.is_empty() { "Connection".to_string() } else { label.to_string() })
                    .text_color(theme.primary)
                    .child(gpui_kit::component::Icon::new(icon).size(px(12.)))
                    .when(!label.is_empty(), |d| d.child(label))
                    .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
                    .into_any_element(),
            );
        }
        if let Some(busy) = &self.gh.busy {
            right.push(item("sb-github", busy.to_string()).role(gpui_kit::Role::Status).text_color(theme.muted_foreground).child(busy.clone()).into_any_element());
        }
        if let Some(mode) = self.vim_status(cx) {
            right.push(item("sb-vim", format!("Vim {mode}")).role(gpui_kit::Role::Status).text_color(theme.primary).font_weight(FontWeight::SEMIBOLD).child(mode).into_any_element());
        }
        if let Some(ix) = self.active {
            let b = &self.buffers[ix];
            if b.editor().is_some() {
                right.push(self.cursor_status.clone().into_any_element());
                let tab = b.tab;
                right.push(
                    item("sb-indent", if tab.hard_tabs { "Indent with tabs. Change".to_string() } else { format!("Indent with {} spaces. Change", tab.tab_size) })
                        .child(if tab.hard_tabs { "Tabs".to_string() } else { format!("Spaces {}", tab.tab_size) })
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(editor_glue::ChangeIndentation), cx))
                        .into_any_element(),
                );
                right.push(
                    item("sb-wrap", if settings.soft_wrap { "Word wrap on".to_string() } else { "Word wrap off".to_string() })
                        .when(settings.soft_wrap, |d| d.text_color(theme.primary))
                        .child(gpui_kit::component::Icon::new(Lucide::TextWrap).size(px(12.)))
                        .child("Wrap")
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(crate::util::keys("Word Wrap  ⌥Z")).build(window, cx)
                        })
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSoftWrap), cx))
                        .into_any_element(),
                );
                if b.path.is_some() || b.dirty {
                    let enc = b.format.encoding.label();
                    right.push(
                        item("sb-enc", format!("Encoding {enc}. Change"))
                            .child(enc)
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(files_glue::ChangeEncoding), cx))
                            .into_any_element(),
                    );
                    let eol = b.format.eol.label();
                    right.push(
                        item("sb-eol", format!("Line endings {eol}. Change"))
                            .child(eol)
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(files_glue::ChangeEol), cx))
                            .into_any_element(),
                    );
                }
                right.push(
                    item("sb-lang", format!("Language: {}. Change", icons::language_label(&b.language)))
                        .child(icons::language_label(&b.language))
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(files_glue::ChangeLanguageMode), cx))
                        .into_any_element(),
                );
                if let Some((spec, _)) = lsp::cached(&b.language).flatten().filter(|_| b.path.is_some()) {
                    let state = match self.lsp.get(spec.name) {
                        Some(LspEntry::Ready(_)) if b.doc.is_some() => Some((spec.name.to_string(), theme.muted_foreground)),
                        Some(LspEntry::Starting(_)) => Some((format!("{} starting…", spec.name), theme.muted_foreground)),
                        Some(LspEntry::Failed) => Some((format!("{} failed", spec.name), theme.danger)),
                        _ => None,
                    };
                    if let Some((label, color)) = state {
                        right.push(
                            item("sb-lsp", format!("Language server {label}. Restart"))
                                .text_color(color)
                                .child(gpui_kit::component::Icon::new(Lucide::Braces).size(px(11.)))
                                .child(label)
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Language server · click to restart").build(window, cx)
                                })
                                .on_click(|_, window, cx| window.dispatch_action(Box::new(RestartLanguageServers), cx))
                                .into_any_element(),
                        );
                    }
                }
            }
            if let Some(name) = b.path.as_ref().and_then(|p| formatter::formatter_name(p)) {
                let fmt_error: SharedString = self
                    .format_error
                    .clone()
                    .map(|e| format!("Formatting failed: {}", e.lines().next().unwrap_or("")))
                    .unwrap_or_else(|| crate::util::keys("Format Document  ⇧⌥F").into())
                    .into();
                right.push(
                    item("sb-fmt", format!("Formatter {name}. {fmt_error}"))
                        .when(self.format_error.is_some(), |d| d.text_color(theme.danger))
                        .when(self.format_error.is_some(), |d| {
                            d.child(gpui_kit::component::Icon::new(IconName::TriangleAlert).size(px(11.)))
                        })
                        .when(settings.format_on_save && self.format_error.is_none(), |d| {
                            d.child(gpui_kit::component::Icon::new(IconName::Check).size(px(11.)))
                        })
                        .child(name)
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(fmt_error.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(ix) = this.active {
                                this.save_buffer(ix, true, window, cx);
                            }
                        }))
                        .into_any_element(),
                );
            }
        }

        let can_go_live = self.root(cx).is_some()
            || self.active_path().is_some_and(|p| {
                p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "html" | "htm"))
            });
        if let Some(live) = &self.live {
            let tip: SharedString = format!("Serving {} at {} · click to stop", live.root.display(), live.url()).into();
            right.push(
                item("sb-live", format!("Live server on port {}. Stop", live.port))
                    .text_color(theme.success)
                    .child(div().size(px(6.)).rounded_full().bg(theme.success))
                    .child(format!("Port {}", live.port))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_live(window, cx)))
                    .into_any_element(),
            );
        } else if can_go_live {
            right.push(
                item("sb-go-live", "Go Live".to_string())
                    .child(gpui_kit::component::Icon::new(Lucide::RadioTower).size(px(12.)))
                    .child("Go Live")
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(crate::util::keys("Start Live Server  ⌥L")).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_live(window, cx)))
                    .into_any_element(),
            );
        }
        match crate::update::state(cx) {
            crate::update::State::Available(r) => {
                let tip: SharedString = format!("QStar {} is out (you have {}) · click to update", r.version, crate::update::CURRENT).into();
                right.push(
                    item("sb-update", format!("Update to QStar {}", r.version))
                        .text_color(theme.primary)
                        .child(gpui_kit::component::Icon::new(Lucide::ArrowDownToLine).size(px(12.)))
                        .child("Update available")
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(|_, _, cx| cx.defer(crate::update::install))
                        .into_any_element(),
                );
            }
            crate::update::State::Installing(r) => {
                right.push(
                    item("sb-update", format!("Updating to {}", r.version)).role(gpui_kit::Role::Status)
                        .child(gpui_kit::component::Icon::new(Lucide::ArrowDownToLine).size(px(12.)))
                        .child(format!("Updating to {}…", r.version))
                        .into_any_element(),
                );
            }
            crate::update::State::Ready(r) => {
                let tip: SharedString = format!("QStar {} is installed · click to restart", r.version).into();
                right.push(
                    item("sb-update", format!("Restart to finish updating to {}", r.version))
                        .text_color(theme.primary)
                        .child(gpui_kit::component::Icon::new(Lucide::RotateCw).size(px(12.)))
                        .child("Restart to update")
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(|_, _, cx| cx.defer(crate::update::restart))
                        .into_any_element(),
                );
            }
            _ => {}
        }
        let empty = right.is_empty() && self.branch.is_none() && self.live.is_none();
        h_flex()
            .h(px(26.))
            .flex_shrink_0()
            .px_2()
            .justify_between()
            .text_xs()
            .text_color(theme.muted_foreground)
            .when(empty, |d| d.hidden())
            .child(
                h_flex()
                    .gap_0p5()
                    .when_some(self.branch.clone(), |d, branch| {
                        let changes = self.git_changes;
                        d.child(
                            item("sb-branch", if changes > 0 { format!("Branch {branch}, {changes} changes. Switch branch") } else { format!("Branch {branch}. Switch branch") })
                                .child(gpui_kit::component::Icon::new(Lucide::GitBranch).size(px(12.)))
                                .child(branch)
                                .when(changes > 0, |d| d.child(format!("· {changes}")))
                                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Switch branch").build(window, cx))
                                .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::git::SwitchBranch), cx)),
                        )
                    })
                    .map(|d| {
                        let (errors, warnings) = self.diagnostic_counts();
                        d.child(
                            item("sb-problems", format!("{errors} errors, {warnings} warnings. Show problems"))
                                .child(gpui_kit::component::Icon::new(IconName::CircleX).size(px(12.)))
                                .child(errors.to_string())
                                .child(gpui_kit::component::Icon::new(IconName::TriangleAlert).size(px(12.)))
                                .child(warnings.to_string())
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(crate::util::keys("Problems  ⇧⌘M")).build(window, cx)
                                })
                                .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowProblems), cx)),
                        )
                    })
            )
            .child(h_flex().gap_0p5().children(right))
    }
}

/// Glass chrome colors: translucent fill and hairline for floating panels.
fn chrome(theme: &Theme) -> (Hsla, Hsla) {
    if theme.is_dark() {
        (white().opacity(0.045), white().opacity(0.085))
    } else {
        (white().opacity(0.55), black().opacity(0.08))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::trace_startup("workspace drawing");
        self.builds += 1;
        self.nav_track_stored();
        self.prune_editor_panes();
        self.note_line_views();
        if self.active.is_none() {
            self.notebooks.stop_listening();
            self.cursor_idle = None;
        }
        self.ext_sync_todos(cx);
        let show_bottom = self.terminal_visible && (self.bottom_tab != BottomTab::Terminal || self.terminal_starting || !self.terminals.is_empty());
        let frame_started = std::time::Instant::now();
        self.sync_doc_views(cx);
        let theme = cx.theme().clone();
        let (_, chrome_line) = chrome(&theme);
        let glass = Settings::get(cx).glass_on();
        let tint = if glass { theme.sidebar } else { Hsla { a: 1.0, ..theme.sidebar } };
        let tool_open = self.tool.is_some();
        let sidebar = self.sidebar_visible;

        // One continuous solid surface for tabs + editor, terminal and the
        // status line; only its leading corner is rounded against the glass.
        // What it holds is cut off along straight edges: GPUI puts a frame
        // together twice when something in it is cut off along a round corner.
        // Whatever fills that corner has to be rounded itself, as the tabs are.
        let inside = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(
                div().flex_1().min_h_0().child(
                    v_resizable("center")
                        .child(
                            resizable_panel()
                                .size_range(px(120.)..Pixels::MAX)
                                .child(self.render_editor_area(cx)),
                        )
                        .child(
                            resizable_panel()
                                .size(px(260.))
                                .size_range(px(80.)..px(1200.))
                                .visible(show_bottom)
                                .when(show_bottom, |panel| panel.child(self.render_terminal_panel(cx))),
                        ),
                ),
            )
            .child(self.render_status_bar(cx));
        let card = v_flex()
            .size_full()
            .bg(theme.background)
            .when(sidebar, |d| d.rounded_tl(CARD_RADIUS).border_l_1().border_t_1().border_color(chrome_line))
            .when(!sidebar, |d| d.border_t_1().border_color(chrome_line))
            .child(inside);

        let body = h_resizable("body")
            .child(
                resizable_panel()
                    .size(px(260.))
                    .size_range(px(180.)..px(560.))
                    .visible(sidebar)
                    .when(sidebar, |panel| panel.child(self.render_sidebar(cx))),
            )
            .child(
                resizable_panel().size_range(px(240.)..Pixels::MAX).child(card),
            )
            .child(
                resizable_panel()
                    .size(px(480.))
                    .size_range(px(300.)..px(1600.))
                    .visible(tool_open)
                    .when(tool_open, |panel| panel.child(self.render_tool_panel(cx))),
            );

        let palette = self.palette.clone().map(|p| {
            deferred(
                div()
                    .absolute()
                    .top(px(56.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(p),
            )
            .with_priority(10)
        });
        // Report after building this view, on the next frame callback.
        // This includes the draw boundary, not physical display scan-out.
        if let Some((event, start)) = self.demand_frame.take() {
            window.on_next_frame(move |_, _| crate::demand_elapsed(event, start));
        }
        let built = frame_started.elapsed();
        if built.as_micros() > 4000 {
            log::warn!("slow frame build: {:.1}ms", built.as_secs_f64() * 1000.0);
        } else {
            log::debug!("frame build: {:.2}ms", built.as_secs_f64() * 1000.0);
        }
        window.set_background_appearance(if glass {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        });

        let root = v_flex().id("workspace");
        let root = self.peek_actions(root, cx);
        let root = self.tab_actions(root, cx);
        let root = self.code_actions(root, cx);
        let root = self.git_actions(root, cx);
        let root = self.snippets_actions(root, cx);
        let root = self.nav_actions(root, cx);
        let root = self.vim_actions(root, cx);
        let root = self.minimap_actions(root, cx);
        let root = self.files_actions(root, cx);
        let root = self.editor_extra_actions(root, cx);
        let root = self.compare_actions(root, cx);
        let root = self.replace_actions(root, cx);
        let root = self.outline_actions(root, cx);
        let root = self.notebook_actions(root, cx);
        let root = self.github_actions(root, cx);
        let root = self.folders_actions(root, cx);
        let root = root
            .on_action(cx.listener(|this, _: &RunTestAtCursor, window, cx| this.run_tests(false, window, cx)))
            .on_action(cx.listener(|this, _: &RunTestsInFile, window, cx| this.run_tests(true, window, cx)));
        let root = self.split_actions(root, cx);
        let root = self.debug_actions(root, cx);
        let root = self.plugins_actions(root, cx);
        let root = self.remote_actions(root, cx);
        let root = self.collab_actions(root, cx);
        let root = self.unreal_actions(root, cx);
        self.ext_actions(root, cx)
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .bg(tint)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| this.open_folder_dialog(window, cx)))
            .on_action(cx.listener(|this, _: &ReviewDevelopmentTools, window, cx| this.review_tools(false, window, cx)))
            .on_action(cx.listener(|this, _: &SetUpLanguages, window, cx| this.show_languages(window, cx)))
            .on_action(cx.listener(|_, _: &InstallShellCommand, window, cx| {
                // The admin prompt (if needed) blocks; run it off the UI thread.
                let task = cx.background_spawn(async move { crate::cli::install() });
                cx.spawn_in(window, async move |_, cx| {
                    let result = task.await;
                    let _ = cx.update(|window, cx| {
                        let note = match result {
                            Ok(path) => Notification::success(format!(
                                "Installed {}. In a new terminal: qstar . opens the current folder, qstar -n opens a new window, qstar --help shows more.",
                                path.display()
                            ))
                            .title("Shell command"),
                            Err(err) => Notification::warning(err).title("Couldn't install the qstar command"),
                        };
                        window.push_notification(note, cx);
                    });
                })
                .detach();
            }))
            .on_action(cx.listener(|_, _: &UninstallShellCommand, window, cx| {
                let task = cx.background_spawn(async move { crate::cli::uninstall() });
                cx.spawn_in(window, async move |_, cx| {
                    let result = task.await;
                    let _ = cx.update(|window, cx| {
                        let note = match result {
                            Ok(()) => Notification::success("Removed the qstar command.").title("Shell command"),
                            Err(err) => Notification::warning(err).title("Couldn't remove the qstar command"),
                        };
                        window.push_notification(note, cx);
                    });
                })
                .detach();
            }))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| this.open_file_dialog(window, cx)))
            .on_action(cx.listener(|this, _: &CloseFolder, window, cx| {
                this.set_root(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewFile, window, cx| this.new_file(window, cx)))
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                if let Some(ix) = this.active {
                    this.save_buffer(ix, false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SaveAll, window, cx| {
                let dirty: Vec<usize> = this
                    .buffers
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.dirty && (b.path.is_some() || b.results.is_some()))
                    .map(|(i, _)| i)
                    .collect();
                for ix in dirty {
                    this.save_buffer(ix, false, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(ix) = this.active {
                    this.close_tab(ix, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &QuickOpen, window, cx| {
                if this.palette.is_some() {
                    this.close_palette(window, cx)
                } else {
                    this.open_palette("", window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| {
                if this.palette.is_some() {
                    this.close_palette(window, cx)
                } else {
                    this.open_palette(">", window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &GoToLine, window, cx| this.open_palette(":", window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_visible = !this.sidebar_visible;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowExplorer, _, cx| {
                this.sidebar_visible = true;
                this.sidebar_mode = SidebarMode::Files;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EditSearchResults, window, cx| this.edit_search_results(window, cx)))
            .on_action(cx.listener(|this, _: &EditProblems, window, cx| this.edit_problems(window, cx)))
            .on_action(cx.listener(|this, _: &JumpToResultSource, window, cx| {
                if !this.jump_to_result(window, cx) { cx.propagate(); }
            }))
            .on_action(cx.listener(|this, _: &FindInFiles, window, cx| {
                this.sidebar_visible = true;
                this.sidebar_mode = SidebarMode::Search;
                { let q = this.search.read(cx).input(); q.update(cx, |s, cx| s.focus(window, cx)); }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminal, window, cx| this.toggle_terminal(window, cx)))
            // From the palette, or with the editor focused: find in the
            // terminal that's showing (a focused terminal handles it itself).
            .on_action(cx.listener(|this, _: &crate::terminal::FindInTerminal, window, cx| {
                if this.terminals.is_empty() {
                    this.new_terminal(None, window, cx);
                }
                this.terminal_visible = true;
                this.bottom_tab = BottomTab::Terminal;
                let term = this.terminals[this.active_terminal].clone();
                term.update(cx, |t, cx| t.open_find(window, cx));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SplitTerminal, window, cx| this.split_terminal(window, cx)))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| {
                this.new_terminal(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleBrowser, window, cx| this.show_tool(Tool::Browser, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleHttp, window, cx| this.show_tool(Tool::Http, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleAi, window, cx| {
                if Settings::get(cx).ai.enabled {
                    this.show_tool(Tool::Ai, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &SetupAi, window, cx| {
                if !Settings::get(cx).ai.enabled {
                    Settings::update(cx, |s| s.ai.enabled = true);
                }
                if this.tool != Some(Tool::Ai) {
                    this.show_tool(Tool::Ai, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RunFile, window, cx| this.run_file(window, cx)))
            .on_action(cx.listener(|this, _: &FormatDocument, window, cx| {
                if let Some(ix) = this.active {
                    let can = this.buffers[ix].path.as_ref().is_some_and(|p| formatter::can_format(p));
                    if can {
                        this.save_buffer(ix, true, window, cx);
                    } else if let Some(kit) = crate::kits::for_language(&this.buffers[ix].language).filter(|k| k.formats() && !k.installed()) {
                        this.offer_kit(kit, None, window, cx);
                    } else {
                        let hint = this.buffers[ix]
                            .path
                            .as_deref()
                            .and_then(formatter::missing_hint)
                            .unwrap_or("There's no formatter for this file type.");
                        window.push_notification(
                            Notification::info(hint).title("No formatter installed").id::<FormatterNotice>(),
                            cx,
                        );
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleLiveServer, window, cx| this.toggle_live(window, cx)))
            .on_action(cx.listener(|this, _: &LiveOpenExternal, window, cx| this.live_open_external(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettingsJson, window, cx| {
                let path = Settings::path();
                if !path.exists() {
                    Settings::get(cx).save();
                }
                this.open_path(path, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(true, window, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| this.cycle_tab(false, window, cx)))
            .on_action(cx.listener(|_, _: &ToggleTheme, _, cx| {
                let dark = cx.theme().is_dark();
                Settings::update(cx, |s| s.theme = if dark { "Lunar".into() } else { "Orion".into() });
            }))
            .on_action(cx.listener(|_, _: &ToggleSoftWrap, _, cx| {
                Settings::update(cx, |s| s.soft_wrap = !s.soft_wrap);
            }))
            .on_action(cx.listener(|_, _: &ToggleRainbowIndent, _, cx| {
                Settings::update(cx, |s| s.rainbow_indent = !s.rainbow_indent);
            }))
            .on_action(cx.listener(|_, _: &ToggleMinimalSyntax, _, cx| {
                Settings::update(cx, |s| s.syntax_colors = if s.minimal_syntax() { "full" } else { "minimal" }.to_string());
            }))
                        .on_action(cx.listener(|this, _: &ToggleComment, window, cx| {
                this.edit_active(window, cx, |e, lang, window, cx| editing::toggle_comment(e, lang, window, cx))
            }))
            .on_action(cx.listener(|this, _: &MoveLineUp, window, cx| {
                this.edit_active(window, cx, |e, _, window, cx| editing::move_lines(e, true, window, cx))
            }))
            .on_action(cx.listener(|this, _: &MoveLineDown, window, cx| {
                this.edit_active(window, cx, |e, _, window, cx| editing::move_lines(e, false, window, cx))
            }))
            .on_action(cx.listener(|this, _: &DuplicateLineUp, window, cx| {
                this.edit_active(window, cx, |e, _, window, cx| editing::duplicate_lines(e, false, window, cx))
            }))
            .on_action(cx.listener(|this, _: &DuplicateLineDown, window, cx| {
                this.edit_active(window, cx, |e, _, window, cx| editing::duplicate_lines(e, true, window, cx))
            }))
            .on_action(cx.listener(|this, _: &DeleteLine, window, cx| {
                this.edit_active(window, cx, |e, _, window, cx| editing::delete_lines(e, window, cx))
            }))
            .on_action(cx.listener(|this, _: &SelectNextOccurrence, window, cx| {
                this.edit_active(window, cx, |e, _, _, cx| editing::select_next_occurrence(e, cx))
            }))
            .on_action(cx.listener(|this, _: &ReopenClosedTab, window, cx| {
                if let Some(p) = this.closed.pop() {
                    this.open_path(p, window, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &ZoomIn, _, cx| {
                Settings::update(cx, |s| {
                    s.font_size = (s.font_size + 1.).min(32.);
                    s.terminal_font_size = (s.terminal_font_size + 1.).min(28.);
                })
            }))
            .on_action(cx.listener(|_, _: &ZoomOut, _, cx| {
                Settings::update(cx, |s| {
                    s.font_size = (s.font_size - 1.).max(9.);
                    s.terminal_font_size = (s.terminal_font_size - 1.).max(9.);
                })
            }))
            .on_action(cx.listener(|_, _: &ZoomReset, _, cx| {
                Settings::update(cx, |s| {
                    s.font_size = crate::settings::DEFAULT_FONT_SIZE;
                    s.terminal_font_size = crate::settings::DEFAULT_FONT_SIZE;
                })
            }))
            .on_action(cx.listener(|this, _: &ToggleMarkdownPreview, window, cx| this.show_tool(Tool::Preview, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleInspector, window, cx| this.show_tool(Tool::Inspector, window, cx)))
            .on_action(cx.listener(|this, _: &RunTask, window, cx| this.open_palette("!task", window, cx)))
            .on_action(cx.listener(|this, _: &GoToSymbol, window, cx| this.open_palette("@", window, cx)))
            .on_action(cx.listener(|this, _: &ShowShortcuts, window, cx| this.show_shortcuts(window, cx)))
            .on_action(cx.listener(|_, _: &ShowWelcomeTour, window, cx| {
                crate::tour::Tour::open(cx.entity().downgrade(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleZenMode, _, cx| this.toggle_zen(cx)))
            .on_action(cx.listener(|this, _: &ShowSourceControl, _, cx| {
                this.sidebar_visible = true;
                this.sidebar_mode = SidebarMode::Git;
                this.git.update(cx, |g, cx| g.refresh(cx));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowProblems, _, cx| {
                this.terminal_visible = true;
                this.bottom_tab = BottomTab::Problems;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &RestartLanguageServers, window, cx| {
                crate::lsp::forget_servers();
                this.lsp.clear();
                this.diagnostics.clear();
                for b in this.buffers.iter_mut() {
                    b.doc = None;
                }
                let ids: Vec<u64> = this.buffers.iter().map(|b| b.id).collect();
                for id in ids {
                    this.attach_lsp(id, window, cx);
                }
                window.push_notification("Language servers restarted", cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                for p in paths.paths() {
                    this.open_path(p.clone(), window, cx);
                }
            }))
            .child(self.render_title_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(self.render_peek(cx))
            .children(palette)
    }
}

#[allow(dead_code)]
fn _assert_theme_api(cx: &mut App) {
    let _ = ThemeRegistry::global(cx);
    Theme::change(ThemeMode::Dark, None, cx);
}

#[cfg(test)]
mod tests {
    use super::detect_indent;

    #[test]
    fn detects_indentation() {
        assert!(detect_indent("fn a() {\n\tx();\n\ty();\n}", 4).hard_tabs);
        assert_eq!(detect_indent("a:\n  b: 1\n  c:\n    d: 2\n", 4).tab_size, 2);
        assert_eq!(detect_indent("def f():\n    return 1\n", 2).tab_size, 4);
        assert_eq!(detect_indent("", 4).tab_size, 4);
    }
}
