//! Snippet, Emmet, inline-suggestion and interface-size commands.

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::Workspace;
use crate::settings::Settings;

actions!(
    snippets,
    [
        ConfigureSnippets,
        ConfigureGlobalSnippets,
        ExpandEmmet,
        ToggleInlineSuggestions,
        IncreaseUiSize,
        DecreaseUiSize,
        ResetUiSize,
        OpenKeybindings,
    ]
);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("Snippets: Configure User Snippets", None, Box::new(ConfigureSnippets)),
        ("Snippets: Configure Snippets for Every Language", None, Box::new(ConfigureGlobalSnippets)),
        ("Emmet: Expand Abbreviation", None, Box::new(ExpandEmmet)),
        ("AI: Toggle Inline Suggestions", None, Box::new(ToggleInlineSuggestions)),
        ("View: Increase Interface Size", None, Box::new(IncreaseUiSize)),
        ("View: Decrease Interface Size", None, Box::new(DecreaseUiSize)),
        ("View: Reset Interface Size", None, Box::new(ResetUiSize)),
        ("Preferences: Keyboard Shortcuts (keybindings.json)", None, Box::new(OpenKeybindings)),
    ]
}

struct SnippetNotice;
struct KeysNotice;

impl Workspace {
    pub(super) fn snippets_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &ConfigureSnippets, window, cx| this.configure_snippets(false, window, cx)))
            .on_action(cx.listener(|this, _: &OpenKeybindings, window, cx| this.open_keybindings(window, cx)))
            .on_action(cx.listener(|this, _: &ConfigureGlobalSnippets, window, cx| this.configure_snippets(true, window, cx)))
            .on_action(cx.listener(|this, _: &ExpandEmmet, window, cx| this.expand_emmet(window, cx)))
            .on_action(cx.listener(|_, _: &ToggleInlineSuggestions, window, cx| {
                let ai = Settings::get(cx).ai.clone();
                if !ai.enabled || ai.active().api_key.trim().is_empty() {
                    window.push_notification(
                        Notification::info("Set up the AI assistant first (AI: Set Up Assistant), then turn inline suggestions on.")
                            .title("Inline suggestions")
                            .id::<SnippetNotice>(),
                        cx,
                    );
                    return;
                }
                let on = !ai.inline_suggestions;
                Settings::update(cx, |s| s.ai.inline_suggestions = on);
                let msg = if on { "On. Pause while typing to see a suggestion; Tab accepts it." } else { "Off." };
                window.push_notification(Notification::info(msg).title("Inline suggestions").id::<SnippetNotice>(), cx);
            }))
            .on_action(cx.listener(|_, _: &IncreaseUiSize, _, cx| {
                Settings::update(cx, |s| s.ui_size = (crate::settings::ui_size(s) + 1.).min(22.));
            }))
            .on_action(cx.listener(|_, _: &DecreaseUiSize, _, cx| {
                Settings::update(cx, |s| s.ui_size = (crate::settings::ui_size(s) - 1.).max(13.));
            }))
            .on_action(cx.listener(|_, _: &ResetUiSize, _, cx| {
                Settings::update(cx, |s| s.ui_size = crate::settings::DEFAULT_UI_SIZE);
            }))
    }

    /// Open (creating if needed) the snippet file for the current file's
    /// language, or the one for every language.
    fn configure_snippets(&mut self, global: bool, window: &mut Window, cx: &mut Context<Self>) {
        let language = self.active.and_then(|ix| self.buffers.get(ix)).map(|b| b.language.clone());
        let dir = crate::snippets::user_dir();
        let (path, label) = match (global, language.as_deref()) {
            (false, Some(lang)) if lang != "text" && lang != "settings" => (dir.join(format!("{lang}.json")), crate::icons::language_label(lang)),
            _ => (dir.join("global.code-snippets"), "every language".to_string()),
        };
        if !path.exists() {
            let starter = if global || language.is_none() {
                "{\n\t// Snippets for every language. Add \"scope\": \"rust,python\" to limit one to some languages.\n\t// \"Print\": {\n\t// \t\"prefix\": \"pr\",\n\t// \t\"body\": [\"print($1)\", \"$0\"],\n\t// \t\"description\": \"Print something\"\n\t// }\n}\n".to_string()
            } else {
                crate::snippets::starter(&label)
            };
            if let Err(err) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, starter)) {
                window.push_notification(Notification::error(format!("Couldn't create {}: {err}", path.display())), cx);
                return;
            }
        }
        self.open_path(path, window, cx);
    }

    /// Open keybindings.json, creating it with examples the first time.
    pub(super) fn open_keybindings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = crate::keybindings::path();
        if !path.exists() {
            let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, crate::keybindings::STARTER));
            if let Err(err) = made {
                window.push_notification(Notification::error(format!("Couldn't create {}: {err}", path.display())), cx);
                return;
            }
        }
        self.open_path(path, window, cx);
    }

    /// Apply keybindings.json; `announce` reports success too, not only problems.
    pub(super) fn keybindings_load(&mut self, announce: bool, window: &mut Window, cx: &mut Context<Self>) {
        let commands: Vec<(String, Box<dyn Action>)> = self.commands(cx).into_iter().map(|c| (c.label.to_string(), c.action)).collect();
        let errors = crate::keybindings::load(&commands, cx);
        if !errors.is_empty() {
            let shown: Vec<String> = errors.iter().take(4).cloned().collect();
            let more = if errors.len() > 4 { format!("\n…and {} more", errors.len() - 4) } else { String::new() };
            window.push_notification(
                Notification::warning(format!("{}{more}", shown.join("\n"))).title("Keyboard shortcuts").id::<KeysNotice>(),
                cx,
            );
        } else if announce {
            window.push_notification(Notification::success("Keyboard shortcuts updated").id::<KeysNotice>(), cx);
        }
    }

    /// `--selftest-keys`: custom shortcuts from keybindings.json. Writes
    /// `$TMPDIR/qstar-keys-report.txt`.
    pub(super) fn keys_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("a.py"), "x = 1\n").unwrap();
        let kb = crate::keybindings::path();
        let had = std::fs::read_to_string(&kb).ok();
        let _ = std::fs::create_dir_all(kb.parent().unwrap());
        std::fs::write(
            &kb,
            "// test\n[\n  { \"key\": \"cmd-shift-9\", \"command\": \"Toggle Comment\" },\n  { \"key\": \"cmd-/\", \"command\": \"-Toggle Comment\" },\n]\n",
        )
        .unwrap();
        self.set_root(Some(dir.clone()), window, cx);
        self.keybindings_load(false, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(100)).await;
                }
                false
            }
            let key = |cx: &mut AsyncWindowContext, k: &str| {
                let Ok(k) = Keystroke::parse(crate::util::intern(&crate::util::shortcut_in(k))) else { return };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            };
            let text = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
            let palette_key = |w: &Workspace, cx: &App| {
                w.commands(cx).into_iter().find(|c| c.label.as_ref() == "Toggle Comment").and_then(|c| c.keys).map(|k| k.to_string())
            };
            let a = dir.join("a.py");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(a.clone(), window, cx));
            let opened = until(&this, cx, 10, |w, _| w.active_path().as_deref() == Some(a.as_path())).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
            });
            wait(300).await;
            report.push((opened, "a.py opens".into()));

            let shown = this.update(cx, |w, cx| palette_key(w, cx)).ok().flatten();
            report.push((shown.as_deref() == Some("cmd-shift-9"), format!("the palette shows the new shortcut ({shown:?})")));
            let sheet = this
                .update(cx, |w, cx| {
                    w.shortcut_rows(cx).into_iter().flat_map(|(_, r)| r).find(|(l, _)| *l == "Toggle Comment").map(|(_, k)| k)
                })
                .ok()
                .flatten();
            report.push((sheet.as_deref() == Some("cmd-shift-9"), format!("the keyboard shortcuts sheet shows it too ({sheet:?})")));
            key(cx, "cmd-shift-9");
            let commented = until(&this, cx, 3, |w, cx| text(w, cx) == "# x = 1\n").await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((commented, format!("the new shortcut runs the command ({t:?})")));
            key(cx, "cmd-/");
            wait(500).await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t == "# x = 1\n", format!("the removed shortcut does nothing now ({t:?})")));

            // Edit the file in QStar and save: it applies at once.
            let _ = this.update_in(cx, |w, window, cx| w.open_path(crate::keybindings::path(), window, cx));
            let _ = until(&this, cx, 10, |w, _| w.active_path().as_deref() == Some(crate::keybindings::path().as_path())).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        e.set_value("[ { \"key\": \"cmd-shift-8\", \"command\": \"toggle comment\", \"when\": \"editor\" } ]\n", window, cx)
                    });
                }
                if let Some(ix) = w.active {
                    w.save_buffer(ix, false, window, cx);
                }
            });
            let reloaded = until(&this, cx, 5, |w, cx| palette_key(w, cx).as_deref() == Some("cmd-shift-8")).await;
            let shown = this.update(cx, |w, cx| palette_key(w, cx)).ok().flatten();
            report.push((reloaded, format!("saving keybindings.json applies it right away ({shown:?})")));
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(ix) = w.buffers.iter().position(|b| b.path.as_deref() == Some(a.as_path())) {
                    w.activate(ix, window, cx);
                }
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
            });
            wait(300).await;
            key(cx, "cmd-shift-8");
            let uncommented = until(&this, cx, 3, |w, cx| text(w, cx) == "x = 1\n").await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((uncommented, format!("the new key works, case-insensitive name and all ({t:?})")));
            key(cx, "cmd-/");
            let back = until(&this, cx, 3, |w, cx| text(w, cx) == "# x = 1\n").await;
            report.push((back, "the built-in ⌘/ is back once the file stops removing it".into()));
            key(cx, "cmd-shift-9");
            wait(500).await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t == "# x = 1\n", format!("the shortcut taken out of the file is gone ({t:?})")));

            // A broken file keeps the last good shortcuts and says why.
            let _ = std::fs::write(crate::keybindings::path(), "[ { \"key\": \"cmd-shift-7\", \"command\": \"No Such Thing\" } ]");
            let _ = this.update_in(cx, |w, window, cx| w.keybindings_load(false, window, cx));
            let errors = this.update(cx, |w, cx| {
                let commands: Vec<(String, Box<dyn Action>)> = w.commands(cx).into_iter().map(|c| (c.label.to_string(), c.action)).collect();
                let entries = crate::keybindings::parse("[ { \"key\": \"cmd-shift-7\", \"command\": \"No Such Thing\" } ]").unwrap();
                crate::keybindings::apply(&entries, &commands, cx)
            });
            let errors = errors.unwrap_or_default();
            report.push((errors.len() == 1 && errors[0].contains("No Such Thing"), format!("an unknown command is reported ({errors:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-keys-report.txt"), out);
            match &had {
                Some(t) => {
                    let _ = std::fs::write(&kb, t);
                }
                None => {
                    let _ = std::fs::remove_file(&kb);
                }
            }
            let _ = this.update_in(cx, |w, _, cx| {
                for b in w.buffers.iter_mut() {
                    b.dirty = false;
                }
                cx.notify();
            });
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }

    /// Saving a snippet file makes its snippets available right away.
    pub(super) fn snippets_saved(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        if path.starts_with(crate::snippets::user_dir()) {
            let ids: Vec<u64> = self.buffers.iter().map(|b| b.id).collect();
            for id in ids {
                self.ext_set_completions(id, cx);
            }
        }
    }

    /// Expand the Emmet abbreviation before the cursor (HTML everywhere but
    /// style sheets, where it's CSS).
    fn expand_emmet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let Some(b) = self.active.and_then(|ix| self.buffers.get(ix)) else { return };
        let path = b.path.clone().unwrap_or_default();
        let mode = match crate::snippets::Emmet::for_file(&b.language, &path) {
            crate::snippets::Emmet::Off => crate::snippets::Emmet::Html { jsx: false },
            m => m,
        };
        let root = self.root(cx);
        let expanded = editor.update(cx, |e, cx| {
            let text = e.text().clone();
            let cursor = e.cursor();
            let line_start = text.slice(..cursor).to_string().rfind('\n').map(|i| i + 1).unwrap_or(0);
            let before = text.slice(line_start..cursor).to_string();
            let found = match mode {
                crate::snippets::Emmet::Css => {
                    let start = before.rfind(|c: char| c.is_whitespace() || c == '{' || c == ';').map(|i| i + 1).unwrap_or(0);
                    crate::emmet::expand_css(&before[start..]).map(|s| (start, s))
                }
                crate::snippets::Emmet::Html { jsx } => crate::emmet::abbreviation_start(&before)
                    .and_then(|start| crate::emmet::expand_html(&before[start..], jsx).map(|s| (start, s))),
                crate::snippets::Emmet::Off => None,
            };
            let Some((start, body)) = found else { return false };
            let vpath = path.clone();
            let vroot = root.clone();
            e.insert_snippet(
                line_start + start..cursor,
                &body,
                &move |name| crate::snippets::variable(name, Some(&vpath), vroot.as_deref()),
                window,
                cx,
            );
            true
        });
        if !expanded {
            window.push_notification(
                Notification::info("No Emmet abbreviation before the cursor (try ul>li*3, .card, or m10 in CSS).")
                    .title("Emmet")
                    .id::<SnippetNotice>(),
                cx,
            );
        }
    }
}

impl Workspace {
    /// `qstar --selftest-snippets`: snippets from completions, Tab through
    /// their places, mirrors, Escape, user snippet files and Emmet, in real
    /// editors. Writes `qstar-snippets-report.txt` to the temp folder and
    /// quits.
    pub(super) fn snippets_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use gpui_kit::EntityInputHandler as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-snippets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes\n\n").unwrap();
        std::fs::write(dir.join("page.html"), "<body>\n  \n</body>\n").unwrap();
        std::fs::write(dir.join("style.css"), "a {\n  \n}\n").unwrap();
        // A user snippet, as if written with Snippets: Configure User Snippets.
        let user = crate::snippets::user_dir();
        let user_file = user.join("markdown.json");
        let had_user_file = user_file.exists();
        if !had_user_file {
            let _ = std::fs::create_dir_all(&user);
            let _ = std::fs::write(&user_file, r#"{ "Signature": { "prefix": "sigx", "body": "-- ${1:me}, $CURRENT_YEAR$0" } }"#);
        }
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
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
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                let Ok(k) = Keystroke::parse(k) else { return };
                let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
            };
            let typing = |cx: &mut AsyncWindowContext, this: &WeakEntity<Workspace>, s: &str| {
                for ch in s.chars() {
                    let _ = this.update_in(cx, |w, window, cx| {
                        if let Some(e) = w.active_editor() {
                            e.update(cx, |e, cx| e.replace_text_in_range(None, &ch.to_string(), window, cx));
                        }
                    });
                }
            };
            let text = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).value().to_string()).unwrap_or_default();
            let selected = |w: &Workspace, cx: &App| w.active_editor().map(|e| e.read(cx).selected_text().to_string()).unwrap_or_default();
            let menu_open = |w: &Workspace, cx: &App| w.active_editor().is_some_and(|e| e.read(cx).completion_menu_state().open);
            let in_snippet = |w: &Workspace, cx: &App| w.active_editor().is_some_and(|e| e.read(cx).in_snippet());
            async fn open_at_end(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, path: std::path::PathBuf, at: Option<usize>) -> bool {
                let p = path.clone();
                let _ = this.update_in(cx, |w, window, cx| w.open_path(p.clone(), window, cx));
                let ok = until(this, cx, 10, |w, _| w.active_path().as_deref() == Some(path.as_path()) && w.active_editor().is_some()).await;
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(editor) = w.active_editor() {
                        editor.update(cx, |e, cx| {
                            let end = at.unwrap_or(e.value().len());
                            e.set_selected_range(end..end, cx);
                            e.focus(window, cx);
                        });
                    }
                });
                smol::Timer::after(Duration::from_millis(200)).await;
                ok
            }

            // -------------------------------------- a snippet from completions
            let opened = open_at_end(&this, cx, dir.join("notes.md"), None).await;
            report.push((opened, "notes.md opens".into()));
            // Completions attach once the tab has loaded.
            let attached = until(&this, cx, 5, |w, cx| {
                w.active_editor().is_some_and(|e| e.read(cx).lsp().completion_provider.is_some())
            })
            .await;
            report.push((attached, "completions attach to the new tab".into()));
            // Completions are dropped when the editor isn't focused; the
            // folder opening can still be taking focus here.
            wait(500).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
            });
            wait(100).await;
            // On a busy machine the first request can miss its moment (it is
            // dropped if focus or the cursor moved meanwhile): retype it.
            let mut shown = false;
            for attempt in 0..3 {
                if attempt > 0 {
                    let _ = this.update_in(cx, |w, window, cx| {
                        if let Some(e) = w.active_editor() {
                            e.update(cx, |e, cx| {
                                let end = e.text().len();
                                e.set_selected_range(end - 3..end, cx);
                                e.replace_text_in_range(None, "", window, cx);
                                e.focus(window, cx);
                            });
                        }
                    });
                    wait(300).await;
                }
                typing(cx, &this, "lin");
                shown = until(&this, cx, 5, |w, cx| menu_open(w, cx)).await;
                if shown {
                    break;
                }
            }
            report.push((shown, "typing \"lin\" in Markdown offers the link snippet".into()));
            key(cx, "enter");
            let inserted = until(&this, cx, 3, |w, cx| text(w, cx).ends_with("[text](url)")).await;
            let sel = this.update(cx, |w, cx| selected(w, cx)).unwrap_or_default();
            report.push((inserted && sel == "text", format!("Enter inserts [text](url) with \"text\" selected (selected {sel:?})")));
            let snap = |w: &Workspace, cx: &App| {
                let t = text(w, cx);
                let sel = w.active_editor().map(|e| e.read(cx).selected_range()).unwrap_or_default();
                format!("{:?} sel={sel:?}", t.lines().last().unwrap_or(""))
            };
            let s1 = this.update(cx, |w, cx| snap(w, cx)).unwrap_or_default();
            typing(cx, &this, "QStar");
            let s2 = this.update(cx, |w, cx| snap(w, cx)).unwrap_or_default();
            key(cx, "tab");
            wait(100).await;
            let s3 = this.update(cx, |w, cx| snap(w, cx)).unwrap_or_default();
            let sel = this.update(cx, |w, cx| selected(w, cx)).unwrap_or_default();
            report.push((sel == "url", format!("typing replaces the place, Tab selects the next (selected {sel:?})")));
            typing(cx, &this, "https://x");
            let s4 = this.update(cx, |w, cx| snap(w, cx)).unwrap_or_default();
            key(cx, "tab");
            wait(100).await;
            let s5 = this.update(cx, |w, cx| snap(w, cx)).unwrap_or_default();
            log::info!("selftest steps: {s1} | {s2} | {s3} | {s4} | {s5}");
            report.push((true, format!("steps: {s1} | {s2} | {s3} | {s4} | {s5}")));
            let (t, snip, at_end) = this
                .update(cx, |w, cx| {
                    let t = text(w, cx);
                    let at_end = w.active_editor().is_some_and(|e| e.read(cx).cursor() == t.len());
                    (t, in_snippet(w, cx), at_end)
                })
                .unwrap_or_default();
            report.push((
                t.ends_with("[QStar](https://x)") && !snip && at_end,
                format!("the last Tab ends at the end and leaves the snippet ({:?})", t.lines().last()),
            ));
            key(cx, "shift-tab");
            wait(50).await;
            let t2 = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t2 == t, "after the snippet, Shift-Tab is an ordinary outdent (nothing jumps back)".into()));

            // ------------------------------------------------------ mirrors
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        let end = e.value().len();
                        e.insert_snippet(end..end, "\n${1:i} + $1 = ${2:two}", &|_| None, window, cx);
                    });
                }
            });
            wait(50).await;
            typing(cx, &this, "k");
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((t.ends_with("\nk + k = two"), format!("a number used twice changes in both places ({:?})", t.lines().rev().take(3).collect::<Vec<_>>())));
            key(cx, "shift-tab");
            wait(50).await;
            let sel = this.update(cx, |w, cx| selected(w, cx)).unwrap_or_default();
            report.push((sel == "k", format!("Shift-Tab goes back to the previous place (selected {sel:?})")));
            key(cx, "escape");
            wait(50).await;
            let snip = this.update(cx, |w, cx| in_snippet(w, cx)).unwrap_or(true);
            report.push((!snip, "Escape leaves the snippet".into()));

            // ------------------------------------------------- user snippets
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| {
                        let end = e.value().len();
                        e.set_selected_range(end..end, cx);
                        e.focus(window, cx);
                    });
                }
            });
            typing(cx, &this, "\nsigx");
            let shown = until(&this, cx, 5, |w, cx| menu_open(w, cx)).await;
            key(cx, "enter");
            let year = crate::snippets::variable("CURRENT_YEAR", None, None).unwrap_or_default();
            let ok = until(&this, cx, 3, |w, cx| text(w, cx).ends_with(&format!("-- me, {year}"))).await;
            let sel = this.update(cx, |w, cx| selected(w, cx)).unwrap_or_default();
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((
                shown && ok && sel == "me",
                format!("a snippet from the user's snippets folder, with $CURRENT_YEAR (selected {sel:?}, {:?})", t.lines().last()),
            ));
            key(cx, "escape");

            // ------------------------------------------------------- Emmet
            let opened = open_at_end(&this, cx, dir.join("page.html"), Some("<body>\n  ".len())).await;
            report.push((opened, "page.html opens".into()));
            typing(cx, &this, "ul>li.item$*2");
            let shown = until(&this, cx, 5, |w, cx| menu_open(w, cx)).await;
            key(cx, "enter");
            let want = "<body>\n  <ul>\n      <li class=\"item1\"></li>\n      <li class=\"item2\"></li>\n  </ul>\n</body>\n";
            let ok = until(&this, cx, 3, |w, cx| text(w, cx) == want).await;
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((shown && ok, format!("Emmet from the completion list, indented to the line ({t:?})")));
            let cursor_ok = this
                .update(cx, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).cursor() == want.find("</li>").unwrap()))
                .unwrap_or(false);
            report.push((cursor_ok, "the cursor waits inside the first <li>".into()));
            key(cx, "escape");

            let opened = open_at_end(&this, cx, dir.join("style.css"), Some("a {\n  ".len())).await;
            report.push((opened, "style.css opens".into()));
            typing(cx, &this, "m10-20");
            let before = this
                .update_in(cx, |w, window, cx| {
                    w.active_editor().map(|e| {
                        let e = e.read(cx);
                        (e.cursor(), e.focus_handle(cx).is_focused(window), e.completion_menu_state().open, w.active_path())
                    })
                })
                .ok()
                .flatten();
            // Actions route through the last drawn frame: let the new tab draw,
            // and ask again if the first one didn't arrive.
            wait(250).await;
            let mut ok = false;
            for _ in 0..3 {
                if this.update(cx, |w, cx| text(w, cx) != "a {\n  m10-20\n}\n").unwrap_or(true) {
                    break;
                }
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ExpandEmmet), cx));
                ok = until(&this, cx, 2, |w, cx| text(w, cx) == "a {\n  margin: 10px 20px;\n}\n").await;
            }
            let t = this.update(cx, |w, cx| text(w, cx)).unwrap_or_default();
            report.push((ok, format!("Emmet: Expand Abbreviation in CSS ({t:?}; before: {before:?})")));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-snippets-report.txt"), out);
            if !had_user_file {
                let _ = std::fs::remove_file(&user_file);
            }
            let _ = this.update_in(cx, |w, _, cx| {
                for b in w.buffers.iter_mut() {
                    b.dirty = false;
                }
                cx.notify();
            });
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
