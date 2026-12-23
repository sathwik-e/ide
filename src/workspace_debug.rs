//! The debugger: breakpoints in the gutter, F5 to debug the current file,
//! stepping, the call stack, variables and a debug console with expression
//! evaluation. Talks to debug adapters over DAP (see `crate::dap`) chosen by
//! `crate::debug`.

use crate::util::Canonical as _;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{
        EditorState, GutterClick, GutterDecoration, GutterDecorationCollection, Input, InputEvent, InputState,
        RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, RopeExt as _,
    },
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use gpui_kit::base::Disableable as _;
use gpui_kit::component::WindowExt as _;
use serde_json::{Value, json};

use super::{BottomTab, Workspace};
use crate::{
    dap::{self, Incoming},
    debug::{self, Adapter, Missing, Plan},
    settings::BreakpointMeta,
};

actions!(
    debugger,
    [
        StartDebugging,
        StopDebugging,
        RestartDebugging,
        PauseDebugging,
        StepOver,
        StepInto,
        StepOut,
        ToggleBreakpoint,
        RemoveAllBreakpoints,
        ShowDebug,
        AddConditionalBreakpoint,
        AddLogpoint,
        EditBreakpoint,
        RunToCursor,
        AddWatch,
        SelectAndStartDebugging,
    ]
);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("f5", StartDebugging, None),
        KeyBinding::new("shift-f5", StopDebugging, None),
        KeyBinding::new(crate::util::shortcut("cmd-shift-f5"), RestartDebugging, None),
        KeyBinding::new("f6", PauseDebugging, None),
        KeyBinding::new("f10", StepOver, None),
        KeyBinding::new("f11", StepInto, None),
        KeyBinding::new("shift-f11", StepOut, None),
        KeyBinding::new("f9", ToggleBreakpoint, None),
    ]
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Debug: Start / Continue", Some("f5"), Box::new(StartDebugging)),
        ("Debug: Stop", Some("shift-f5"), Box::new(StopDebugging)),
        ("Debug: Restart", Some("cmd-shift-f5"), Box::new(RestartDebugging)),
        ("Debug: Pause", Some("f6"), Box::new(PauseDebugging)),
        ("Debug: Step Over", Some("f10"), Box::new(StepOver)),
        ("Debug: Step Into", Some("f11"), Box::new(StepInto)),
        ("Debug: Step Out", Some("shift-f11"), Box::new(StepOut)),
        ("Debug: Toggle Breakpoint", Some("f9"), Box::new(ToggleBreakpoint)),
        ("Debug: Remove All Breakpoints", None, Box::new(RemoveAllBreakpoints)),
        ("Debug: Show Panel", None, Box::new(ShowDebug)),
        ("Debug: Add Conditional Breakpoint…", None, Box::new(AddConditionalBreakpoint)),
        ("Debug: Add Logpoint…", None, Box::new(AddLogpoint)),
        ("Debug: Edit Breakpoint…", None, Box::new(EditBreakpoint)),
        ("Debug: Run to Cursor", None, Box::new(RunToCursor)),
        ("Debug: Add Watch Expression…", None, Box::new(AddWatch)),
        ("Debug: Select and Start Debugging", None, Box::new(SelectAndStartDebugging)),
    ]
}

const BREAKPOINT: u32 = 0xe5484d;
/// A breakpoint with a condition or hit count.
const CONDITIONAL: u32 = 0xd0559f;
/// A logpoint: logs instead of pausing.
const LOGPOINT: u32 = 0x4c9fd6;

/// One of a breakpoint's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BpSetting {
    Condition,
    Hit,
    Log,
}

/// A breakpoint: its 1-based line and settings.
pub type Bp = (u32, BreakpointMeta);

fn bp_color(meta: &BreakpointMeta) -> Hsla {
    rgb(if meta.log.is_some() {
        LOGPOINT
    } else if meta.condition.is_some() || meta.hit.is_some() {
        CONDITIONAL
    } else {
        BREAKPOINT
    }).into()
}

/// How a breakpoint's settings read in the Breakpoints list.
pub fn bp_summary(meta: &BreakpointMeta) -> String {
    let mut parts = Vec::new();
    if let Some(c) = &meta.condition {
        parts.push(crate::i18n::tr("when {}").replacen("{}", c, 1));
    }
    if let Some(h) = &meta.hit {
        parts.push(crate::i18n::tr("hit {}").replacen("{}", h, 1));
    }
    if let Some(l) = &meta.log {
        parts.push(crate::i18n::tr("log {}").replacen("{}", l, 1));
    }
    parts.join(" · ")
}
const EXEC: u32 = 0xf5a524;
/// Console lines kept.
const CONSOLE_LIMIT: usize = 5000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineKind {
    Out,
    Err,
    Info,
    Input,
    Result,
}

/// Per text buffer: breakpoint dots and the current-line marks.
pub struct Marks {
    bp: GutterDecorationCollection,
    /// Each dot's settings, in the dots' order.
    meta: Vec<BreakpointMeta>,
    exec_gutter: GutterDecorationCollection,
    exec_line: RangeDecorationCollection,
}

impl Marks {
    /// The highlighted current-line range(s), for tests.
    pub fn exec_line_ranges(&self, cx: &App) -> Vec<std::ops::Range<usize>> {
        self.exec_line.get_ranges(cx)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Building,
    Starting,
    Running,
    Paused(String),
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<PathBuf>,
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub value: String,
    pub ty: Option<String>,
    pub reference: i64,
}

pub struct Session {
    pub name: &'static str,
    pub file: PathBuf,
    plan: Plan,
    /// Every connection; the first is the root, later ones are child
    /// sessions (js-debug runs the program in one).
    clients: Vec<Arc<dap::Client>>,
    caps: HashMap<u64, Value>,
    /// The connection whose threads and stack are shown.
    active: Option<Arc<dap::Client>>,
    pub status: Status,
    threads: Vec<(i64, String)>,
    thread: Option<i64>,
    pub frames: Vec<Frame>,
    pub frame: Option<i64>,
    scopes: Vec<(String, i64)>,
    pub vars: HashMap<i64, Vec<Var>>,
    open: HashSet<i64>,
    server: Option<std::process::Child>,
    /// Java's language server, which hosts the debugger; stopped after the
    /// adapters (when the session drops).
    jdtls: Option<Arc<crate::lsp::LspClient>>,
    /// Held open so the adapter server exits if QStar goes away.
    server_stdin: Option<std::process::ChildStdin>,
    port: Option<u16>,
    /// Bumped on each stop, so late replies for an old stop are dropped.
    stop_gen: u64,
    /// Run to Cursor's one-time stop, until the program next stops.
    run_to: Option<(PathBuf, u32)>,
    /// Watch expressions' values at this stop: (value, children reference)
    /// or the error.
    pub watch: HashMap<String, Result<(String, i64), String>>,
}

impl Drop for Session {
    /// However the session goes away (stopped, window closed, QStar
    /// quitting, replaced by a new one): ask each adapter to end the program
    /// (waiting a moment at most), then stop the adapters.
    fn drop(&mut self) {
        let clients = std::mem::take(&mut self.clients);
        self.active = None;
        let open: Vec<&Arc<dap::Client>> = clients.iter().rev().filter(|c| !c.is_closed()).collect();
        // A process QStar attached to keeps running.
        let terminate = self.plan.request != "attach";
        if !open.is_empty() {
            let deadline = std::time::Instant::now() + Duration::from_millis(400);
            for c in open {
                let rx = c.request("disconnect", json!({ "restart": false, "terminateDebuggee": terminate }));
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                smol::block_on(smol::future::or(
                    async {
                        let _ = rx.recv().await;
                    },
                    async {
                        smol::Timer::after(left).await;
                    },
                ));
            }
        }
        for c in &clients {
            c.kill();
        }
        if let Some(mut s) = self.server.take() {
            let _ = s.kill();
            let _ = s.wait();
        }
        self.server_stdin = None;
    }
}

#[derive(Default)]
pub struct DebugState {
    /// Open editors hold their breakpoints as gutter marks that follow
    /// edits; other files' are in the shared session (`breakpoints`).
    pub marks: HashMap<u64, Marks>,
    pub session: Option<Session>,
    /// Breakpoints the adapter couldn't place: (file, line).
    pub unverified: HashSet<(PathBuf, u32)>,
    pub console: Vec<(LineKind, String)>,
    pub console_scroll: UniformListScrollHandle,
    /// What's missing to debug, offered with an Install button.
    pub missing: Option<Missing>,
    pub busy: Option<String>,
    repl: Option<Entity<InputState>>,
    next_client: u64,
    session_gen: u64,
}

/// A Python-like short label for a stop reason.
fn reason_label(reason: &str, description: Option<&str>) -> String {
    if let Some(d) = description.filter(|d| !d.is_empty()) {
        return d.to_string();
    }
    match reason {
        "breakpoint" | "function breakpoint" | "data breakpoint" => "Paused on breakpoint".into(),
        "step" => "Paused after step".into(),
        "exception" => "Paused on exception".into(),
        "pause" => "Paused".into(),
        "entry" => "Paused on entry".into(),
        other => format!("Paused ({other})"),
    }
}

impl Workspace {
    // -------------------------------------------------------- breakpoints

    /// Wire breakpoints into a new text editor (called from `ext_attach`).
    pub(super) fn dbg_attach(&mut self, id: u64, editor: &Entity<EditorState>, language: &str, path: Option<&Path>, cx: &mut Context<Self>) {
        let debuggable = path.is_some() && debug::supports(language);
        let ws = cx.weak_entity();
        let hover: Hsla = rgb(BREAKPOINT).into();
        let marks = editor.update(cx, |e, cx| {
            let marks = Marks {
                bp: e.create_gutter_decorations_collection(Vec::new(), cx),
                meta: Vec::new(),
                exec_gutter: e.create_gutter_decorations_collection(Vec::new(), cx),
                exec_line: e.create_range_decorations_collection(Vec::new(), cx),
            };
            if debuggable {
                e.set_gutter_decorations_width(px(14.), cx);
                e.set_gutter_hover_dot(Some(hover.opacity(0.35)), cx);
            }
            e.set_gutter_click_handler(Some(std::rc::Rc::new(move |click: GutterClick, window: &mut Window, cx: &mut App| {
                if let Some(ws) = ws.upgrade() {
                    ws.update(cx, |this, cx| this.on_gutter_click(id, click, window, cx));
                }
            })));
            marks
        });
        self.debug.marks.insert(id, marks);
        let saved = path.map(|p| self.dbg_stored(p)).filter(|b| !b.is_empty());
        if let Some(bps) = saved {
            self.dbg_set_marks(id, &bps, cx);
        }
    }

    /// Keep a closing editor's breakpoints by line number.
    pub(super) fn dbg_detach(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(path) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.path.clone())
            && self.debug.marks.contains_key(&id)
        {
            let bps = self.dbg_editor_bps(id, cx);
            self.dbg_store(path, bps);
        }
        self.debug.marks.remove(&id);
    }

    /// `path`'s breakpoints as last stored.
    fn dbg_stored(&self, path: &Path) -> Vec<Bp> {
        let session = self.session.borrow();
        let meta = session.breakpoint_meta.get(path);
        session
            .breakpoints
            .get(path)
            .map(|lines| lines.iter().map(|l| (*l, meta.and_then(|m| m.get(l)).cloned().unwrap_or_default())).collect())
            .unwrap_or_default()
    }

    /// Remember `path`'s breakpoints in the session shared by all windows
    /// (one file at a time, so windows don't overwrite each other).
    fn dbg_store(&mut self, path: PathBuf, bps: Vec<Bp>) {
        let lines: Vec<u32> = bps.iter().map(|b| b.0).collect();
        let meta: BTreeMap<u32, BreakpointMeta> = bps.into_iter().filter(|b| !b.1.is_plain()).collect();
        let mut session = self.session.borrow_mut();
        let mut changed = if lines.is_empty() {
            session.breakpoints.remove(&path).is_some()
        } else {
            session.breakpoints.insert(path.clone(), lines.clone()) != Some(lines)
        };
        changed |= if meta.is_empty() {
            session.breakpoint_meta.remove(&path).is_some()
        } else {
            session.breakpoint_meta.insert(path, meta.clone()) != Some(meta)
        };
        if changed {
            session.save();
        }
    }

    /// An open editor's breakpoints, where its dots are now (they follow
    /// edits, and each keeps its settings).
    fn dbg_editor_bps(&self, id: u64, cx: &App) -> Vec<Bp> {
        let (Some(marks), Some(editor)) = (self.debug.marks.get(&id), self.buffers.iter().find(|b| b.id == id).and_then(|b| b.editor())) else {
            return Vec::new();
        };
        let text = editor.read(cx).text();
        let mut bps: Vec<Bp> = marks
            .bp
            .get_ranges(cx)
            .into_iter()
            .enumerate()
            .map(|(i, r)| (text.offset_to_point(r.start.min(text.len())).row as u32 + 1, marks.meta.get(i).cloned().unwrap_or_default()))
            .collect();
        // Dots never pass each other; two that met on one line (the lines
        // between them deleted) become one, keeping any settings.
        bps.sort_by_key(|b| b.0);
        let mut out: Vec<Bp> = Vec::with_capacity(bps.len());
        for bp in bps {
            match out.last_mut() {
                Some(last) if last.0 == bp.0 => {
                    if last.1.is_plain() {
                        last.1 = bp.1;
                    }
                }
                _ => out.push(bp),
            }
        }
        out
    }

    fn dbg_set_marks(&mut self, id: u64, bps: &[Bp], cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let Some(editor) = b.editor().cloned() else { return };
        let path = b.path.clone();
        let text = editor.read(cx).text().clone();
        let active = self.debug.session.is_some();
        let mut kept: Vec<Bp> = bps.iter().filter(|b| b.0 >= 1 && (b.0 as usize) <= text.lines_len()).cloned().collect();
        kept.sort_by_key(|b| b.0);
        kept.dedup_by_key(|b| b.0);
        let marks: Vec<GutterDecoration> = kept
            .iter()
            .map(|(l, meta)| {
                let start = text.line_start_offset(*l as usize - 1);
                let end = (start + 1).min(text.len()).max(start);
                let unverified = active && path.as_ref().is_some_and(|p| self.debug.unverified.contains(&(p.clone(), *l)));
                let mark = GutterDecoration::new(start..end).with_color(bp_color(meta));
                if unverified { mark.with_ring() } else { mark.with_dot() }
            })
            .collect();
        if let Some(m) = self.debug.marks.get_mut(&id) {
            m.bp.set(marks, cx);
            m.meta = kept.into_iter().map(|b| b.1).collect();
        }
        cx.notify();
    }

    /// The open editor showing `path` with breakpoint marks, if any.
    fn dbg_editor_for(&self, path: &Path) -> Option<u64> {
        self.buffers
            .iter()
            .find(|b| b.path.as_deref() == Some(path) && self.debug.marks.contains_key(&b.id) && b.editor().is_some())
            .map(|b| b.id)
    }

    /// `path`'s breakpoints: from its editor if open, else stored.
    pub(super) fn dbg_bps(&self, path: &Path, cx: &App) -> Vec<Bp> {
        match self.dbg_editor_for(path) {
            Some(id) => self.dbg_editor_bps(id, cx),
            None => self.dbg_stored(path),
        }
    }

    /// Breakpoint lines for `path`.
    pub(super) fn dbg_lines(&self, path: &Path, cx: &App) -> Vec<u32> {
        self.dbg_bps(path, cx).into_iter().map(|b| b.0).collect()
    }

    /// Every file with breakpoints, and its breakpoints.
    fn dbg_all(&self, cx: &App) -> BTreeMap<PathBuf, Vec<Bp>> {
        let mut all: BTreeMap<PathBuf, Vec<Bp>> = self.session.borrow().breakpoints.keys().map(|p| (p.clone(), self.dbg_stored(p))).collect();
        for b in &self.buffers {
            if let (Some(path), true) = (&b.path, self.debug.marks.contains_key(&b.id)) {
                let bps = self.dbg_editor_bps(b.id, cx);
                if bps.is_empty() {
                    all.remove(path);
                } else {
                    all.insert(path.clone(), bps);
                }
            }
        }
        all
    }

    /// Add, change or remove the breakpoint on `path`'s 1-based `line`:
    /// `change` gets its settings (None: no breakpoint there) and returns
    /// the new ones (None: remove it).
    pub(super) fn dbg_modify(&mut self, path: &Path, line: u32, change: impl FnOnce(Option<BreakpointMeta>) -> Option<BreakpointMeta>, cx: &mut Context<Self>) {
        let id = self.dbg_editor_for(path);
        let mut bps = match id {
            Some(id) => self.dbg_editor_bps(id, cx),
            None => self.dbg_stored(path),
        };
        let pos = bps.iter().position(|b| b.0 == line);
        match (pos, change(pos.map(|p| bps[p].1.clone()))) {
            (Some(p), Some(meta)) => bps[p].1 = meta,
            (Some(p), None) => {
                bps.remove(p);
            }
            (None, Some(meta)) => {
                bps.push((line, meta));
                bps.sort_by_key(|b| b.0);
            }
            (None, None) => return,
        }
        self.debug.unverified.remove(&(path.to_path_buf(), line));
        if let Some(id) = id {
            self.dbg_set_marks(id, &bps, cx);
        }
        self.dbg_store(path.to_path_buf(), bps);
        self.dbg_send_breakpoints(path, cx);
        cx.notify();
    }

    /// F9 or a click in the gutter's dot lane.
    pub(super) fn dbg_toggle_breakpoint(&mut self, id: u64, line0: u32, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.iter().find(|b| b.id == id) else { return };
        let Some(path) = b.path.clone() else { return };
        if !debug::supports(&b.language) {
            return;
        }
        self.dbg_modify(&path, line0 + 1, |old| if old.is_some() { None } else { Some(BreakpointMeta::default()) }, cx);
    }

    /// The focused file and the cursor's 1-based line, where it can have
    /// breakpoints.
    fn dbg_cursor(&self, cx: &App) -> Option<(PathBuf, u32)> {
        let b = self.active.and_then(|ix| self.buffers.get(ix))?;
        if !debug::supports(&b.language) {
            return None;
        }
        let line = b.editor()?.read(cx).cursor_position().line + 1;
        Some((b.path.clone()?, line))
    }

    fn dbg_toggle_at_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let Some(editor) = self.buffers[ix].editor().cloned() else { return };
        let id = self.buffers[ix].id;
        let line = editor.read(cx).cursor_position().line;
        self.dbg_toggle_breakpoint(id, line, cx);
    }

    fn dbg_remove_all(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self.dbg_all(cx).into_keys().collect();
        let ids: Vec<u64> = self.debug.marks.keys().copied().collect();
        for id in ids {
            self.dbg_set_marks(id, &[], cx);
        }
        self.debug.unverified.clear();
        {
            let mut session = self.session.borrow_mut();
            session.breakpoints.clear();
            session.breakpoint_meta.clear();
            session.save();
        }
        for f in files {
            self.dbg_send_breakpoints(&f, cx);
        }
        cx.notify();
    }

    /// After a save, the adapter gets the breakpoints where they are now.
    pub(super) fn dbg_saved(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(path) = self.buffers.iter().find(|b| b.id == id).and_then(|b| b.path.clone()) else { return };
        if self.debug.marks.contains_key(&id) {
            let bps = self.dbg_editor_bps(id, cx);
            self.dbg_store(path.clone(), bps);
        }
        self.dbg_send_breakpoints(&path, cx);
    }

    /// `path`'s breakpoints as the adapter should have them: with a Run to
    /// Cursor stop added while one is pending.
    fn dbg_bps_to_send(&self, path: &Path, cx: &App) -> Vec<Bp> {
        let mut bps = self.dbg_bps(path, cx);
        if let Some((p, line)) = self.debug.session.as_ref().and_then(|s| s.run_to.clone())
            && p == path
            && !bps.iter().any(|b| b.0 == line)
        {
            bps.push((line, BreakpointMeta::default()));
            bps.sort_by_key(|b| b.0);
        }
        bps
    }

    /// Tell every connection of the running session about `path`'s breakpoints.
    fn dbg_send_breakpoints(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(session) = &self.debug.session else { return };
        let clients: Vec<Arc<dap::Client>> = session.clients.iter().filter(|c| !c.is_closed()).cloned().collect();
        if clients.is_empty() {
            return;
        }
        let bps = self.dbg_bps_to_send(path, cx);
        for client in clients {
            self.dbg_set_breakpoints_on(&client, path.to_path_buf(), bps.clone(), cx);
        }
    }

    /// The `setBreakpoints` entries for `bps`, with only the settings the
    /// adapter says it supports; the others are named in `unsupported`.
    fn dbg_breakpoint_args(caps: &Value, bps: &[Bp], unsupported: &mut Vec<&'static str>) -> Vec<Value> {
        let can = |key: &str| caps[key].as_bool().unwrap_or(false);
        bps.iter()
            .filter_map(|(line, meta)| {
                let mut bp = json!({ "line": line });
                if let Some(c) = &meta.condition {
                    if can("supportsConditionalBreakpoints") {
                        bp["condition"] = json!(c);
                    } else {
                        unsupported.push("conditions");
                    }
                }
                if let Some(h) = &meta.hit {
                    if can("supportsHitConditionalBreakpoints") {
                        bp["hitCondition"] = json!(h);
                    } else {
                        unsupported.push("hit counts");
                    }
                }
                if let Some(m) = &meta.log {
                    if can("supportsLogPoints") {
                        bp["logMessage"] = json!(m);
                    } else {
                        // Never pause where only a log line was asked for.
                        unsupported.push("logpoints");
                        return None;
                    }
                }
                Some(bp)
            })
            .collect()
    }

    fn dbg_set_breakpoints_on(&mut self, client: &Arc<dap::Client>, path: PathBuf, bps: Vec<Bp>, cx: &mut Context<Self>) -> smol::channel::Receiver<dap::Reply> {
        let caps = self.debug.session.as_ref().and_then(|s| s.caps.get(&client.id)).cloned().unwrap_or(Value::Null);
        let mut unsupported = Vec::new();
        let breakpoints = Self::dbg_breakpoint_args(&caps, &bps, &mut unsupported);
        unsupported.sort_unstable();
        unsupported.dedup();
        if !unsupported.is_empty() {
            let adapter = self.debug.session.as_ref().map(|s| s.name).unwrap_or("This debugger");
            let note = format!("{adapter} doesn't support breakpoint {}; those settings are left out.", unsupported.join(", "));
            if self.debug.console.last().is_none_or(|(_, t)| *t != note) {
                self.dbg_log(LineKind::Err, &note);
            }
        }
        // The lines actually sent, in the order the reply lists them.
        let lines: Vec<u32> = breakpoints.iter().filter_map(|b| b["line"].as_u64().map(|l| l as u32)).collect();
        let args = json!({
            "source": { "path": path, "name": path.file_name().map(|n| n.to_string_lossy().to_string()) },
            "breakpoints": breakpoints,
            "lines": lines,
            "sourceModified": false,
        });
        let rx = client.request("setBreakpoints", args);
        let (done_tx, done_rx) = smol::channel::bounded(1);
        cx.spawn(async move |this, cx| {
            let reply = rx.recv().await.unwrap_or(Err("no reply".into()));
            if let Ok(body) = &reply {
                let verified: Vec<bool> = body["breakpoints"]
                    .as_array()
                    .map(|a| a.iter().map(|b| b["verified"].as_bool().unwrap_or(true)).collect())
                    .unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    for (i, line) in lines.iter().enumerate() {
                        let key = (path.clone(), *line);
                        if verified.get(i) == Some(&false) {
                            this.debug.unverified.insert(key);
                        } else {
                            this.debug.unverified.remove(&key);
                        }
                    }
                    this.dbg_refresh_marks(&path, cx);
                });
            }
            let _ = done_tx.try_send(reply);
        })
        .detach();
        done_rx
    }

    fn dbg_refresh_marks(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(id) = self.dbg_editor_for(path) {
            let bps = self.dbg_editor_bps(id, cx);
            self.dbg_set_marks(id, &bps, cx);
        }
    }

    // ------------------------------------------- breakpoint settings

    /// "Debug: Edit Breakpoint…" on the cursor's line (adding one there if
    /// there's none), or a row's pencil in the Breakpoints list.
    pub(super) fn dbg_edit_breakpoint(&mut self, path: PathBuf, line: u32, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        let meta = self.dbg_bps(&path, cx).into_iter().find(|b| b.0 == line).map(|b| b.1).unwrap_or_default();
        let show = |v: &Option<String>| v.clone().unwrap_or_else(|| tr("none").to_string());
        let items = vec![
            (format!("{}: {}", tr("Condition"), show(&meta.condition)), "condition".to_string()),
            (format!("{}: {}", tr("Hit Count"), show(&meta.hit)), "hit".to_string()),
            (format!("{}: {}", tr("Log Message"), show(&meta.log)), "log".to_string()),
            (tr("Remove Breakpoint").to_string(), "remove".to_string()),
        ];
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let prompt = crate::palette::Prompt {
            placeholder: tr("Breakpoint at {} line {}").replacen("{}", &name, 1).replacen("{}", &line.to_string(), 1),
            icon: Some(Lucide::Pencil),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                if let super::prompt_glue::Answer::Picked(v) = answer {
                    match v.as_str() {
                        "remove" => this.dbg_modify(&path, line, |_| None, cx),
                        "condition" => this.dbg_ask_setting(path, line, BpSetting::Condition, window, cx),
                        "hit" => this.dbg_ask_setting(path, line, BpSetting::Hit, window, cx),
                        _ => this.dbg_ask_setting(path, line, BpSetting::Log, window, cx),
                    }
                }
            },
            window,
            cx,
        );
    }

    /// Ask for one of a breakpoint's settings; empty clears it. A
    /// breakpoint is added on that line if there's none.
    pub(super) fn dbg_ask_setting(&mut self, path: PathBuf, line: u32, which: BpSetting, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        let meta = self.dbg_bps(&path, cx).into_iter().find(|b| b.0 == line).map(|b| b.1).unwrap_or_default();
        let (current, placeholder) = match which {
            BpSetting::Condition => (meta.condition, tr("Pause only when this is true, e.g. i == 3")),
            BpSetting::Hit => (meta.hit, tr("Pause on this hit, e.g. 3, or >= 5 where the debugger allows it")),
            BpSetting::Log => (meta.log, tr("Log this instead of pausing; {name} shows a value")),
        };
        let prompt = crate::palette::Prompt {
            placeholder: placeholder.to_string(),
            empty_hint: tr("Press Enter to save; leave it empty to clear it").to_string(),
            free_text: true,
            initial: current.unwrap_or_default(),
            icon: Some(Lucide::Pencil),
            typed_verb: Some(tr("Set").to_string()),
        };
        self.ask_with(
            prompt,
            Vec::new(),
            move |this, answer, _, cx| {
                let (super::prompt_glue::Answer::Typed(text) | super::prompt_glue::Answer::Picked(text)) = answer;
                let value = Some(text.trim().to_string()).filter(|t| !t.is_empty());
                this.dbg_set_setting(&path, line, which, value, cx);
            },
            window,
            cx,
        );
    }

    /// Set one setting of the breakpoint on `line` (adding the breakpoint).
    pub(super) fn dbg_set_setting(&mut self, path: &Path, line: u32, which: BpSetting, value: Option<String>, cx: &mut Context<Self>) {
        self.dbg_modify(
            path,
            line,
            move |old| {
                let mut meta = old.unwrap_or_default();
                match which {
                    BpSetting::Condition => meta.condition = value,
                    BpSetting::Hit => meta.hit = value,
                    BpSetting::Log => meta.log = value,
                }
                Some(meta)
            },
            cx,
        );
    }

    fn dbg_setting_at_cursor(&mut self, which: Option<BpSetting>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, line)) = self.dbg_cursor(cx) else {
            window.push_notification(crate::i18n::tr("Put the cursor on a line of a file QStar can debug."), cx);
            return;
        };
        match which {
            Some(which) => self.dbg_ask_setting(path, line, which, window, cx),
            None => self.dbg_edit_breakpoint(path, line, window, cx),
        }
    }

    // ------------------------------------------------------- run to cursor

    /// Continue until the cursor's line (once; breakpoints on the way still
    /// stop it).
    pub(super) fn dbg_run_to_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paused = self.debug.session.as_ref().is_some_and(|s| matches!(s.status, Status::Paused(_)));
        if !paused {
            let message = if self.debug.session.is_some() { "Run to Cursor works while the program is paused." } else { "Start debugging (F5) and pause first, then Run to Cursor." };
            window.push_notification(crate::i18n::tr(message), cx);
            return;
        }
        let Some((path, line)) = self.dbg_cursor(cx) else {
            window.push_notification(crate::i18n::tr("Put the cursor on a line of a file QStar can debug."), cx);
            return;
        };
        if let Some(s) = self.debug.session.as_mut() {
            s.run_to = Some((path.clone(), line));
        }
        // The adapter handles requests in order: the stop is in place
        // before it continues.
        self.dbg_send_breakpoints(&path, cx);
        self.dbg_command("continue", window, cx);
    }

    /// Take Run to Cursor's stop away again (the program stopped, wherever).
    fn dbg_clear_run_to(&mut self, cx: &mut Context<Self>) {
        let Some((path, line)) = self.debug.session.as_mut().and_then(|s| s.run_to.take()) else { return };
        if !self.dbg_bps(&path, cx).iter().any(|b| b.0 == line) {
            self.debug.unverified.remove(&(path.clone(), line));
        }
        self.dbg_send_breakpoints(&path, cx);
    }

    // -------------------------------------------------------------- watch

    pub(super) fn dbg_watches(&self) -> Vec<String> {
        self.session.borrow().watches.clone()
    }

    pub(super) fn dbg_add_watch(&mut self, expression: &str, cx: &mut Context<Self>) {
        let expression = expression.trim().to_string();
        if expression.is_empty() {
            return;
        }
        {
            let mut session = self.session.borrow_mut();
            if !session.watches.contains(&expression) {
                session.watches.push(expression);
                session.save();
            }
        }
        self.dbg_eval_watches(cx);
        cx.notify();
    }

    pub(super) fn dbg_remove_watch(&mut self, expression: &str, cx: &mut Context<Self>) {
        {
            let mut session = self.session.borrow_mut();
            session.watches.retain(|w| w != expression);
            session.save();
        }
        if let Some(s) = self.debug.session.as_mut() {
            s.watch.remove(expression);
        }
        cx.notify();
    }

    /// Ask for an expression to watch: the selection or the word at the
    /// cursor to start with.
    pub(super) fn dbg_ask_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        let initial = self
            .active_editor()
            .map(|e| {
                let e = e.read(cx);
                let text = e.value().to_string();
                let sel = e.selected_range();
                if sel.start < sel.end && sel.end <= text.len() && text.is_char_boundary(sel.start) && text.is_char_boundary(sel.end) {
                    text[sel.clone()].to_string()
                } else {
                    crate::edit_ops::word_at(&text, sel.start).map(|r| text[r].to_string()).unwrap_or_default()
                }
            })
            .filter(|t| !t.contains('\n'))
            .unwrap_or_default();
        let prompt = crate::palette::Prompt {
            placeholder: tr("Expression to watch").to_string(),
            empty_hint: tr("Its value shows in the Watch list each time the program pauses").to_string(),
            free_text: true,
            initial,
            icon: Some(Lucide::Eye),
            typed_verb: Some(tr("Watch").to_string()),
        };
        self.ask_with(
            prompt,
            Vec::new(),
            |this, answer, _, cx| {
                let (super::prompt_glue::Answer::Typed(text) | super::prompt_glue::Answer::Picked(text)) = answer;
                this.dbg_add_watch(&text, cx);
            },
            window,
            cx,
        );
    }

    /// Evaluate every watch in the selected frame (while paused).
    fn dbg_eval_watches(&mut self, cx: &mut Context<Self>) {
        let watches = self.dbg_watches();
        let Some(s) = self.debug.session.as_ref() else { return };
        if !matches!(s.status, Status::Paused(_)) {
            return;
        }
        let (Some(client), Some(frame)) = (s.active.clone(), s.frame) else { return };
        let stop_gen = s.stop_gen;
        for expression in watches {
            let rx = client.request("evaluate", json!({ "expression": expression, "frameId": frame, "context": "watch" }));
            cx.spawn(async move |this, cx| {
                let value = match rx.recv().await {
                    Ok(Ok(body)) => Ok((body["result"].as_str().unwrap_or_default().to_string(), body["variablesReference"].as_i64().unwrap_or(0))),
                    Ok(Err(err)) => Err(err),
                    Err(_) => return,
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(s) = this.debug.session.as_mut()
                        && s.stop_gen == stop_gen
                        && s.frame == Some(frame)
                    {
                        s.watch.insert(expression, value);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    // ---------------------------------------------------------- console

    fn dbg_log(&mut self, kind: LineKind, text: &str) {
        let text = text.strip_suffix('\n').unwrap_or(text);
        for line in text.split('\n') {
            self.debug.console.push((kind, line.trim_end_matches('\r').to_string()));
        }
        let over = self.debug.console.len().saturating_sub(CONSOLE_LIMIT);
        if over > 0 {
            self.debug.console.drain(..over);
        }
        let last = self.debug.console.len().saturating_sub(1);
        self.debug.console_scroll.scroll_to_item(last, ScrollStrategy::Bottom);
    }

    pub(super) fn dbg_show_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_visible = true;
        self.bottom_tab = BottomTab::Debug;
        self.dbg_ensure_repl(window, cx);
        cx.notify();
    }

    fn dbg_ensure_repl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.debug.repl.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Evaluate an expression while paused…"));
        let sub = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let expr = input.read(cx).value().to_string();
                if !expr.trim().is_empty() {
                    input.update(cx, |i, cx| i.set_value("", window, cx));
                    this.dbg_evaluate(expr, cx);
                }
            }
        });
        self._subscriptions.push(sub);
        self.debug.repl = Some(input);
    }

    // ---------------------------------------------------------- session

    pub(super) fn dbg_start_or_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        log::debug!("F5 with {:?}", self.debug.session.as_ref().map(|s| (&s.status, s.active.is_some())));
        match self.debug.session.as_ref().map(|s| s.status.clone()) {
            Some(Status::Paused(_)) => self.dbg_command("continue", window, cx),
            Some(_) => self.dbg_show_panel(window, cx),
            None => self.dbg_start(window, cx),
        }
    }

    /// F5: the folder's launch.json configuration (the one picked last, or
    /// the first) when it has one, else the focused file.
    pub(super) fn dbg_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.root(cx) {
            match crate::launch::launch_configs(&root) {
                Err(err) => {
                    self.dbg_show_panel(window, cx);
                    self.dbg_log(LineKind::Err, &err);
                    cx.notify();
                    return;
                }
                Ok(configs) if !configs.is_empty() => {
                    let choice = self.session.borrow().launch_choice.get(&root.to_string_lossy().to_string()).cloned();
                    match choice.as_deref() {
                        Some("") => {}
                        Some(name) if configs.iter().any(|c| c.name == name) => {
                            let config = configs.into_iter().find(|c| c.name == name).unwrap();
                            return self.dbg_start_config(root, config, window, cx);
                        }
                        _ => return self.dbg_start_config(root, configs.into_iter().next().unwrap(), window, cx),
                    }
                }
                Ok(_) => {}
            }
        }
        self.dbg_start_file(window, cx);
    }

    /// "Debug: Select and Start Debugging": pick a launch.json
    /// configuration (or the current file); F5 starts that one from then on.
    pub(super) fn dbg_select_and_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        let Some(root) = self.root(cx) else {
            return self.dbg_start_file(window, cx);
        };
        let configs = match crate::launch::launch_configs(&root) {
            Ok(c) => c,
            Err(err) => {
                self.dbg_show_panel(window, cx);
                self.dbg_log(LineKind::Err, &err);
                cx.notify();
                return;
            }
        };
        let mut items: Vec<(String, String)> = configs.iter().map(|c| (c.name.clone(), format!("config:{}", c.name))).collect();
        items.push((tr("Debug the Current File").to_string(), "file".into()));
        let prompt = crate::palette::Prompt {
            placeholder: if configs.is_empty() { tr("No launch.json in this folder: debug the current file").to_string() } else { tr("Pick what F5 debugs").to_string() },
            icon: Some(Lucide::Play),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let super::prompt_glue::Answer::Picked(v) = answer else { return };
                let name = v.strip_prefix("config:").map(str::to_string);
                {
                    let mut session = this.session.borrow_mut();
                    session.launch_choice.insert(root.to_string_lossy().to_string(), name.clone().unwrap_or_default());
                    session.save();
                }
                match name.and_then(|n| configs.into_iter().find(|c| c.name == n)) {
                    Some(config) => this.dbg_start_config(root, config, window, cx),
                    None => this.dbg_start_file(window, cx),
                }
            },
            window,
            cx,
        );
    }

    /// The `${…}` variables as things stand.
    pub(super) fn launch_vars(&self, root: &Path, cx: &App) -> crate::launch::Vars {
        let b = self.active.and_then(|ix| self.buffers.get(ix));
        let editor = b.and_then(|b| b.editor()).map(|e| e.read(cx));
        crate::launch::Vars {
            folder: root.to_path_buf(),
            file: b.and_then(|b| b.path.clone()),
            line: editor.map(|e| e.cursor_position().line + 1),
            selection: editor.and_then(|e| {
                let text = e.value();
                let r = e.selected_range();
                (r.start < r.end && r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end)).then(|| text[r].to_string())
            }),
        }
    }

    /// Start a launch.json configuration: fill in its variables, run its
    /// preLaunchTask, then debug. The first time a folder's launch.json and
    /// tasks.json (as they are now) are used, ask: they come with the
    /// project and run commands.
    pub(super) fn dbg_start_config(&mut self, root: PathBuf, config: crate::launch::LaunchConfig, window: &mut Window, cx: &mut Context<Self>) {
        use crate::i18n::tr;
        self.dbg_show_panel(window, cx);
        let vars = self.launch_vars(&root, cx);
        let prepared = (|| -> Result<(Value, Option<debug::Build>, Option<String>), String> {
            let filled = crate::launch::substitute_value(&config.config, &vars)?;
            let task = match filled["preLaunchTask"].as_str().filter(|t| !t.is_empty()) {
                Some(label) => {
                    let defs = crate::launch::task_defs(&root)?;
                    let chain = crate::launch::task_chain(&defs, label, &vars, crate::runner::Shell::LOCAL)?;
                    if let Some(bg) = chain.iter().find(|t| t.background) {
                        return Err(format!("QStar can't wait for the background task \u{201c}{}\u{201d} before debugging yet.", bg.label));
                    }
                    let line = crate::launch::chain_line(&chain, crate::runner::Shell::LOCAL);
                    Some((debug::task_build(label, &line, &root), line))
                }
                None => None,
            };
            let (build, line) = task.map(|(b, l)| (Some(b), Some(l))).unwrap_or((None, None));
            Ok((filled, build, line))
        })();
        let (filled, build, task_line) = match prepared {
            Ok(p) => p,
            Err(err) => {
                self.dbg_log(LineKind::Err, &err);
                cx.notify();
                return;
            }
        };
        let fingerprint = crate::launch::fingerprint(&root);
        if !self.session.borrow().trusted_launch.contains(&fingerprint) {
            let what = filled["program"].as_str().or(filled["module"].as_str()).map(str::to_string).unwrap_or_else(|| config.name.clone());
            let mut description = tr("It starts {}.").replacen("{}", &what, 1);
            if let Some(line) = &task_line {
                description.push(' ');
                description.push_str(&tr("First it runs: {}").replacen("{}", line, 1));
            }
            description.push(' ');
            description.push_str(tr("These come with the project: only run them if you trust it."));
            let title = tr("Run \u{201c}{}\u{201d} from this project's launch.json?").replacen("{}", &config.name, 1);
            let ws = cx.entity();
            let (root, config) = (std::rc::Rc::new(root), std::rc::Rc::new(config));
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let (ws, root, config, fingerprint) = (ws.clone(), root.clone(), config.clone(), fingerprint.clone());
                dialog.title(title.clone()).description(description.clone()).confirm().ok_text(tr("Run")).on_ok(move |_, window, cx| {
                    ws.update(cx, |this, cx| {
                        {
                            let mut session = this.session.borrow_mut();
                            session.trusted_launch.push(fingerprint.clone());
                            session.save();
                        }
                        this.dbg_start_config((*root).clone(), (*config).clone(), window, cx);
                    });
                    true
                })
            });
            return;
        }
        let dirty: Vec<usize> = self.buffers.iter().enumerate().filter(|(_, b)| b.dirty && b.path.is_some()).map(|(i, _)| i).collect();
        for ix in dirty {
            self.save_buffer(ix, false, window, cx);
        }
        let active = self.active.and_then(|ix| self.buffers.get(ix)).and_then(|b| Some((b.path.clone()?, b.language.clone())));
        let plan = debug::plan_from_launch(&filled, &root, active.as_ref().map(|(p, l)| (p.as_path(), l.as_str()))).map(|mut plan| {
            plan.build = build;
            plan
        });
        let file = vars.file.clone().unwrap_or_else(|| root.clone());
        self.dbg_run_plan(plan, file, window, cx);
    }

    /// Run Task's list: tasks.json's tasks first (each with what it depends
    /// on), then the scripts QStar finds in the project.
    pub(super) fn all_tasks(&self, root: &Path, cx: &App) -> Vec<crate::tasks::ProjectTask> {
        let shell = crate::runner::Shell::LOCAL;
        let vars = self.launch_vars(root, cx);
        let defs = crate::launch::task_defs(root).unwrap_or_else(|err| {
            log::warn!("{err}");
            Vec::new()
        });
        let mut out: Vec<crate::tasks::ProjectTask> = defs
            .iter()
            .filter_map(|t| {
                let label = crate::launch::task_label(t)?;
                match crate::launch::task_chain(&defs, &label, &vars, shell) {
                    Ok(chain) => Some(crate::tasks::ProjectTask { label, command: crate::launch::chain_line(&chain, shell) }),
                    Err(err) => {
                        log::info!("task {label}: {err}");
                        None
                    }
                }
            })
            .collect();
        out.extend(crate::tasks::detect(root, self.remote_shell_line().is_none()));
        out
    }

    /// Debug the focused file.
    pub(super) fn dbg_start_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.active.and_then(|ix| self.buffers.get(ix)) else {
            window.push_notification("Open the file you want to debug, then press F5.", cx);
            return;
        };
        let (Some(file), language) = (b.path.clone(), b.language.clone()) else {
            window.push_notification("Save the file first, then press F5.", cx);
            return;
        };
        // Debug what's on screen: save edited files first.
        let dirty: Vec<usize> = self.buffers.iter().enumerate().filter(|(_, b)| b.dirty && b.path.is_some()).map(|(i, _)| i).collect();
        for ix in dirty {
            self.save_buffer(ix, false, window, cx);
        }
        self.dbg_show_panel(window, cx);
        let root = self.root(cx);
        let plan = debug::plan(&file, &language, root.as_deref());
        self.dbg_run_plan(plan, file, window, cx);
    }

    /// Start a session from `plan` (or say what's missing). `file` is what
    /// the session is about: the debugged file, or the plan's target.
    pub(super) fn dbg_run_plan(&mut self, plan: Result<Plan, Missing>, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.dbg_show_panel(window, cx);
        let plan = match plan {
            Ok(p) => p,
            Err(missing) => {
                self.dbg_log(LineKind::Err, &missing.message());
                self.debug.missing = Some(missing);
                cx.notify();
                return;
            }
        };
        self.debug.missing = None;
        self.debug.session = None;
        self.dbg_clear_exec(cx);
        self.debug.unverified.clear();
        self.debug.session_gen += 1;
        let session_gen = self.debug.session_gen;
        let name = plan.name;
        let file_name = plan.target.clone().unwrap_or_else(|| file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        let verb = if plan.request == "attach" { "Attaching to" } else { "Debugging" };
        self.dbg_log(LineKind::Info, &format!("{verb} {file_name} ({name})"));
        self.debug.session = Some(Session {
            name,
            file: file.clone(),
            plan: plan.clone(),
            clients: Vec::new(),
            caps: HashMap::new(),
            active: None,
            status: if plan.build.is_some() { Status::Building } else { Status::Starting },
            threads: Vec::new(),
            thread: None,
            frames: Vec::new(),
            frame: None,
            scopes: Vec::new(),
            vars: HashMap::new(),
            open: HashSet::new(),
            server: None,
            server_stdin: None,
            jdtls: None,
            port: None,
            stop_gen: 0,
            run_to: None,
            watch: HashMap::new(),
        });
        cx.notify();

        let (events_tx, events_rx) = smol::channel::unbounded::<(u64, Incoming)>();
        let (log_tx, log_rx) = smol::channel::unbounded::<String>();
        // Build output and adapter messages go to the console.
        cx.spawn(async move |this, cx| {
            while let Ok(line) = log_rx.recv().await {
                let ok = this.update(cx, |this, cx| {
                    this.dbg_log(LineKind::Info, &line);
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        // Events from every connection of this session.
        cx.spawn_in(window, async move |this, cx| {
            while let Ok((client, message)) = events_rx.recv().await {
                let ok = this.update_in(cx, |this, window, cx| {
                    if this.debug.session_gen == session_gen {
                        this.dbg_on_message(client, message, window, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        let client_id = self.dbg_next_client();
        let task = cx.background_spawn(async move {
            let mut plan = plan;
            if let Some(build) = plan.build.clone() {
                let program = debug::run_build(&build, &log_tx)?;
                if !matches!(build.kind, debug::BuildKind::Task { .. }) {
                    plan.config["program"] = json!(program);
                }
            }
            let mut jdtls = None;
            let (client, server, port) = match &plan.adapter {
                Adapter::Stdio { program, args } => {
                    (dap::Client::spawn(client_id, program, args, Some(&plan.cwd), events_tx.clone(), log_tx.clone()).map_err(|e| e.to_string())?, None, None)
                }
                Adapter::Jdtls { java, project, file } => {
                    let java_session = crate::java_debug::start(java, project, file, &log_tx)?;
                    if let (Some(config), Some(extra)) = (plan.config.as_object_mut(), java_session.launch.as_object()) {
                        config.extend(extra.clone());
                    }
                    let client = dap::Client::connect(client_id, java_session.port, events_tx.clone()).map_err(|e| e.to_string())?;
                    let port = java_session.port;
                    jdtls = Some(java_session.client);
                    (client, None, Some(port))
                }
                Adapter::Server { program, args } => {
                    let port = dap::free_port().ok_or("no free port")?;
                    let args: Vec<String> = args.iter().map(|a| a.replace("{port}", &port.to_string())).collect();
                    let mut child = crate::util::cmd(program)
                        .args(&args)
                        .env("PATH", crate::util::login_path())
                        .envs(crate::kits::env())
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                        .map_err(|e| format!("couldn't start the debug adapter: {e}"))?;
                    if let Some(stderr) = child.stderr.take() {
                        let log = log_tx.clone();
                        std::thread::spawn(move || {
                            use std::io::BufRead;
                            for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                                let _ = log.try_send(line);
                            }
                        });
                    }
                    match dap::Client::connect(client_id, port, events_tx.clone()) {
                        Ok(c) => (c, Some(child), Some(port)),
                        Err(e) => {
                            let _ = child.kill();
                            return Err(e.to_string());
                        }
                    }
                }
            };
            Ok::<_, String>((plan, client, server, port, jdtls))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.debug.session_gen != session_gen {
                    return;
                }
                match result {
                    Ok((plan, client, mut server, port, jdtls)) => {
                        let Some(s) = this.debug.session.as_mut() else { return };
                        s.jdtls = jdtls;
                        s.plan = plan;
                        s.server_stdin = server.as_mut().and_then(|c| c.stdin.take());
                        s.server = server;
                        s.port = port;
                        s.status = Status::Starting;
                        s.clients.push(client.clone());
                        s.active = Some(client.clone());
                        let config = s.plan.config.clone();
                        let adapter_id = s.plan.adapter_id;
                        let request = s.plan.request;
                        this.dbg_initialize(client, adapter_id, request, config, window, cx);
                    }
                    Err(err) => {
                        this.dbg_log(LineKind::Err, &err);
                        this.dbg_end(cx);
                    }
                }
            });
        })
        .detach();
    }

    fn dbg_next_client(&mut self) -> u64 {
        self.debug.next_client += 1;
        self.debug.next_client
    }

    /// `initialize`, then `launch`/`attach`. Breakpoints and
    /// `configurationDone` follow the adapter's `initialized` event.
    fn dbg_initialize(&mut self, client: Arc<dap::Client>, adapter_id: &str, request: &str, config: Value, window: &mut Window, cx: &mut Context<Self>) {
        let init = client.request(
            "initialize",
            json!({
                "clientID": "qstar",
                "clientName": "QStar",
                "adapterID": adapter_id,
                "locale": "en",
                "pathFormat": "path",
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "supportsVariableType": true,
                "supportsVariablePaging": false,
                "supportsRunInTerminalRequest": false,
                "supportsStartDebuggingRequest": true,
                "supportsProgressReporting": false,
                "supportsInvalidatedEvent": false,
                "supportsMemoryReferences": false,
            }),
        );
        let request = request.to_string();
        let session_gen = self.debug.session_gen;
        cx.spawn_in(window, async move |this, cx| {
            let caps = init.recv().await.unwrap_or(Err("no reply".into()));
            let launch = this.update(cx, |this, cx| {
                if this.debug.session_gen != session_gen {
                    return None;
                }
                match caps {
                    Ok(caps) => {
                        if let Some(s) = this.debug.session.as_mut() {
                            s.caps.insert(client.id, caps);
                        }
                        Some(client.request(&request, config))
                    }
                    Err(err) => {
                        this.dbg_log(LineKind::Err, &format!("The debug adapter didn't start: {err}"));
                        this.dbg_end(cx);
                        None
                    }
                }
            });
            let Ok(Some(launch)) = launch else { return };
            // Adapters answer launch only once configuration is done (debugpy)
            // or right away; either way a failure ends the session.
            let reply = launch.recv().await.unwrap_or(Err("no reply".into()));
            if let Err(err) = reply {
                let _ = this.update(cx, |this, cx| {
                    if this.debug.session_gen == session_gen {
                        this.dbg_log(LineKind::Err, &format!("Couldn't start the program: {err}"));
                        this.dbg_end(cx);
                    }
                });
            }
        })
        .detach();
    }

    fn dbg_client(&self, id: u64) -> Option<Arc<dap::Client>> {
        self.debug.session.as_ref()?.clients.iter().find(|c| c.id == id).cloned()
    }

    fn dbg_on_message(&mut self, client_id: u64, message: Incoming, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.dbg_client(client_id) else { return };
        match message {
            Incoming::Event { event, body } => self.dbg_on_event(client, &event, body, window, cx),
            Incoming::Request { seq, command, arguments } => match command.as_str() {
                "startDebugging" => {
                    client.respond(seq, &command, true, Value::Null);
                    self.dbg_start_child(arguments, window, cx);
                }
                _ => client.respond(seq, &command, false, json!({ "error": { "id": 1, "format": "not supported" } })),
            },
            Incoming::Closed => {
                let root = self.debug.session.as_ref().and_then(|s| s.clients.first()).map(|c| c.id) == Some(client_id);
                if root {
                    self.dbg_end(cx);
                } else if let Some(s) = self.debug.session.as_mut() {
                    s.clients.retain(|c| c.id != client_id);
                    if s.active.as_ref().map(|c| c.id) == Some(client_id) {
                        s.active = s.clients.last().cloned();
                    }
                }
            }
        }
        cx.notify();
    }

    /// js-debug runs the program in a child session on a new connection.
    fn dbg_start_child(&mut self, arguments: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(port) = self.debug.session.as_ref().and_then(|s| s.port) else { return };
        let request = arguments["request"].as_str().unwrap_or("launch").to_string();
        let config = arguments["configuration"].clone();
        let id = self.dbg_next_client();
        // Reuse the session's event channel: the root client's reader holds
        // the sender, so make a fresh pair and forward it.
        let (tx, rx) = smol::channel::unbounded::<(u64, Incoming)>();
        let session_gen = self.debug.session_gen;
        cx.spawn_in(window, async move |this, cx| {
            while let Ok((client, message)) = rx.recv().await {
                let ok = this.update_in(cx, |this, window, cx| {
                    if this.debug.session_gen == session_gen {
                        this.dbg_on_message(client, message, window, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        let task = cx.background_spawn(async move { dap::Client::connect(id, port, tx) });
        let adapter_id = self.debug.session.as_ref().map(|s| s.plan.adapter_id).unwrap_or("pwa-node");
        cx.spawn_in(window, async move |this, cx| {
            let client = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.debug.session_gen != session_gen {
                    return;
                }
                match client {
                    Ok(client) => {
                        if let Some(s) = this.debug.session.as_mut() {
                            s.clients.push(client.clone());
                            s.active = Some(client.clone());
                        }
                        this.dbg_initialize(client, adapter_id, &request, config, window, cx);
                    }
                    Err(err) => this.dbg_log(LineKind::Err, &format!("Couldn't attach to the program: {err}")),
                }
            });
        })
        .detach();
    }

    fn dbg_on_event(&mut self, client: Arc<dap::Client>, event: &str, body: Value, window: &mut Window, cx: &mut Context<Self>) {
        log::debug!("dap event {event}: {body}");
        match event {
            "initialized" => self.dbg_configure(client, window, cx),
            "output" => {
                let category = body["category"].as_str().unwrap_or("console");
                if category == "telemetry" {
                    return;
                }
                let kind = match category {
                    "stderr" => LineKind::Err,
                    "stdout" => LineKind::Out,
                    "important" => LineKind::Err,
                    _ => LineKind::Info,
                };
                if let Some(text) = body["output"].as_str() {
                    self.dbg_log(kind, text);
                }
            }
            "stopped" => {
                let reason = reason_label(body["reason"].as_str().unwrap_or("pause"), body["description"].as_str());
                let thread = body["threadId"].as_i64();
                if let Some(s) = self.debug.session.as_mut() {
                    s.active = Some(client.clone());
                    s.status = Status::Paused(reason);
                    s.thread = thread.or(s.thread);
                    s.stop_gen += 1;
                    s.frames.clear();
                    s.scopes.clear();
                    s.vars.clear();
                    s.watch.clear();
                }
                self.dbg_clear_run_to(cx);
                self.dbg_fetch_stack(client, window, cx);
            }
            "continued" => {
                let all = body["allThreadsContinued"].as_bool().unwrap_or(true);
                let thread = body["threadId"].as_i64();
                let ours = self.debug.session.as_ref().is_some_and(|s| all || s.thread == thread);
                if ours {
                    self.dbg_running(cx);
                }
            }
            "breakpoint" => {
                let bp = &body["breakpoint"];
                if let (Some(path), Some(line)) = (bp["source"]["path"].as_str(), bp["line"].as_u64()) {
                    let path = PathBuf::from(path);
                    let path = path.canon().unwrap_or(path);
                    let key = (path.clone(), line as u32);
                    if bp["verified"].as_bool() == Some(false) {
                        self.debug.unverified.insert(key);
                    } else {
                        self.debug.unverified.remove(&key);
                    }
                    self.dbg_refresh_marks(&path, cx);
                }
            }
            "exited" => {
                if let Some(code) = body["exitCode"].as_i64() {
                    self.dbg_log(LineKind::Info, &format!("Program exited with code {code}"));
                }
            }
            "terminated" => {
                let root = self.debug.session.as_ref().and_then(|s| s.clients.first()).map(|c| c.id) == Some(client.id);
                if root {
                    self.dbg_finish(cx);
                } else if let Some(s) = self.debug.session.as_mut() {
                    s.clients.retain(|c| c.id != client.id);
                    if s.active.as_ref().map(|c| c.id) == Some(client.id) {
                        s.active = s.clients.last().cloned();
                    }
                    let _ = client.request("disconnect", json!({}));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Send every breakpoint, then `configurationDone`.
    fn dbg_configure(&mut self, client: Arc<dap::Client>, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.dbg_all(cx);
        let mut replies = Vec::new();
        for (path, bps) in all {
            replies.push(self.dbg_set_breakpoints_on(&client, path, bps, cx));
        }
        let wants_done = self
            .debug
            .session
            .as_ref()
            .and_then(|s| s.caps.get(&client.id))
            .is_none_or(|c| c["supportsConfigurationDoneRequest"].as_bool().unwrap_or(false));
        let (exceptions, filters) = self.dbg_exception_filters(client.id);
        cx.spawn_in(window, async move |this, cx| {
            for r in replies {
                let _ = r.recv().await;
            }
            if exceptions {
                let _ = client.request("setExceptionBreakpoints", json!({ "filters": filters })).recv().await;
            }
            if wants_done {
                let reply = client.request("configurationDone", json!({})).recv().await;
                if let Ok(Err(err)) = reply {
                    let _ = this.update(cx, |this, cx| {
                        this.dbg_log(LineKind::Err, &format!("configurationDone failed: {err}"));
                        cx.notify();
                    });
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = this.debug.session.as_mut()
                    && s.status == Status::Starting
                {
                    s.status = Status::Running;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Break on uncaught exceptions where the adapter offers that filter.
    /// Not on every C++ throw in a whole program (an attached editor, say):
    /// big programs throw and catch all the time.
    fn dbg_exception_filters(&self, client: u64) -> (bool, Vec<String>) {
        let Some(s) = self.debug.session.as_ref() else { return (false, Vec::new()) };
        let Some(caps) = s.caps.get(&client) else { return (false, Vec::new()) };
        let Some(filters) = caps["exceptionBreakpointFilters"].as_array() else { return (false, Vec::new()) };
        let program = s.plan.target.is_some();
        let wanted: Vec<String> = filters
            .iter()
            .filter_map(|f| f["filter"].as_str())
            .filter(|f| matches!(*f, "uncaught" | "userUnhandled" | "rust_panic") || (*f == "cpp_throw" && !program))
            .map(str::to_string)
            .collect();
        (true, wanted)
    }

    fn dbg_fetch_stack(&mut self, client: Arc<dap::Client>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref() else { return };
        let stop_gen = s.stop_gen;
        let thread = s.thread;
        let threads_rx = client.request("threads", json!({}));
        cx.spawn_in(window, async move |this, cx| {
            let threads: Vec<(i64, String)> = match threads_rx.recv().await {
                Ok(Ok(body)) => body["threads"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|t| Some((t["id"].as_i64()?, t["name"].as_str().unwrap_or("thread").to_string()))).collect())
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let thread = thread.or(threads.first().map(|t| t.0));
            let Some(thread) = thread else { return };
            let stack = client.request("stackTrace", json!({ "threadId": thread, "startFrame": 0, "levels": 64 })).recv().await;
            let frames: Vec<Frame> = match stack {
                Ok(Ok(body)) => body["stackFrames"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|f| {
                                let path = f["source"]["path"].as_str().map(|p| {
                                    let p = PathBuf::from(p);
                                    p.canon().unwrap_or(p)
                                });
                                Some(Frame {
                                    id: f["id"].as_i64()?,
                                    name: f["name"].as_str().unwrap_or("?").to_string(),
                                    path,
                                    line: f["line"].as_u64().unwrap_or(0) as u32,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(s) = this.debug.session.as_mut() else { return };
                if s.stop_gen != stop_gen {
                    return;
                }
                s.threads = threads;
                s.thread = Some(thread);
                s.frames = frames;
                // The first frame in a file we can show (skips runtime internals).
                let top = s
                    .frames
                    .iter()
                    .find(|f| f.path.as_ref().is_some_and(|p| p.is_file()))
                    .or(s.frames.first())
                    .map(|f| f.id);
                if let Some(frame) = top {
                    this.dbg_select_frame(frame, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn dbg_select_frame(&mut self, frame_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_mut() else { return };
        let Some(client) = s.active.clone() else { return };
        let Some(frame) = s.frames.iter().find(|f| f.id == frame_id).cloned() else { return };
        s.frame = Some(frame_id);
        s.scopes.clear();
        s.vars.clear();
        s.watch.clear();
        let stop_gen = s.stop_gen;
        if let Some(path) = frame.path.clone().filter(|p| p.is_file()) {
            self.open_path(path.clone(), window, cx);
            self.go_to(frame.line.max(1), 1, window, cx);
            self.dbg_show_exec(&path, frame.line, cx);
        }
        self.dbg_eval_watches(cx);
        let scopes_rx = client.request("scopes", json!({ "frameId": frame_id }));
        cx.spawn(async move |this, cx| {
            let scopes: Vec<(String, i64, bool)> = match scopes_rx.recv().await {
                Ok(Ok(body)) => body["scopes"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|s| {
                                Some((
                                    s["name"].as_str().unwrap_or("Scope").to_string(),
                                    s["variablesReference"].as_i64()?,
                                    s["expensive"].as_bool().unwrap_or(false),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(s) = this.debug.session.as_mut() else { return };
                if s.stop_gen != stop_gen || s.frame != Some(frame_id) {
                    return;
                }
                s.scopes = scopes.iter().map(|(n, r, _)| (n.clone(), *r)).collect();
                // Open the cheap scopes (Locals), leave the expensive ones shut.
                let first: Vec<i64> = scopes.iter().filter(|(_, _, exp)| !exp).take(1).map(|(_, r, _)| *r).collect();
                s.open.extend(first.iter().copied());
                for r in first {
                    this.dbg_fetch_vars(r, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn dbg_fetch_vars(&mut self, reference: i64, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref() else { return };
        let Some(client) = s.active.clone() else { return };
        let stop_gen = s.stop_gen;
        let rx = client.request("variables", json!({ "variablesReference": reference }));
        cx.spawn(async move |this, cx| {
            let vars: Vec<Var> = match rx.recv().await {
                Ok(Ok(body)) => body["variables"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|v| Var {
                                name: v["name"].as_str().unwrap_or("?").to_string(),
                                value: v["value"].as_str().unwrap_or_default().to_string(),
                                ty: v["type"].as_str().filter(|t| !t.is_empty()).map(str::to_string),
                                reference: v["variablesReference"].as_i64().unwrap_or(0),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                Ok(Err(err)) => vec![Var { name: "error".into(), value: err, ty: None, reference: 0 }],
                Err(_) => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = this.debug.session.as_mut()
                    && s.stop_gen == stop_gen
                {
                    s.vars.insert(reference, vars);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn dbg_toggle_var(&mut self, reference: i64, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_mut() else { return };
        if !s.open.remove(&reference) {
            s.open.insert(reference);
            if !s.vars.contains_key(&reference) {
                self.dbg_fetch_vars(reference, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn dbg_evaluate(&mut self, expression: String, cx: &mut Context<Self>) {
        self.dbg_log(LineKind::Input, &format!("› {expression}"));
        let Some(s) = self.debug.session.as_ref() else {
            self.dbg_log(LineKind::Err, "Start debugging (F5) and pause to evaluate expressions.");
            cx.notify();
            return;
        };
        let Some(client) = s.active.clone() else { return };
        let frame = s.frame;
        let paused = matches!(s.status, Status::Paused(_));
        let mut args = json!({ "expression": expression, "context": "repl" });
        if let (Some(f), true) = (frame, paused) {
            args["frameId"] = json!(f);
        }
        let rx = client.request("evaluate", args);
        cx.spawn(async move |this, cx| {
            let reply = rx.recv().await.unwrap_or(Err("no reply".into()));
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(body) => {
                        let result = body["result"].as_str().unwrap_or_default().to_string();
                        this.dbg_log(LineKind::Result, &result);
                    }
                    Err(err) => this.dbg_log(LineKind::Err, &err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// continue / next / stepIn / stepOut / pause.
    fn dbg_command(&mut self, command: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref() else { return };
        let Some(client) = s.active.clone() else { return };
        let paused = matches!(s.status, Status::Paused(_));
        if command == "pause" {
            if paused {
                return;
            }
        } else if !paused {
            return;
        }
        let thread = s.thread.or(s.threads.first().map(|t| t.0)).unwrap_or(1);
        log::debug!("dap command {command} thread {thread}");
        let rx = client.request(command, json!({ "threadId": thread }));
        if command != "pause" {
            self.dbg_running(cx);
        }
        let command = command.to_string();
        cx.spawn(async move |this, cx| {
            if let Ok(Err(err)) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.dbg_log(LineKind::Err, &format!("{command}: {err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn dbg_running(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.debug.session.as_mut() {
            s.status = Status::Running;
            s.frames.clear();
            s.frame = None;
            s.scopes.clear();
            s.vars.clear();
            s.stop_gen += 1;
        }
        self.dbg_clear_exec(cx);
        cx.notify();
    }

    /// End any session right away (QStar is quitting).
    pub(super) fn dbg_shutdown(&mut self) {
        self.debug.session = None;
    }

    /// Stop: ask the adapter to end the program, then close everything.
    pub(super) fn dbg_stop(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref() else { return };
        let clients: Vec<Arc<dap::Client>> = s.clients.iter().rev().cloned().collect();
        let terminate = s.plan.request != "attach";
        self.dbg_log(LineKind::Info, if terminate { "Stopping…" } else { "Detaching (the program keeps running)…" });
        let session_gen = self.debug.session_gen;
        cx.spawn(async move |this, cx| {
            for c in clients {
                let rx = c.request("disconnect", json!({ "restart": false, "terminateDebuggee": terminate }));
                let timeout = smol::Timer::after(Duration::from_secs(2));
                let _ = smol::future::or(async { rx.recv().await.ok(); }, async { timeout.await; }).await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.debug.session_gen == session_gen {
                    this.dbg_finish(cx);
                }
            });
        })
        .detach();
    }

    /// The program ended normally.
    fn dbg_finish(&mut self, cx: &mut Context<Self>) {
        if self.debug.session.is_some() {
            self.dbg_log(LineKind::Info, "Debugging ended.");
        }
        self.dbg_end(cx);
    }

    fn dbg_end(&mut self, cx: &mut Context<Self>) {
        self.debug.session = None;
        self.debug.session_gen += 1;
        self.debug.unverified.clear();
        self.dbg_clear_exec(cx);
        let ids: Vec<u64> = self.debug.marks.keys().copied().collect();
        for id in ids {
            let bps = self.dbg_editor_bps(id, cx);
            self.dbg_set_marks(id, &bps, cx);
        }
        cx.notify();
    }

    fn dbg_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((file, plan)) = self.debug.session.as_ref().map(|s| (s.file.clone(), s.plan.clone())) else {
            self.dbg_start(window, cx);
            return;
        };
        // Attaching or launching a program again rather than a file.
        let again = plan.target.is_some().then_some(plan);
        self.dbg_stop(cx);
        let session_gen = self.debug.session_gen;
        cx.spawn_in(window, async move |this, cx| {
            // Wait for the old session to finish (or give up after a moment).
            for _ in 0..30 {
                let done = this.update(cx, |this, _| this.debug.session.is_none() || this.debug.session_gen != session_gen).unwrap_or(true);
                if done {
                    break;
                }
                smol::Timer::after(Duration::from_millis(100)).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug.session = None;
                match again {
                    Some(plan) => this.dbg_run_plan(Ok(plan), file, window, cx),
                    None => {
                        this.open_path(file, window, cx);
                        this.dbg_start_file(window, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn dbg_show_exec(&mut self, path: &Path, line: u32, cx: &mut Context<Self>) {
        self.dbg_clear_exec(cx);
        let Some(b) = self.buffers.iter().find(|b| b.path.as_deref() == Some(path)) else { return };
        let (Some(editor), Some(marks)) = (b.editor().cloned(), self.debug.marks.get(&b.id)) else { return };
        let text = editor.read(cx).text().clone();
        let row = (line.max(1) as usize - 1).min(text.lines_len().saturating_sub(1));
        let start = text.line_start_offset(row);
        let next = if row + 1 < text.lines_len() { text.line_start_offset(row + 1) } else { text.len() };
        let color: Hsla = rgb(EXEC).into();
        marks.exec_gutter.set(vec![GutterDecoration::new(start..(start + 1).min(text.len()).max(start)).with_color(color).with_ring()], cx);
        marks.exec_line.set(
            vec![RangeDecoration::new(start..next).with_style(RangeDecorationStyle::Fill).with_color(color.opacity(0.16))],
            cx,
        );
    }

    fn dbg_clear_exec(&mut self, cx: &mut Context<Self>) {
        for m in self.debug.marks.values() {
            m.exec_gutter.clear(cx);
            m.exec_line.clear(cx);
        }
    }

    pub(super) fn dbg_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(missing) = self.debug.missing.clone() else { return };
        if self.debug.busy.is_some() {
            return;
        }
        let (log_tx, log_rx) = smol::channel::unbounded::<String>();
        self.debug.busy = Some(match missing {
            Missing::Debugpy => "Installing debugpy…".into(),
            Missing::Delve => "Installing Delve…".into(),
            Missing::Netcoredbg => "Downloading netcoredbg…".into(),
            Missing::Jdtls => "Downloading the Java language server…".into(),
            _ => "Downloading js-debug…".into(),
        });
        cx.spawn(async move |this, cx| {
            while let Ok(line) = log_rx.recv().await {
                if this.update(cx, |this, cx| {
                    this.dbg_log(LineKind::Info, &line);
                    cx.notify();
                })
                .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let task = cx.background_spawn(async move {
            match missing {
                Missing::Debugpy => debug::install_debugpy(&log_tx),
                Missing::JsDebug => debug::install_js_debug(&log_tx),
                Missing::Delve => debug::install_delve(&log_tx),
                Missing::Netcoredbg => debug::install_netcoredbg(&log_tx),
                Missing::Jdtls => crate::java_debug::install(&log_tx, &|| false),
                _ => Ok(()),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug.busy = None;
                match result {
                    Ok(()) => {
                        this.debug.missing = None;
                        this.dbg_log(LineKind::Info, "Installed. Starting the debugger…");
                        this.dbg_start(window, cx);
                    }
                    Err(err) => this.dbg_log(LineKind::Err, &format!("Install failed: {err}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn debug_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &StartDebugging, window, cx| this.dbg_start_or_continue(window, cx)))
            .on_action(cx.listener(|this, _: &StopDebugging, _, cx| this.dbg_stop(cx)))
            .on_action(cx.listener(|this, _: &RestartDebugging, window, cx| this.dbg_restart(window, cx)))
            .on_action(cx.listener(|this, _: &PauseDebugging, window, cx| this.dbg_command("pause", window, cx)))
            .on_action(cx.listener(|this, _: &StepOver, window, cx| this.dbg_command("next", window, cx)))
            .on_action(cx.listener(|this, _: &StepInto, window, cx| this.dbg_command("stepIn", window, cx)))
            .on_action(cx.listener(|this, _: &StepOut, window, cx| this.dbg_command("stepOut", window, cx)))
            .on_action(cx.listener(|this, _: &ToggleBreakpoint, _, cx| this.dbg_toggle_at_cursor(cx)))
            .on_action(cx.listener(|this, _: &RemoveAllBreakpoints, _, cx| this.dbg_remove_all(cx)))
            .on_action(cx.listener(|this, _: &ShowDebug, window, cx| this.dbg_show_panel(window, cx)))
            .on_action(cx.listener(|this, _: &AddConditionalBreakpoint, window, cx| this.dbg_setting_at_cursor(Some(BpSetting::Condition), window, cx)))
            .on_action(cx.listener(|this, _: &AddLogpoint, window, cx| this.dbg_setting_at_cursor(Some(BpSetting::Log), window, cx)))
            .on_action(cx.listener(|this, _: &EditBreakpoint, window, cx| this.dbg_setting_at_cursor(None, window, cx)))
            .on_action(cx.listener(|this, _: &RunToCursor, window, cx| this.dbg_run_to_cursor(window, cx)))
            .on_action(cx.listener(|this, _: &AddWatch, window, cx| this.dbg_ask_watch(window, cx)))
            .on_action(cx.listener(|this, _: &SelectAndStartDebugging, window, cx| this.dbg_select_and_start(window, cx)))
    }

    // ------------------------------------------------------------- views

    /// Status bar label while a session runs.
    pub(super) fn dbg_status_label(&self) -> Option<(String, bool)> {
        let s = self.debug.session.as_ref()?;
        let name = s.plan.target.clone().unwrap_or_else(|| s.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        Some(match &s.status {
            Status::Building => (format!("Building {name}"), false),
            Status::Starting => (format!("Starting {name}"), false),
            Status::Running => (format!("Debugging {name} ({})", s.name), false),
            Status::Paused(_) => (format!("Paused · {name}"), true),
        })
    }

    pub(super) fn render_debug(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let session = self.debug.session.as_ref();
        let paused = session.is_some_and(|s| matches!(s.status, Status::Paused(_)));
        let running = session.is_some_and(|s| s.status == Status::Running);
        let status_text = match session.map(|s| &s.status) {
            None => "Not debugging · F5 debugs the current file".to_string(),
            Some(Status::Building) => "Building…".into(),
            Some(Status::Starting) => "Starting…".into(),
            Some(Status::Running) => "Running".into(),
            Some(Status::Paused(r)) => r.clone(),
        };
        let tool = |id: &'static str, icon: Lucide, tip: &'static str, enabled: bool| {
            Button::new(id).xsmall().ghost().icon(icon).tooltip(tip).disabled(!enabled)
        };
        let toolbar = h_flex()
            .h(px(30.))
            .px_2()
            .gap_0p5()
            .border_b_1()
            .border_color(theme.border.opacity(0.6))
            .child(if paused {
                tool("dbg-continue", Lucide::Play, "Continue (F5)", true)
                    .on_click(cx.listener(|this, _, window, cx| this.dbg_command("continue", window, cx)))
                    .into_any_element()
            } else if session.is_some() {
                tool("dbg-pause", Lucide::Pause, "Pause (F6)", running)
                    .on_click(cx.listener(|this, _, window, cx| this.dbg_command("pause", window, cx)))
                    .into_any_element()
            } else {
                tool("dbg-start", Lucide::Play, "Start Debugging (F5)", true)
                    .on_click(cx.listener(|this, _, window, cx| this.dbg_start(window, cx)))
                    .into_any_element()
            })
            .child(tool("dbg-over", Lucide::Redo2, "Step Over (F10)", paused).on_click(cx.listener(|this, _, window, cx| this.dbg_command("next", window, cx))))
            .child(tool("dbg-into", Lucide::ArrowDownToLine, "Step Into (F11)", paused).on_click(cx.listener(|this, _, window, cx| this.dbg_command("stepIn", window, cx))))
            .child(tool("dbg-out", Lucide::ArrowUpFromLine, crate::util::keys("Step Out (⇧F11)"), paused).on_click(cx.listener(|this, _, window, cx| this.dbg_command("stepOut", window, cx))))
            .child(tool("dbg-restart", Lucide::RotateCcw, crate::util::keys("Restart (⇧⌘F5)"), session.is_some()).on_click(cx.listener(|this, _, window, cx| this.dbg_restart(window, cx))))
            .child(tool("dbg-stop", Lucide::Square, crate::util::keys("Stop (⇧F5)"), session.is_some()).on_click(cx.listener(|this, _, _, cx| this.dbg_stop(cx))))
            .child(div().w(px(1.)).h(px(14.)).mx_1p5().bg(theme.border))
            .child(
                div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(if paused { rgb(EXEC).into() } else if session.is_some() { theme.success } else { theme.muted_foreground.opacity(0.4) }),
            )
            .child(div().pl_1p5().text_xs().text_color(theme.muted_foreground).truncate().child(status_text))
            .child(div().flex_1())
            .when_some(self.debug.missing.as_ref().and_then(|m| m.kit()), |d, kit| {
                d.child(
                    Button::new("dbg-kit")
                        .xsmall()
                        .primary()
                        .label(format!("Set Up {}", kit.name))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // Debugging this file starts by itself once it's
                            // there, whatever is in front by then.
                            let file = this.active.and_then(|ix| this.buffers.get(ix)).and_then(|b| Some((b.path.clone()?, b.language.clone())));
                            let then: Option<Box<dyn FnOnce(&mut Self, &mut Window, &mut Context<Self>)>> = match file {
                                Some((file, language)) => Some(Box::new(move |this, window, cx| {
                                    let plan = debug::plan(&file, &language, this.root(cx).as_deref());
                                    this.dbg_run_plan(plan, file, window, cx);
                                })),
                                None => None,
                            };
                            this.offer_kit(kit, then, window, cx)
                        })),
                )
            })
            .when_some(self.debug.missing.as_ref().filter(|m| m.installable()), |d, _| {
                d.child(
                    Button::new("dbg-install")
                        .xsmall()
                        .primary()
                        .label(self.debug.busy.clone().unwrap_or_else(|| "Install Debugger".into()))
                        .disabled(self.debug.busy.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.dbg_install(window, cx))),
                )
            })
            .child(
                Button::new("dbg-clear")
                    .xsmall()
                    .ghost()
                    .icon(Lucide::Eraser)
                    .tooltip("Clear Console")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.debug.console.clear();
                        cx.notify();
                    })),
            );

        let split = h_resizable("debug-split")
            .child(resizable_panel().size(px(260.)).size_range(px(160.)..px(600.)).child(self.render_debug_stack(cx)))
            .child(resizable_panel().size(px(320.)).size_range(px(160.)..px(900.)).child(self.render_debug_vars(cx)))
            .child(resizable_panel().size_range(px(200.)..Pixels::MAX).child(self.render_debug_console(cx)));
        v_flex().size_full().child(toolbar).child(div().flex_1().min_h_0().child(split)).into_any_element()
    }

    fn section_header(&self, label: &'static str, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .px_2()
            .pt_1p5()
            .pb_1()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(label)
    }

    fn render_debug_stack(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let session = self.debug.session.as_ref();
        let frames: Vec<Frame> = session.map(|s| s.frames.clone()).unwrap_or_default();
        let selected = session.and_then(|s| s.frame);
        let breakpoints = self.dbg_all(cx);
        let mono = theme.mono_font_family.clone();
        v_flex()
            .id("dbg-stack")
            .size_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border.opacity(0.5))
            .child(self.section_header("Call stack", cx))
            .when(frames.is_empty(), |d| {
                d.child(div().px_2().pb_2().text_xs().text_color(theme.muted_foreground.opacity(0.7)).child(if session.is_some() {
                    "Pause to see the stack."
                } else {
                    "—"
                }))
            })
            .children(frames.into_iter().map(|f| {
                let active = selected == Some(f.id);
                let location = f
                    .path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| format!("{}:{}", n.to_string_lossy(), f.line))
                    .unwrap_or_default();
                let id = f.id;
                h_flex()
                    .id(("frame", f.id as u64))
                    .px_2()
                    .h(px(22.))
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme.list_active))
                    .hover(|d| d.bg(theme.list_hover))
                    .when(f.path.as_ref().is_none_or(|p| !p.is_file()), |d| d.opacity(0.55))
                    .child(div().flex_1().truncate().font_family(mono.clone()).child(f.name.clone()))
                    .child(div().text_color(theme.muted_foreground).child(location))
                    .on_click(cx.listener(move |this, _, window, cx| this.dbg_select_frame(id, window, cx)))
            }))
            .child(self.section_header("Breakpoints", cx))
            .when(breakpoints.is_empty(), |d| {
                d.child(div().px_2().pb_2().text_xs().text_color(theme.muted_foreground.opacity(0.7)).child("Click left of a line number, or press F9."))
            })
            .children(breakpoints.into_iter().flat_map(|(path, bps)| {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                bps.into_iter().map(move |(line, meta)| (path.clone(), name.clone(), line, meta))
            }).map(|(path, name, line, meta)| {
                let unverified = self.debug.session.is_some() && self.debug.unverified.contains(&(path.clone(), line));
                let open_path = path.clone();
                let remove_path = path.clone();
                let edit_path = path.clone();
                let color = bp_color(&meta);
                let summary = bp_summary(&meta);
                let label = if summary.is_empty() { format!("{name}, line {line}") } else { format!("{name}, line {line}, {summary}") };
                let key = SharedString::from(format!("bp-{}-{line}", path.display()));
                h_flex()
                    .id(ElementId::Name(key.clone()))
                    .group(key.clone())
                    .role(Role::ListItem)
                    .aria_label(label)
                    .px_2()
                    .h(px(22.))
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.list_hover))
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded_full()
                            .when(!unverified, |d| d.bg(color))
                            .when(unverified, |d| d.border_1().border_color(color)),
                    )
                    .child(div().flex_none().max_w(px(140.)).truncate().child(name))
                    .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).text_color(theme.muted_foreground).child(summary))
                    .child(div().flex_none().text_color(theme.muted_foreground).child(line.to_string()))
                    .child(
                        div()
                            .id(ElementId::Name(format!("{key}-edit").into()))
                            .role(Role::Button)
                            .aria_label(crate::i18n::tr("Edit Breakpoint"))
                            .invisible()
                            .group_hover(key.clone(), |d| d.visible())
                            .child(gpui_kit::component::Icon::new(Lucide::Pencil).size(px(11.)).text_color(theme.muted_foreground))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.dbg_edit_breakpoint(edit_path.clone(), line, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(format!("{key}-x").into()))
                            .role(Role::Button)
                            .aria_label(crate::i18n::tr("Remove Breakpoint"))
                            .invisible()
                            .group_hover(key, |d| d.visible())
                            .child(gpui_kit::component::Icon::new(Lucide::X).size(px(11.)).text_color(theme.muted_foreground))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.dbg_remove_breakpoint(&remove_path, line, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_path(open_path.clone(), window, cx);
                        this.go_to(line, 1, window, cx);
                    }))
            }))
            .into_any_element()
    }

    fn dbg_remove_breakpoint(&mut self, path: &Path, line: u32, cx: &mut Context<Self>) {
        self.dbg_modify(path, line, |_| None, cx);
    }

    fn render_debug_vars(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(s) = self.debug.session.as_ref() {
            for (name, reference) in &s.scopes {
                rows.push(self.var_row(0, name, None, None, *reference, true, &mono, cx));
                if s.open.contains(reference) {
                    self.push_vars(&mut rows, *reference, 1, &mono, 0, cx);
                }
            }
        }
        let empty = rows.is_empty();
        let watch_rows = self.render_watch_rows(&mono, cx);
        v_flex()
            .id("dbg-vars")
            .size_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border.opacity(0.5))
            .child(
                h_flex()
                    .justify_between()
                    .pr_1()
                    .child(self.section_header("Watch", cx))
                    .child(
                        Button::new("dbg-add-watch")
                            .xsmall()
                            .ghost()
                            .icon(Lucide::Plus)
                            .tooltip(crate::i18n::tr("Add Watch Expression"))
                            .on_click(cx.listener(|this, _, window, cx| this.dbg_ask_watch(window, cx))),
                    ),
            )
            .children(watch_rows)
            .child(self.section_header("Variables", cx))
            .when(empty, |d| d.child(div().px_2().text_xs().text_color(theme.muted_foreground.opacity(0.7)).child("—")))
            .children(rows)
            .into_any_element()
    }

    /// The Watch list: each expression and its value at this stop.
    fn render_watch_rows(&self, mono: &SharedString, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let watches = self.dbg_watches();
        if watches.is_empty() {
            return vec![div().px_2().pb_1().text_xs().text_color(theme.muted_foreground.opacity(0.7)).child(crate::i18n::tr("Add an expression to see its value each time the program pauses.")).into_any_element()];
        }
        let session = self.debug.session.as_ref();
        let paused = session.is_some_and(|s| matches!(s.status, Status::Paused(_)));
        let mut rows = Vec::new();
        for (ix, expression) in watches.into_iter().enumerate() {
            let value = session.and_then(|s| s.watch.get(&expression)).cloned();
            let reference = match &value {
                Some(Ok((_, r))) if paused => *r,
                _ => 0,
            };
            let open = reference > 0 && session.is_some_and(|s| s.open.contains(&reference));
            let (shown, failed) = match &value {
                Some(Ok((v, _))) => (v.replace('\n', " "), false),
                Some(Err(e)) => (e.replace('\n', " "), true),
                None if paused => (crate::i18n::tr("Loading…").to_string(), false),
                None => (crate::i18n::tr("not available").to_string(), true),
            };
            let key = SharedString::from(format!("watch-{ix}"));
            let remove = expression.clone();
            rows.push(
                h_flex()
                    .id(ElementId::Name(key.clone()))
                    .group(key.clone())
                    .role(Role::ListItem)
                    .aria_label(format!("{expression} = {shown}"))
                    .pl(px(6.))
                    .pr_2()
                    .h(px(21.))
                    .gap_1()
                    .text_xs()
                    .when(reference > 0, |d| d.cursor_pointer())
                    .hover(|d| d.bg(theme.list_hover))
                    .child(div().w(px(12.)).flex_shrink_0().when(reference > 0, |d| {
                        d.child(gpui_kit::component::Icon::new(if open { Lucide::ChevronDown } else { Lucide::ChevronRight }).size(px(11.)).text_color(theme.muted_foreground))
                    }))
                    .child(div().flex_shrink_0().max_w(px(160.)).truncate().font_family(mono.clone()).text_color(theme.primary).child(expression.clone()))
                    .child(div().text_color(theme.muted_foreground).child("="))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .when(failed, |d| d.text_color(theme.muted_foreground.opacity(0.75)).italic())
                            .when(!paused && !failed, |d| d.opacity(0.55))
                            .child(shown),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(format!("{key}-x").into()))
                            .role(Role::Button)
                            .aria_label(crate::i18n::tr("Remove Watch Expression"))
                            .invisible()
                            .group_hover(key, |d| d.visible())
                            .child(gpui_kit::component::Icon::new(Lucide::X).size(px(11.)).text_color(theme.muted_foreground))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.dbg_remove_watch(&remove, cx);
                            })),
                    )
                    .when(reference > 0, |d| d.on_click(cx.listener(move |this, _, _, cx| this.dbg_toggle_var(reference, cx))))
                    .into_any_element(),
            );
            if open {
                self.push_vars(&mut rows, reference, 1, mono, 0, cx);
            }
        }
        rows
    }

    fn push_vars(&self, rows: &mut Vec<AnyElement>, reference: i64, depth: usize, mono: &SharedString, guard: usize, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref() else { return };
        let Some(vars) = s.vars.get(&reference) else {
            rows.push(div().pl(px(12. + depth as f32 * 14.)).text_xs().text_color(cx.theme().muted_foreground).child("Loading…").into_any_element());
            return;
        };
        if guard > 12 || rows.len() > 2000 {
            return;
        }
        for v in vars.clone() {
            rows.push(self.var_row(depth, &v.name, Some(&v.value), v.ty.as_deref(), v.reference, false, mono, cx));
            if v.reference > 0 && s.open.contains(&v.reference) {
                self.push_vars(rows, v.reference, depth + 1, mono, guard + 1, cx);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn var_row(&self, depth: usize, name: &str, value: Option<&str>, ty: Option<&str>, reference: i64, scope: bool, mono: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let open = self.debug.session.as_ref().is_some_and(|s| s.open.contains(&reference));
        let expandable = reference > 0;
        let key = SharedString::from(format!("var-{depth}-{reference}-{name}"));
        h_flex()
            .id(ElementId::Name(key))
            .pl(px(6. + depth as f32 * 14.))
            .pr_2()
            .h(px(21.))
            .gap_1()
            .text_xs()
            .when(expandable, |d| d.cursor_pointer().hover(|d| d.bg(theme.list_hover)))
            .child(
                div().w(px(12.)).flex_shrink_0().when(expandable, |d| {
                    d.child(gpui_kit::component::Icon::new(if open { Lucide::ChevronDown } else { Lucide::ChevronRight }).size(px(11.)).text_color(theme.muted_foreground))
                }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .when(scope, |d| d.font_weight(FontWeight::MEDIUM))
                    .when(!scope, |d| d.font_family(mono.clone()).text_color(theme.primary))
                    .child(name.to_string()),
            )
            .when_some(value, |d, v| {
                d.child(div().text_color(theme.muted_foreground).child("="))
                    .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).child(v.replace('\n', " ")))
            })
            .when_some(ty.filter(|_| value.is_some()), |d, t| d.child(div().flex_shrink_0().text_color(theme.muted_foreground.opacity(0.6)).child(t.to_string())))
            .when(expandable, |d| d.on_click(cx.listener(move |this, _, _, cx| this.dbg_toggle_var(reference, cx))))
            .into_any_element()
    }

    fn render_debug_console(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let lines = self.debug.console.clone();
        let mono = theme.mono_font_family.clone();
        let (fg, muted, err, accent) = (theme.foreground, theme.muted_foreground, theme.danger, theme.primary);
        v_flex()
            .size_full()
            .child(self.section_header("Console", cx))
            .child(
                uniform_list("dbg-console", lines.len(), move |range, _, _| {
                    range
                        .map(|i| {
                            let (kind, text) = &lines[i];
                            let color = match kind {
                                LineKind::Out => fg,
                                LineKind::Err => err,
                                LineKind::Info => muted,
                                LineKind::Input => accent,
                                LineKind::Result => fg,
                            };
                            div()
                                .h(px(18.))
                                .px_2()
                                .whitespace_nowrap()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(color)
                                .child(if text.is_empty() { " ".to_string() } else { text.replace('\t', "    ") })
                        })
                        .collect()
                })
                .track_scroll(&self.debug.console_scroll)
                .flex_1(),
            )
            .when_some(self.debug.repl.clone(), |d, input| {
                d.child(div().p_1p5().border_t_1().border_color(theme.border.opacity(0.5)).child(Input::new(&input).small()))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{BreakpointMeta, Workspace};
    use serde_json::json;

    #[test]
    fn settings_go_only_to_adapters_that_take_them() {
        let bps = vec![
            (3, BreakpointMeta::default()),
            (5, BreakpointMeta { condition: Some("i == 3".into()), hit: Some("2".into()), log: None }),
            (7, BreakpointMeta { log: Some("i is {i}".into()), ..Default::default() }),
        ];
        let all = json!({"supportsConditionalBreakpoints": true, "supportsHitConditionalBreakpoints": true, "supportsLogPoints": true});
        let mut missing = Vec::new();
        let sent = Workspace::dbg_breakpoint_args(&all, &bps, &mut missing);
        assert!(missing.is_empty());
        assert_eq!(sent, vec![json!({"line": 3}), json!({"line": 5, "condition": "i == 3", "hitCondition": "2"}), json!({"line": 7, "logMessage": "i is {i}"})]);
        let mut missing = Vec::new();
        let sent = Workspace::dbg_breakpoint_args(&json!({"supportsConditionalBreakpoints": true}), &bps, &mut missing);
        // A logpoint isn't sent as a plain breakpoint: the program would pause.
        assert_eq!(sent, vec![json!({"line": 3}), json!({"line": 5, "condition": "i == 3"})]);
        assert_eq!(missing, vec!["hit counts", "logpoints"]);
    }
}
