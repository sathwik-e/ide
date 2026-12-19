//! A self-test for the interface languages: every text the menus, command
//! palette, welcome screen, Settings and tour show has a translation in
//! each language, and switching language changes what they show.

use super::*;

impl Workspace {
    pub(super) fn i18n_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::time::Duration;
        // Drawn frames are what ask for the texts: be in front, where macOS
        // doesn't hold back a window's frames.
        cx.activate(true);
        window.activate_window();
        crate::i18n::set("en");
        crate::i18n::record(true);
        set_menus(cx);
        self.set_root(None, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let frames = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            let mut report: Vec<(bool, String)> = Vec::new();
            frames(400).await;
            let _ = this.update_in(cx, |w, window, cx| w.open_palette(">", window, cx));
            frames(300).await;
            let _ = this.update_in(cx, |w, window, cx| w.close_palette(window, cx));
            let _ = this.update_in(cx, |w, window, cx| w.open_settings(window, cx));
            for _ in 0..4 {
                frames(150).await;
                let _ = this.update_in(cx, |_, window, _| window.refresh());
            }
            let tour = this.update_in(cx, |_, window, cx| crate::tour::Tour::open(cx.entity().downgrade(), window, cx)).ok();
            if let Some(tour) = &tour {
                for step in 0..10 {
                    let _ = this.update_in(cx, |_, window, cx| tour.update(cx, |t, cx| t.go(step, window, cx)));
                    for _ in 0..4 {
                        frames(120).await;
                        let _ = this.update_in(cx, |_, window, _| window.refresh());
                    }
                }
                // The AI step with the assistant turned on shows its setup.
                let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.ai.enabled = true));
                let _ = this.update_in(cx, |_, window, cx| tour.update(cx, |t, cx| t.go(7, window, cx)));
                for _ in 0..4 {
                    frames(120).await;
                    let _ = this.update_in(cx, |_, window, _| window.refresh());
                }
                let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.ai.enabled = false));
            }
            let asked = crate::i18n::record(false);
            let _ = std::fs::write(std::env::temp_dir().join("qstar-i18n-keys.txt"), asked.iter().map(|k| format!("{k}\n")).collect::<String>());
            report.push((asked.len() > 200, format!("the interface asked for {} texts", asked.len())));
            for (code, name) in crate::i18n::LANGUAGES.iter().skip(1) {
                let missing: Vec<&String> = asked.iter().filter(|k| crate::i18n::lookup(code, k).is_none()).collect();
                report.push((missing.is_empty(), format!("{name} has every text ({} missing{})", missing.len(), if missing.is_empty() { String::new() } else { format!(", e.g. {:?}", missing.iter().take(5).collect::<Vec<_>>()) })));
            }

            // Switching language changes the menus and palette at once.
            let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.language = "es".into()));
            frames(200).await;
            let es = crate::i18n::current();
            let names = this
                .update_in(cx, |w, window, cx| {
                    w.open_palette(">", window, cx);
                    w.palette.as_ref().map(|p| p.read(cx).command_names()).unwrap_or_default()
                })
                .unwrap_or_default();
            report.push((es == "es", format!("choosing Español switches the interface ({es})")));
            report.push((names.iter().any(|n| n == "Guardar todo"), format!("the command palette speaks Spanish ({:?})", names.iter().take(4).collect::<Vec<_>>())));
            let found = this
                .update_in(cx, |w, window, cx| {
                    w.palette.as_ref().map(|p| {
                        p.update(cx, |p, cx| {
                            p.set_query(">save all", window, cx);
                            p.first_label()
                        })
                    })
                })
                .ok()
                .flatten()
                .flatten();
            report.push((found.as_deref() == Some("Guardar todo"), format!("typing the English name still finds it ({found:?})")));
            let _ = this.update_in(cx, |w, window, cx| w.close_palette(window, cx));
            let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.language = "system".into()));

            let passed = report.iter().filter(|r| r.0).count();
            let mut text: String = report.iter().map(|(ok, m)| format!("{} {m}\n", if *ok { "PASS" } else { "FAIL" })).collect();
            text.push_str(&format!("{passed} passed, {} failed\n", report.len() - passed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-i18n-report.txt"), text);
            let _ = this.update(cx, |_, cx| cx.defer(|cx| cx.dispatch_action(&super::Quit)));
        })
        .detach();
    }
}
