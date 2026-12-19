//! Running notebooks from their tab: Run All, ▶ Run on a cell, Interrupt,
//! Restart and Clear Outputs. Outputs are written into the .ipynb and the
//! page reloads at the cell that ran.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::Notification,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{BufferKind, Workspace};
use crate::{
    notebook::{self, Kernel},
    viewer::DocKind,
};

actions!(notebook_cmd, [RunAllCells, InterruptKernel, RestartKernel, ClearOutputs]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Notebook: Run All Cells", None, Box::new(RunAllCells)),
        ("Notebook: Interrupt", None, Box::new(InterruptKernel)),
        ("Notebook: Restart Kernel", None, Box::new(RestartKernel)),
        ("Notebook: Clear All Outputs", None, Box::new(ClearOutputs)),
    ]
}

#[derive(Default)]
pub struct NotebookState {
    kernels: HashMap<PathBuf, Kernel>,
    /// Cells waiting to run, per notebook; the bool stops the rest when one fails.
    queue: HashMap<PathBuf, VecDeque<(usize, bool)>>,
    running: HashMap<PathBuf, usize>,
    counts: HashMap<PathBuf, u64>,
    polling: bool,
    /// Notebooks whose kernel was restarted while a cell ran: drop its answer.
    restarted: HashSet<PathBuf>,
}

struct NotebookNotice;

impl Workspace {
    pub(super) fn notebook_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &RunAllCells, window, cx| {
            if let Some(path) = this.nb_active() {
                this.nb_run_all(path, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &InterruptKernel, _, cx| {
            if let Some(path) = this.nb_active() {
                this.nb_interrupt(&path, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &RestartKernel, window, cx| {
            if let Some(path) = this.nb_active() {
                this.nb_restart(&path, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ClearOutputs, window, cx| {
            if let Some(path) = this.nb_active() {
                this.nb_clear(&path, window, cx);
            }
        }))
    }

    /// The notebook in the active tab.
    pub(super) fn nb_active(&self) -> Option<PathBuf> {
        let b = self.buffers.get(self.active?)?;
        matches!(b.kind, BufferKind::Doc(_, DocKind::Notebook)).then(|| b.path.clone()).flatten()
    }

    /// Pick up ▶ Run clicks from notebook pages (once per window).
    pub(super) fn nb_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notebooks.polling {
            return;
        }
        self.notebooks.polling = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                smol::Timer::after(Duration::from_millis(150)).await;
                let requests = notebook::take_requests();
                if requests.is_empty() {
                    continue;
                }
                let alive = this
                    .update_in(cx, |w, window, cx| {
                        for (path, cell) in requests {
                            // Only from the notebook in front: a link in one
                            // document can't run another.
                            if w.nb_active().as_deref() == Some(path.as_path()) {
                                w.nb_run(path, vec![(cell, false)], window, cx);
                            }
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// Status for the notebook header, e.g. "Running cell 3".
    pub(super) fn nb_status(&self, path: &Path) -> Option<String> {
        let cell = *self.notebooks.running.get(path)?;
        let waiting = self.notebooks.queue.get(path).map_or(0, |q| q.len());
        Some(if waiting > 0 { format!("Running cell {}, {waiting} more", cell + 1) } else { format!("Running cell {}", cell + 1) })
    }

    /// Buttons for a notebook's header.
    pub(super) fn nb_header(&self, path: &Path, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let busy = self.notebooks.running.contains_key(path);
        let has_kernel = self.notebooks.kernels.contains_key(path);
        h_flex()
            .gap_1()
            .when_some(self.nb_status(path), |d, s| d.child(div().text_color(theme.primary).mr_1().child(s)))
            .child(
                Button::new("nb-run-all")
                    .xsmall()
                    .ghost()
                    .icon(Lucide::Play)
                    .label("Run All")
                    .disabled(busy)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(RunAllCells), cx)),
            )
            .when(busy, |d| {
                d.child(
                    Button::new("nb-interrupt")
                        .xsmall()
                        .ghost()
                        .icon(Lucide::Square)
                        .label("Interrupt")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(InterruptKernel), cx)),
                )
            })
            .when(has_kernel, |d| {
                d.child(
                    Button::new("nb-restart")
                        .xsmall()
                        .ghost()
                        .icon(Lucide::RotateCcw)
                        .label("Restart")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(RestartKernel), cx)),
                )
            })
            .child(
                Button::new("nb-clear")
                    .xsmall()
                    .ghost()
                    .icon(Lucide::Eraser)
                    .label("Clear Outputs")
                    .disabled(busy)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ClearOutputs), cx)),
            )
    }

    fn nb_read(path: &Path) -> Result<serde_json::Value, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("couldn't read the notebook: {e}"))?;
        serde_json::from_str(&text).map_err(|_| "the notebook isn't valid JSON".to_string())
    }

    fn nb_notify(&self, message: impl Into<SharedString>, error: bool, window: &mut Window, cx: &mut App) {
        let n = if error { Notification::error(message.into()) } else { Notification::info(message.into()) };
        window.push_notification(n.id::<NotebookNotice>(), cx);
    }

    pub(super) fn nb_run_all(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match Self::nb_read(&path) {
            Ok(nb) => {
                let cells: Vec<(usize, bool)> = notebook::code_cells(&nb).into_iter().map(|c| (c, true)).collect();
                self.nb_run(path, cells, window, cx);
            }
            Err(e) => self.nb_notify(e, true, window, cx),
        }
    }

    /// Queue cells and start running if this notebook is idle.
    pub(super) fn nb_run(&mut self, path: PathBuf, cells: Vec<(usize, bool)>, window: &mut Window, cx: &mut Context<Self>) {
        let nb = match Self::nb_read(&path) {
            Ok(nb) => nb,
            Err(e) => return self.nb_notify(e, true, window, cx),
        };
        let lang = notebook::language(&nb);
        if lang != "python" {
            return self.nb_notify(format!("QStar runs Python notebooks; this one is {lang}. Use Run (⌘R) to run it with Jupyter."), true, window, cx);
        }
        self.notebooks.queue.entry(path.clone()).or_default().extend(cells);
        if !self.notebooks.running.contains_key(&path) {
            self.nb_next(path, window, cx);
        }
        cx.notify();
    }

    /// Run the next queued cell of a notebook.
    fn nb_next(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cell, stop_on_error)) = self.notebooks.queue.get_mut(&path).and_then(|q| q.pop_front()) else {
            self.notebooks.running.remove(&path);
            cx.notify();
            return;
        };
        let code = match Self::nb_read(&path).map(|nb| notebook::source(&nb, cell)) {
            Ok(Some(code)) => code,
            Ok(None) => return self.nb_next(path, window, cx),
            Err(e) => {
                self.notebooks.queue.remove(&path);
                self.notebooks.running.remove(&path);
                return self.nb_notify(e, true, window, cx);
            }
        };
        // A kernel for this notebook, started in its folder.
        let alive = self.notebooks.kernels.get_mut(&path).is_some_and(|k| k.alive());
        if !alive {
            let python = Kernel::python(self.root(cx).as_deref(), &path);
            let cwd = path.parent().map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir);
            match Kernel::start(&python, &cwd) {
                Ok(k) => {
                    self.notebooks.kernels.insert(path.clone(), k);
                    self.notebooks.counts.insert(path.clone(), 0);
                }
                Err(e) => {
                    self.notebooks.queue.remove(&path);
                    self.notebooks.running.remove(&path);
                    return self.nb_notify(format!("Couldn't start {}: {e}", python.display()), true, window, cx);
                }
            }
        }
        let runner = self.notebooks.kernels[&path].runner();
        self.notebooks.running.insert(path.clone(), cell);
        self.notebooks.restarted.remove(&path);
        cx.notify();
        let task = cx.background_spawn(async move { runner.run(&code) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if w.notebooks.restarted.remove(&path) {
                    return;
                }
                match answer {
                    Ok(result) => {
                        let count = {
                            let c = w.notebooks.counts.entry(path.clone()).or_insert(0);
                            *c += 1;
                            *c
                        };
                        match Self::nb_read(&path) {
                            Ok(mut nb) => {
                                notebook::set_outputs(&mut nb, cell, count, &result);
                                if let Err(e) = notebook::save(&path, &nb) {
                                    w.nb_notify(format!("Couldn't save the outputs: {e}"), true, window, cx);
                                }
                            }
                            Err(e) => w.nb_notify(e, true, window, cx),
                        }
                        w.nb_reload(&path, Some(cell), cx);
                        if result.failed() && stop_on_error {
                            w.notebooks.queue.remove(&path);
                        }
                    }
                    Err(e) => {
                        w.notebooks.queue.remove(&path);
                        w.notebooks.kernels.remove(&path);
                        w.nb_notify(format!("The notebook's Python stopped ({e}). Run again to start a new one."), true, window, cx);
                    }
                }
                w.nb_next(path.clone(), window, cx);
            });
        })
        .detach();
    }

    /// Reload a notebook's page, at a cell.
    fn nb_reload(&self, path: &Path, cell: Option<usize>, cx: &mut Context<Self>) {
        for b in &self.buffers {
            if b.path.as_deref() == Some(path)
                && let BufferKind::Doc(view, DocKind::Notebook) = &b.kind
            {
                let mut url = crate::viewer::view_url(path);
                if let Some(c) = cell {
                    url.push_str(&format!("#cell-{c}"));
                }
                view.update(cx, |v, _| v.load_url(&url));
            }
        }
    }

    pub(super) fn nb_interrupt(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.notebooks.queue.remove(path);
        if let Some(k) = self.notebooks.kernels.get(path) {
            k.interrupt();
        }
        cx.notify();
    }

    pub(super) fn nb_restart(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.notebooks.queue.remove(path);
        if self.notebooks.running.remove(path).is_some() {
            self.notebooks.restarted.insert(path.to_path_buf());
        }
        self.notebooks.kernels.remove(path);
        self.notebooks.counts.remove(path);
        self.nb_notify("Kernel restarted: variables are cleared", false, window, cx);
        cx.notify();
    }

    pub(super) fn nb_clear(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match Self::nb_read(path) {
            Ok(mut nb) => {
                notebook::clear_outputs(&mut nb);
                if let Err(e) = notebook::save(path, &nb) {
                    return self.nb_notify(format!("Couldn't save: {e}"), true, window, cx);
                }
                self.nb_reload(path, None, cx);
            }
            Err(e) => self.nb_notify(e, true, window, cx),
        }
    }

    /// `--selftest-notebook`: writes `$TMPDIR/qstar-notebook-report.txt`.
    pub(super) fn notebook_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::Instant;
        let base = std::env::temp_dir().join(format!("qstar-nb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let nb = serde_json::json!({
            "cells": [
                { "cell_type": "markdown", "metadata": {}, "source": ["# Numbers"] },
                { "cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": ["x = 21\n", "%matplotlib inline"] },
                { "cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": ["print('hello')\n", "x * 2"] },
                { "cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": ["1 / 0"] },
                { "cell_type": "code", "metadata": {}, "execution_count": null, "outputs": [], "source": ["after = True"] }
            ],
            "metadata": { "kernelspec": { "language": "python", "name": "python3", "display_name": "Python 3" } },
            "nbformat": 4, "nbformat_minor": 5
        });
        let file = dir.join("nums.ipynb");
        notebook::save(&file, &nb).unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            }
            let read = |f: &Path| Workspace::nb_read(f).unwrap_or_default();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(file.clone(), window, cx));
            let opened = until(&this, cx, 10, |w, _| w.nb_active().as_deref() == Some(file.as_path())).await;
            report.push((opened, "the notebook opens in its viewer".into()));
            let page = crate::viewer::render(&file, DocKind::Notebook, &crate::viewer::Palette::plain());
            report.push((page.matches("qstar://localhost/run/").count() == 4, "each code cell has a ▶ Run link".into()));

            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(RunAllCells), cx));
            let started = until(&this, cx, 5, |w, _| w.notebooks.running.contains_key(&file)).await;
            let done = until(&this, cx, 30, |w, _| !w.notebooks.running.contains_key(&file)).await;
            let nb = read(&file);
            let out2 = &nb["cells"][2]["outputs"];
            report.push((started && done, "Run All runs, then finishes".into()));
            report.push((
                out2[0]["text"] == serde_json::json!(["hello\n"]) && out2[1]["data"]["text/plain"] == serde_json::json!(["42"]),
                format!("printed text and the last value are saved as outputs ({out2})"),
            ));
            report.push((nb["cells"][1]["execution_count"] == 1 && nb["cells"][2]["execution_count"] == 2, "cells are numbered in run order".into()));
            report.push((nb["cells"][3]["outputs"][0]["ename"] == "ZeroDivisionError", "an error is shown as the cell's output".into()));
            report.push((nb["cells"][4]["outputs"].as_array().is_some_and(|a| a.is_empty()) && nb["cells"][4]["execution_count"].is_null(), "Run All stops at the error".into()));

            // A ▶ Run click on the last cell: state from earlier cells is kept.
            notebook::request(file.clone(), 2);
            let ok = until(&this, cx, 15, |_, _| read(&file)["cells"][2]["execution_count"] == 4).await;
            report.push((ok, "▶ Run on one cell runs it again in the same kernel".into()));

            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(RestartKernel), cx));
            notebook::request(file.clone(), 2);
            let ok = until(&this, cx, 15, |_, _| read(&file)["cells"][2]["outputs"].as_array().is_some_and(|a| a.iter().any(|o| o["ename"] == "NameError"))).await;
            report.push((ok, "after Restart the variables are gone".into()));

            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ClearOutputs), cx));
            let ok = until(&this, cx, 5, |_, _| notebook::code_cells(&read(&file)).iter().all(|&c| read(&file)["cells"][c]["outputs"] == serde_json::json!([]))).await;
            report.push((ok, "Clear Outputs empties every cell".into()));

            // Interrupt a long cell.
            let _ = this.update(cx, |w, _| {
                let mut nb = read(&file);
                nb["cells"][4]["source"] = serde_json::json!(["import time\n", "time.sleep(30)"]);
                let _ = notebook::save(&file, &nb);
                let _ = w;
            });
            notebook::request(file.clone(), 4);
            let running = until(&this, cx, 10, |w, _| w.notebooks.running.contains_key(&file)).await;
            smol::Timer::after(Duration::from_millis(600)).await;
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(InterruptKernel), cx));
            let stopped = until(&this, cx, 10, |w, _| !w.notebooks.running.contains_key(&file)).await;
            let ki = read(&file)["cells"][4]["outputs"].as_array().is_some_and(|a| a.iter().any(|o| o["ename"] == "KeyboardInterrupt"));
            report.push((running && stopped && ki, "Interrupt stops a running cell".into()));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-notebook-report.txt"), out);
            let _ = this.update(cx, |w, _| w.notebooks.kernels.clear());
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
