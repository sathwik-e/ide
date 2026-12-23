//! User extensions in the window: their commands in the palette (and on
//! keys), save/open hooks, and the commands to create, install, reload and
//! remove them. The engine lives in `crate::plugins`.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::{
    WindowExt as _,
    notification::Notification,
};
use gpui_kit::*;
use serde::Deserialize;

use super::{BufferKind, Tool, Workspace, prompt_glue::Answer};
use crate::{
    palette::CommandEntry,
    plugins::{self, Action as PluginAction, Plugin, Request, Selection},
    settings::Settings,
};

/// Run one command of one extension. Carries data, so each extension command
/// is its own palette entry and can have its own key binding.
#[derive(Clone, PartialEq, Eq, Deserialize, gpui_kit::Action)]
#[action(namespace = plugins, no_json)]
pub struct RunPluginCommand {
    pub plugin: String,
    pub command: String,
}

actions!(
    plugins,
    [
        CreateExtension,
        InstallExtension,
        BrowseExtensions,
        ReloadExtensions,
        OpenExtensionsFolder,
        UninstallExtension,
        ToggleExtension,
        RunExtensionCommand,
    ]
);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn gpui_kit::Action>)> {
    vec![
        ("Extensions: Create New Extension…", None, Box::new(CreateExtension)),
        ("Extensions: Browse Gallery…", None, Box::new(BrowseExtensions)),
        ("Extensions: Install from Git URL…", None, Box::new(InstallExtension)),
        ("Extensions: Run Extension Command…", None, Box::new(RunExtensionCommand)),
        ("Extensions: Enable / Disable…", None, Box::new(ToggleExtension)),
        ("Extensions: Uninstall…", None, Box::new(UninstallExtension)),
        ("Extensions: Reload", None, Box::new(ReloadExtensions)),
        ("Extensions: Open Extensions Folder", None, Box::new(OpenExtensionsFolder)),
    ]
}

struct PluginNotice;

#[derive(Default)]
pub struct PluginState {
    pub list: Vec<Plugin>,
    /// Problems from the last scan, one per broken extension.
    pub errors: Vec<String>,
    /// Key bindings already registered (GPUI can't unbind one by one).
    bound: HashSet<String>,
}

impl Workspace {
    fn enabled_plugins<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Plugin> + 'a {
        let disabled = &Settings::get(cx).disabled_user_extensions;
        self.plugins.list.iter().filter(move |p| !disabled.iter().any(|d| d == p.id()))
    }

    /// Rescan the extensions folder and bind any new command keys.
    pub(super) fn plugins_reload(&mut self, announce: bool, cx: &mut Context<Self>) {
        let (list, mut errors) = plugins::scan(&plugins::dir());
        let mut bindings = Vec::new();
        for p in &list {
            for c in &p.manifest.commands {
                let Some(key) = c.key.as_deref().map(str::trim).filter(|k| !k.is_empty()) else { continue };
                let tag = format!("{key}\u{0}{}\u{0}{}", p.id(), c.id);
                if self.plugins.bound.contains(&tag) {
                    continue;
                }
                let action = RunPluginCommand { plugin: p.id().to_string(), command: c.id.clone() };
                // Written for the Mac (`cmd-alt-w`): Ctrl on Windows and Linux.
                let key = &crate::util::shortcut_in(key);
                match KeyBinding::load(key, Box::new(action), None, false, None, cx) {
                    Ok(b) => {
                        self.plugins.bound.insert(tag);
                        bindings.push(b);
                    }
                    Err(_) => errors.push(format!("{}: \"{key}\" isn't a valid key binding", p.label())),
                }
            }
        }
        if !bindings.is_empty() {
            cx.bind_keys(bindings);
        }
        self.plugins.list = list;
        self.plugins.errors = errors;
        if announce {
            let n = self.plugins.list.len();
            let msg = format!("{n} extension{} loaded", if n == 1 { "" } else { "s" });
            let errors = self.plugins.errors.clone();
            let ws = cx.weak_entity();
            cx.defer(move |cx| {
                let Some(ws) = ws.upgrade() else { return };
                let Some(window) = cx.active_window() else { return };
                let _ = window.update(cx, |_, window, cx| {
                    let note = if errors.is_empty() {
                        Notification::success(msg)
                    } else {
                        Notification::warning(format!("{msg}. Couldn't load: {}", errors.join("; ")))
                    };
                    window.push_notification(note.title("Extensions").id::<PluginNotice>(), cx);
                });
                drop(ws);
            });
        }
        cx.notify();
    }

    /// Palette entries for every enabled extension command.
    pub(super) fn plugin_commands(&self, cx: &App) -> Vec<CommandEntry> {
        let mut out = Vec::new();
        for p in self.enabled_plugins(cx) {
            for c in &p.manifest.commands {
                let title = if c.title.trim().is_empty() {
                    format!("{}: {}", p.label(), c.id)
                } else {
                    c.title.clone()
                };
                out.push(CommandEntry {
                    label: title.into(),
                    keys: None,
                    action: Box::new(RunPluginCommand { plugin: p.id().to_string(), command: c.id.clone() }),
                });
            }
        }
        out
    }

    /// What the extension gets about buffer `id` (or no file at all).
    fn plugin_request(&self, event: &str, command: Option<String>, id: Option<u64>, cx: &App) -> Request {
        let mut req = Request {
            event: event.into(),
            command,
            root: self.root(cx).map(|r| r.to_string_lossy().to_string()),
            ..Default::default()
        };
        let buffer = id.and_then(|id| self.buffers.iter().find(|b| b.id == id));
        if let Some(b) = buffer {
            req.file = b.path.as_ref().map(|p| p.to_string_lossy().to_string());
            req.language = Some(b.language.clone());
            if let Some(editor) = b.editor() {
                let state = editor.read(cx);
                let text = state.value().to_string();
                let range = state.selected_range();
                let pos = state.cursor_position();
                req.selection = Some(Selection {
                    start: range.start.min(text.len()),
                    end: range.end.min(text.len()),
                    text: state.selected_text().to_string(),
                });
                req.line = Some(pos.line + 1);
                req.column = Some(pos.character + 1);
                req.text = Some(text);
            }
        }
        req
    }

    fn run_plugin(&mut self, plugin_id: &str, command_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.enabled_plugins(cx).find(|p| p.id() == plugin_id).cloned() else {
            window.push_notification(
                Notification::warning(format!("The extension \"{plugin_id}\" isn't installed or is disabled"))
                    .id::<PluginNotice>(),
                cx,
            );
            return;
        };
        let Some(spec) = plugin.manifest.commands.iter().find(|c| c.id == command_id).cloned() else {
            return;
        };
        let id = self.active.and_then(|ix| self.buffers.get(ix)).map(|b| b.id);
        let req = self.plugin_request("command", Some(spec.id.clone()), id, cx);
        self.spawn_plugin(plugin, spec.run, req, id, true, window, cx);
    }

    /// Run the "save"/"open" hooks of every extension that wants them.
    pub(super) fn plugins_hook(&mut self, id: u64, event: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let language = b.language.clone();
        let hooks: Vec<(Plugin, String)> = self
            .enabled_plugins(cx)
            .filter(|p| p.applies_to(&language))
            .filter_map(|p| {
                let run = match event {
                    "save" => p.manifest.hooks.on_save.clone(),
                    "open" => p.manifest.hooks.on_open.clone(),
                    _ => None,
                }?;
                (!run.trim().is_empty()).then(|| (p.clone(), run))
            })
            .collect();
        for (plugin, run) in hooks {
            let req = self.plugin_request(event, None, Some(id), cx);
            self.spawn_plugin(plugin, run, req, Some(id), false, window, cx);
        }
    }

    fn spawn_plugin(
        &mut self,
        plugin: Plugin,
        run: String,
        req: Request,
        id: Option<u64>,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = plugin.label().to_string();
        // The text the request was built from: edits from the extension only
        // apply if the document hasn't changed while it ran.
        let sent = req.text.clone();
        let task = cx.background_spawn(async move { plugins::invoke(&plugin, &run, &req) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(actions) => this.apply_plugin_actions(&label, id, sent, actions, window, cx),
                Err(err) => {
                    // Hooks fail quietly into the log unless asked for; commands explain.
                    log::warn!("extension {label}: {err}");
                    if explicit {
                        window.push_notification(
                            Notification::error(err).title(label).id::<PluginNotice>(),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn apply_plugin_actions(
        &mut self,
        label: &str,
        id: Option<u64>,
        mut sent: Option<String>,
        actions: Vec<PluginAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = id
            .and_then(|id| self.buffers.iter().find(|b| b.id == id))
            .and_then(|b| b.editor().cloned());
        for action in actions {
            match action {
                PluginAction::ReplaceSelection { text } | PluginAction::Insert { text }
                    if editor.is_none() =>
                {
                    let _ = text;
                    window.push_notification(
                        Notification::warning(format!("{label} wanted to edit a file, but none is open"))
                            .id::<PluginNotice>(),
                        cx,
                    );
                }
                PluginAction::ReplaceSelection { text } => {
                    let Some(editor) = &editor else { continue };
                    if !unchanged(editor, &sent, cx) {
                        stale(label, window, cx);
                        continue;
                    }
                    editor.update(cx, |e, cx| {
                        let range = e.selected_range();
                        let end = range.start + text.len();
                        e.replace_text_in_ranges(&[(range.clone(), text)], window, cx);
                        e.set_selected_range(range.start..end, cx);
                    });
                    // Later edits in the same reply build on this one.
                    sent = Some(editor.read(cx).value().to_string());
                }
                PluginAction::Insert { text } => {
                    let Some(editor) = &editor else { continue };
                    if !unchanged(editor, &sent, cx) {
                        stale(label, window, cx);
                        continue;
                    }
                    editor.update(cx, |e, cx| {
                        let at = e.cursor();
                        e.replace_text_in_ranges(&[(at..at, text.clone())], window, cx);
                        e.set_selected_range(at + text.len()..at + text.len(), cx);
                    });
                    sent = Some(editor.read(cx).value().to_string());
                }
                PluginAction::ReplaceDocument { text } => {
                    let Some(id) = id.filter(|_| editor.is_some()) else { continue };
                    if editor.as_ref().is_some_and(|e| !unchanged(e, &sent, cx)) {
                        stale(label, window, cx);
                        continue;
                    }
                    self.ext_replace_text(id, text, window, cx);
                    sent = editor.as_ref().map(|e| e.read(cx).value().to_string());
                }
                PluginAction::Notify { message, level, title } => {
                    let note = match level.as_deref() {
                        Some("error") => Notification::error(message),
                        Some("warning") => Notification::warning(message),
                        Some("success") => Notification::success(message),
                        _ => Notification::info(message),
                    };
                    window.push_notification(note.title(title.unwrap_or_else(|| label.to_string())), cx);
                }
                PluginAction::OpenFile { path, line } => {
                    let mut p = PathBuf::from(&path);
                    if p.is_relative() {
                        if let Some(root) = self.root(cx) {
                            p = root.join(p);
                        }
                    }
                    self.open_path(p, window, cx);
                    if let Some(line) = line {
                        self.go_to(line.max(1), 1, window, cx);
                    }
                }
                PluginAction::ShowOutput { text, language } => {
                    self.new_file(window, cx);
                    if let Some(b) = self.active.and_then(|ix| self.buffers.get_mut(ix)) {
                        if let BufferKind::Text(e) = &b.kind {
                            let e = e.clone();
                            let lang = language.clone().unwrap_or_else(|| "text".into());
                            b.language = lang.clone();
                            e.update(cx, |e, cx| {
                                e.set_highlighter(lang, cx);
                                e.set_value(text, window, cx);
                            });
                            b.dirty = false;
                        }
                    }
                }
                PluginAction::RunInTerminal { command } => {
                    let t = self.new_terminal(None, window, cx);
                    t.update(cx, |t, _| t.run(&command, false));
                }
                PluginAction::OpenUrl { url, external } => {
                    if external {
                        let _ = open::that(&url);
                    } else {
                        if self.tool != Some(Tool::Browser) {
                            self.show_tool(Tool::Browser, window, cx);
                        }
                        if let Some(b) = self.browser.clone() {
                            b.update(cx, |b, cx| b.navigate(&url, window, cx));
                        }
                    }
                }
                PluginAction::Copy { text } => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------- managing

    fn create_extension(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_text(
            "Name your extension, e.g. Word Count",
            |this, name, window, cx| match plugins::scaffold(&plugins::dir(), &name) {
                Ok(dir) => {
                    this.plugins_reload(false, cx);
                    this.open_path(dir.join("main.py"), window, cx);
                    this.open_path(dir.join(plugins::MANIFEST), window, cx);
                    window.push_notification(
                        Notification::success(format!(
                            "Created in {}. Try its commands from the palette, then make it yours.",
                            dir.display()
                        ))
                        .title("New extension")
                        .id::<PluginNotice>(),
                        cx,
                    );
                }
                Err(e) => window.push_notification(Notification::error(e).id::<PluginNotice>(), cx),
            },
            window,
            cx,
        );
    }

    fn browse_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = crate::gallery::catalogue().into_iter().map(|e| {
            let installed = self.plugins.list.iter().any(|p| p.id() == e.name);
            let action = if installed { "Installed" } else { "Install" };
            (format!("{action}  ·  {}  —  {}", e.display_name, e.description), e.name)
        }).collect();
        self.ask("QStar Gallery  ·  Search offline tools and press Enter to install", "No matching tool", items, false,
            |this, answer, window, cx| {
                let Answer::Picked(id) = answer else { return };
                if this.plugins.list.iter().any(|p| p.id() == id) {
                    return this.pick_extension_command(window, cx);
                }
                let note = match crate::gallery::install(&plugins::dir(), &id) {
                    Ok(label) => {
                        this.plugins_reload(false, cx);
                        Notification::success(format!("Installed {label}. Find its commands in the palette."))
                    }
                    Err(e) => Notification::error(e),
                };
                window.push_notification(note.id::<PluginNotice>(), cx);
            }, window, cx);
    }

    fn install_extension(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_text(
            "Git URL of the extension, e.g. https://github.com/you/qstar-word-count",
            |_, url, window, cx| {
                window.push_notification(
                    Notification::info(format!("Installing from {url}…")).id::<PluginNotice>(),
                    cx,
                );
                let task = cx.background_spawn(async move { plugins::install_git(&plugins::dir(), &url) });
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.plugins_reload(false, cx);
                        let note = match result {
                            Ok(dir) => Notification::success(format!(
                                "Installed {}. Its commands are in the palette.",
                                dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                            )),
                            Err(e) => Notification::error(e),
                        };
                        window.push_notification(note.title("Extensions").id::<PluginNotice>(), cx);
                    });
                })
                .detach();
            },
            window,
            cx,
        );
    }

    fn pick_extension_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<(String, String)> = self
            .plugin_commands(cx)
            .into_iter()
            .filter_map(|c| {
                let a = c.action.as_any().downcast_ref::<RunPluginCommand>()?.clone();
                Some((c.label.to_string(), format!("{}\u{0}{}", a.plugin, a.command)))
            })
            .collect();
        self.ask(
            "Run an extension command",
            "No extension commands. Create one with \u{201c}Extensions: Create New Extension\u{201d}.",
            items,
            false,
            |this, answer, window, cx| {
                if let Answer::Picked(v) = answer {
                    if let Some((p, c)) = v.split_once('\u{0}') {
                        this.run_plugin(p, c, window, cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    fn toggle_extension(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let disabled = Settings::get(cx).disabled_user_extensions.clone();
        let items = self
            .plugins
            .list
            .iter()
            .map(|p| {
                let off = disabled.iter().any(|d| d == p.id());
                (format!("{} {}", if off { "○ Enable" } else { "● Disable" }, p.label()), p.id().to_string())
            })
            .collect();
        self.ask(
            "Enable or disable an extension",
            "No extensions installed",
            items,
            false,
            |this, answer, _, cx| {
                if let Answer::Picked(id) = answer {
                    Settings::update(cx, |s| {
                        if let Some(i) = s.disabled_user_extensions.iter().position(|d| *d == id) {
                            s.disabled_user_extensions.remove(i);
                        } else {
                            s.disabled_user_extensions.push(id);
                        }
                    });
                    cx.notify();
                    let _ = this;
                }
            },
            window,
            cx,
        );
    }

    fn uninstall_extension(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self
            .plugins
            .list
            .iter()
            .map(|p| (format!("{}  ({})", p.label(), p.dir.display()), p.dir.to_string_lossy().to_string()))
            .collect();
        self.ask(
            "Uninstall an extension (it goes to the Trash)",
            "No extensions installed",
            items,
            false,
            |this, answer, window, cx| {
                let Answer::Picked(dir) = answer else { return };
                let dir = PathBuf::from(dir);
                // Only ever remove folders inside the extensions folder.
                if !dir.starts_with(plugins::dir()) {
                    return;
                }
                let note = match trash::delete(&dir) {
                    Ok(()) => Notification::success("Moved to the Trash"),
                    Err(e) => Notification::error(format!("Couldn't remove it: {e}")),
                };
                this.plugins_reload(false, cx);
                window.push_notification(note.title("Extensions").id::<PluginNotice>(), cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn plugins_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, a: &RunPluginCommand, window, cx| {
            this.run_plugin(&a.plugin, &a.command, window, cx)
        }))
        .on_action(cx.listener(|this, _: &CreateExtension, window, cx| this.create_extension(window, cx)))
        .on_action(cx.listener(|this, _: &BrowseExtensions, window, cx| this.browse_gallery(window, cx)))
        .on_action(cx.listener(|this, _: &InstallExtension, window, cx| this.install_extension(window, cx)))
        .on_action(cx.listener(|this, _: &RunExtensionCommand, window, cx| this.pick_extension_command(window, cx)))
        .on_action(cx.listener(|this, _: &ToggleExtension, window, cx| this.toggle_extension(window, cx)))
        .on_action(cx.listener(|this, _: &UninstallExtension, window, cx| this.uninstall_extension(window, cx)))
        .on_action(cx.listener(|this, _: &ReloadExtensions, _, cx| this.plugins_reload(true, cx)))
        .on_action(cx.listener(|_, _: &OpenExtensionsFolder, _, _| {
            let dir = plugins::dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = open::that(dir);
        }))
    }
}

fn unchanged(editor: &Entity<gpui_kit::component::input::EditorState>, sent: &Option<String>, cx: &App) -> bool {
    sent.as_deref().is_none_or(|s| editor.read(cx).value().as_ref() == s)
}

fn stale(label: &str, window: &mut Window, cx: &mut App) {
    window.push_notification(
        Notification::warning(format!("{label}: the file changed while it was running, so its edit was skipped"))
            .id::<PluginNotice>(),
        cx,
    );
}
