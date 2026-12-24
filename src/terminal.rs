//! Integrated terminal: alacritty's emulator core, rendered natively with GPUI.

use std::{borrow::Cow, collections::HashMap, path::PathBuf, sync::Arc};

use alacritty_terminal::{
    event::{Event as TermEvent, EventListener, Notify, OnResize, WindowSize},
    event_loop::{EventLoop, Notifier},
    grid::{Dimensions, Scroll},
    index::{Column, Direction, Line, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{Config, Term, TermMode, cell::Flags, search::{Match, RegexIter, RegexSearch}},
    tty,
    vte::ansi::{Color, NamedColor, Processor, Rgb},
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::i18n::tr;
use crate::term_links::{self, Link};

actions!(terminal, [FindInTerminal, FindNextInTerminal, FindPreviousInTerminal, CloseTerminalFind]);

/// Find in the terminal: ⌘F on macOS. Elsewhere Ctrl+F belongs to the shell
/// (it moves the cursor right), so it's Ctrl+Shift+F, as in GNOME Terminal
/// and Windows Terminal.
pub fn key_bindings() -> Vec<KeyBinding> {
    let find = if crate::util::MAC { "cmd-f" } else { "ctrl-shift-f" };
    vec![
        KeyBinding::new(find, FindInTerminal, Some("Terminal")),
        KeyBinding::new("escape", CloseTerminalFind, Some("TerminalFind")),
        KeyBinding::new(if crate::util::MAC { "cmd-g" } else { "f3" }, FindNextInTerminal, Some("TerminalFind")),
        KeyBinding::new(if crate::util::MAC { "cmd-shift-g" } else { "shift-f3" }, FindPreviousInTerminal, Some("TerminalFind")),
    ]
}

/// The keystroke that opens find, as `on_key_down` sees it.
fn is_find_key(ks: &Keystroke) -> bool {
    let m = ks.modifiers;
    ks.key == "f" && !m.alt && if crate::util::MAC { m.platform && !m.shift && !m.control } else { m.control && m.shift }
}

/// Most matches found and highlighted at once.
const MAX_MATCHES: usize = 5000;

struct TermFind {
    input: Entity<InputState>,
    /// The text the matches are for.
    query: String,
    matches: Vec<Match>,
    current: Option<usize>,
    /// New output arrived since the matches were found.
    stale: bool,
    found_at: std::time::Instant,
    _sub: Subscription,
}

/// The link under the mouse while ⌘ (Ctrl) is held.
#[derive(Clone)]
struct HoverLink {
    start: GridPoint,
    end: GridPoint,
    link: Link,
}

#[derive(Clone)]
pub struct Listener(smol::channel::Sender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.try_send(event);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct GridSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub enum TerminalEvent {
    TitleChanged,
    Exited,
    OpenUrl(String),
    OpenFile { path: PathBuf, line: Option<u32>, col: Option<u32> },
}

pub struct TerminalView {
    first_wakeup: Option<std::time::Instant>,
    term: Arc<FairMutex<Term<Listener>>>,
    /// None when no shell would start: the terminal then only says why.
    notifier: Option<Notifier>,
    focus_handle: FocusHandle,
    pub title: SharedString,
    pub exited: bool,
    size: GridSize,
    cell: Size<Pixels>,
    origin: Point<Pixels>,
    selecting: bool,
    cwd: PathBuf,
    #[cfg(unix)]
    pid: Option<u32>,
    /// The shell's working directory, and when it was last asked.
    shell_cwd: Option<(std::time::Instant, PathBuf)>,
    find: Option<TermFind>,
    hover: Option<HoverLink>,
    _events: Task<()>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

/// Carries the PATH past the shell's start-up files.
#[cfg(unix)]
pub(crate) const KIT_PATH: &str = "QSTAR_TOOLS_PATH";

/// How to start `shell` so that it finds the languages QStar set up, with
/// all your start-up files read as always: PATH is put right after them.
/// None when there are none, or for a shell this isn't known to work with.
#[cfg(unix)]
pub(crate) fn with_kits(shell: &str) -> Option<(Vec<String>, String)> {
    if crate::kits::folders().is_empty() {
        return None;
    }
    let quoted = crate::runner::shell_quote(shell);
    let through_login = |script: String| vec!["-l".to_string(), "-c".to_string(), script];
    let args = match std::path::Path::new(shell).file_name()?.to_str()? {
        // A login shell that becomes the interactive one, which reads .zshrc.
        "zsh" => through_login(format!("export PATH=\"${KIT_PATH}\"; unset {KIT_PATH}; exec {quoted} -i")),
        "fish" => through_login(format!("set -gx PATH (string split : -- ${KIT_PATH}); set -e {KIT_PATH}; exec {quoted} -i")),
        // Bash reads .bash_profile only as a login shell and .bashrc only as
        // another one: this file stands for the login's.
        "bash" => {
            let file = crate::kits::root().join("bashrc");
            let text = format!(
                "[ -r /etc/profile ] && . /etc/profile\nfor f in ~/.bash_profile ~/.bash_login ~/.profile; do\n  if [ -r \"$f\" ]; then . \"$f\"; break; fi\ndone\nunset f\nexport PATH=\"${KIT_PATH}\"\nunset {KIT_PATH}\n"
            );
            if std::fs::read_to_string(&file).is_ok_and(|t| t == text) || std::fs::write(&file, text).is_ok() {
                vec!["--rcfile".to_string(), file.to_string_lossy().to_string(), "-i".to_string()]
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some((args, crate::util::login_path()))
}

/// Windows' own program `name` in System32, by its full path: PATH may lack
/// the folder, or have another program of that name.
#[cfg(windows)]
fn system_program(name: &str) -> String {
    let path = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32").join(name)).filter(|p| p.is_file());
    path.map_or_else(|| name.rsplit('\\').next().unwrap_or(name).to_string(), |p| p.to_string_lossy().to_string())
}

/// The plain shell for when the usual one doesn't start.
fn backup_shell() -> tty::Shell {
    #[cfg(windows)]
    return tty::Shell::new(system_program("cmd.exe"), Vec::new());
    #[cfg(unix)]
    tty::Shell::new("/bin/sh".to_string(), Vec::new())
}

fn backup_shell_name() -> String {
    if cfg!(windows) { "cmd.exe".into() } else { "sh".into() }
}

/// Start `shell`, else `backup`, in `options`' folder, else in the home
/// folder. The shell that started, or what was wrong with the first.
fn start_shell(options: &tty::Options, size: WindowSize, shell: (String, Vec<String>), backup: Option<tty::Shell>) -> Result<(tty::Pty, bool), String> {
    let first = tty::Shell::new(shell.0.clone(), shell.1);
    let home = dirs::home_dir();
    let mut problem = None;
    for (backed_up, program) in std::iter::once((false, first)).chain(backup.map(|b| (true, b))) {
        for dir in [&options.working_directory, &home] {
            let options = tty::Options { shell: Some(program.clone()), working_directory: dir.clone(), ..options.clone() };
            match tty::new(&options, size, 0) {
                Ok(pty) => {
                    if let Some(problem) = &problem {
                        log::warn!("the usual terminal didn't start ({problem}); another did (backup shell: {backed_up})");
                    }
                    return Ok((pty, backed_up));
                }
                Err(e) => _ = problem.get_or_insert(format!("{}: {e}", shell.0)),
            }
        }
    }
    Err(problem.unwrap_or_default())
}

impl TerminalView {
    pub fn new(cwd: Option<PathBuf>, setup: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first_wakeup = crate::demand_start();
        #[cfg(unix)]
        let setup_path = setup.as_ref().map(|_| crate::util::login_path());
        let (tx, rx) = smol::channel::unbounded();
        let listener = Listener(tx);
        let size = GridSize { cols: 100, rows: 24 };
        let term = Term::new(Config::default(), &size, listener.clone());
        let term = Arc::new(FairMutex::new(term));

        #[cfg(unix)]
        let (shell, shell_args) = (crate::util::user_shell(), vec!["-l".to_string()]);
        // The languages QStar set up are for its own programs only, and a
        // shell's start-up files set PATH anew: put them back after those.
        #[cfg(unix)]
        let (shell_args, kit_path) = match with_kits(&shell) {
            Some((args, path)) if setup.is_none() => (args, Some(path)),
            _ => (shell_args, None),
        };
        // Windows: PowerShell, without its logo banner. Its default policy
        // blocks the npm.ps1 and npx.ps1 that Node installs; this one, for
        // this terminal only, runs scripts that are local or signed.
        #[cfg(windows)]
        let (shell, shell_args) = (system_program("WindowsPowerShell\\v1.0\\powershell.exe"), ["-NoLogo", "-ExecutionPolicy", "RemoteSigned"].map(str::to_string).to_vec());
        // Pass a fixed script directly to the local shell. Never paste a
        // multi-line install into the user's interactive or remote session.
        // An installation is written for this one shell.
        let backup = setup.is_none().then(backup_shell);
        #[cfg(unix)]
        let (shell, shell_args) = if let Some(script) = setup {
            ("/bin/bash".to_string(), vec!["-c".to_string(), script])
        } else { (shell, shell_args) };
        #[cfg(windows)]
        let (shell, shell_args) = if let Some(script) = setup {
            (shell, vec!["-NoProfile".to_string(), "-NoExit".into(), "-Command".into(), script])
        } else { (shell, shell_args) };
        let mut env = HashMap::new();
        #[cfg(unix)]
        if let Some(path) = setup_path { env.insert("PATH".to_string(), path); }
        #[cfg(unix)]
        if let Some(path) = kit_path { env.insert(KIT_PATH.to_string(), path); }
        // What was installed since QStar started works in a new terminal.
        #[cfg(windows)]
        env.insert("PATH".to_string(), crate::util::login_path());
        env.extend(crate::kits::env().into_iter().map(|(name, value)| (name.to_string(), value.to_string_lossy().to_string())));
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "qstar".to_string());
        let start_dir = cwd.filter(|p| p.is_dir()).or_else(dirs::home_dir);
        let options = tty::Options {
            shell: None,
            working_directory: start_dir.clone(),
            drain_on_exit: true,
            env,
            #[cfg(windows)]
            escape_args: true,
        };
        let window_size = WindowSize {
            num_lines: size.rows as u16,
            num_cols: size.cols as u16,
            cell_width: 8,
            cell_height: 16,
        };
        #[cfg(unix)]
        let mut pid = None;
        let started = start_shell(&options, window_size, (shell.clone(), shell_args), backup).and_then(|(pty, backed_up)| {
            let name = if backed_up { backup_shell_name() } else { shell.clone() };
            #[cfg(unix)]
            {
                pid = Some(pty.child().id());
                log::info!("terminal shell {name} started as pid {}", pty.child().id());
            }
            #[cfg(windows)]
            log::info!("terminal shell {name} started");
            let event_loop = EventLoop::new(term.clone(), listener, pty, true, false).map_err(|e| e.to_string())?;
            let notifier = Notifier(event_loop.channel());
            event_loop.spawn();
            Ok((notifier, name))
        });
        let (notifier, shell) = match started {
            Ok((notifier, name)) => (Some(notifier), name),
            Err(problem) => {
                log::error!("no terminal: {problem}");
                let text = format!("QStar couldn't start a terminal.\r\n{problem}\r\n\r\nCheck that this shell is installed, then open a new terminal.\r\n");
                let mut parser: Processor = Processor::new();
                parser.advance(&mut *term.lock(), text.as_bytes());
                (None, shell)
            }
        };

        let events = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let keep = this.update(cx, |this, cx| this.handle_event(event, cx));
                if keep.is_err() {
                    break;
                }
            }
        });

        let name = std::path::Path::new(&shell)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "shell".into());

        Self {
            first_wakeup,
            term,
            notifier,
            focus_handle: cx.focus_handle(),
            title: name.into(),
            exited: false,
            size,
            cell: gpui_kit::size(px(8.), px(16.)),
            origin: Point::default(),
            selecting: false,
            cwd: start_dir.unwrap_or_default(),
            #[cfg(unix)]
            pid,
            shell_cwd: None,
            find: None,
            hover: None,
            _events: events,
        }
    }

    fn handle_event(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        match event {
            TermEvent::Wakeup => {
                if let Some(t) = self.first_wakeup.take() {
                    crate::demand_elapsed("terminal-first-wakeup", t);
                }
                if let Some(find) = self.find.as_mut() {
                    find.stale = true;
                }
                self.hover = None;
                cx.notify()
            }
            TermEvent::CursorBlinkingChange | TermEvent::MouseCursorDirty => cx.notify(),
            TermEvent::Title(title) => {
                self.title = title.into();
                cx.emit(TerminalEvent::TitleChanged);
                cx.notify();
            }
            TermEvent::PtyWrite(text) => self.write(text.into_bytes()),
            TermEvent::ClipboardStore(_, text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text))
            }
            TermEvent::ClipboardLoad(_, format) => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|c| c.text())
                    .unwrap_or_default();
                self.write(format(&text).into_bytes());
            }
            TermEvent::ColorRequest(index, format) => {
                let rgb = to_rgb(default_color(index));
                self.write(format(rgb).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(format) => {
                let ws = self.window_size();
                self.write(format(ws).into_bytes());
            }
            TermEvent::Exit | TermEvent::ChildExit(_) => {
                log::warn!("terminal shell exited: {event:?}");
                self.exited = true;
                cx.emit(TerminalEvent::Exited);
                cx.notify();
            }
            TermEvent::Bell | TermEvent::ResetTitle => {}
        }
    }

    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.size.rows as u16,
            num_cols: self.size.cols as u16,
            cell_width: f32::from(self.cell.width) as u16,
            cell_height: f32::from(self.cell.height) as u16,
        }
    }

    /// Everything on screen and in the scrollback, as text.
    pub fn text(&self) -> String {
        let term = self.term.lock();
        let top = GridPoint::new(term.grid().topmost_line(), Column(0));
        let bottom = GridPoint::new(term.grid().bottommost_line(), term.grid().last_column());
        term.bounds_to_string(top, bottom)
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        if let Some(notifier) = &self.notifier {
            notifier.notify(bytes);
        }
    }

    /// Run a shell command line in this terminal, as if typed.
    pub fn run(&mut self, command: &str, clear: bool) {
        let mut line = String::new();
        if clear {
            line.push_str("clear; ");
        }
        line.push_str(command);
        line.push('\r');
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(line.into_bytes());
    }

    fn resize(&mut self, bounds: Bounds<Pixels>, cell: Size<Pixels>) {
        self.origin = bounds.origin;
        self.cell = cell;
        let cols = ((bounds.size.width / cell.width).floor() as usize).max(2);
        let rows = ((bounds.size.height / cell.height).floor() as usize).max(1);
        let next = GridSize { cols, rows };
        if next != self.size {
            self.size = next;
            self.term.lock().resize(next);
            let ws = self.window_size();
            if let Some(notifier) = &mut self.notifier {
                notifier.on_resize(ws);
            }
        }
    }

    fn grid_point(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let x = (position.x - self.origin.x).max(px(0.));
        let y = (position.y - self.origin.y).max(px(0.));
        let col_f = x / self.cell.width;
        let col = (col_f.floor() as usize).min(self.size.cols.saturating_sub(1));
        let row = (y / self.cell.height).floor() as i32;
        let row = row.min(self.size.rows as i32 - 1);
        let offset = self.term.lock().grid().display_offset() as i32;
        let side = if col_f.fract() > 0.5 { Side::Right } else { Side::Left };
        (GridPoint::new(Line(row - offset), Column(col)), side)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        // The find bar has the keyboard: what's typed there isn't for the
        // shell. And find's own shortcut goes on to its binding.
        if !self.focus_handle.is_focused(window) || is_find_key(ks) {
            cx.propagate();
            return;
        }
        // macOS: ⌘C/⌘V/⌘K/⌘A. Windows and Linux (where Ctrl keys belong to
        // the shell): Ctrl+Shift+C/V, Ctrl+V, and Ctrl+C while text is
        // selected; with nothing selected Ctrl+C interrupts, as in Windows
        // Terminal.
        let command_key = if !crate::util::MAC {
            m.control
                && !m.alt
                && match ks.key.as_str() {
                    "v" => true,
                    "c" => m.shift || self.term.lock().selection.as_ref().is_some_and(|s| !s.is_empty()),
                    _ => false,
                }
        } else {
            m.platform
        };
        if command_key {
            match ks.key.as_str() {
                "c" => {
                    let mut term = self.term.lock();
                    if let Some(text) = term.selection_to_string() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    if !crate::util::MAC {
                        term.selection = None;
                    }
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.paste(&text);
                    }
                }
                "k" => {
                    self.write(b"\x0c".as_slice());
                    let mut term = self.term.lock();
                    term.grid_mut().clear_history();
                }
                "a" => {
                    let mut term = self.term.lock();
                    let top = term.grid().topmost_line();
                    let bottom = term.grid().bottommost_line();
                    let last = term.grid().last_column();
                    let mut sel = Selection::new(
                        SelectionType::Simple,
                        GridPoint::new(top, Column(0)),
                        Side::Left,
                    );
                    sel.update(GridPoint::new(bottom, last), Side::Right);
                    term.selection = Some(sel);
                }
                _ => {
                    cx.propagate();
                    return;
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        let mode = *self.term.lock().mode();
        let app_cursor = mode.contains(TermMode::APP_CURSOR);
        let arrow = |c: char| {
            if m.shift || m.alt || m.control {
                let code = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
                format!("\x1b[1;{code}{c}")
            } else if app_cursor {
                format!("\x1bO{c}")
            } else {
                format!("\x1b[{c}")
            }
        };
        let bytes: Option<Vec<u8>> = match ks.key.as_str() {
            "enter" => Some(if m.alt { b"\x1b\r".to_vec() } else { b"\r".to_vec() }),
            "backspace" => Some(if m.alt {
                b"\x1b\x7f".to_vec()
            } else if m.control {
                b"\x08".to_vec()
            } else {
                b"\x7f".to_vec()
            }),
            "tab" => Some(if m.shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }),
            "escape" => Some(b"\x1b".to_vec()),
            "up" => Some(arrow('A').into_bytes()),
            "down" => Some(arrow('B').into_bytes()),
            "right" => Some(if m.alt && !m.shift {
                b"\x1bf".to_vec()
            } else {
                arrow('C').into_bytes()
            }),
            "left" => Some(if m.alt && !m.shift {
                b"\x1bb".to_vec()
            } else {
                arrow('D').into_bytes()
            }),
            "home" => Some(b"\x1b[H".to_vec()),
            "end" => Some(b"\x1b[F".to_vec()),
            "pageup" if m.shift => {
                self.term.lock().scroll_display(Scroll::PageUp);
                cx.notify();
                None
            }
            "pagedown" if m.shift => {
                self.term.lock().scroll_display(Scroll::PageDown);
                cx.notify();
                None
            }
            "pageup" => Some(b"\x1b[5~".to_vec()),
            "pagedown" => Some(b"\x1b[6~".to_vec()),
            "delete" => Some(b"\x1b[3~".to_vec()),
            "space" if m.control => Some(vec![0]),
            key if m.control && key.chars().count() == 1 => {
                let c = key.chars().next().unwrap().to_ascii_lowercase();
                match c {
                    'a'..='z' => Some(vec![(c as u8) & 0x1f]),
                    '[' => Some(vec![0x1b]),
                    '\\' => Some(vec![0x1c]),
                    ']' => Some(vec![0x1d]),
                    '/' => Some(vec![0x1f]),
                    _ => None,
                }
            }
            _ => {
                if m.alt && !m.shift && ks.key.chars().count() == 1 {
                    // Option acts as Meta, like most terminal setups for developers.
                    Some(format!("\x1b{}", ks.key).into_bytes())
                } else {
                    ks.key_char.clone().map(|s| s.into_bytes()).or_else(|| {
                        (ks.key == "space").then(|| b" ".to_vec())
                    })
                }
            }
        };
        if let Some(bytes) = bytes {
            {
                let mut term = self.term.lock();
                term.selection = None;
                term.scroll_display(Scroll::Bottom);
            }
            self.write(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    // ------------------------------------------------------------- links

    /// The shell's current folder, so `cd src` then `cargo build` still
    /// resolves `main.rs:3`. Asked at most every couple of seconds.
    fn current_dir(&mut self) -> PathBuf {
        if let Some((at, dir)) = &self.shell_cwd
            && at.elapsed() < std::time::Duration::from_secs(2)
        {
            return dir.clone();
        }
        let dir = self.ask_shell_dir().filter(|d| d.is_dir()).unwrap_or_else(|| self.cwd.clone());
        self.shell_cwd = Some((std::time::Instant::now(), dir.clone()));
        dir
    }

    #[cfg(target_os = "linux")]
    fn ask_shell_dir(&self) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{}/cwd", self.pid?)).ok()
    }

    #[cfg(target_os = "macos")]
    fn ask_shell_dir(&self) -> Option<PathBuf> {
        let out = std::process::Command::new("lsof").args(["-a", "-p", &self.pid?.to_string(), "-d", "cwd", "-Fn"]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.strip_prefix('n').map(PathBuf::from))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn ask_shell_dir(&self) -> Option<PathBuf> {
        None
    }

    /// The link at `point`, looking along the whole (wrapped) line.
    fn link_at(&mut self, point: GridPoint) -> Option<HoverLink> {
        let dir = self.current_dir();
        let term = self.term.lock();
        if point.line < term.grid().topmost_line() || point.line > term.grid().bottommost_line() {
            return None;
        }
        let start = term.line_search_left(point);
        let end = term.line_search_right(point);
        let cols = term.grid().columns();
        let mut text = String::new();
        let mut cells: Vec<(usize, GridPoint)> = Vec::new();
        let mut line = start.line;
        while line <= end.line {
            let first = if line == start.line { start.column.0 } else { 0 };
            let last = if line == end.line { end.column.0 } else { cols - 1 };
            for col in first..=last {
                let p = GridPoint::new(line, Column(col));
                let cell = &term.grid()[p];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                cells.push((text.len(), p));
                text.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
            line += 1;
        }
        drop(term);
        let at = cells.iter().rev().find(|(_, p)| *p <= point)?.0;
        let (range, link) = term_links::links(&text, |p| term_links::resolve(p, &dir).is_some())
            .into_iter()
            .find(|(r, _)| r.contains(&at))?;
        let first = cells.iter().find(|(o, _)| *o >= range.start)?.1;
        let last = cells.iter().rev().find(|(o, _)| *o < range.end)?.1;
        Some(HoverLink { start: first, end: last, link })
    }

    fn open_link(&mut self, link: Link, cx: &mut Context<Self>) {
        match link {
            Link::Url(url) => cx.emit(TerminalEvent::OpenUrl(url)),
            Link::File { path, line, col } => {
                let dir = self.current_dir();
                if let Some(path) = term_links::resolve(&path, &dir) {
                    cx.emit(TerminalEvent::OpenFile { path, line, col });
                }
            }
        }
    }

    /// Where `needle` last shows, as a grid line and column (for the self-test).
    pub fn locate(&self, needle: &str) -> Option<(i32, usize)> {
        let term = self.term.lock();
        let last = term.grid().last_column();
        let (top, bottom) = (term.grid().topmost_line().0, term.grid().bottommost_line().0);
        (top..=bottom).rev().find_map(|line| {
            let row = term.bounds_to_string(GridPoint::new(Line(line), Column(0)), GridPoint::new(Line(line), last));
            row.find(needle).map(|c| (line, row[..c].chars().count()))
        })
    }

    /// What a ⌘-click (Ctrl+click) at this cell would open, without opening it.
    pub fn link_text_at(&mut self, line: i32, col: usize) -> Option<String> {
        self.link_at(GridPoint::new(Line(line), Column(col))).map(|h| match h.link {
            Link::Url(u) => u,
            Link::File { path, line, col } => format!("{path}:{}:{}", line.unwrap_or(0), col.unwrap_or(0)),
        })
    }

    /// Open the link under `point` as a ⌘-click (Ctrl+click) would (for the self-test).
    pub fn click_link_at(&mut self, line: i32, col: usize, cx: &mut Context<Self>) -> bool {
        match self.link_at(GridPoint::new(Line(line), Column(col))) {
            Some(hover) => {
                self.open_link(hover.link, cx);
                true
            }
            None => false,
        }
    }

    // -------------------------------------------------------------- find

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            let input = find.input.clone();
            input.update(cx, |i, cx| {
                i.focus(window, cx);
                i.select_all(window, cx);
            });
            return;
        }
        let selected = self.term.lock().selection_to_string().filter(|s| !s.is_empty() && !s.contains('\n'));
        let input = cx.new(|cx| {
            let i = InputState::new(window, cx).placeholder(tr("Find in terminal"));
            match &selected {
                Some(text) => i.default_value(text.clone()),
                None => i,
            }
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            // Enter reports a change too: find again only if the text did.
            InputEvent::Change => {
                let query = this.find.as_ref().map(|f| f.input.read(cx).value().to_string());
                if this.find.as_ref().is_some_and(|f| Some(&f.query) != query.as_ref()) {
                    this.refind(true, cx)
                }
            }
            InputEvent::PressEnter { shift, .. } => this.find_step(!*shift, window, cx),
            _ => {}
        });
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        self.find = Some(TermFind { input, query: String::new(), matches: Vec::new(), current: None, stale: false, found_at: std::time::Instant::now(), _sub: sub });
        self.refind(true, cx);
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// Matches found, and which one is current (1-based), for the bar and the self-test.
    pub fn find_status(&self) -> Option<(usize, Option<usize>)> {
        self.find.as_ref().map(|f| (f.matches.len(), f.current.map(|c| c + 1)))
    }

    /// Find the query again. `jump`: make the newest match current.
    fn refind(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else { return };
        let query = find.input.read(cx).value().to_string();
        let old = find.current.and_then(|c| find.matches.get(c).cloned());
        find.query = query.clone();
        find.matches.clear();
        find.stale = false;
        find.found_at = std::time::Instant::now();
        if !query.is_empty()
            && let Ok(mut regex) = RegexSearch::new(&regex::escape(&query))
        {
            let term = self.term.lock();
            let top = GridPoint::new(term.grid().topmost_line(), Column(0));
            let bottom = GridPoint::new(term.grid().bottommost_line(), term.grid().last_column());
            find.matches = RegexIter::new(top, bottom, Direction::Right, &term, &mut regex).take(MAX_MATCHES).collect();
        }
        find.current = if find.matches.is_empty() {
            None
        } else if jump {
            Some(find.matches.len() - 1)
        } else {
            old.and_then(|m| find.matches.iter().position(|x| *x == m)).or(Some(find.matches.len() - 1))
        };
        if jump {
            self.reveal_current();
        }
        cx.notify();
    }

    fn reveal_current(&mut self) {
        let Some(m) = self.find.as_ref().and_then(|f| f.current.and_then(|c| f.matches.get(c).cloned())) else { return };
        self.term.lock().scroll_to_point(*m.start());
    }

    /// The next match (down) or the previous one (up), going round.
    pub fn find_step(&mut self, forward: bool, _: &mut Window, cx: &mut Context<Self>) {
        if self.find.as_ref().is_some_and(|f| f.stale) {
            self.refind(false, cx);
        }
        let Some(find) = self.find.as_mut() else { return };
        let n = find.matches.len();
        if n == 0 {
            return;
        }
        find.current = Some(match find.current {
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
            None => n - 1,
        });
        self.reveal_current();
        cx.notify();
    }

    fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let theme = cx.theme();
        let count = match (find.matches.len(), find.current) {
            (_, _) if find.input.read(cx).value().is_empty() => String::new(),
            (0, _) => tr("No results").to_string(),
            (n, Some(c)) => tr("{} of {}").replacen("{}", &(c + 1).to_string(), 1).replacen("{}", &if n >= MAX_MATCHES { format!("{n}+") } else { n.to_string() }, 1),
            (n, None) => n.to_string(),
        };
        Some(
            h_flex()
                .id("terminal-find")
                .key_context("TerminalFind")
                .on_action(cx.listener(|this, _: &CloseTerminalFind, window, cx| this.close_find(window, cx)))
                .on_action(cx.listener(|this, _: &FindNextInTerminal, window, cx| this.find_step(true, window, cx)))
                .on_action(cx.listener(|this, _: &FindPreviousInTerminal, window, cx| this.find_step(false, window, cx)))
                .absolute()
                .top_1()
                .right_3()
                .gap_1()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_md()
                .child(div().w(px(220.)).child(Input::new(&find.input).small()))
                .child(div().min_w(px(64.)).text_xs().text_color(theme.muted_foreground).child(count))
                .child(
                    Button::new("term-find-prev")
                        .xsmall()
                        .ghost()
                        .icon(Lucide::ChevronUp)
                        .tooltip(tr("Previous match (⇧Enter)"))
                        .on_click(cx.listener(|this, _, window, cx| this.find_step(false, window, cx))),
                )
                .child(
                    Button::new("term-find-next")
                        .xsmall()
                        .ghost()
                        .icon(Lucide::ChevronDown)
                        .tooltip(tr("Next match (Enter)"))
                        .on_click(cx.listener(|this, _, window, cx| this.find_step(true, window, cx))),
                )
                .child(
                    Button::new("term-find-close")
                        .xsmall()
                        .ghost()
                        .icon(Lucide::X)
                        .tooltip(tr("Close (Esc)"))
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }

    fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if bracketed {
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(self.cell.height);
        let lines = (delta.y / self.cell.height).round() as i32;
        if lines == 0 {
            return;
        }
        let alt_screen = self.term.lock().mode().contains(TermMode::ALT_SCREEN);
        if alt_screen {
            let seq: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
            for _ in 0..lines.unsigned_abs().min(10) {
                self.write(seq.to_vec());
            }
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        let (point, side) = self.grid_point(event.position);
        if link_modifier(&event.modifiers)
            && let Some(hover) = self.link_at(point)
        {
            self.open_link(hover.link, cx);
            return;
        }
        let ty = match event.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.term.lock().selection = Some(Selection::new(ty, point, side));
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting && link_modifier(&event.modifiers) {
            let (point, _) = self.grid_point(event.position);
            let inside = self.hover.as_ref().is_some_and(|h| (h.start..=h.end).contains(&point));
            if !inside {
                self.hover = self.link_at(point);
                cx.notify();
            }
            return;
        }
        if self.hover.take().is_some() {
            cx.notify();
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (point, side) = self.grid_point(event.position);
        if let Some(sel) = self.term.lock().selection.as_mut() {
            sel.update(point, side);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        let mut term = self.term.lock();
        if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            term.selection = None;
        }
        cx.notify();
    }
}

/// ⌘ on macOS, Ctrl elsewhere: held, terminal links are clickable.
fn link_modifier(m: &Modifiers) -> bool {
    if crate::util::MAC { m.platform } else { m.control }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn hex(c: u32) -> Hsla {
    rgb(c).into()
}

fn default_color(index: usize) -> Hsla {
    const ANSI: [u32; 16] = [
        0x1c1f27, 0xf2727f, 0x7fd19b, 0xe5c07b, 0x7c9cff, 0xc49bff, 0x6fd3e6, 0xc8ccd6, 0x4b5160,
        0xff8f9a, 0x9be3b2, 0xf3d29a, 0x9cb4ff, 0xd6b6ff, 0x92e2f0, 0xf2f4f8,
    ];
    match index {
        0..=15 => hex(ANSI[index]),
        16..=231 => {
            let i = index - 16;
            let step = |v: usize| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            let (r, g, b) = (step(i / 36), step((i / 6) % 6), step(i % 6));
            hex((r << 16) | (g << 8) | b)
        }
        232..=255 => {
            let v = 8 + (index as u32 - 232) * 10;
            hex((v << 16) | (v << 8) | v)
        }
        _ => hex(0xd5d8e0),
    }
}

fn to_rgb(c: Hsla) -> Rgb {
    let rgba = c.to_rgb();
    Rgb {
        r: (rgba.r * 255.) as u8,
        g: (rgba.g * 255.) as u8,
        b: (rgba.b * 255.) as u8,
    }
}

fn resolve(color: Color, fg: Hsla, bg: Hsla, colors: &alacritty_terminal::term::color::Colors) -> Hsla {
    match color {
        Color::Spec(c) => Rgba {
            r: c.r as f32 / 255.,
            g: c.g as f32 / 255.,
            b: c.b as f32 / 255.,
            a: 1.,
        }
        .into(),
        Color::Indexed(i) => colors[i as usize]
            .map(|c| resolve(Color::Spec(c), fg, bg, colors))
            .unwrap_or_else(|| default_color(i as usize)),
        Color::Named(named) => {
            if let Some(c) = colors[named] {
                return resolve(Color::Spec(c), fg, bg, colors);
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground => fg,
                NamedColor::Background => bg,
                NamedColor::DimForeground => fg.opacity(0.7),
                NamedColor::Cursor => fg,
                n => {
                    let idx = n as usize;
                    if idx < 16 {
                        default_color(idx)
                    } else if idx >= NamedColor::DimBlack as usize {
                        default_color(idx - NamedColor::DimBlack as usize).opacity(0.7)
                    } else {
                        fg
                    }
                }
            }
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Output moves what's in the grid: find again, a few times a second
        // at most while it keeps coming.
        if let Some(find) = &self.find
            && find.stale
        {
            if find.found_at.elapsed() >= std::time::Duration::from_millis(250) {
                self.refind(false, cx);
            } else {
                let wait = std::time::Duration::from_millis(260) - find.found_at.elapsed();
                cx.spawn(async move |this, cx| {
                    smol::Timer::after(wait).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
        let theme = cx.theme();
        let fg = theme.foreground;
        let bg = theme.background;
        let term_size = crate::settings::Settings::get(cx).terminal_font_size.clamp(8., 32.);
        let font_size = px(term_size);
        let line_height = px((term_size * 1.4).round());
        let family = theme.mono_font_family.clone();
        let base_font = font(family.clone());
        let font_id = window.text_system().resolve_font(&base_font);
        let cell_width = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map(|s| s.width)
            .unwrap_or(px(8.));
        let cell = size(cell_width, line_height);
        let focused = self.focus_handle.is_focused(window);
        let selection_bg = theme.selection;
        let cursor_color = theme.caret;

        let term = self.term.lock();
        let content = term.renderable_content();
        let rows = self.size.rows;
        let display_offset = content.display_offset as i32;
        let selection = content.selection;
        let cursor = content.cursor;
        let show_cursor = content.mode.contains(TermMode::SHOW_CURSOR);
        let colors = content.colors;
        // What's on screen, as grid lines.
        let (view_top, view_bottom) = (Line(-display_offset), Line(rows as i32 - 1 - display_offset));
        let (found, current): (Vec<Match>, Option<Match>) = match &self.find {
            Some(f) => (
                f.matches.iter().filter(|m| m.start().line <= view_bottom && m.end().line >= view_top).cloned().collect(),
                f.current.and_then(|c| f.matches.get(c).cloned()),
            ),
            None => (Vec::new(), None),
        };
        let hover = self.hover.clone();
        let link_color = theme.link;
        let found_bg = theme.warning.opacity(0.35);
        let current_bg = theme.warning.opacity(0.8);

        let mut lines: Vec<(String, Vec<TextRun>)> = vec![(String::new(), Vec::new()); rows];
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + display_offset;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let cell_flags = indexed.cell.flags;
            if cell_flags.contains(Flags::WIDE_CHAR_SPACER)
                || cell_flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let mut cfg = resolve(indexed.cell.fg, fg, bg, colors);
            let mut cbg = resolve(indexed.cell.bg, fg, bg, colors);
            if cell_flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut cfg, &mut cbg);
            }
            if cell_flags.contains(Flags::DIM) {
                cfg = cfg.opacity(0.65);
            }
            let selected = selection
                .as_ref()
                .is_some_and(|s| s.contains(indexed.point));
            let is_current = current.as_ref().is_some_and(|m| m.contains(&indexed.point));
            let is_found = !is_current && found.iter().any(|m| m.contains(&indexed.point));
            let hovered = hover.as_ref().is_some_and(|h| (h.start..=h.end).contains(&indexed.point));
            if hovered {
                cfg = link_color;
            }
            if is_current {
                cfg = theme.background;
            }
            let background = if selected {
                Some(selection_bg)
            } else if is_current {
                Some(current_bg)
            } else if is_found {
                Some(found_bg)
            } else if cbg != bg {
                Some(cbg)
            } else {
                None
            };
            let c = if cell_flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                indexed.cell.c
            };
            let mut f = base_font.clone();
            if cell_flags.contains(Flags::BOLD) {
                f.weight = FontWeight::BOLD;
            }
            if cell_flags.contains(Flags::ITALIC) {
                f.style = FontStyle::Italic;
            }
            let underline = (hovered || cell_flags.intersects(Flags::ALL_UNDERLINES)).then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(cfg),
                wavy: cell_flags.contains(Flags::UNDERCURL),
            });
            let (text, runs) = &mut lines[row as usize];
            let start = text.len();
            text.push(if c == '\0' { ' ' } else { c });
            if let Some(zw) = indexed.cell.zerowidth() {
                for z in zw {
                    text.push(*z);
                }
            }
            let len = text.len() - start;
            match runs.last_mut() {
                Some(last)
                    if last.color == cfg
                        && last.background_color == background
                        && last.font == f
                        && last.underline == underline =>
                {
                    last.len += len
                }
                _ => runs.push(TextRun {
                    len,
                    font: f,
                    color: cfg,
                    background_color: background,
                    underline,
                    strikethrough: None,
                }),
            }
        }
        drop(term);

        let cursor_row = cursor.point.line.0 + display_offset;
        let cursor_el = (show_cursor && !self.exited && cursor_row >= 0 && (cursor_row as usize) < rows)
            .then(|| {
                let x = cell_width * cursor.point.column.0 as f32;
                let y = line_height * cursor_row as f32;
                div()
                    .absolute()
                    .left(x)
                    .top(y)
                    .w(cell_width)
                    .h(line_height)
                    .when(focused, |d| d.bg(cursor_color.opacity(0.75)))
                    .when(!focused, |d| d.border_1().border_color(cursor_color.opacity(0.6)))
            });

        let view = cx.entity();
        let find_bar = self.render_find(cx);
        let pointer = self.hover.is_some();
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &FindInTerminal, window, cx| this.open_find(window, cx)))
            .size_full()
            .px_3()
            .pt_1()
            .bg(bg)
            .relative()
            .cursor(if pointer { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .font_family(family)
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(fg)
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                view.update(cx, |this, _| this.resize(bounds, cell));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(lines.into_iter().enumerate().map(|(ix, (text, runs))| {
                        div()
                            .id(("term-row", ix))
                            .h(line_height)
                            .whitespace_nowrap()
                            .child(if text.is_empty() {
                                StyledText::new(" ")
                            } else {
                                StyledText::new(text).with_runs(runs)
                            })
                    }))
                    .children(cursor_el),
            )
            .children(find_bar)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::system_program;
    use super::{WindowSize, backup_shell, start_shell, tty};

    /// A shell that is gone (or not on PATH) once took all of QStar down.
    #[test]
    fn a_missing_shell_is_replaced_or_explained() {
        let size = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 };
        let missing = || ("no-such-shell-for-qstar".to_string(), Vec::new());
        let options = tty::Options { working_directory: Some(std::env::temp_dir()), ..Default::default() };
        let (pty, backed_up) = start_shell(&options, size, missing(), Some(backup_shell())).expect("the backup starts");
        assert!(backed_up);
        drop(pty);
        let problem = start_shell(&options, size, missing(), None).err().unwrap();
        assert!(problem.starts_with("no-such-shell-for-qstar: "), "{problem}");
        // A folder that is gone doesn't cost you the usual shell.
        let gone = tty::Options { working_directory: Some(std::env::temp_dir().join("qstar-no-such-folder")), ..Default::default() };
        let usual = backup_shell();
        let (_pty, backed_up) = start_shell(&gone, size, (if cfg!(windows) { system() } else { "/bin/sh".into() }, Vec::new()), Some(usual)).unwrap();
        assert!(!backed_up);
    }

    fn system() -> String {
        #[cfg(windows)]
        return system_program("WindowsPowerShell\\v1.0\\powershell.exe");
        #[cfg(unix)]
        String::new()
    }
}
