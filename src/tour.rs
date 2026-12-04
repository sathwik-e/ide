//! The welcome tour: a short walkthrough shown once, on first launch (and
//! any time from Help → Welcome Tour or the command palette). It introduces
//! what QStar can do and lets people pick their look on the spot: every
//! choice applies immediately and is saved like any other setting.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::settings::Settings;
use crate::settings_view::{accent_swatches, font_buttons, row, segmented, stepper, theme_cards};
use crate::workspace::Workspace;

/// (title, what the step is about)
const STEPS: &[(&str, &str)] = &[
    ("Welcome to QStar", "A fast, native code editor for the Mac. This takes about a minute."),
    ("Pick a look", "Choose a theme. It applies right away, and you can change it whenever you like."),
    ("Make the code yours", "How code looks in the editor."),
    ("What's inside", "Everything is built in. No setup, no extensions needed to start."),
    ("Customize everything", "Where to find the rest of the settings."),
    ("You're all set", "Two shortcuts are all you need to remember."),
];

/// (icon, name, what it does, shortcut)
const FEATURES: &[(Lucide, &str, &str, &str)] = &[
    (Lucide::Search, "Go to file", "Jump to any file by typing part of its name", "⌘P"),
    (Lucide::Command, "Command palette", "Every command, searchable", "⇧⌘P"),
    (Lucide::SquareTerminal, "Terminal", "A real terminal next to your code", "⌘J"),
    (Lucide::Play, "Run & debug", "Run the current file; breakpoints and stepping", "⌘R · F5"),
    (Lucide::Globe, "Live Server", "Preview web pages that reload as you type", "⌥L"),
    (Lucide::GitBranch, "Source control", "Stage, commit and browse changes with git", "⌃⇧G"),
    (Lucide::Bot, "AI assistant", "Claude, ChatGPT or Gemini, with your own key", "⌘I"),
    (Lucide::Users, "Live Share", "Edit the same project together over an encrypted link", "⇧⌘P"),
    (Lucide::Server, "Remote & containers", "Open folders over SSH or in a dev container", "⇧⌘P"),
    (Lucide::Send, "HTTP client", "Send API requests without leaving the editor", "⌥⌘H"),
];

pub struct Tour {
    step: usize,
    workspace: WeakEntity<Workspace>,
    _settings: Subscription,
}

impl Tour {
    /// Open the tour in `window` as a dialog. Marks it as seen right away, so
    /// it never appears on its own again however it's closed.
    pub fn open(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
        if !Settings::get(cx).tour_seen {
            Settings::update(cx, |s| s.tour_seen = true);
        }
        let tour = cx.new(|cx| Tour {
            step: 0,
            workspace,
            _settings: cx.observe_global::<Settings>(|_, cx| cx.notify()),
        });
        window.open_dialog(cx, move |dialog, _, _| dialog.w(px(760.)).close_button(true).child(tour.clone()));
    }

    fn go(&mut self, step: usize, cx: &mut Context<Self>) {
        self.step = step.min(STEPS.len() - 1);
        cx.notify();
    }

    fn welcome(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let point = |icon: Lucide, title: &'static str, text: &'static str| {
            h_flex()
                .gap_3()
                .items_start()
                .child(div().pt_0p5().child(Icon::new(icon).size_4().text_color(theme.foreground)))
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                        .child(div().text_sm().text_color(theme.muted_foreground).child(text)),
                )
        };
        v_flex()
            .items_center()
            .gap_6()
            .py_4()
            .child(svg().path("brand/qstar.svg").size(px(56.)).text_color(theme.foreground))
            .child(
                v_flex()
                    .w(px(460.))
                    .gap_4()
                    .child(point(Lucide::Zap, "Native and fast", "Opens instantly and stays responsive on big projects."))
                    .child(point(Lucide::Palette, "Looks the way you like", "20 themes, glass or solid windows, and a theme editor of your own."))
                    .child(point(Lucide::Boxes, "Batteries included", "Terminal, git, debugger, live preview, AI and collaboration, all built in.")),
            )
            .into_any_element()
    }

    fn look(&self, cx: &App) -> AnyElement {
        let s = Settings::get(cx);
        v_flex()
            .gap_3()
            .child(theme_cards(104., cx))
            .child(row("Accent color", "Buttons, links and highlights", accent_swatches(cx), cx))
            .child(row(
                "Window",
                "Translucent glass shows your desktop through; solid doesn't",
                segmented("tour-material", &[(true, "Glass"), (false, "Solid")], s.glass, |s, v| s.glass = v),
                cx,
            ))
            .into_any_element()
    }

    fn code(&self, cx: &App) -> AnyElement {
        let s = Settings::get(cx);
        let theme = cx.theme();
        let sample = |minimal: bool| {
            let c = |full: Hsla, keep: bool| if minimal && !keep { theme.foreground } else { full };
            let kw = c(theme.primary, false);
            let st = c(gpui_kit::hsla(0.33, 0.45, 0.6, 1.), true);
            let cm = theme.muted_foreground;
            let span = |t: &'static str, col: Hsla| div().text_color(col).child(t);
            v_flex()
                .p_3()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .child(span("// say hello", cm))
                .child(h_flex().child(span("fn ", kw)).child(span("greet", c(theme.foreground, false))).child(span("() {", theme.foreground)))
                .child(h_flex().pl_4().child(span("println!(", theme.foreground)).child(span("\"hi\"", st)).child(span(");", theme.foreground)))
                .child(span("}", theme.foreground))
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .pb_2()
                    .child(v_flex().flex_1().gap_1().child(div().text_xs().text_color(theme.muted_foreground).child("Full")).child(sample(false)))
                    .child(v_flex().flex_1().gap_1().child(div().text_xs().text_color(theme.muted_foreground).child("Minimal")).child(sample(true))),
            )
            .child(row(
                "Code colors",
                "Full colors every kind of token; Minimal only comments, strings and constants",
                segmented(
                    "tour-syntax",
                    &[(false, "Full"), (true, "Minimal")],
                    s.minimal_syntax(),
                    |s, v| s.syntax_colors = if v { "minimal" } else { "full" }.to_string(),
                ),
                cx,
            ))
            .child(row("Editor font", "Also used by the terminal", font_buttons(cx), cx))
            .child(row("Font size", "Points", stepper("tour-font-size", s.font_size, 10., 28., |s, v| s.font_size = v, cx), cx))
            .child(row(
                "Word wrap",
                "Wrap long lines to the window",
                segmented("tour-wrap", &[(false, "Off"), (true, "On")], s.soft_wrap, |s, v| s.soft_wrap = v),
                cx,
            ))
            .into_any_element()
    }

    fn features(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        div()
            .grid()
            .grid_cols(2)
            .gap_x_6()
            .gap_y_3()
            .children(FEATURES.iter().map(|&(icon, name, text, keys)| {
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .size(px(30.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(theme.foreground.opacity(0.07))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(icon).size_4().text_color(theme.foreground)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child(keys)),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(text)),
                    )
            }))
            .into_any_element()
    }

    fn customize(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = |icon: Lucide, title: &'static str, text: &'static str| {
            h_flex()
                .gap_3()
                .items_start()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .child(div().pt_0p5().child(Icon::new(icon).size_4().text_color(theme.foreground)))
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(text)),
                )
        };
        v_flex()
            .gap_1()
            .child(item(Lucide::Settings, "Settings  ⌘,", "Every option with a switch: editor, terminal, formatting, auto save, Live Server and more."))
            .child(item(Lucide::Paintbrush, "Your own theme", "Settings → Custom theme: start from any theme and pick each color, code colors included."))
            .child(item(Lucide::Braces, "settings.json", "The same settings as a file, for anything not in the window. Command palette → Settings: Edit settings.json."))
            .child(item(Lucide::Puzzle, "Extensions", "Add commands written in any language. Command palette → Extensions: Create New Extension, or install one from a git URL."))
            .child(item(Lucide::Cloud, "Settings Sync", "Keep settings and themes the same on every Mac through iCloud. API keys never leave this Mac."))
            .child(item(Lucide::Keyboard, "Keyboard shortcuts", "Help → Keyboard Shortcuts, or ⌘K ⌘S."))
            .child(
                h_flex().pt_3().child(
                    Button::new("tour-open-settings")
                        .small()
                        .outline()
                        .icon(Lucide::Settings)
                        .label("Open Settings now")
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.close_dialog(cx);
                            if let Some(ws) = this.workspace.upgrade() {
                                ws.update(cx, |ws, cx| ws.open_settings(window, cx));
                            }
                        })),
                ),
            )
            .into_any_element()
    }

    fn done(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let key = |keys: &'static str, text: &'static str| {
            h_flex()
                .w(px(360.))
                .justify_between()
                .py_2()
                .border_b_1()
                .border_color(theme.border)
                .child(div().text_sm().child(text))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(keys))
        };
        v_flex()
            .items_center()
            .gap_5()
            .py_4()
            .child(svg().path("brand/qstar.svg").size(px(44.)).text_color(theme.foreground))
            .child(v_flex().child(key("⌘P", "Open any file")).child(key("⇧⌘P", "Find any command")))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("You can take this tour again from Help → Welcome Tour."),
            )
            .into_any_element()
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (title, about) = STEPS[self.step];
        let last = self.step + 1 == STEPS.len();
        let body = match self.step {
            0 => self.welcome(cx),
            1 => self.look(cx),
            2 => self.code(cx),
            3 => self.features(cx),
            4 => self.customize(cx),
            _ => self.done(cx),
        };
        let dots = h_flex().gap_1p5().children((0..STEPS.len()).map(|i| {
            div()
                .id(("tour-dot", i))
                .h(px(6.))
                .w(px(if i == self.step { 18. } else { 6. }))
                .rounded_full()
                .cursor_pointer()
                .bg(if i == self.step { theme.foreground } else { theme.foreground.opacity(0.2) })
                .on_click(cx.listener(move |this, _, _, cx| this.go(i, cx)))
        }));
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} of {}", self.step + 1, STEPS.len())))
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(about)),
            )
            .child(div().id("tour-body").min_h(px(320.)).max_h(px(480.)).overflow_y_scroll().child(body))
            .child(
                h_flex()
                    .pt_2()
                    .justify_between()
                    .items_center()
                    .child(dots)
                    .child(
                        h_flex()
                            .gap_2()
                            .when(!last, |d| {
                                d.child(
                                    Button::new("tour-skip")
                                        .small()
                                        .ghost()
                                        .label("Skip tour")
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                )
                            })
                            .when(self.step > 0, |d| {
                                d.child(
                                    Button::new("tour-back")
                                        .small()
                                        .outline()
                                        .label("Back")
                                        .on_click(cx.listener(|this, _, _, cx| this.go(this.step.saturating_sub(1), cx))),
                                )
                            })
                            .child(if last {
                                Button::new("tour-finish")
                                    .small()
                                    .primary()
                                    .label("Start coding")
                                    .on_click(|_, window, cx| window.close_dialog(cx))
                            } else {
                                Button::new("tour-next")
                                    .small()
                                    .primary()
                                    .label(if self.step == 0 { "Take the tour" } else { "Next" })
                                    .on_click(cx.listener(|this, _, _, cx| this.go(this.step + 1, cx)))
                            }),
                    ),
            )
    }
}
