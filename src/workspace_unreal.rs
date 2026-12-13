//! Unreal Engine projects in the window: when the folder has a `.uproject`,
//! clangd gets the compile database Unreal's build tool writes, the
//! palette gets build / clean / project-file / editor commands (run in the
//! terminal; their errors land in Problems), and the debugger can attach to
//! a running editor or game. Logic lives in `crate::unreal`.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    notification::Notification,
};
use gpui_kit::*;

use super::{BottomTab, LspEntry, Workspace, prompt_glue::Answer};
use crate::{
    debug, icons, runner,
    unreal::{self, Action as UbtAction, Engine, EngineError, Project},
};

actions!(
    unreal,
    [
        SetUpCompletion,
        BuildEditor,
        BuildGame,
        CleanEditor,
        GenerateProjectFiles,
        LaunchEditor,
        DebugEditor,
        AttachToUnreal,
        AttachToProcess,
    ]
);

/// Palette commands; the Unreal ones only in an Unreal project.
pub fn commands(unreal_project: bool) -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    let mut c: Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> = Vec::new();
    if unreal_project {
        c.extend([
            ("Unreal: Set Up Code Completion", None, Box::new(SetUpCompletion) as Box<dyn Action>),
            ("Unreal: Build Editor", None, Box::new(BuildEditor)),
            ("Unreal: Build Game", None, Box::new(BuildGame)),
            ("Unreal: Clean Editor Build", None, Box::new(CleanEditor)),
            ("Unreal: Generate Project Files", None, Box::new(GenerateProjectFiles)),
            ("Unreal: Launch Editor", None, Box::new(LaunchEditor)),
            ("Unreal: Launch Editor with Debugger", None, Box::new(DebugEditor)),
            ("Debug: Attach to Unreal Editor or Game…", None, Box::new(AttachToUnreal)),
        ]);
    }
    c.push(("Debug: Attach to Process…", None, Box::new(AttachToProcess)));
    c
}

struct UnrealNotice;

/// What a UnrealBuildTool run QStar started is for.
#[derive(Clone, Debug, PartialEq)]
enum Run {
    Database,
    Other(String),
}

#[derive(Default)]
pub struct UnrealState {
    /// The project open in this window, if it's an Unreal one.
    pub project: Option<Project>,
    /// Its engine, once known (or picked).
    pub engine: Option<Engine>,
    /// Engines to pick from when the project names none.
    choices: Vec<Engine>,
    /// Why the engine wasn't found.
    error: Option<String>,
    /// Projects already offered code completion this session.
    offered: HashSet<PathBuf>,
    /// Problems from the last build, as diagnostics (source "UBT").
    pub problems: BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>>,
    /// The build log and compile database as last seen (modified, length).
    log_seen: Option<(SystemTime, u64)>,
    db_seen: Option<SystemTime>,
    /// UnrealBuildTool's own database as last converted, and as it last
    /// failed to convert (it may have been half written).
    ubt_seen: Option<(SystemTime, u64)>,
    ubt_failed: Option<(SystemTime, u64)>,
    /// How the last build in the log ended.
    pub result: Option<bool>,
    /// The run QStar started last, until its result is in.
    running: Option<Run>,
    /// Whether the clangd running now was started with the database.
    pub clangd_with_database: bool,
    watch: Option<Task<()>>,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The end of a log: build logs stay small, but never read more than this.
fn read_tail(path: &Path, max: u64) -> (String, bool) {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return (String::new(), true) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > max {
        let _ = f.seek(SeekFrom::Start(len - max));
    }
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    (String::from_utf8_lossy(&bytes).into_owned(), len <= max)
}

/// Problems and result of the latest run in the build log.
fn read_log(path: &Path) -> (Vec<unreal::Problem>, Option<bool>) {
    let (text, whole) = read_tail(path, 16 << 20);
    unreal::current_run(&text, whole).map(unreal::parse_log).unwrap_or_default()
}

fn diagnostic(p: &unreal::Problem) -> lsp_types::Diagnostic {
    let at = lsp_types::Position { line: p.line.saturating_sub(1), character: p.column.saturating_sub(1) };
    lsp_types::Diagnostic {
        range: lsp_types::Range { start: at, end: at },
        severity: Some(match p.severity {
            unreal::Severity::Error => lsp_types::DiagnosticSeverity::ERROR,
            unreal::Severity::Warning => lsp_types::DiagnosticSeverity::WARNING,
        }),
        source: Some("UBT".into()),
        message: p.message.clone(),
        ..Default::default()
    }
}

/// Files clangd handles.
fn is_c_family(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "inl" | "m" | "mm")
    )
}

impl Workspace {
    fn unreal_note(&self, n: Notification, window: &mut Window, cx: &mut App) {
        window.push_notification(n.title("Unreal Engine").id::<UnrealNotice>(), cx);
    }

    /// The editor language for `path`: Unreal headers (the project's and,
    /// from go to definition, the engine's) are C++.
    pub(super) fn language_of(&self, path: &Path) -> String {
        let lang = icons::language_for(path);
        let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        let in_project = self.unreal.project.as_ref().is_some_and(|p| path.starts_with(&p.dir))
            || self.unreal.engine.as_ref().is_some_and(|e| path.starts_with(&e.root));
        if in_project && matches!(ext.as_str(), "h" | "inl") { "cpp".into() } else { lang }
    }

    /// clangd's extra flags here: the project's compile database, once
    /// written.
    pub(super) fn unreal_clangd_args(&self) -> Vec<String> {
        match &self.unreal.project {
            Some(p) if p.database().is_file() => unreal::clangd_args(p),
            _ => Vec::new(),
        }
    }

    /// Every problem to show: the language servers' and the last build's.
    pub(super) fn all_problems(&self) -> BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>> {
        if self.unreal.problems.is_empty() {
            return self.diagnostics.clone();
        }
        let mut all = self.diagnostics.clone();
        for (path, list) in &self.unreal.problems {
            all.entry(path.clone()).or_default().extend(list.iter().cloned());
        }
        all
    }

    /// A folder was opened (before its language servers start).
    pub(super) fn unreal_on_root_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offered = std::mem::take(&mut self.unreal.offered);
        self.unreal = UnrealState { offered, ..Default::default() };
        let Some(root) = self.root(cx) else { return };
        if self.is_collab_copy(&root) {
            return;
        }
        let Some(project) = unreal::load(&root) else { return };
        match unreal::find_engine(&project.association, &project.dir, &unreal::Places::system()) {
            Ok(engine) => self.unreal.engine = Some(engine),
            Err(EngineError::Choose(list)) => self.unreal.choices = list,
            Err(e) => self.unreal.error = Some(e.message()),
        }
        log::info!(
            "unreal project {} (association {:?}): engine {:?}, targets {:?}",
            project.name,
            project.association,
            self.unreal.engine.as_ref().map(|e| e.root.display().to_string()),
            project.targets.iter().map(|t| &t.name).collect::<Vec<_>>()
        );
        self.unreal.log_seen = stamp(&project.build_log());
        self.unreal_sync_database(&project);
        self.unreal.db_seen = stamp(&project.database()).map(|s| s.0);
        // Problems from a build before QStar opened the folder.
        let (problems, result) = read_log(&project.build_log());
        self.unreal.result = result;
        self.set_build_problems(&problems);
        let offer = project.has_code() && !project.database().is_file() && self.unreal.offered.insert(project.dir.clone());
        let name = project.name.clone();
        self.unreal.project = Some(project);
        self.unreal_watch(window, cx);
        if let Some(err) = self.unreal.error.clone() {
            self.unreal_note(Notification::warning(err), window, cx);
        } else if offer && !std::env::args().any(|a| a.starts_with("--selftest")) {
            let engine = self.unreal.engine.as_ref().map(|e| e.label()).unwrap_or_else(|| "Unreal Engine".into());
            let ws = cx.weak_entity();
            let n = Notification::info(format!(
                "{name} is an {engine} project. Set up C++ code completion? Unreal's build tool writes each file's compile flags for clangd (about a minute the first time)."
            ))
            .autohide(false)
            .action(move |_, _, _| {
                let ws = ws.clone();
                Button::new("unreal-setup").small().primary().label("Set Up").on_click(move |_, window, cx| {
                    if let Some(ws) = ws.upgrade() {
                        ws.update(cx, |this, cx| this.unreal_set_up_completion(window, cx));
                    }
                })
            });
            self.unreal_note(n, window, cx);
        }
    }

    fn set_build_problems(&mut self, problems: &[unreal::Problem]) {
        use crate::util::Canonical as _;
        let mut map: BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>> = BTreeMap::new();
        let base = self.unreal.project.as_ref().map(|p| p.dir.clone());
        for p in problems {
            let path = if p.path.is_relative() { base.as_ref().map(|b| b.join(&p.path)).unwrap_or(p.path.clone()) } else { p.path.clone() };
            let path = path.canon().unwrap_or(path);
            map.entry(path).or_default().push(diagnostic(p));
        }
        self.unreal.problems = map;
    }

    /// Watch the build log (problems, results) and the compile database
    /// (restart clangd when it changes).
    fn unreal_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unreal.watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                smol::Timer::after(Duration::from_millis(700)).await;
                if this.update_in(cx, |this, window, cx| this.unreal_poll(window, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn unreal_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.unreal.project.clone() else { return };
        let log = stamp(&project.build_log());
        if log != self.unreal.log_seen {
            self.unreal.log_seen = log;
            let (problems, result) = read_log(&project.build_log());
            self.set_build_problems(&problems);
            if result.is_some() && result != self.unreal.result {
                self.unreal_finished(result == Some(true), window, cx);
            }
            self.unreal.result = result;
            cx.notify();
        }
        self.unreal_sync_database(&project);
        let db = stamp(&project.database()).map(|s| s.0);
        if db != self.unreal.db_seen {
            self.unreal.db_seen = db;
            if db.is_some() {
                self.unreal_restart_clangd(window, cx);
                self.unreal_note(Notification::success("Code completion is ready: clangd now uses the project's compile database and indexes the engine headers in the background."), window, cx);
            }
        }
    }

    /// Write clangd's database from UnrealBuildTool's when that is new.
    /// Done as soon as UnrealBuildTool writes it (and before any build
    /// QStar starts): the response files it points at change with the
    /// next build.
    fn unreal_sync_database(&mut self, project: &Project) {
        let ubt = stamp(&project.ubt_database());
        if ubt.is_none() || ubt == self.unreal.ubt_seen {
            return;
        }
        let ours = stamp(&project.database()).map(|s| s.0);
        if self.unreal.ubt_seen.is_none() && ours.is_some_and(|t| ubt.is_some_and(|u| t >= u.0)) {
            // Converted before QStar opened the folder.
            self.unreal.ubt_seen = ubt;
            return;
        }
        match unreal::convert_database(project) {
            Ok(n) => {
                log::info!("unreal: wrote {} ({n} files)", project.database().display());
                self.unreal.ubt_seen = ubt;
            }
            Err(e) if self.unreal.ubt_failed != ubt => {
                log::info!("unreal: {} not readable yet: {e}", project.ubt_database().display());
                self.unreal.ubt_failed = ubt;
            }
            Err(e) => {
                log::warn!("unreal: can't convert {}: {e}", project.ubt_database().display());
                self.unreal.ubt_seen = ubt;
            }
        }
    }

    /// A build in the log just ended.
    fn unreal_finished(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.unreal.running.take();
        let what = match &run {
            Some(Run::Other(label)) => label.clone(),
            Some(Run::Database) => "Writing the compile database".into(),
            None => "The Unreal build".into(),
        };
        let errors: usize = self
            .unreal
            .problems
            .values()
            .flatten()
            .filter(|d| d.severity == Some(lsp_types::DiagnosticSeverity::ERROR))
            .count();
        if ok {
            if run != Some(Run::Database) {
                self.unreal_note(Notification::success(format!("{what} succeeded.")), window, cx);
            }
            return;
        }
        let ws = cx.weak_entity();
        let text = match errors {
            0 => format!("{what} failed. The terminal has the details."),
            1 => format!("{what} failed with 1 error."),
            n => format!("{what} failed with {n} errors."),
        };
        let mut n = Notification::error(text);
        if errors > 0 {
            n = n.action(move |_, _, _| {
                let ws = ws.clone();
                Button::new("unreal-problems").small().label("Show Problems").on_click(move |_, _, cx| {
                    if let Some(ws) = ws.upgrade() {
                        ws.update(cx, |this, cx| {
                            this.terminal_visible = true;
                            this.bottom_tab = BottomTab::Problems;
                            cx.notify();
                        });
                    }
                })
            });
        }
        self.unreal_note(n, window, cx);
    }

    /// Start clangd again (with the database's flags) for open C/C++ files.
    fn unreal_restart_clangd(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<&'static str> = self.lsp.keys().copied().filter(|n| *n == "clangd").collect();
        for n in names {
            self.lsp.remove(n);
        }
        self.diagnostics.retain(|p, _| !is_c_family(p));
        let ids: Vec<u64> = self
            .buffers
            .iter_mut()
            .filter(|b| b.path.as_deref().is_some_and(is_c_family))
            .map(|b| {
                b.doc = None;
                b.id
            })
            .collect();
        for id in ids {
            self.attach_lsp(id, window, cx);
        }
    }

    /// Whether clangd is running with the project's compile database.
    pub(super) fn unreal_clangd_ready(&self) -> bool {
        matches!(self.lsp.get("clangd"), Some(LspEntry::Ready(_))) && self.unreal.clangd_with_database
    }

    /// Run `then` with the project and its engine, asking which engine when
    /// the project doesn't say and several are installed.
    fn with_engine(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Workspace, Project, Engine, &mut Window, &mut Context<Workspace>) + 'static,
    ) {
        let Some(project) = self.unreal.project.clone() else {
            self.unreal_note(Notification::info("Open a folder that has a .uproject file to use the Unreal commands."), window, cx);
            return;
        };
        if let Some(engine) = self.unreal.engine.clone() {
            then(self, project, engine, window, cx);
            return;
        }
        if !self.unreal.choices.is_empty() {
            let items = self.unreal.choices.iter().map(|e| (format!("{}  ·  {}", e.label(), e.root.display()), e.root.to_string_lossy().to_string())).collect();
            self.ask("Which Unreal Engine does this project use?", "No engines", items, false, move |this, answer, window, cx| {
                let Answer::Picked(root) = answer else { return };
                let Some(engine) = this.unreal.choices.iter().find(|e| e.root.to_string_lossy() == root.as_str()).cloned() else { return };
                this.unreal.engine = Some(engine.clone());
                then(this, project, engine, window, cx);
            }, window, cx);
            return;
        }
        let err = self.unreal.error.clone().unwrap_or_else(|| "No Unreal Engine found.".into());
        self.unreal_note(Notification::warning(err), window, cx);
    }

    /// Run an Unreal command in a new terminal in the project folder.
    fn unreal_run(&mut self, project: &Project, command: &unreal::Command, run: Option<Run>, window: &mut Window, cx: &mut Context<Self>) {
        // UnrealBuildTool writes its log and database here but won't make
        // the folders.
        let _ = std::fs::create_dir_all(project.ubt_database().parent().unwrap_or(&project.qstar_dir()));
        if run.is_some() {
            self.unreal_sync_database(project);
            // Build what's on screen.
            let dirty: Vec<usize> = self
                .buffers
                .iter()
                .enumerate()
                .filter(|(_, b)| b.dirty && b.path.as_deref().is_some_and(|p| p.starts_with(&project.dir)))
                .map(|(i, _)| i)
                .collect();
            for ix in dirty {
                self.save_buffer(ix, false, window, cx);
            }
            // A fresh log: the last build's problems go until this one's arrive.
            let _ = std::fs::remove_file(project.build_log());
            self.unreal.problems.clear();
            self.unreal.result = None;
            self.unreal.running = run;
        }
        let line = command.line(runner::Shell::LOCAL);
        let t = self.spawn_terminal(Some(project.dir.clone()), true, window, cx);
        t.update(cx, |t, _| t.run(&line, false));
        self.terminal_visible = true;
        self.bottom_tab = BottomTab::Terminal;
        cx.notify();
    }

    pub(super) fn unreal_set_up_completion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_engine(window, cx, |this, project, engine, window, cx| {
            let Some(target) = project.editor_target().cloned() else {
                this.unreal_note(Notification::info("This project has no C++ code yet (no Source/*Editor.Target.cs). Add a C++ class in the Unreal Editor first."), window, cx);
                return;
            };
            let cmd = unreal::clang_database(&engine, &project, &target.name, unreal::Host::THIS);
            this.unreal_run(&project, &cmd, Some(Run::Database), window, cx);
        });
    }

    fn unreal_build(&mut self, editor: bool, action: UbtAction, window: &mut Window, cx: &mut Context<Self>) {
        self.with_engine(window, cx, move |this, project, engine, window, cx| {
            let target = if editor { project.editor_target() } else { project.game_target() }.cloned();
            let Some(target) = target else {
                let kind = if editor { "an editor" } else { "a game" };
                this.unreal_note(Notification::info(format!("This project has no {kind} target in Source/*.Target.cs.")), window, cx);
                return;
            };
            let verb = if action == UbtAction::Clean { "Cleaning" } else { "Building" };
            let cmd = unreal::ubt(&engine, &project, &target.name, action, unreal::Host::THIS);
            this.unreal_run(&project, &cmd, Some(Run::Other(format!("{verb} {}", target.name))), window, cx);
        });
    }

    fn unreal_project_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_engine(window, cx, |this, project, engine, window, cx| {
            let cmd = unreal::project_files(&engine, &project, unreal::Host::THIS);
            this.unreal_run(&project, &cmd, Some(Run::Other("Generating project files".into())), window, cx);
        });
    }

    fn unreal_launch_editor(&mut self, debug: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_engine(window, cx, move |this, project, engine, window, cx| {
            let cmd = unreal::launch_editor(&engine, &project, unreal::Host::THIS);
            if debug {
                let plan = debug::launch_plan(&cmd.program, &cmd.args, &project.dir, engine.lldb_formatters().as_deref());
                this.dbg_run_plan(plan, cmd.program.clone(), window, cx);
            } else {
                this.unreal_run(&project, &cmd, None, window, cx);
            }
        });
    }

    /// Pick a running process and attach the debugger to it.
    fn unreal_pick_process(&mut self, only_unreal: bool, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.unreal.project.as_ref().map(|p| p.name.clone());
        let task = cx.background_spawn(async move { unreal::processes() });
        cx.spawn_in(window, async move |this, cx| {
            let all = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let me = std::process::id();
                let mut list: Vec<unreal::Process> = if only_unreal {
                    unreal::unreal_processes(&all, project.as_deref())
                } else {
                    let mut l: Vec<_> = all.into_iter().filter(|p| p.pid != me && p.pid > 1).collect();
                    l.sort_by_key(|p| (p.name.to_ascii_lowercase(), p.pid));
                    l
                };
                list.retain(|p| p.pid != me);
                if list.is_empty() {
                    let msg = if only_unreal {
                        "No Unreal Editor or game is running. Start one with Unreal: Launch Editor, or use Unreal: Launch Editor with Debugger."
                    } else {
                        "Couldn't list the running processes."
                    };
                    this.unreal_note(Notification::info(msg), window, cx);
                    return;
                }
                let items: Vec<(String, String)> = list
                    .iter()
                    .map(|p| {
                        let opened = p.command.split_whitespace().find(|w| w.ends_with(".uproject")).and_then(|w| Path::new(w).file_name()).map(|n| format!("  ·  {}", n.to_string_lossy())).unwrap_or_default();
                        (format!("{}{opened}  ·  pid {}", p.name, p.pid), p.pid.to_string())
                    })
                    .collect();
                this.ask("Attach the debugger to…", "No matching process", items, false, move |this, answer, window, cx| {
                    let Answer::Picked(pid) = answer else { return };
                    let Some(p) = list.iter().find(|p| p.pid.to_string() == pid) else { return };
                    this.unreal_attach(p.pid, &p.name, window, cx);
                }, window, cx);
            });
        })
        .detach();
    }

    /// Attach LLDB to `pid` (with Unreal's data formatters when this is an
    /// Unreal project).
    pub(super) fn unreal_attach(&mut self, pid: u32, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.unreal.project.as_ref().map(|p| p.dir.clone()).or_else(|| self.root(cx)).or_else(dirs::home_dir).unwrap_or_default();
        let formatters = self.unreal.engine.as_ref().and_then(|e| e.lldb_formatters());
        let plan = debug::attach_plan(pid, name, &cwd, formatters.as_deref());
        self.dbg_run_plan(plan, PathBuf::from(name), window, cx);
    }

    pub(super) fn unreal_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &SetUpCompletion, window, cx| this.unreal_set_up_completion(window, cx)))
            .on_action(cx.listener(|this, _: &BuildEditor, window, cx| this.unreal_build(true, UbtAction::Build, window, cx)))
            .on_action(cx.listener(|this, _: &BuildGame, window, cx| this.unreal_build(false, UbtAction::Build, window, cx)))
            .on_action(cx.listener(|this, _: &CleanEditor, window, cx| this.unreal_build(true, UbtAction::Clean, window, cx)))
            .on_action(cx.listener(|this, _: &GenerateProjectFiles, window, cx| this.unreal_project_files(window, cx)))
            .on_action(cx.listener(|this, _: &LaunchEditor, window, cx| this.unreal_launch_editor(false, window, cx)))
            .on_action(cx.listener(|this, _: &DebugEditor, window, cx| this.unreal_launch_editor(true, window, cx)))
            .on_action(cx.listener(|this, _: &AttachToUnreal, window, cx| this.unreal_pick_process(true, window, cx)))
            .on_action(cx.listener(|this, _: &AttachToProcess, window, cx| this.unreal_pick_process(false, window, cx)))
    }
}

// ---------------------------------------------------------------- self-test

/// Kills the editor the self-test started, however the test ends.
struct EditorGuard(Option<std::process::Child>);

impl Drop for EditorGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false)
}

impl Workspace {
    /// `qstar --selftest-unreal`: against the installed engine, writes a
    /// small C++ project, opens it, and drives the real features: the
    /// compile database and clangd completing a UCLASS, Build Editor, build
    /// errors (C++ and UHT) in Problems, attaching to a running editor and
    /// stopping at a breakpoint (detaching leaves it running), launching
    /// the editor under the debugger and plainly, project files, Build Game,
    /// and Clean, after which completion still works. Writes
    /// `qstar-unreal-report.txt` in the temp folder and quits.
    pub(super) fn unreal_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use gpui_kit::component::input::CompletionProvider as _;
        use std::time::Instant;
        use super::debug_glue::Status;

        let report_path = std::env::temp_dir().join("qstar-unreal-report.txt");
        let places = unreal::Places::system();
        let Some((id, _)) = unreal::installed(&places).into_iter().find(|(id, _)| id.chars().all(|c| c.is_ascii_digit() || c == '.')) else {
            let _ = std::fs::write(&report_path, "SKIP no Unreal Engine installed\n");
            window.dispatch_action(Box::new(super::Quit), cx);
            return;
        };
        let base = std::env::temp_dir().join(format!("qstar-unreal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("Unreal Projects").join("QGame");
        unreal::sample::write(&dir, &id).unwrap();
        let dir = dir.canon().unwrap();
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            async fn wait_for(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |this, _| f(this)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(250)).await;
                }
                false
            }
            let cpp = dir.join("Source/QGame/Private/Spinner.cpp");
            let header = dir.join("Source/QGame/Public/Spinner.h");

            // ------------------------------------------------ the project
            let (found, engine, commands, tasks) = this
                .update(cx, |this, cx| {
                    let commands: Vec<String> = this.commands(cx).iter().map(|c| c.label.to_string()).filter(|l| l.starts_with("Unreal:") || l.starts_with("Debug: Attach")).collect();
                    let tasks: Vec<String> = crate::tasks::detect(&dir).into_iter().map(|t| t.label).filter(|l| l.starts_with("Unreal:")).collect();
                    (this.unreal.project.as_ref().map(|p| p.name.clone()), this.unreal.engine.as_ref().map(|e| e.label()), commands, tasks)
                })
                .unwrap();
            report.push((found.as_deref() == Some("QGame") && engine.is_some(), format!("opening the folder finds QGame.uproject and its engine ({engine:?})")));
            report.push((commands.len() == 9, format!("the palette has the Unreal commands ({commands:?})")));
            report.push((tasks.iter().any(|t| t == "Unreal: Build QGameEditor") && tasks.iter().any(|t| t == "Unreal: Clean QGame"), format!("Run Task lists UnrealBuildTool tasks ({tasks:?})")));
            let _ = this.update_in(cx, |this, window, cx| this.open_path(header.clone(), window, cx));
            wait(300).await;
            let lang = this.update(cx, |this, _| this.buffers.iter().find(|b| b.path.as_deref() == Some(header.as_path())).map(|b| b.language.clone())).unwrap();
            let engine_lang = this
                .update(cx, |this, _| this.unreal.engine.as_ref().map(|e| this.language_of(&e.root.join("Engine/Source/Runtime/Engine/Classes/GameFramework/Actor.h"))))
                .unwrap();
            report.push((lang.as_deref() == Some("cpp") && engine_lang.as_deref() == Some("cpp"), format!("Spinner.h and the engine's Actor.h open as C++ ({lang:?}, {engine_lang:?})")));

            // ------------------------------------------- code completion
            let _ = this.update_in(cx, |this, window, cx| this.open_path(cpp.clone(), window, cx));
            wait(300).await;
            // The palette runs a command by dispatching its action from the
            // focused editor; do the same.
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(e) = this.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
                window.dispatch_action(Box::new(SetUpCompletion), cx);
            });
            let dispatched = wait_for(&this, cx, 5, |this| this.unreal.running == Some(Run::Database)).await;
            if !dispatched {
                let _ = this.update_in(cx, |this, window, cx| this.unreal_set_up_completion(window, cx));
            }
            report.push((dispatched, "the Set Up Code Completion command reaches its handler".into()));
            let started = Instant::now();
            let ready = wait_for(&this, cx, 600, |this| this.unreal_clangd_ready() && this.buffers.iter().any(|b| b.path.as_deref() == Some(cpp.as_path()) && b.doc.is_some())).await;
            let terminal = this.update(cx, |this, cx| this.terminals.last().map(|t| t.read(cx).title.to_string())).unwrap();
            report.push((ready && !dir.join("compile_commands.json").exists(), format!("Set Up Code Completion runs UnrealBuildTool in a terminal ({terminal:?}), writes Intermediate/QStar/compile_commands.json and restarts clangd with it ({:.0?})", started.elapsed())));
            // Completion through the editor's own provider, after `this->`.
            let complete = async |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, typed: &str| -> Vec<String> {
                let text = unreal::sample::SPINNER_CPP.replace("\tTicks++;", &format!("\tTicks++;\n\t{typed}"));
                let offset = text.find(typed).unwrap() + typed.len();
                let task = this
                    .update_in(cx, |this, window, cx| {
                        let b = this.buffers.iter().find(|b| b.path.as_deref() == Some(cpp.as_path()))?;
                        let (doc, editor) = (b.doc.clone()?, b.editor()?.clone());
                        editor.update(cx, |e, cx| e.replace_all(text.clone(), window, cx));
                        let rope = editor.read(cx).text().clone();
                        let trigger = lsp_types::CompletionContext { trigger_kind: lsp_types::CompletionTriggerKind::INVOKED, trigger_character: None };
                        Some(crate::lsp::Provider(doc).completions(&rope, offset, trigger, window, cx))
                    })
                    .ok()
                    .flatten();
                let Some(task) = task else { return Vec::new() };
                let done = smol::future::or(async { task.await.ok() }, async {
                    smol::Timer::after(Duration::from_secs(300)).await;
                    None
                })
                .await;
                let items = match done {
                    Some(lsp_types::CompletionResponse::Array(items)) => items,
                    Some(lsp_types::CompletionResponse::List(list)) => list.items,
                    None => Vec::new(),
                };
                items.into_iter().map(|i| i.filter_text.unwrap_or(i.label).trim().to_string()).collect()
            };
            // Until clangd has parsed the engine headers it answers with words
            // from the file; ask again (as typing does) until it has.
            let has = |l: &[String], w: &str| l.iter().any(|x| x == w);
            let started = Instant::now();
            let mut labels = Vec::new();
            while started.elapsed() < Duration::from_secs(300) {
                labels = complete(&this, cx, "this->").await;
                if has(&labels, "SetActorTickEnabled") {
                    break;
                }
                wait(2000).await;
            }
            report.push((
                has(&labels, "DegreesPerSecond") && has(&labels, "Ticks") && has(&labels, "SetActorTickEnabled"),
                format!("typing this-> in Spinner.cpp completes its UPROPERTYs and AActor's members, like SetActorTickEnabled ({} items, {:.0?} after the restart)", labels.len(), started.elapsed()),
            ));
            let labels = complete(&this, cx, "this->GetActorLoc").await;
            report.push((has(&labels, "GetActorLocation"), format!("…and engine methods: this->GetActorLoc → GetActorLocation ({:?})", &labels[..labels.len().min(5)])));
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(e) = this.buffers.iter().find(|b| b.path.as_deref() == Some(cpp.as_path())).and_then(|b| b.editor().cloned()) {
                    e.update(cx, |e, cx| e.replace_all(unreal::sample::SPINNER_CPP.to_string(), window, cx));
                }
            });
            // clangd reports nothing for a clean file, so put one known
            // error in Spinner.h (unsaved) and wait for it: then it must be
            // the only one.
            let header_errors = async |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext| -> Option<Vec<String>> {
                let set = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, text: String| {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.open_path(header.clone(), window, cx);
                        if let Some(e) = this.buffers.iter().find(|b| b.path.as_deref() == Some(header.as_path())).and_then(|b| b.editor().cloned()) {
                            e.update(cx, |e, cx| e.replace_all(text, window, cx));
                        }
                    });
                };
                let errors = |this: &Workspace| -> Vec<String> {
                    let list = this.diagnostics.get(&header).into_iter().flatten();
                    list.filter(|d| d.severity == Some(lsp_types::DiagnosticSeverity::ERROR)).map(|d| format!("{}: {}", d.range.start.line + 1, d.message)).collect()
                };
                // At file scope, after the class: an error inside it would
                // make clang give up on the class and report more.
                set(this, cx, format!("{}static_assert(false, \"QStarProbe\");\n", unreal::sample::SPINNER_H));
                let seen = wait_for(this, cx, 300, |this| errors(this).iter().any(|e| e.contains("QStarProbe"))).await;
                wait(1000).await;
                let found = this.update(cx, |this, _| errors(this)).unwrap_or_default();
                set(this, cx, unreal::sample::SPINNER_H.to_string());
                seen.then_some(found)
            };
            let errs = header_errors(&this, cx).await;
            report.push((
                errs.as_ref().is_some_and(|e| e.len() == 1),
                format!("Spinner.h parses cleanly: UCLASS, UPROPERTY and GENERATED_BODY resolve, and clangd reports only the error put in to check ({errs:?})"),
            ));

            // ------------------------------------------------------ build
            let build = async |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext| -> (Option<bool>, BTreeMap<PathBuf, Vec<lsp_types::Diagnostic>>, Duration) {
                let started = Instant::now();
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(e) = this.active_editor() {
                        e.update(cx, |e, cx| e.focus(window, cx));
                    }
                    window.dispatch_action(Box::new(BuildEditor), cx);
                });
                if !wait_for(this, cx, 5, |this| this.unreal.running.is_some()).await {
                    log::warn!("selftest: Build Editor didn't dispatch; calling it directly");
                    let _ = this.update_in(cx, |this, window, cx| this.unreal_build(true, UbtAction::Build, window, cx));
                }
                wait_for(this, cx, 1200, |this| this.unreal.result.is_some() && this.unreal.running.is_none()).await;
                this.update(cx, |this, _| (this.unreal.result, this.unreal.problems.clone(), started.elapsed())).unwrap()
            };
            let (result, problems, took) = build(&this, cx).await;
            report.push((result == Some(true) && problems.is_empty(), format!("Unreal: Build Editor builds QGameEditor with UnrealBuildTool ({result:?} in {took:.0?})")));

            // Edit the open files, as a person would; Build saves them first.
            let set_text = async |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: &Path, text: &str| {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_path(path.to_path_buf(), window, cx);
                    if let Some(e) = this.buffers.iter().find(|b| b.path.as_deref() == Some(path)).and_then(|b| b.editor().cloned()) {
                        e.update(cx, |e, cx| e.replace_all(text.to_string(), window, cx));
                    }
                });
                smol::Timer::after(Duration::from_millis(400)).await;
            };
            let bad_line = unreal::sample::line_of(unreal::sample::SPINNER_CPP, "Ticks++");
            set_text(&this, cx, &cpp, &unreal::sample::SPINNER_CPP.replace("Ticks++;", "Ticks += NotDeclaredAnywhere;")).await;
            let (result, problems, _) = build(&this, cx).await;
            let saved = std::fs::read_to_string(&cpp).unwrap_or_default().contains("NotDeclaredAnywhere");
            report.push((saved, "Build saves the edited Spinner.cpp first".into()));
            let row = problems.get(&cpp).and_then(|d| d.first()).map(|d| (d.range.start.line + 1, d.message.clone(), d.severity));
            let shown = this.update(cx, |this, _| this.all_problems().get(&cpp).map(|d| d.len()).unwrap_or(0) > 0 && this.diagnostic_counts().0 > 0).unwrap();
            report.push((
                result == Some(false) && row.as_ref().is_some_and(|(l, m, s)| *l == bad_line && m.contains("NotDeclaredAnywhere") && *s == Some(lsp_types::DiagnosticSeverity::ERROR)) && shown,
                format!("a C++ error fails the build and shows in Problems at Spinner.cpp:{bad_line} ({result:?}, {row:?}, in panel {shown})"),
            ));
            // Clicking the row opens the file at the line (what the row's click does).
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_path(cpp.clone(), window, cx);
                this.go_to(bad_line, 1, window, cx);
            });
            wait(300).await;
            let cursor = this.update(cx, |this, cx| this.active_editor().map(|e| e.read(cx).cursor_position().line + 1)).unwrap();
            report.push((cursor == Some(bad_line), format!("going to the problem puts the cursor on line {bad_line} ({cursor:?})")));
            set_text(&this, cx, &cpp, unreal::sample::SPINNER_CPP).await;

            let uht_line = unreal::sample::line_of(unreal::sample::SPINNER_H, "int32 Ticks = 0;") + 3;
            set_text(&this, cx, &header, &unreal::sample::SPINNER_H.replace("\tint32 Ticks = 0;\n", "\tint32 Ticks = 0;\n\n\tUPROPERTY()\n\tFNotAType Broken;\n")).await;
            let (result, problems, _) = build(&this, cx).await;
            let row = problems.get(&header).and_then(|d| d.first()).map(|d| (d.range.start.line + 1, d.message.clone()));
            report.push((result == Some(false) && row.as_ref().is_some_and(|(l, _)| *l == uht_line), format!("an Unreal Header Tool error shows in Problems at Spinner.h:{uht_line} ({result:?}, {row:?})")));
            set_text(&this, cx, &header, unreal::sample::SPINNER_H).await;
            let (result, problems, _) = build(&this, cx).await;
            report.push((result == Some(true) && problems.is_empty(), format!("fixed, it builds again and Problems clears ({result:?}, {} left)", problems.len())));

            // ------------------------------------------------- debugging
            let engine = this.update(cx, |this, _| this.unreal.engine.clone()).unwrap().unwrap();
            let uproject = dir.join("QGame.uproject");
            let beat = unreal::sample::line_of(unreal::sample::SPINNER_CPP, "// heartbeat");
            let _ = this.update_in(cx, |this, window, cx| this.open_path(cpp.clone(), window, cx));
            wait(300).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(id) = this.buffers.iter().find(|b| b.path.as_deref() == Some(cpp.as_path())).map(|b| b.id) {
                    this.dbg_toggle_breakpoint(id, beat - 1, cx);
                }
            });
            let headless = ["-nullrhi", "-nosplash", "-unattended", "-nosound", "-NoLiveCoding"].map(String::from);
            let editor = std::process::Command::new(engine.editor(unreal::Host::THIS))
                .arg(&uproject)
                .args(&headless)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            let guard = EditorGuard(editor.ok());
            let pid = guard.0.as_ref().map(|c| c.id()).unwrap_or(0);
            // The picker's list: this editor, found by name.
            let mut listed = Vec::new();
            for _ in 0..120 {
                listed = unreal::unreal_processes(&unreal::processes(), Some("QGame"));
                if listed.iter().any(|p| p.pid == pid) {
                    break;
                }
                wait(500).await;
            }
            let entry = listed.iter().find(|p| p.pid == pid).cloned();
            report.push((entry.as_ref().is_some_and(|p| p.name == "UnrealEditor" && p.command.contains("QGame.uproject")), format!("the attach picker lists the running editor ({entry:?})")));
            // Let it load the project's module, then attach.
            wait(20_000).await;
            let paused_at = |this: &Workspace| -> Option<(String, u32)> {
                let s = this.debug.session.as_ref()?;
                if !matches!(s.status, Status::Paused(_)) {
                    return None;
                }
                let f = s.frames.iter().find(|f| Some(f.id) == s.frame)?;
                Some((f.path.as_ref()?.file_name()?.to_string_lossy().to_string(), f.line))
            };
            let _ = this.update_in(cx, |this, window, cx| this.unreal_attach(pid, "UnrealEditor", window, cx));
            let stopped = wait_for(&this, cx, 600, |this| paused_at(this).is_some()).await;
            let at = this.update(cx, |this, _| paused_at(this)).unwrap();
            let tail = this.update(cx, |this, _| this.debug.console.iter().rev().take(8).map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
            report.push((stopped && at == Some(("Spinner.cpp".into(), beat)), format!("attaching to the running editor stops at the breakpoint in Spinner.cpp:{beat} ({at:?}) {}", if stopped { String::new() } else { format!("{tail:?}") })));
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::debug_glue::StopDebugging), cx));
            let detached = wait_for(&this, cx, 30, |this| this.debug.session.is_none()).await;
            wait(2000).await;
            let still = alive(pid);
            report.push((detached && still, format!("stopping detaches and the editor keeps running (detached {detached}, running {still})")));
            drop(guard);

            let mut args = vec![uproject.to_string_lossy().to_string()];
            args.extend(headless.iter().cloned());
            let program = engine.editor(unreal::Host::THIS);
            let _ = this.update_in(cx, |this, window, cx| {
                let plan = debug::launch_plan(&program, &args, &dir, engine.lldb_formatters().as_deref());
                this.dbg_run_plan(plan, program.clone(), window, cx);
            });
            // With a debugger attached, Unreal breaks on failed ensures; go on
            // past those, as a person would with F5.
            let mut other_stops = Vec::new();
            let mut stopped = false;
            for _ in 0..10 {
                stopped = wait_for(&this, cx, 900, |this| paused_at(this).is_some()).await;
                let at = this.update(cx, |this, _| paused_at(this)).unwrap();
                if !stopped || at.as_ref().is_some_and(|(f, _)| f == "Spinner.cpp") {
                    break;
                }
                let reason = this.update(cx, |this, _| this.debug.session.as_ref().map(|s| format!("{:?}", s.status))).unwrap();
                other_stops.push(format!("{at:?} {}", reason.unwrap_or_default()));
                let _ = this.update_in(cx, |this, window, cx| this.dbg_start_or_continue(window, cx));
                wait(1000).await;
            }
            log::info!("selftest: stops before the breakpoint: {other_stops:?}");
            let at = this.update(cx, |this, _| paused_at(this)).unwrap();
            let delta = this.update(cx, |this, _| this.debug.session.as_ref().and_then(|s| s.vars.values().flatten().find(|v| v.name == "DeltaTime").map(|v| v.value.clone()))).unwrap();
            report.push((stopped && at == Some(("Spinner.cpp".into(), beat)), format!("Launch Editor with Debugger stops at the same breakpoint ({at:?}, DeltaTime {delta:?}; continued past {other_stops:?})")));
            let _ = this.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(super::debug_glue::StopDebugging), cx));
            let ended = wait_for(&this, cx, 30, |this| this.debug.session.is_none()).await;
            wait(3000).await;
            let left = unreal::unreal_processes(&unreal::processes(), Some("QGame")).into_iter().filter(|p| p.command.contains(&*uproject.to_string_lossy())).count();
            report.push((ended && left == 0, format!("stopping that session ends the editor (ended {ended}, left running {left})")));

            // ------------------------------------------- the other commands
            // Each from the palette (its action, from the focused editor),
            // until its UnrealBuildTool run reports a result.
            let run = async |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, action: Box<dyn Action>, secs: u64| -> (bool, Option<bool>, Duration) {
                let started = Instant::now();
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(e) = this.active_editor() {
                        e.update(cx, |e, cx| e.focus(window, cx));
                    }
                    window.dispatch_action(action, cx);
                });
                let dispatched = wait_for(this, cx, 5, |this| this.unreal.running.is_some()).await;
                wait_for(this, cx, secs, |this| this.unreal.result.is_some() && this.unreal.running.is_none()).await;
                (dispatched, this.update(cx, |this, _| this.unreal.result).unwrap(), started.elapsed())
            };
            // Launch Editor: the editor opens on the project (then closes).
            let terminals = this.update(cx, |this, _| this.terminals.len()).unwrap();
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(e) = this.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
                window.dispatch_action(Box::new(LaunchEditor), cx);
            });
            let mut opened = Vec::new();
            for _ in 0..120 {
                opened = unreal::unreal_processes(&unreal::processes(), Some("QGame")).into_iter().filter(|p| p.command.contains(&*uproject.to_string_lossy())).collect();
                if !opened.is_empty() {
                    break;
                }
                wait(500).await;
            }
            let new_terminal = this.update(cx, |this, _| this.terminals.len() > terminals).unwrap();
            report.push((opened.len() == 1 && opened[0].name == "UnrealEditor" && new_terminal, format!("Unreal: Launch Editor opens the editor on QGame.uproject from a terminal ({opened:?})")));
            wait(5000).await;
            for p in &opened {
                let _ = std::process::Command::new("kill").arg(p.pid.to_string()).status();
            }
            for _ in 0..60 {
                if opened.iter().all(|p| !alive(p.pid)) {
                    break;
                }
                wait(500).await;
            }
            for p in opened.iter().filter(|p| alive(p.pid)) {
                let _ = std::process::Command::new("kill").args(["-9", &p.pid.to_string()]).status();
            }

            let (dispatched, result, took) = run(&this, cx, Box::new(GenerateProjectFiles), 600).await;
            let workspaces: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".xcworkspace") || n.ends_with(".sln")).collect();
            report.push((dispatched && result == Some(true) && !workspaces.is_empty(), format!("Unreal: Generate Project Files writes {workspaces:?} ({result:?} in {took:.0?})")));

            let (dispatched, result, took) = run(&this, cx, Box::new(BuildGame), 3600).await;
            let game = dir.join("Binaries").join(unreal::Host::THIS.ubt_name());
            let built: Vec<String> = std::fs::read_dir(&game).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("QGame") && !n.contains("Editor")).collect();
            report.push((dispatched && result == Some(true) && !built.is_empty(), format!("Unreal: Build Game builds the QGame target ({built:?}, {result:?} in {took:.0?})")));

            // Clean deletes the response files UnrealBuildTool's database
            // points at; completion goes on from QStar's copy.
            let ubt_db = std::fs::read_to_string(dir.join("Intermediate/QStar/UBT/compile_commands.json")).unwrap_or_default();
            let referenced: Vec<PathBuf> = serde_json::from_str::<Vec<serde_json::Value>>(&ubt_db)
                .unwrap_or_default()
                .iter()
                .flat_map(|e| unreal::split_args(e["command"].as_str().unwrap_or_default()))
                .filter_map(|a| a.strip_prefix('@').map(PathBuf::from))
                .collect();
            let (dispatched, result, took) = run(&this, cx, Box::new(CleanEditor), 600).await;
            let gone = !referenced.is_empty() && referenced.iter().all(|p| !p.exists());
            report.push((dispatched && result == Some(true) && gone, format!("Unreal: Clean Editor cleans QGameEditor and deletes the {} response files UnrealBuildTool's database names ({result:?} in {took:.0?})", referenced.len())));
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_path(header.clone(), window, cx);
                this.open_path(cpp.clone(), window, cx);
                this.unreal_restart_clangd(window, cx);
            });
            wait_for(&this, cx, 120, |this| this.unreal_clangd_ready() && this.buffers.iter().any(|b| b.path.as_deref() == Some(cpp.as_path()) && b.doc.is_some())).await;
            let started = Instant::now();
            let mut labels = Vec::new();
            while started.elapsed() < Duration::from_secs(300) {
                labels = complete(&this, cx, "this->").await;
                if has(&labels, "SetActorTickEnabled") {
                    break;
                }
                wait(2000).await;
            }
            report.push((
                has(&labels, "DegreesPerSecond") && has(&labels, "SetActorTickEnabled"),
                format!("after the Clean, a fresh clangd still completes this-> ({} items, {:.0?})", labels.len(), started.elapsed()),
            ));
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(e) = this.buffers.iter().find(|b| b.path.as_deref() == Some(cpp.as_path())).and_then(|b| b.editor().cloned()) {
                    e.update(cx, |e, cx| e.replace_all(unreal::sample::SPINNER_CPP.to_string(), window, cx));
                }
            });
            let errs = header_errors(&this, cx).await;
            report.push((errs.as_ref().is_some_and(|e| e.len() == 1), format!("…and Spinner.h still parses cleanly ({errs:?})")));

            // The checks put the files back as they were; save them so
            // quitting doesn't stop to ask.
            let _ = this.update_in(cx, |this, window, cx| {
                let dirty: Vec<usize> = this.buffers.iter().enumerate().filter(|(_, b)| b.dirty).map(|(i, _)| i).collect();
                for ix in dirty {
                    this.save_buffer(ix, false, window, cx);
                }
            });
            wait(500).await;

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(&report_path, out);
            if failed == 0 {
                let _ = std::fs::remove_dir_all(&base);
            }
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
