//! One overlay for everything you'd otherwise click through menus for:
//! type to fuzzy-find files, `>` for commands, `:` to go to a line.

use std::path::{Path, PathBuf};

use gpui_kit::component::{
    ActiveTheme as _,
    input::{self, Input, InputEvent, InputState},
    kbd::Kbd,
    v_flex, h_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use nucleo_matcher::{
    Config, Matcher,
    pattern::{CaseMatching, Normalization, Pattern},
};

use crate::{symbols::Symbol, tasks::ProjectTask};

pub struct CommandEntry {
    pub label: SharedString,
    /// Mac-style (`cmd-shift-p`, `cmd-k cmd-f` for a chord).
    pub keys: Option<SharedString>,
    pub action: Box<dyn Action>,
}

/// `cmd-shift-p` read out as "Command Shift P" (Ctrl on Windows and Linux);
/// chords are joined with "then".
pub fn spoken_keys(binding: &str) -> String {
    binding
        .split_whitespace()
        .map(|chord| {
            crate::util::shortcut_in(chord)
                .split('-')
                .filter(|k| !k.is_empty())
                .map(|k| match k {
                    "cmd" => "Command".to_string(),
                    "ctrl" => if crate::util::MAC { "Control".to_string() } else { "Ctrl".to_string() },
                    "alt" => if crate::util::MAC { "Option".to_string() } else { "Alt".to_string() },
                    "shift" => "Shift".to_string(),
                    "enter" => "Return".to_string(),
                    "escape" => "Escape".to_string(),
                    "space" => "Space".to_string(),
                    "tab" => "Tab".to_string(),
                    "`" => "Backtick".to_string(),
                    "\\" => "Backslash".to_string(),
                    "/" => "Slash".to_string(),
                    "," => "Comma".to_string(),
                    "." => "Period".to_string(),
                    other => {
                        let mut c = other.chars();
                        match c.next() {
                            Some(f) => f.to_uppercase().chain(c).collect(),
                            None => String::new(),
                        }
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(", then ")
}

/// `cart.py:12:5` → (`cart.py`, line 12, column 5); `cart.py:12` → column 1.
fn split_line(query: &str) -> (&str, Option<(u32, u32)>) {
    let mut parts = query.rsplitn(3, ':').collect::<Vec<_>>();
    parts.reverse();
    let num = |s: &str| s.trim().parse::<u32>().ok().filter(|n| *n > 0);
    match parts.as_slice() {
        [name, line, col] if !name.is_empty() && num(line).is_some() && num(col).is_some() => (name, Some((num(line).unwrap(), num(col).unwrap()))),
        [.., line, col] if num(col).is_some() && num(line).is_none() => {
            let name = &query[..query.len() - col.len() - 1];
            if name.is_empty() { (query, None) } else { (name, Some((num(col).unwrap(), 1))) }
        }
        [name, line] if !name.is_empty() && num(line).is_some() => (name, Some((num(line).unwrap(), 1))),
        _ => (query, None),
    }
}

pub enum PaletteEvent {
    /// A file, and the line and column typed after its name (`cart.py:12`).
    OpenFile(PathBuf, Option<(u32, u32)>),
    Run(Box<dyn Action>),
    GoToLine(u32, u32),
    RunTask(String),
    /// Free text typed into a prompt (see [`Prompt`]) and confirmed with Enter.
    Submit(String),
    Dismiss,
}

/// Turns the task list into a general picker / text prompt. Items are
/// `ProjectTask`s whose `command` is an opaque value handed back through
/// `PaletteEvent::RunTask`; with `free_text`, Enter on an empty list (or with
/// nothing matching) hands back what was typed through `PaletteEvent::Submit`.
#[derive(Clone, Default)]
pub struct Prompt {
    pub placeholder: String,
    pub empty_hint: String,
    pub free_text: bool,
    /// Text already typed when the prompt opens, selected (a rename shows
    /// the old name).
    pub initial: String,
    /// The icon on each item; a play icon when unset.
    pub icon: Option<gpui_kit::assets::IconName>,
    /// The row for typed text says this before it (\u{201c}Use\u{201d} when
    /// unset). That row hides while the text is still `initial`.
    pub typed_verb: Option<String>,
}

impl EventEmitter<PaletteEvent> for Palette {}

#[derive(Clone)]
enum Item {
    File { rel: String },
    Command { ix: usize },
    Line { line: u32, col: u32 },
    Symbol { ix: usize },
    Task { ix: usize },
    /// Use the typed text (free-text prompts).
    Typed,
}

pub type SymbolLoader = Box<dyn FnOnce() -> Vec<Symbol>>;

pub struct Palette {
    input: Entity<InputState>,
    root: Option<PathBuf>,
    files: std::rc::Rc<Vec<String>>,
    commands: Vec<CommandEntry>,
    /// Each command's name in the interface language.
    names: Vec<SharedString>,
    symbols: Vec<Symbol>,
    load_symbols: Option<SymbolLoader>,
    tasks: Option<Vec<ProjectTask>>,
    prompt: Option<Prompt>,
    items: Vec<Item>,
    /// Added workspace folders: files listed as "name/…" open from `folder`.
    folders: Vec<(String, PathBuf)>,
    selected: usize,
    scroll: UniformListScrollHandle,
    matcher: Matcher,
    _subscriptions: Vec<Subscription>,
}

impl Palette {
    pub fn new(
        initial: &str,
        root: Option<PathBuf>,
        files: std::rc::Rc<Vec<String>>,
        commands: Vec<CommandEntry>,
        load_symbols: Option<SymbolLoader>,
        tasks: Option<Vec<ProjectTask>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = if tasks.is_some() {
            crate::i18n::tr("Run a task")
        } else if root.is_some() {
            crate::i18n::tr("Go to file  ·  > commands  ·  @ symbols  ·  : line")
        } else {
            crate::i18n::tr("> commands  ·  @ symbols  ·  : go to line")
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(initial.to_string())
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::Change => {
                this.refresh(cx);
            }
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => {}
        });
        let mut this = Self {
            input,
            root,
            files,
            names: commands.iter().map(|c| SharedString::from(crate::i18n::tr(&c.label).to_string())).collect(),
            commands,
            symbols: Vec::new(),
            load_symbols,
            tasks,
            prompt: None,
            items: Vec::new(),
            folders: Vec::new(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            _subscriptions: vec![sub],
        };
        this.refresh(cx);
        this
    }

    /// Use the palette as a picker or text prompt (needs a task list, even an
    /// empty one).
    pub fn set_prompt(&mut self, prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = prompt.placeholder.clone();
        let initial = prompt.initial.clone();
        self.input.update(cx, |i, cx| {
            i.set_placeholder(placeholder, window, cx);
            if !initial.is_empty() {
                i.set_value(initial, window, cx);
                i.select_all(window, cx);
            }
        });
        self.prompt = Some(prompt);
        self.refresh(cx);
    }

    /// The prompt's hint, shown while nothing is typed.
    pub fn placeholder(&self, _: &App) -> String {
        self.prompt.as_ref().map(|p| p.placeholder.clone()).unwrap_or_default()
    }

    /// The choices of a prompt (for self-tests).
    pub fn prompt_labels(&self) -> Vec<String> {
        self.tasks.as_ref().map(|t| t.iter().map(|i| i.label.clone()).collect()).unwrap_or_default()
    }

    /// What a screen reader says for row `ix`.
    fn spoken(&self, ix: usize, typed: &str) -> String {
        match self.items.get(ix) {
            Some(Item::File { rel }) => {
                let path = Path::new(rel);
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| rel.clone());
                match path.parent().map(|p| p.to_string_lossy().to_string()).filter(|d| !d.is_empty()) {
                    Some(dir) => format!("{name}, in {dir}"),
                    None => name,
                }
            }
            Some(Item::Command { ix }) => {
                let entry = &self.commands[*ix];
                match &entry.keys {
                    Some(k) => format!("{}, {}", self.names[*ix], spoken_keys(k)),
                    None => self.names[*ix].to_string(),
                }
            }
            Some(Item::Line { line, col }) => format!("Go to line {line}, column {col}"),
            Some(Item::Symbol { ix }) => {
                let sym = &self.symbols[*ix];
                format!("{} {}, line {}", sym.kind, sym.name, sym.line)
            }
            Some(Item::Task { ix }) => self.tasks.as_ref().and_then(|t| t.get(*ix)).map(|t| t.label.clone()).unwrap_or_default(),
            Some(Item::Typed) => format!("Use \u{201c}{}\u{201d}", typed.trim()),
            None => String::new(),
        }
    }

    /// The commands' names as shown, in the interface language.
    pub fn command_names(&self) -> Vec<String> {
        self.names.iter().map(|n| n.to_string()).collect()
    }

    /// What the first row shows, for commands.
    pub fn first_label(&self) -> Option<String> {
        match self.items.first() {
            Some(Item::Command { ix }) => Some(self.names[*ix].to_string()),
            _ => None,
        }
    }

    pub fn set_folders(&mut self, folders: Vec<(String, PathBuf)>) {
        self.folders = folders;
    }

    pub fn input(&self) -> Entity<InputState> {
        self.input.clone()
    }

    /// Replace what's typed and filter the list, as typing it would.
    pub fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_value(text.to_string(), window, cx));
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        self.selected = 0;
        if let Some(tasks) = &self.tasks {
            let q = query.trim();
            let pattern = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);
            let labels: Vec<Labeled> = tasks.iter().enumerate().map(|(i, t)| Labeled(i, t.label.clone())).collect();
            let mut matched = pattern.match_list(labels, &mut self.matcher);
            if !q.is_empty() {
                matched.sort_by(|a, b| b.1.cmp(&a.1));
            }
            self.items = matched.into_iter().map(|(l, _)| Item::Task { ix: l.0 }).collect();
            let free = self.prompt.as_ref().is_some_and(|p| p.free_text);
            let unchanged = self.prompt.as_ref().is_some_and(|p| !p.initial.is_empty() && p.initial == q);
            if free && !q.is_empty() && !unchanged && !tasks.iter().any(|t| t.label == q) {
                self.items.push(Item::Typed);
            }
        } else if let Some(rest) = query.strip_prefix('@') {
            if let Some(load) = self.load_symbols.take() {
                self.symbols = load();
            }
            let q = rest.trim();
            let pattern = Pattern::parse(q, CaseMatching::Smart, Normalization::Smart);
            let labels: Vec<Labeled> = self.symbols.iter().enumerate().map(|(i, s)| Labeled(i, s.name.clone())).collect();
            let mut matched = pattern.match_list(labels, &mut self.matcher);
            if !q.is_empty() {
                matched.sort_by(|a, b| b.1.cmp(&a.1));
            }
            self.items = matched.into_iter().map(|(l, _)| Item::Symbol { ix: l.0 }).collect();
        } else if let Some(rest) = query.strip_prefix(':') {
            let mut parts = rest.split(':').map(|s| s.trim().parse::<u32>().ok());
            let line = parts.next().flatten();
            let col = parts.next().flatten().unwrap_or(1);
            self.items = line
                .map(|line| vec![Item::Line { line, col }])
                .unwrap_or_default();
        } else if let Some(rest) = query.strip_prefix('>') {
            let pattern = Pattern::parse(rest.trim(), CaseMatching::Ignore, Normalization::Smart);
            let labels: Vec<(usize, String)> = self
                .commands
                .iter()
                .enumerate()
                // Typing the English name finds a command in any language.
                .map(|(ix, c)| {
                    let name = &self.names[ix];
                    (ix, if name.as_ref() == c.label.as_ref() { name.to_string() } else { format!("{name} {}", c.label) })
                })
                .collect();
            if rest.trim().is_empty() {
                self.items = labels.into_iter().map(|(ix, _)| Item::Command { ix }).collect();
            } else {
                let mut matched = pattern.match_list(
                    labels.iter().map(|(ix, l)| Labeled(*ix, l.clone())),
                    &mut self.matcher,
                );
                matched.sort_by(|a, b| b.1.cmp(&a.1));
                self.items = matched
                    .into_iter()
                    .map(|(l, _)| Item::Command { ix: l.0 })
                    .collect();
            }
        } else {
            let (q, _) = split_line(query.trim());
            if q.is_empty() {
                self.items = self
                    .files
                    .iter()
                    .take(200)
                    .map(|rel| Item::File { rel: rel.clone() })
                    .collect();
            } else {
                let pattern = Pattern::parse(q, CaseMatching::Smart, Normalization::Smart);
                let mut matched = pattern.match_list(self.files.iter(), &mut self.matcher);
                matched.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.len().cmp(&b.0.len())));
                self.items = matched
                    .into_iter()
                    .take(200)
                    .map(|(rel, _)| Item::File { rel: rel.clone() })
                    .collect();
            }
        }
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.selected).cloned() else {
            if self.prompt.as_ref().is_some_and(|p| p.free_text) {
                let text = self.input.read(cx).value().trim().to_string();
                cx.emit(PaletteEvent::Submit(text));
            }
            return;
        };
        match item {
            Item::File { rel } => {
                if let Some(root) = &self.root {
                    let (_, at) = split_line(self.input.read(cx).value().trim());
                    cx.emit(PaletteEvent::OpenFile(resolve_file(root, &self.folders, &rel), at));
                }
            }
            Item::Command { ix } => {
                let action = self.commands[ix].action.boxed_clone();
                cx.emit(PaletteEvent::Run(action));
            }
            Item::Line { line, col } => cx.emit(PaletteEvent::GoToLine(line, col)),
            Item::Symbol { ix } => cx.emit(PaletteEvent::GoToLine(self.symbols[ix].line, 1)),
            Item::Task { ix } => {
                if let Some(t) = self.tasks.as_ref().and_then(|t| t.get(ix)) {
                    cx.emit(PaletteEvent::RunTask(t.command.clone()));
                }
            }
            Item::Typed => {
                let text = self.input.read(cx).value().trim().to_string();
                cx.emit(PaletteEvent::Submit(text));
            }
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as isize;
        self.selected = ((self.selected as isize + delta).rem_euclid(len)) as usize;
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
        cx.notify();
    }
}

struct Labeled(usize, String);
impl AsRef<str> for Labeled {
    fn as_ref(&self) -> &str {
        &self.1
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let view = cx.entity();
        let count = self.items.len();
        let q = self.input.read(cx).value().to_string();
        let empty_hint: SharedString = if let Some(p) = &self.prompt {
            if p.free_text && !q.trim().is_empty() && q.trim() != p.initial {
                format!("Press Enter to use \u{201c}{}\u{201d}", q.trim()).into()
            } else {
                p.empty_hint.clone().into()
            }
        } else if self.tasks.is_some() {
            crate::i18n::tr("No tasks found in this folder (package.json, Cargo.toml, Makefile, justfile, go.mod…)").into()
        } else if q.starts_with(':') {
            crate::i18n::tr("Type a line number, e.g. :42 or :42:8").into()
        } else if q.starts_with('@') {
            crate::i18n::tr("No symbols in this file").into()
        } else {
            crate::i18n::tr("No matches").into()
        };

        v_flex()
            .id("palette")
            .key_context("Palette")
            .w(px(620.))
            .max_h(px(440.))
            .rounded(theme.radius_lg)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_2xl()
            .overflow_hidden()
            .capture_action(cx.listener(|this, _: &input::MoveUp, _, cx| {
                this.move_selection(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::MoveDown, _, cx| {
                this.move_selection(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|_, _: &input::Escape, _, cx| {
                cx.emit(PaletteEvent::Dismiss);
                cx.stop_propagation();
            }))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Dismiss)))
            .child(
                div().p_2().border_b_1().border_color(theme.border).child(
                    Input::new(&self.input)
                        .appearance(false)
                        .bordered(false),
                ),
            )
            .when(count == 0, |d| {
                d.child(
                    div()
                        .px_4()
                        .py_3()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(empty_hint),
                )
            })
            .when(count > 0, |d| {
                d.child(
                    uniform_list("palette-items", count, move |range, _, cx| {
                        let theme = cx.theme().clone();
                        let this = view.read(cx);
                        range
                            .map(|ix| {
                                let selected = ix == this.selected;
                                let row = h_flex()
                                    .id(("palette-row", ix))
                                    .role(gpui_kit::Role::ListBoxOption)
                                    .aria_label(this.spoken(ix, this.input.read(cx).value().as_ref()))
                                    .aria_selected(selected)
                                    .when(selected, |d| d.aria_active_descendant())
                                    .mx_1()
                                    .px_3()
                                    .h(px(30.))
                                    .gap_2()
                                    .rounded(theme.radius)
                                    .text_sm()
                                    .cursor_pointer()
                                    .when(selected, |d| d.bg(theme.list_active))
                                    .when(!selected, |d| d.hover(|d| d.bg(theme.list_hover)));
                                let row = match &this.items[ix] {
                                    Item::File { rel } => {
                                        let path = std::path::Path::new(rel);
                                        let name = path
                                            .file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_else(|| rel.clone());
                                        let dir = path
                                            .parent()
                                            .map(|p| p.to_string_lossy().to_string())
                                            .unwrap_or_default();
                                        row.child(crate::ui::file_badge(path, 16., cx))
                                            .child(div().flex_shrink_0().child(name))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(dir),
                                            )
                                    }
                                    Item::Command { ix: cix } => {
                                        let entry = &this.commands[*cix];
                                        row.justify_between()
                                            .child(this.names[*cix].clone())
                                            .child(
                                                h_flex().gap_1().children(
                                                    entry
                                                        .keys
                                                        .iter()
                                                        .flat_map(|k| k.split_whitespace().map(|s| crate::util::shortcut_in(s)).collect::<Vec<_>>())
                                                        .filter_map(|k| Keystroke::parse(crate::util::intern(&k)).ok())
                                                        .map(Kbd::new),
                                                ),
                                            )
                                    }
                                    Item::Line { line, col } => row.child(format!(
                                        "Go to line {line}, column {col}"
                                    )),
                                    Item::Symbol { ix: six } => {
                                        let sym = &this.symbols[*six];
                                        row.child(
                                            div()
                                                .w(px(64.))
                                                .flex_shrink_0()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(sym.kind),
                                        )
                                        .child(div().flex_1().truncate().child(sym.name.clone()))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(format!(":{}", sym.line)),
                                        )
                                    }
                                    Item::Task { ix: tix } => {
                                        let label = this
                                            .tasks
                                            .as_ref()
                                            .and_then(|t| t.get(*tix))
                                            .map(|t| t.label.clone())
                                            .unwrap_or_default();
                                        let icon = this
                                            .prompt
                                            .as_ref()
                                            .and_then(|p| p.icon.clone())
                                            .unwrap_or(gpui_kit::assets::IconName::Play);
                                        row.child(
                                            gpui_kit::component::Icon::new(icon)
                                                .size(px(12.))
                                                .text_color(theme.muted_foreground),
                                        )
                                        .child(label)
                                    }
                                    Item::Typed => row
                                        .child(
                                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::ChevronRight)
                                                .size(px(12.))
                                                .text_color(theme.muted_foreground),
                                        )
                                        .child(format!(
                                            "{} \u{201c}{}\u{201d}",
                                            this.prompt.as_ref().and_then(|p| p.typed_verb.as_deref()).unwrap_or("Use"),
                                            q.trim()
                                        )),
                                };
                                let view = view.clone();
                                row.on_click(move |_, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.selected = ix;
                                        this.confirm(cx);
                                    })
                                })
                            })
                            .collect()
                    })
                    .track_scroll(&self.scroll)
                    .py_1()
                    .h(px((count.min(12) as f32) * 30. + 8.)),
                )
            })
    }
}

#[cfg(test)]
mod line_tests {
    use super::split_line;

    #[core::prelude::v1::test]
    fn splits_a_line_after_the_name() {
        assert_eq!(split_line("cart.py:12"), ("cart.py", Some((12, 1))));
        assert_eq!(split_line("src/cart.py:12:5"), ("src/cart.py", Some((12, 5))));
        assert_eq!(split_line("cart.py"), ("cart.py", None));
        assert_eq!(split_line("cart.py:"), ("cart.py:", None));
        assert_eq!(split_line("a:b:7"), ("a:b", Some((7, 1))));
        assert_eq!(split_line(":7"), (":7", None));
    }
}

/// The file a Quick Open entry names: "name/…" in an added folder called
/// `name` (when that file exists there), else under the root.
pub fn resolve_file(root: &Path, folders: &[(String, PathBuf)], rel: &str) -> PathBuf {
    for (name, folder) in folders {
        if let Some(rest) = rel.strip_prefix(name.as_str()).and_then(|r| r.strip_prefix('/')) {
            let p = folder.join(rest);
            if p.is_file() {
                return p;
            }
        }
    }
    root.join(rel)
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn shortcuts_read_out_in_words() {
        let cmd = if crate::util::MAC { "Command" } else { "Ctrl" };
        assert_eq!(spoken_keys("cmd-shift-p"), format!("{cmd} Shift P"));
        assert_eq!(spoken_keys("cmd-k cmd-\\"), format!("{cmd} K, then {cmd} Backslash"));
        assert_eq!(spoken_keys("f5"), "F5");
    }

    #[core::prelude::v1::test]
    fn quick_open_finds_files_in_added_folders() {
        let dir = std::env::temp_dir().join(format!("qstar-palfolders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/src")).unwrap();
        std::fs::create_dir_all(dir.join("lib/src")).unwrap();
        std::fs::write(dir.join("lib/src/a.rs"), "").unwrap();
        std::fs::write(dir.join("app/src/b.rs"), "").unwrap();
        let folders = vec![("lib".to_string(), dir.join("lib"))];
        assert_eq!(resolve_file(&dir.join("app"), &folders, "lib/src/a.rs"), dir.join("lib/src/a.rs"));
        assert_eq!(resolve_file(&dir.join("app"), &folders, "src/b.rs"), dir.join("app/src/b.rs"));
        // A root folder of the same name wins when the added one lacks the file.
        assert_eq!(resolve_file(&dir.join("app"), &folders, "lib/x.rs"), dir.join("app/lib/x.rs"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
