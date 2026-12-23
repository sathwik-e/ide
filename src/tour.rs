//! The welcome tour: a short walkthrough shown once, on first launch (and
//! any time from Help → Welcome Tour or the command palette). It introduces
//! what QStar can do and lets people choose their look and set up the AI
//! assistant on the spot: every choice applies immediately and is saved
//! like any other setting.
//!
//! Motion: each step slides in from the side it came from while it fades
//! in, the progress bar and dots move on springs (a quick second click
//! retargets them mid-flight instead of restarting), and the feature list
//! arrives in a short stagger. With macOS's Reduce Motion on, GPUI shows
//! every end state straight away.

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogEntrance,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::i18n::tr;
use crate::settings::Settings;
use crate::settings_view::{accent_swatches, font_buttons, row, segmented, stepper, theme_cards, toggle};
use crate::workspace::Workspace;

actions!(tour, [TourNext, TourBack]);

/// Enter and the arrow keys move through the tour. Bound in the tour's own
/// key context, which sits inside the dialog's: the dialog binds Enter to
/// "OK" (closing it), and the deepest context wins. A text field inside the
/// tour (the API key) keeps its own Enter and arrows the same way.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", TourNext, Some("Tour")),
        KeyBinding::new("right", TourNext, Some("Tour")),
        KeyBinding::new("left", TourBack, Some("Tour")),
    ]);
}

/// (title, what the step is about)
const STEPS: &[(&str, &str)] = &[
    ("Welcome to QStar", if crate::util::MAC { "A fast, native code editor for the Mac. This takes about two minutes." } else { "A fast, native code editor. This takes about two minutes." }),
    ("Pick a look", "Choose a theme. It applies right away, and you can change it whenever you like."),
    ("Make the code yours", "How code looks in the editor."),
    ("Write code faster", "Open a file in any common language. If its tools aren't on your computer, QStar offers to set them up in one step."),
    ("Run, debug and preview", "From a one-line script to a whole website, without leaving the editor."),
    ("Git, teamwork and remote", "Version control and working with others are built in."),
    ("Find your way around", "Get anywhere in a project with a few keys."),
    ("AI assistant", "Optional: ask Claude, ChatGPT or Gemini about your code, using your own API key."),
    ("Customize everything", "Where to find the rest of the settings."),
    ("You're all set", "Two shortcuts are all you need to remember."),
];

/// The steps that list features, and what each lists.
const FEATURE_STEPS: &[(usize, &[Feature])] = &[(3, WRITE), (4, RUN), (5, TEAM), (6, FIND)];

/// (icon, name, what it does, shortcut). ⌘, ⌥ and ⇧ read as Ctrl, Alt and
/// Shift off the Mac.
type Feature = (Lucide, &'static str, &'static str, &'static str);

const WRITE: &[Feature] = &[
    (Lucide::Braces, "Completions and live errors", "For Rust, Python, JS/TS, Go, C/C++, Swift and more", ""),
    (Lucide::Crosshair, "Go to definition", "Jump to where a name is made, or ⌘-click it", "F12"),
    (Lucide::ListTree, "Find all references", "Every place a name is used, across the project", "⇧F12"),
    (Lucide::PencilLine, "Rename symbol", "Rename it everywhere at once; one undo puts it back", "F2"),
    (Lucide::WandSparkles, "Quick fix", "Fixes for the error under the cursor, like a missing import", "⌘."),
    (Lucide::TextCursorInput, "Parameter hints", "A call's parameters as you type, the current one in bold", "⇧⌘Space"),
    (Lucide::Layers2, "Multiple cursors", "Select the next match, or add a cursor above or below", "⌘D"),
    (Lucide::Paintbrush, "Format document", "Prettier, or your language's own formatter", "⇧⌥F"),
    (Lucide::Scissors, "Snippets and Emmet", "Short words that grow into code; Emmet abbreviations in HTML and CSS", "Tab"),
    (Lucide::Sparkles, "AI suggestions as you type", "Optional grey completions from your AI assistant; Tab accepts", ""),
];

const RUN: &[Feature] = &[
    (Lucide::Play, "Run the current file", "Python, JavaScript, Rust, Go, C, C++ and many more", "⌘R"),
    (Lucide::Zap, "Run a task", "npm scripts, cargo, make, just and go tasks, found for you", "⌥⌘R"),
    (Lucide::Bug, "Debugger", "Breakpoints and stepping for Python, JS/TS, Rust, C++, Go, Java and C#", "F5"),
    (Lucide::SquareTerminal, "Terminal", "Real terminals in tabs, right under your code", "⌘J"),
    (Lucide::RadioTower, "Live Server", "Serves your site and reloads it every time you save", "⌥L"),
    (Lucide::Globe, "Built-in browser", "Preview pages at phone and tablet sizes; Markdown with ⇧⌘V", "⇧⌘B"),
    (Lucide::Send, "HTTP client", "Send API requests and read the responses", "⌥⌘H"),
    (Lucide::FlaskConical, "Run tests", "The test at the cursor, or the file's: pytest, cargo, Go, Vitest, Jest", "⌥⌘T"),
];

const TEAM: &[Feature] = &[
    (Lucide::GitCommitHorizontal, "Source control", "Stage, commit, push and pull", "⌃⇧G"),
    (Lucide::GitBranch, "Branches, history, stash", "Switch, create and merge branches; read any commit", ""),
    (Lucide::GitMerge, "Merge conflicts", "Keep your change, the incoming one or both with ⌘.", ""),
    (Lucide::GitCompare, "Changes beside each line", "See what changed since the last commit; peek and revert", "⌥F5"),
    (Lucide::Eye, "Git blame", "Who last changed the current line, and when", ""),
    (Lucide::Users, "Live Share", "Edit one project together over an encrypted link", ""),
    (Lucide::Server, "Remote SSH", "Open a folder on a server and work at local speed", ""),
    (Lucide::Container, "Dev Containers", "Work inside a project's container, with its tools", ""),
    (Lucide::Github, "GitHub pull requests and issues", "Read, check out and open them without leaving the editor", ""),
];

const FIND: &[Feature] = &[
    (Lucide::Search, "Go to file", "Any file, by typing part of its name", "⌘P"),
    (Lucide::Command, "Command palette", "Every command, searchable", "⇧⌘P"),
    (Lucide::TextSearch, "Find in files", "Search and replace across the whole project", "⇧⌘F"),
    (Lucide::ScanSearch, "Go to symbol", "Functions and headings; the breadcrumbs show where you are", "⇧⌘O"),
    (Lucide::CircleAlert, "Problems", "Every error and warning in one list", "⇧⌘M"),
    (Lucide::Bookmark, "Bookmarks", "Mark lines and jump between them", "⌥⌘K"),
    (Lucide::Columns2, "Split editor", "Two files side by side; more windows with ⇧⌘N", "⌘\\"),
    (Lucide::Gamepad2, "Unreal Engine C++", "Open a .uproject for completions, build and launch", ""),
    (Lucide::FolderPlus, "Multi-folder workspaces", "Add more folders to one window; search and Go to File cover them all", ""),
    (Lucide::FileText, "Document previews", "PDF, Word, Excel, PowerPoint, OpenDocument, images and notebooks", ""),
];

/// (settings id, name, where its API keys are made, that site's name)
const PROVIDERS: &[(&str, &str, &str, &str)] = &[
    ("anthropic", "Claude", "https://platform.claude.com/settings/keys", "Claude Console"),
    ("openai", "ChatGPT", "https://platform.openai.com/api-keys", "OpenAI platform"),
    ("gemini", "Gemini", "https://aistudio.google.com/apikey", "Google AI Studio"),
];

/// Near-critically damped (ζ ≈ 0.95): quick to settle, no wobble.
const SPRING: SpringConfig = SpringConfig::new(300.0, 33.0, 1.0);
/// How far a step travels as it slides in, and for how long.
const SLIDE: f32 = 20.0;
const ENTER: Duration = Duration::from_millis(320);

fn provider(id: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    PROVIDERS.iter().copied().find(|p| p.0 == id).unwrap_or(PROVIDERS[0])
}

/// Fast start, gentle stop: what an entrance should feel like.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

pub struct Tour {
    step: usize,
    /// Bumped on every step change and never reset: keys the enter
    /// transition, so it plays again even when going back to a step.
    transition: usize,
    /// Which way the last change went: 1 forward, -1 back.
    direction: f32,
    workspace: WeakEntity<Workspace>,
    key_input: Entity<InputState>,
    /// After "Save key": whether it worked, and what to say.
    key_note: Option<(bool, SharedString)>,
    focus_handle: FocusHandle,
    /// Whether the tour has had keyboard focus yet. Until it has, it takes
    /// it back from whatever the window focuses while it starts up, so
    /// ← → and Esc work without clicking first.
    had_focus: bool,
    _subscriptions: Vec<Subscription>,
}

impl Tour {
    /// Open the tour in `window` as a dialog. Marks it as seen right away, so
    /// it never appears on its own again however it's closed.
    pub fn open(workspace: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) -> Entity<Tour> {
        if !Settings::get(cx).tour_seen {
            Settings::update(cx, |s| s.tour_seen = true);
        }
        let tour = cx.new(|cx| {
            let key_input = cx.new(|cx| InputState::new(window, cx).placeholder("Paste your API key").masked(true));
            let enter = cx.subscribe_in(&key_input, window, |this: &mut Tour, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_key(window, cx);
                }
            });
            Tour {
                step: 0,
                transition: 0,
                direction: 1.0,
                workspace,
                key_input,
                key_note: None,
                focus_handle: cx.focus_handle(),
                had_focus: false,
                _subscriptions: vec![cx.observe_global::<Settings>(|_, cx| cx.notify()), enter],
            }
        });
        let content = tour.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(780.)).entrance(DialogEntrance::FadeSlide).close_button(true).child(content.clone())
        });
        // The dialog takes focus as it opens; give it to the tour so the
        // arrow keys move between steps.
        let handle = tour.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
        tour
    }

    /// The step shown (for the self-test).
    pub fn step(&self) -> usize {
        self.step
    }

    /// Whether the keyboard is in the tour (for the self-test).
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.contains_focused(window, cx)
    }

    /// Show `step`, sliding in from the side it's on.
    pub(crate) fn go(&mut self, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        let step = step.min(STEPS.len() - 1);
        if step == self.step {
            return;
        }
        self.direction = if step > self.step { 1.0 } else { -1.0 };
        self.step = step;
        self.transition += 1;
        self.key_note = None;
        // Keep the keyboard on the tour (a clicked button may have taken it).
        if !self.key_input.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// Next step, or close the tour from the last one.
    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The key field reports Enter (it saves the key) and then passes the
        // key on; it mustn't turn the page as well.
        if self.key_input.focus_handle(cx).is_focused(window) {
            return;
        }
        if self.step + 1 == STEPS.len() {
            window.close_dialog(cx);
        } else {
            self.go(self.step + 1, window, cx);
        }
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key_input.read(cx).value().trim().to_string();
        let (id, name, _, _) = provider(&Settings::get(cx).ai.provider);
        if key.is_empty() {
            self.key_note = Some((false, tr("Paste a key first.").into()));
        } else {
            crate::ai::save_setup(cx, id, &key, None);
            self.key_input.update(cx, |s, cx| s.set_value("", window, cx));
            self.key_note = Some((true, crate::util::keys_in(&format!("Saved. {name} is ready: press ⌘I.")).into()));
        }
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
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr(title)))
                        .child(div().text_sm().text_color(theme.muted_foreground).child(tr(text))),
                )
        };
        v_flex()
            .items_center()
            .gap_6()
            .py_4()
            .child(svg().path("brand/qstar.svg").size(px(56.)).text_color(theme.foreground))
            .child(
                v_flex()
                    .w(px(470.))
                    .gap_4()
                    .child(point(Lucide::Zap, "Native and fast", "Opens instantly and stays responsive on big projects."))
                    .child(point(Lucide::Palette, "Looks the way you like", "23 themes including two high-contrast ones, glass or solid windows, and a theme editor of your own."))
                    .child(point(
                        Lucide::Boxes,
                        "Batteries included",
                        "Terminal, git, debugger, live preview and collaboration built in, plus an optional AI assistant.",
                    )),
            )
            .into_any_element()
    }

    fn look(&self, cx: &App) -> AnyElement {
        let s = Settings::get(cx);
        v_flex()
            .gap_3()
            .child(theme_cards(92., cx))
            .child(row("Accent color", "Buttons, links and highlights", accent_swatches(cx), cx))
            .when(crate::settings::glass_supported(), |d| {
                d.child(row(
                    "Window",
                    "Translucent glass shows your desktop through; solid doesn't",
                    segmented("tour-material", &[(true, "Glass"), (false, "Solid")], s.glass, |s, v| s.glass = v),
                    cx,
                ))
            })
            .into_any_element()
    }

    fn code(&self, cx: &App) -> AnyElement {
        let s = Settings::get(cx);
        let theme = cx.theme();
        // The current theme's own code colors, as the editor uses them; a
        // theme without a palette here (a JSON theme) gets close stand-ins.
        let pal = crate::themes::palette_for(&s.theme, s);
        let known = !pal.name.is_empty() && !pal.text.is_empty();
        let hx = |h: &str| crate::settings_view::to_hsla(h);
        let (fg, kw_full, fn_full, st_full, cm_full) = if known {
            (hx(&pal.text), hx(&pal.keyword), hx(&pal.function), hx(&pal.string), hx(&pal.comment))
        } else {
            (theme.foreground, theme.primary, theme.foreground, gpui_kit::hsla(0.33, 0.45, 0.6, 1.), theme.muted_foreground)
        };
        let cm_minimal = if known { hx(&crate::themes::mix(&pal.comment, &pal.text, 0.45)) } else { cm_full };
        let sample = |minimal: bool| {
            let kw = if minimal { fg } else { kw_full };
            let name = if minimal { fg } else { fn_full };
            let st = st_full;
            let cm = if minimal { cm_minimal } else { cm_full };
            let span = |t: &'static str, col: Hsla| div().text_color(col).child(t);
            v_flex()
                .p_3()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(theme.mono_font_family.clone())
                // The chosen size, so the stepper below shows its effect.
                .text_size(px(s.font_size))
                .child(span("// say hello", cm))
                .child(h_flex().child(span("fn ", kw)).child(span("greet", name)).child(span("() {", fg)))
                .child(h_flex().pl_4().child(span("println!(", fg)).child(span("\"hi\"", st)).child(span(");", fg)))
                .child(span("}", fg))
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .pb_2()
                    .child(v_flex().flex_1().gap_1().child(div().text_xs().text_color(theme.muted_foreground).child(tr("Full"))).child(sample(false)))
                    .child(v_flex().flex_1().gap_1().child(div().text_xs().text_color(theme.muted_foreground).child(tr("Minimal"))).child(sample(true))),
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

    fn features(&self, list: &'static [Feature], cx: &App) -> AnyElement {
        let theme = cx.theme();
        let transition = self.transition;
        div()
            .grid()
            .grid_cols(2)
            .gap_x_6()
            .gap_y_4()
            .children(list.iter().enumerate().map(|(i, &(icon, name, text, keys))| {
                // A short stagger: each card 18 ms after the one before.
                let delay = 18.0 * i as f32;
                let total = delay + 220.0;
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
                                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr(name)))
                                    .child(div().text_xs().text_color(theme.muted_foreground).child(crate::util::keys(keys))),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(crate::util::keys(tr(text)))),
                    )
                    .with_animation(
                        ("tour-feature", transition * 64 + i),
                        Animation::new(Duration::from_millis(total as u64))
                            .with_easing(move |t| ease_out((t * total - delay) / 220.0)),
                        |card, v| card.opacity(v).relative().top(px((1.0 - v) * 6.0)),
                    )
            }))
            .into_any_element()
    }

    fn ai(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let s = Settings::get(cx).clone();
        let on = s.ai.enabled;
        let switch = row(
            "AI assistant",
            crate::util::keys(tr("Off unless you turn it on. When it's on, ⌘I opens it beside your code.")),
            toggle("tour-ai", on, |s, v| s.ai.enabled = v),
            cx,
        );
        if !on {
            let point = |icon: Lucide, title: &'static str, text: &'static str| {
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().pt_0p5().child(Icon::new(icon).size_4().text_color(theme.foreground)))
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr(title)))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(tr(text))),
                    )
            };
            return v_flex()
                .gap_1()
                .child(switch)
                .child(
                    v_flex()
                        .gap_4()
                        .pt_4()
                        .child(point(Lucide::Sparkles, "Ask about your code", "Explain a file, track down a bug, or draft a test, in a panel beside the editor."))
                        .child(point(Lucide::KeyRound, "Your provider, your key", "Claude, ChatGPT or Gemini, with an API key from that provider's site."))
                        .child(point(Lucide::ShieldCheck, "Nothing sent until you ask", if crate::util::MAC {
                            "Your key stays on this Mac and is never synced; questions go only to the provider you pick."
                        } else if cfg!(windows) {
                            "Your key stays on this PC and is never synced; questions go only to the provider you pick."
                        } else {
                            "Your key stays on this computer and is never synced; questions go only to the provider you pick."
                        })),
                )
                .child(
                    div()
                        .pt_4()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr("Turn it on now, or later in Settings → Assistant or with “AI: Set Up Assistant” in the command palette.")),
                )
                .into_any_element();
        }
        let (id, name, url, site) = provider(&s.ai.provider);
        let ready = s.ai_ready();
        let number = |n: &'static str| {
            div()
                .size(px(20.))
                .flex_none()
                .rounded_full()
                .bg(theme.foreground.opacity(0.08))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(n)
        };
        let status = h_flex()
            .gap_2()
            .items_center()
            .text_sm()
            .child(div().size(px(8.)).rounded_full().bg(if ready { theme.success } else { theme.warning }))
            .child(if ready {
                crate::util::keys_in(&format!("Ready. Press ⌘I and ask {name} about your code."))
            } else {
                format!("Needs a {name} API key.")
            });
        let steps = v_flex()
            .gap_2p5()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(number("1"))
                    .child(div().flex_1().text_sm().child(format!("Create a key in the {site}.")))
                    .child(
                        Button::new("tour-ai-get-key")
                            .small()
                            .outline()
                            .icon(Lucide::ExternalLink)
                            .label(format!("Open {site}"))
                            .on_click(move |_, _, cx| {
                                if crate::util::is_web_link(url) {
                                    cx.open_url(url);
                                }
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(number("2"))
                    .child(div().text_sm().child(tr(if ready { "Replace it here:" } else { "Paste it here:" })))
                    .child(div().flex_1().child(Input::new(&self.key_input).small().mask_toggle()))
                    .child(
                        Button::new("tour-ai-save")
                            .small()
                            .primary()
                            .label(tr("Save key"))
                            .on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx))),
                    ),
            )
            .when_some(self.key_note.clone(), |d, (ok, note)| {
                d.child(
                    div()
                        .pl(px(32.))
                        .text_xs()
                        .text_color(if ok { theme.success } else { theme.danger })
                        .child(note),
                )
            })
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(number("3"))
                    .child(div().text_sm().child(crate::util::keys(tr("Press ⌘I and ask about the file you're working on.")))),
            );
        v_flex()
            .gap_1()
            .child(switch)
            .child(
                v_flex()
                    .gap_3()
                    .pt_3()
                    .child(row(
                        "Provider",
                        "Each uses its own API key",
                        segmented(
                            "tour-ai-provider",
                            &[("anthropic", "Claude"), ("openai", "ChatGPT"), ("gemini", "Gemini")],
                            id,
                            |s, v| s.ai.provider = v.to_string(),
                        ),
                        cx,
                    ))
                    .child(status)
                    .child(steps)
                    .child(
                        div()
                            .pt_1()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "Your key is saved in settings.json on {this}, readable only by you, and never synced. \
                                 Nothing is sent until you ask a question, and then only to {name}, with the open file \
                                 unless you switch that off in the assistant.",
                                this = crate::util::THIS_COMPUTER
                            )),
                    )
                    // Turning it on unfolds the setup.
                    .with_animation(
                        ("tour-ai-setup", self.transition),
                        Animation::new(Duration::from_millis(260)).with_easing(ease_out),
                        |setup, v| setup.opacity(v).relative().top(px((1.0 - v) * -8.0)),
                    ),
            )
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
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr(title)))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(tr(text))),
                )
        };
        v_flex()
            .gap_1()
            .child(item(Lucide::Settings, crate::util::keys(tr("Settings  ⌘,")), "Every option with a switch: editor, terminal, formatting, auto save, Live Server and more."))
            .child(item(Lucide::Paintbrush, "Your own theme", "Settings → Custom theme: start from any theme and pick each color, code colors included."))
            .child(item(Lucide::Braces, "settings.json", "The same settings as a file, for anything not in the window. Command palette → Settings: Edit settings.json."))
            .child(item(Lucide::Puzzle, "Extensions", "Add commands written in any language. Command palette → Extensions: Create New Extension, or install one from a git URL."))
            .when(crate::sync::AVAILABLE, |d| {
                d.child(item(Lucide::Cloud, "Settings Sync", if cfg!(target_os = "linux") { "Keep settings and themes the same on every computer through a synced folder (Dropbox, Nextcloud, Syncthing…). API keys never leave this computer." } else { "Keep settings and themes the same on every computer through iCloud Drive or a synced folder you choose. API keys never leave this computer." }))
            })
            .child(item(Lucide::Keyboard, "Keyboard shortcuts", crate::util::keys(tr("Help → Keyboard Shortcuts, or ⌘K ⌘S. Change any of them in keybindings.json, or turn on Vim mode in Settings."))))
            .child(item(Lucide::Languages, "Language and accessibility", "Settings → Language changes the interface language. Screen readers can read every control, and two themes have high contrast."))
            .child(
                h_flex().pt_3().child(
                    Button::new("tour-open-settings")
                        .small()
                        .outline()
                        .icon(Lucide::Settings)
                        .label(tr("Open Settings now"))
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
                .child(div().text_sm().child(tr(text)))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(keys))
        };
        v_flex()
            .items_center()
            .gap_5()
            .py_4()
            .child(svg().path("brand/qstar.svg").size(px(44.)).text_color(theme.foreground))
            .child(v_flex().child(key(crate::util::keys("⌘P"), "Open any file")).child(key(crate::util::keys("⇧⌘P"), "Find any command")))
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("QStar keeps itself up to date: new versions install in the background."))
                    .child(tr("You can take this tour again from Help → Welcome Tour.")),
            )
            .into_any_element()
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.had_focus {
            if self.focus_handle.contains_focused(window, cx) {
                self.had_focus = true;
            } else {
                window.focus(&self.focus_handle, cx);
            }
        }
        let theme = cx.theme().clone();
        let (title, about) = STEPS[self.step];
        let last = self.step + 1 == STEPS.len();
        let body = match self.step {
            0 => self.welcome(cx),
            1 => self.look(cx),
            2 => self.code(cx),
            7 => self.ai(cx),
            8 => self.customize(cx),
            n => match FEATURE_STEPS.iter().find(|(step, _)| *step == n) {
                Some((_, list)) => self.features(list, cx),
                None => self.done(cx),
            },
        };
        // One height for every step, so the dialog never jumps; tall steps
        // scroll. Smaller windows get a shorter body.
        let body_height = (f32::from(window.viewport_size().height) - 330.0).clamp(220.0, 400.0);
        let direction = self.direction;
        let transition = self.transition;
        // The welcome and the last step are short: centre them.
        let centered = matches!(self.step, 0) || last;
        let progress = (self.step + 1) as f32 / STEPS.len() as f32;
        let fg = theme.foreground;

        let dots = h_flex().gap_1p5().children((0..STEPS.len()).map(|i| {
            let active = i == self.step;
            div()
                .id(("tour-dot", i))
                .h(px(6.))
                .rounded_full()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| this.go(i, window, cx)))
                .with_spring(
                    ("tour-dot-motion", i),
                    SpringAnimation::new(SPRING).to(if active { 1.0_f32 } else { 0.0 }),
                    move |dot, p| dot.w(px(6.0 + 12.0 * p)).bg(fg.opacity(0.22 + 0.78 * p.clamp(0.0, 1.0))),
                )
        }));

        v_flex()
            .key_context("Tour")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &TourNext, window, cx| this.next(window, cx)))
            .on_action(cx.listener(|this, _: &TourBack, window, cx| {
                if !this.key_input.focus_handle(cx).is_focused(window) {
                    this.go(this.step.saturating_sub(1), window, cx);
                }
            }))
            .gap_4()
            .child(
                // Progress.
                // (Clear of the dialog's close button on the right.)
                div().h(px(3.)).mr(px(30.)).rounded_full().bg(theme.foreground.opacity(0.08)).child(
                    div().h_full().rounded_full().bg(theme.primary).with_spring(
                        "tour-progress",
                        SpringAnimation::new(SPRING).to(progress),
                        |bar, p| bar.w(relative(p.clamp(0.0, 1.0))),
                    ),
                ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(tr("{} of {}").replacen("{}", &(self.step + 1).to_string(), 1).replacen("{}", &STEPS.len().to_string(), 1)))
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(tr(title)))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(tr(about)))
                    .with_animation(
                        ("tour-heading", transition),
                        Animation::new(ENTER).with_easing(ease_out),
                        move |heading, t| heading.opacity(t).relative().left(px((1.0 - t) * SLIDE * 0.5 * direction)),
                    ),
            )
            .child(
                // The clip keeps the sliding step inside the dialog, reaching
                // into its padding so a step isn't cut while it slides in.
                // The scroll area is new for each step, so each starts at the
                // top; a fade at the bottom says when there's more below.
                div()
                    .relative()
                    .h(px(body_height))
                    .mx(px(-16.))
                    .overflow_hidden()
                    .child(
                        div().id(("tour-body", transition)).size_full().overflow_y_scroll().child(
                            div()
                                .relative()
                                .px(px(16.))
                                .pb(px(24.))
                                .when(centered, |d| d.min_h(px(body_height)).flex().flex_col().justify_center())
                                .child(body)
                                .with_animation(
                                    ("tour-step", transition),
                                    Animation::new(ENTER).with_easing(ease_out),
                                    move |step, t| step.opacity(t).left(px((1.0 - t) * SLIDE * direction)),
                                ),
                        ),
                    )
                    .child(div().absolute().left_0().right_0().bottom_0().h(px(28.)).bg(linear_gradient(
                        180.,
                        linear_color_stop(theme.background.opacity(0.), 0.),
                        linear_color_stop(theme.background, 1.),
                    ))),
            )
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(dots)
                            .child(div().text_xs().text_color(theme.muted_foreground.opacity(0.8)).child("← → to move · esc to close")),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .when(!last, |d| {
                                d.child(
                                    Button::new("tour-skip")
                                        .small()
                                        .ghost()
                                        .label(tr("Skip tour"))
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                )
                            })
                            .when(self.step > 0, |d| {
                                d.child(
                                    Button::new("tour-back")
                                        .small()
                                        .outline()
                                        .label(tr("Back"))
                                        .on_click(cx.listener(|this, _, window, cx| this.go(this.step.saturating_sub(1), window, cx))),
                                )
                            })
                            .child(if last {
                                Button::new("tour-finish")
                                    .small()
                                    .primary()
                                    .label(tr("Start coding"))
                                    .on_click(|_, window, cx| window.close_dialog(cx))
                            } else {
                                Button::new("tour-next")
                                    .small()
                                    .primary()
                                    .label(tr(if self.step == 0 { "Take the tour" } else { "Next" }))
                                    .on_click(cx.listener(|this, _, window, cx| this.go(this.step + 1, window, cx)))
                            }),
                    ),
            )
    }
}
