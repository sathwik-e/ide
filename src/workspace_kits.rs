//! Setting up a language with one click: the question before anything is
//! downloaded, the progress in the status bar, and the list of languages.
use super::*;
use crate::kits::{self, Job, Kit};
use gpui_kit::base::Disableable as _;

struct KitNotice;

type Then = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

/// What to go on with once a kit is there, and the project it was for: a
/// command for one project must never run in another, or on a server.
pub(super) struct Waiting {
    kit: &'static Kit,
    root: Option<PathBuf>,
    remote: Option<String>,
    then: Then,
}

impl Waiting {
    fn still_fits(&self, ws: &Workspace, cx: &App) -> bool {
        self.root == ws.root(cx) && self.remote == ws.remote_shell_line()
    }
}

impl Workspace {
    /// Ask to set `kit` up, saying what is downloaded and from where. When
    /// it's done, `then` goes on with what needed it.
    pub(super) fn offer_kit(&mut self, kit: &'static Kit, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        // Asked and agreed already: only wait for it.
        if let Some(job) = kits::running().into_iter().find(|j| j.kit == kit) {
            if then.is_some() {
                let text = format!("{} is still being set up. This starts when it's done.", kit.name);
                window.push_notification(Notification::info(text).id::<KitNotice>(), cx);
            }
            return self.follow_kit(job, then, window, cx);
        }
        let ws = cx.weak_entity();
        let then = Rc::new(std::cell::RefCell::new(then));
        let runs = then.borrow().is_some();
        let go = Rc::new(move |window: &mut Window, cx: &mut App| {
            window.close_dialog(cx);
            let then = then.borrow_mut().take();
            let _ = ws.update(cx, |this, cx| this.start_kit(kit, then, window, cx));
        });
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (enter, click) = (go.clone(), go.clone());
            let muted = cx.theme().muted_foreground;
            dialog
                .title(format!("Set up {}?", kit.name))
                .close_button(true)
                .child(v_flex().gap_2().text_sm().children(explain(kit).into_iter().enumerate().map(|(i, line)| div().when(i > 0, |d| d.text_color(muted)).child(line))))
                .on_ok(move |_, window, cx| {
                    enter(window, cx);
                    false
                })
                .footer(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1())
                        .child(Button::new("kit-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("kit-go").primary().label(if runs { "Set Up and Run" } else { "Set Up" }).on_click(move |_, window, cx| click(window, cx))),
                )
        });
    }

    fn start_kit(&mut self, kit: &'static Kit, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        if !kit.c_ready() && cfg!(target_os = "linux") {
            // apt asks for the password, so it runs where you can see it.
            let t = self.spawn_local_terminal(None, true, None, window, cx);
            t.update(cx, |t, _| t.run(kit.c_command(), false));
        }
        self.follow_kit(kits::start(kit), then, window, cx);
    }

    /// Show `job`'s progress until it ends, then go on.
    fn follow_kit(&mut self, job: Arc<Job>, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let followed = self.kit_waiting.iter().any(|(k, _)| *k == job.kit);
        if let Some(then) = then {
            // Only the last thing asked for goes on, however often you press Run.
            self.kit_waiting.retain(|(k, _)| *k != job.kit);
            let waiting = Waiting { kit: job.kit, root: self.root(cx), remote: self.remote_shell_line(), then };
            self.kit_waiting.push((job.kit, Some(waiting)));
        } else if !followed {
            self.kit_waiting.push((job.kit, None));
        }
        if followed {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut shown = String::new();
            let result = loop {
                if let Some(result) = job.result() {
                    break result;
                }
                let now = job.progress();
                if now != shown {
                    shown = now;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                cx.notify();
                let waiting = this.kit_waiting.iter().position(|(k, _)| *k == job.kit).and_then(|at| this.kit_waiting.remove(at).1);
                match result {
                    Ok(()) => {
                        this.tools_changed(window, cx);
                        if let Some(note) = job.note() {
                            let text = format!("Programs run, but something for the editor couldn't be added: {note}");
                            window.push_notification(Notification::warning(text).title(format!("{} is set up", job.kit.name)).id::<KitNotice>(), cx);
                        }
                        match waiting {
                            Some(w) if w.still_fits(this, cx) => (w.then)(this, window, cx),
                            Some(w) => {
                                let text = format!("{} is ready. The project changed meanwhile, so nothing was started.", w.kit.name);
                                window.push_notification(Notification::info(text).id::<KitNotice>(), cx);
                            }
                            None if job.note().is_some() => {}
                            None => window.push_notification(Notification::success(format!("{} is ready.", job.kit.name)).id::<KitNotice>(), cx),
                        }
                    }
                    Err(e) if e == kits::CANCELLED => {}
                    Err(e) => {
                        let (ws, kit) = (cx.weak_entity(), job.kit);
                        // Trying again still goes on with what you asked for.
                        let waiting = Rc::new(std::cell::RefCell::new(waiting));
                        let note = Notification::error(e).title(format!("Couldn't set up {}", kit.name)).id::<KitNotice>().action(move |_, _, _| {
                            let (ws, waiting) = (ws.clone(), waiting.clone());
                            Button::new("kit-again").small().primary().label("Try Again").on_click(move |_, window, cx| {
                                let _ = ws.update(cx, |this, cx| {
                                    let then = waiting.borrow_mut().take().filter(|w| w.still_fits(this, cx)).map(|w| w.then);
                                    this.start_kit(kit, then, window, cx)
                                });
                            })
                        });
                        window.push_notification(note, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// The language of the file in front, if QStar could set it up and it
    /// has no completions now.
    pub(super) fn kit_to_offer(&self) -> Option<&'static Kit> {
        let b = self.active.and_then(|ix| self.buffers.get(ix))?;
        b.path.as_ref()?;
        // Looked for, and none found (not: still looking).
        let none_found = lsp::cached(&b.language).is_some_and(|found| found.is_none());
        kits::for_language(&b.language).filter(|_| none_found && b.editor().is_some())
    }

    /// The status bar's part: a set-up going on, or one to offer.
    pub(super) fn kit_status(&self) -> Option<(String, Option<&'static Kit>)> {
        let running = kits::running();
        if let Some(job) = running.first() {
            return Some((format!("{}: {}", job.kit.name, job.progress()), None));
        }
        self.kit_to_offer().map(|kit| (format!("Set Up {}", kit.name), Some(kit)))
    }

    pub(super) fn show_languages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.weak_entity();
        let view = cx.new(|cx: &mut Context<Languages>| {
            // Kept fresh while open: a set-up may be going on.
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                    let busy = !kits::running().is_empty();
                    let gone = this.update(cx, |this: &mut Languages, cx| {
                        if busy || this.busy {
                            this.busy = busy;
                            cx.notify();
                        }
                    });
                    if gone.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Languages { workspace, busy: false, removing: None, error: None }
        });
        window.open_dialog(cx, move |dialog, window, _| dialog.title("Languages").w((window.viewport_size().width - px(48.)).min(px(620.))).child(view.clone()));
    }
}

impl Workspace {
    /// `--selftest-kits`: the offer, the list of languages, an update and a
    /// removal, with made-up folders and no download. Writes
    /// `$TMPDIR/qstar-kits-report.txt`; with QSTAR_SELFTEST_PAUSE set, stops
    /// that many seconds at each thing to look at, named in
    /// `$TMPDIR/qstar-kits-step`.
    pub(super) fn kits_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("qstar-kits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("greet.lua");
        std::fs::write(&file, "local function greet(name)\n  return \"Hello, \" .. name\nend\n\nprint(greet(\"world\"))\n").unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, f: impl Fn(&mut Workspace) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(10) {
                    if this.update(cx, |w, _| f(w)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            }
            async fn look(step: &str) {
                let pause = std::env::var("QSTAR_SELFTEST_PAUSE").ok().and_then(|s| s.parse().ok()).unwrap_or(0.3);
                smol::Timer::after(Duration::from_millis(600)).await;
                let _ = std::fs::write(std::env::temp_dir().join("qstar-kits-step"), step);
                smol::Timer::after(Duration::from_secs_f64(pause)).await;
            }
            let lua = kits::for_language("lua").unwrap();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(file.clone(), window, cx));
            if lua.installed() || crate::formatter::find_tool("lua-language-server").is_some() {
                report.push((true, "skipped: Lua is set up on this computer".into()));
            } else {
                let offered = until(&this, cx, |w| w.kit_status().is_some_and(|(t, k)| t == "Set Up Lua" && k == Some(lua))).await;
                report.push((offered, "the status bar offers to set up the language in front".into()));
                look("status").await;
                let _ = this.update_in(cx, |w, window, cx| w.offer_kit(lua, Some(Box::new(|_, _, _| {})), window, cx));
                let open = cx.update(|window, cx| window.has_active_dialog(cx)).unwrap_or(false);
                report.push((open && kits::running().is_empty(), "it asks first, and nothing is downloaded meanwhile".into()));
                look("offer").await;
                let _ = cx.update(|window, cx| window.close_dialog(cx));

                // An older version of it, then the one this QStar brings.
                let folder = lua.folders().remove(0);
                let old = folder.with_file_name(format!("{}-0.0.1", folder.file_name().unwrap().to_string_lossy().rsplit_once('-').unwrap().0));
                std::fs::create_dir_all(old.join("bin")).unwrap();
                std::fs::write(old.join(".ready"), "").unwrap();
                report.push((lua.installed() && lua.outdated() && lua.removable(), "an older version counts, with a newer one to get".into()));
                let _ = this.update_in(cx, |w, window, cx| w.show_languages(window, cx));
                look("languages").await;
                std::fs::create_dir_all(folder.join("bin")).unwrap();
                std::fs::write(folder.join(".ready"), "").unwrap();
                report.push((lua.installed() && !lua.outdated(), "the newer one replaces it".into()));

                let view = this.update_in(cx, |w, _, cx| { let workspace = cx.weak_entity(); let _ = w; cx.new(|_| Languages { workspace, busy: false, removing: None, error: None }) });
                if let Ok(view) = view {
                    let started = Instant::now();
                    let _ = view.update_in(cx, |v, window, cx| v.remove(lua, window, cx));
                    report.push((started.elapsed() < Duration::from_millis(100), "removing doesn't hold the window up".into()));
                    let gone = until(&this, cx, |_| !lua.removable()).await;
                    let clean = view.update(cx, |v, _| v.error.is_none());
                    report.push((gone && clean && !old.exists() && !folder.exists(), "removing deletes every version".into()));
                }
                look("removed").await;
                let _ = cx.update(|window, cx| window.close_dialog(cx));
            }
            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out: String = report.iter().map(|(ok, line)| format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" })).collect();
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-kits-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}

/// What the question says, line by line.
fn explain(kit: &Kit) -> Vec<String> {
    let mut lines = Vec::new();
    let own = !kit.about.is_empty() && kit.size() > 0;
    if own {
        lines.push(format!("{}.", kit.about));
        lines.push(format!(
            "Downloads about {} MB from {}. Each file is checked before it's used. It all goes in QStar's own folder, and nothing else on {} changes.",
            kit.size().div_ceil(1_000_000),
            kit.source,
            crate::util::THIS_COMPUTER
        ));
    }
    if !kit.c_ready() {
        lines.push(if cfg!(target_os = "macos") {
            format!(
                "{} Apple's command line tools (compiler, completions and debugger for C). Apple's own installer opens for them, and they are for the whole Mac.",
                if own { "It also needs" } else { "This needs" }
            )
        } else {
            format!("{} your system's C compiler, which is installed for the whole computer. A terminal opens and asks for your password: {}", if own { "It also needs" } else { "This needs" }, kit.c_command())
        });
    }
    lines
}

struct Languages {
    workspace: WeakEntity<Workspace>,
    busy: bool,
    /// The kit whose folders are being deleted.
    removing: Option<&'static str>,
    error: Option<String>,
}

impl Languages {
    fn remove(&mut self, kit: &'static Kit, window: &mut Window, cx: &mut Context<Self>) {
        // Its servers may be running from the folder.
        let _ = self.workspace.update(cx, |ws, _| ws.lsp.clear());
        (self.removing, self.error) = (Some(kit.id), None);
        cx.notify();
        let work = cx.background_spawn(async move { kit.remove() });
        cx.spawn_in(window, async move |this, cx| {
            let done = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                (this.removing, this.error) = (None, done.err());
                window.dispatch_action(Box::new(RestartLanguageServers), cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Languages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let running = kits::running();
        // One thing at a time: removing waits for no download.
        let busy = !running.is_empty() || self.removing.is_some();
        let this_removing = self.removing;
        let height = (window.viewport_size().height - px(280.)).clamp(px(160.), px(460.));
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(theme.muted_foreground).child("QStar uses the tools you already have. For a language without any, it can set up its own, in its own folder."))
            .child(div().id("languages-scroll").max_h(height).overflow_y_scroll().children(kits::all().map(|kit| {
                let job = running.iter().find(|j| j.kit == kit).cloned();
                let installed = kit.installed();
                let outdated = kit.outdated();
                let state = match &job {
                    Some(job) => job.progress(),
                    None if this_removing == Some(kit.id) => "Removing".into(),
                    None if installed && kit.size() == 0 => "On this computer".into(),
                    None if kit.outdated() => format!("Newer version, {} MB", kit.size().div_ceil(1_000_000)),
                    None if installed => "Set up".into(),
                    None if kit.size() == 0 => "Uses the system's tools".into(),
                    None if kit.yours() => "On this computer".into(),
                    None => format!("{} MB", kit.size().div_ceil(1_000_000)),
                };
                h_flex()
                    .gap_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(v_flex().flex_1().min_w_0().child(div().text_sm().child(kit.name)).child(div().text_xs().text_color(theme.muted_foreground).child(kit.about)))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(state))
                    .children(if let Some(job) = job {
                        Some(Button::new(SharedString::from(format!("kit-stop-{}", kit.id))).small().label("Cancel").on_click(move |_, _, _| job.cancel()))
                    } else if !installed || outdated {
                        Some(Button::new(SharedString::from(format!("kit-add-{}", kit.id)))
                            .small()
                            .label(if outdated { "Update" } else { "Set Up" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // This dialog names the size and source, but
                                // the question also says what else changes.
                                let _ = this.workspace.update(cx, |ws, cx| ws.offer_kit(kit, None, window, cx));
                            })))
                    } else {
                        None
                    })
                    .when(kit.removable(), |d| {
                        d.child(
                            Button::new(SharedString::from(format!("kit-remove-{}", kit.id)))
                                .small()
                                .label("Remove")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| this.remove(kit, window, cx))),
                        )
                    })
            })))
            .children(self.error.clone().map(|e| div().text_sm().text_color(theme.danger).child(e)))
            .child(h_flex().justify_end().child(Button::new("languages-close").label("Close").on_click(|_, window, cx| window.close_dialog(cx))))
    }
}
