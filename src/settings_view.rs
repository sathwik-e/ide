//! Settings, as a tab. Every control applies immediately; the JSON file stays
//! available for anything not shown here.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit::base::{Disableable as _, Selectable as _};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::settings::Settings;
use crate::themes::{self, Palette};

const FONTS: &[&str] = &["JetBrains Mono", "SF Mono", "Menlo", "Monaco"];

/// Editable slots of the custom theme: (label, getter, setter).
type Slot = (&'static str, fn(&Palette) -> &String, fn(&mut Palette, String));
const SLOTS: &[Slot] = &[
    ("Background", |p| &p.background, |p, v| p.background = v),
    ("Sidebar", |p| &p.sidebar, |p, v| p.sidebar = v),
    ("Text", |p| &p.text, |p, v| p.text = v),
    ("Muted text", |p| &p.muted, |p, v| p.muted = v),
    ("Accent", |p| &p.accent, |p, v| p.accent = v),
    ("Keywords", |p| &p.keyword, |p, v| p.keyword = v),
    ("Functions", |p| &p.function, |p, v| p.function = v),
    ("Strings", |p| &p.string, |p, v| p.string = v),
    ("Numbers", |p| &p.number, |p, v| p.number = v),
    ("Types", |p| &p.types, |p, v| p.types = v),
    ("Comments", |p| &p.comment, |p, v| p.comment = v),
    ("Tags", |p| &p.tag, |p, v| p.tag = v),
    ("Properties", |p| &p.property, |p, v| p.property = v),
    ("Operators", |p| &p.operator, |p, v| p.operator = v),
];

pub(crate) fn to_hsla(hex: &str) -> Hsla {
    let h = hex.trim().trim_start_matches('#');
    rgb(u32::from_str_radix(h.get(0..6).unwrap_or("000000"), 16).unwrap_or(0)).into()
}

fn to_hex(c: Hsla) -> String {
    let c = c.to_rgb();
    let b = |x: f32| (x * 255.).round().clamp(0., 255.) as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

pub struct SettingsView {
    focus_handle: FocusHandle,
    pickers: Vec<Entity<ColorPickerState>>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let custom = Settings::get(cx).custom_theme.clone();
        let mut pickers = Vec::new();
        let mut subs = vec![cx.observe_global::<Settings>(|_, cx| cx.notify())];
        for (ix, (_, get, _)) in SLOTS.iter().enumerate() {
            let value = to_hsla(get(&custom));
            let state = cx.new(|cx| ColorPickerState::new(window, cx).default_value(value));
            subs.push(cx.subscribe(&state, move |_, _, event: &ColorPickerEvent, cx| {
                let ColorPickerEvent::Change(Some(color)) = event else { return };
                let hex = to_hex(*color);
                let set = SLOTS[ix].2;
                Settings::update(cx, |s| {
                    set(&mut s.custom_theme, hex);
                    s.theme = "Custom".into();
                });
            }));
            pickers.push(state);
        }
        Self {
            focus_handle: cx.focus_handle(),
            pickers,
            _subscriptions: subs,
        }
    }

    /// Copy a theme's palette into the custom theme and refresh the pickers.
    fn start_from(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Settings::get(cx).clone();
        let palette = themes::palette_for(name, &settings).renamed("Custom");
        for (state, (_, get, _)) in self.pickers.iter().zip(SLOTS) {
            let color = to_hsla(get(&palette));
            state.update(cx, |s, cx| s.set_value(color, window, cx));
        }
        Settings::update(cx, |s| {
            s.custom_theme = palette;
            s.theme = "Custom".into();
        });
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub(crate) fn section(title: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex().gap_1().child(
        div()
            .pb_2()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground.opacity(0.9))
            .child(crate::i18n::tr(title)),
    )
}

/// Code and a terminal line at the chosen font and sizes, so a change
/// shows here as it's made (Settings covers the editor it applies to).
fn font_preview(s: &Settings, cx: &App) -> Div {
    let theme = cx.theme();
    let pal = themes::palette_for(&s.theme, s);
    let known = !pal.name.is_empty() && !pal.text.is_empty();
    let (fg, kw, name, st, cm) = if known {
        (to_hsla(&pal.text), to_hsla(&pal.keyword), to_hsla(&pal.function), to_hsla(&pal.string), to_hsla(&pal.comment))
    } else {
        (theme.foreground, theme.primary, theme.foreground, hsla(0.33, 0.45, 0.6, 1.), theme.muted_foreground)
    };
    let span = |t: &'static str, c: Hsla| div().text_color(c).child(t);
    let pane = || v_flex().p_3().rounded(px(8.)).border_1().border_color(theme.border).overflow_hidden().whitespace_nowrap().font_family(theme.mono_font_family.clone());
    v_flex()
        .gap_2()
        .pt_2()
        .pb_1()
        .child(
            pane()
                .text_size(px(s.font_size))
                .child(span("// preview", cm))
                .child(h_flex().child(span("fn ", kw)).child(span("greet", name)).child(span("(name: &str) {", fg)))
                .child(h_flex().pl_4().child(span("println!(", fg)).child(span("\"hi {name}\"", st)).child(span(");", fg)))
                .child(span("}", fg)),
        )
        .child(
            pane()
                .text_size(px(s.terminal_font_size))
                .child(h_flex().child(span("~/project % ", theme.muted_foreground)).child(span("cargo run", fg))),
        )
}

pub(crate) fn row(label: &'static str, hint: &'static str, control: impl IntoElement, cx: &App) -> Div {
    row_translated(label, crate::i18n::tr(hint), control, cx)
}

/// `row` for a hint that is already in the interface language (one with values filled in).
pub(crate) fn row_translated(label: &'static str, hint: &'static str, control: impl IntoElement, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .py_2p5()
        .gap_6()
        .justify_between()
        .border_b_1()
        .border_color(theme.border)
        .child(
            v_flex()
                .gap_0p5()
                .child(div().text_sm().text_color(theme.foreground).child(crate::i18n::tr(label)))
                .child(div().text_xs().text_color(theme.muted_foreground).child(hint)),
        )
        .child(control)
}

/// The interface language: the computer's, or one QStar has words for.
fn language_menu(s: &Settings) -> impl IntoElement {
    let name = |code: &str| crate::i18n::LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, n)| *n).unwrap_or("English");
    let label = if s.language.is_empty() || s.language == "system" {
        format!("{} ({})", crate::i18n::tr("Same as computer"), name(crate::i18n::resolve("system")))
    } else {
        name(&s.language).to_string()
    };
    let current = s.language.clone();
    Button::new("set-language").small().outline().label(label).dropdown_menu(move |menu, _, _| {
        let mut menu = menu.item(
            PopupMenuItem::new(crate::i18n::tr("Same as computer"))
                .checked(current.is_empty() || current == "system")
                .on_click(|_, _, cx| Settings::update(cx, |s| s.language = "system".into())),
        );
        for (code, native) in crate::i18n::LANGUAGES {
            menu = menu.item(
                PopupMenuItem::new(*native)
                    .checked(current == *code)
                    .on_click(move |_, _, cx| Settings::update(cx, |s| s.language = code.to_string())),
            );
        }
        menu
    })
}

pub(crate) fn toggle(id: &'static str, checked: bool, apply: fn(&mut Settings, bool)) -> Switch {
    Switch::new(id).checked(checked).on_click(move |value: &bool, _, cx| {
        let value = *value;
        Settings::update(cx, |s| apply(s, value));
    })
}

pub(crate) fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    current: T,
    apply: fn(&mut Settings, T),
) -> impl IntoElement {
    h_flex().gap_1().children(
        options
            .iter()
            .map(move |&(value, label)| {
                Button::new(SharedString::from(format!("{id}-{label}")))
                    .small()
                    .outline()
                    .selected(current == value)
                    .label(crate::i18n::tr(label))
                    .on_click(move |_, _, cx| Settings::update(cx, |s| apply(s, value)))
            })
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn stepper(id: &'static str, value: f32, min: f32, max: f32, apply: fn(&mut Settings, f32), cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .gap_1()
        .child(
            Button::new(SharedString::from(format!("{id}-dec")))
                .xsmall()
                .outline()
                .icon(IconName::Minus)
                .disabled(value <= min)
                .on_click(move |_, _, cx| Settings::update(cx, |s| apply(s, (value - 1.).max(min)))),
        )
        .child(
            div()
                .w(px(36.))
                .text_center()
                .text_sm()
                .text_color(theme.foreground)
                .child(format!("{}", value as i32)),
        )
        .child(
            Button::new(SharedString::from(format!("{id}-inc")))
                .xsmall()
                .outline()
                .icon(IconName::Plus)
                .disabled(value >= max)
                .on_click(move |_, _, cx| Settings::update(cx, |s| apply(s, (value + 1.).min(max)))),
        )
}

/// The theme gallery (every built-in, user and custom theme), cards `card_w`
/// wide. A click applies the theme at once. Shared with the welcome tour.
pub(crate) fn theme_cards(card_w: f32, cx: &App) -> Div {
    let theme = cx.theme().clone();
    let s = Settings::get(cx).clone();
        // Theme gallery, built from the registry so custom and user themes appear too.
        let names = themes::ordered_names(cx);
        let cards = h_flex().flex_wrap().gap_3().children(
            names
                .into_iter()
                .filter_map(|name| {
                    let [bg, side, fg, accent, muted] = themes::preview(&name, cx)?;
                    let selected = s.theme == name;
                    let (bg, side, fg, accent, muted) =
                        (to_hsla(&bg), to_hsla(&side), to_hsla(&fg), to_hsla(&accent), to_hsla(&muted));
                    let line = |w: f32, c: Hsla| div().h(px(4.)).w(px(w)).rounded_full().bg(c);
                    let label = name.clone();
                    Some(
                        v_flex()
                            .id(SharedString::from(format!("theme-{name}")))
                            .w(px(card_w))
                            .gap_1p5()
                            .cursor_pointer()
                            .child(
                                h_flex()
                                    .h(px(card_w * 0.6))
                                    .rounded(px(10.))
                                    .overflow_hidden()
                                    .border_2()
                                    .border_color(if selected { theme.primary } else { theme.border })
                                    .bg(bg)
                                    .child(
                                        v_flex()
                                            .w(px(26.))
                                            .h_full()
                                            .bg(side)
                                            .p_1p5()
                                            .gap_1()
                                            .child(div().h(px(3.)).w(px(12.)).rounded_full().bg(fg).opacity(0.35))
                                            .child(div().h(px(3.)).w(px(10.)).rounded_full().bg(accent))
                                            .child(div().h(px(3.)).w(px(12.)).rounded_full().bg(fg).opacity(0.35)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .p_2()
                                            .gap_1p5()
                                            .child(h_flex().gap_1().child(line(16., accent)).child(line(30., fg.opacity(0.8))))
                                            .child(h_flex().gap_1().pl_2().child(line(20., muted)).child(line(26., fg.opacity(0.6))))
                                            .child(h_flex().gap_1().pl_2().child(line(12., accent.opacity(0.7))).child(line(18., muted)))
                                            .child(line(10., fg.opacity(0.5))),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(if selected { theme.foreground } else { theme.muted_foreground })
                                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    .child(label),
                            )
                            .on_click(move |_, _, cx| Settings::update(cx, |s| s.theme = name.clone())),
                    )
                })
                .collect::<Vec<_>>(),
        );
        cards
}

/// Accent color swatches ("Theme default" first).
pub(crate) fn accent_swatches(cx: &App) -> Div {
    let theme = cx.theme().clone();
    let s = Settings::get(cx).clone();
        let swatch = |id: String, color: Option<Hsla>, selected: bool, label: &'static str| {
            div()
                .id(SharedString::from(id))
                .size(px(24.))
                .rounded_full()
                .cursor_pointer()
                .border_2()
                .border_color(if selected { theme.foreground } else { transparent_black() })
                .p(px(2.))
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .when_some(color, |d, c| d.bg(c))
                        .when(color.is_none(), |d| d.border_1().border_color(theme.muted_foreground)),
                )
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx))
        };
        let accents = h_flex()
            .gap_1()
            .child(
                swatch("accent-theme".into(), None, s.accent.is_empty(), "Theme default")
                    .on_click(|_, _, cx| Settings::update(cx, |s| s.accent.clear())),
            )
            .children(
                crate::ACCENTS
                    .iter()
                    .map(|&(name, hex)| {
                        swatch(format!("accent-{name}"), Some(to_hsla(hex)), s.accent.eq_ignore_ascii_case(hex), name)
                            .on_click(move |_, _, cx| Settings::update(cx, |s| s.accent = hex.to_string()))
                    })
                    .collect::<Vec<_>>(),
            );
        accents
}

/// Editor font choices.
pub(crate) fn font_buttons(cx: &App) -> Div {
    let s = Settings::get(cx).clone();
        let fonts = h_flex().gap_1().children(
            FONTS
                .iter()
                .map(|&font| {
                    Button::new(SharedString::from(format!("font-{font}")))
                        .small()
                        .outline()
                        .selected(s.editor_font == font)
                        .child(div().font_family(font).text_xs().child(font))
                        .on_click(move |_, _, cx| Settings::update(cx, |s| s.editor_font = font.to_string()))
                })
                .collect::<Vec<_>>(),
        );
        fonts
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let s = Settings::get(cx).clone();

        let cards = theme_cards(132., cx);
        let accents = accent_swatches(cx);
        let fonts = font_buttons(cx);

        // Custom theme editor: a grid of color pickers.
        let current = s.theme.clone();
        let editor = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(segmented(
                        "custom-base",
                        &[(true, "Dark"), (false, "Light")],
                        s.custom_theme.dark,
                        |s, v| {
                            s.custom_theme.dark = v;
                            s.theme = "Custom".into();
                        },
                    ))
                    .child(div().flex_1())
                    .when(current != "Custom", |d| {
                        d.child(
                            Button::new("custom-from")
                                .small()
                                .ghost()
                                .icon(IconName::Copy)
                                .label(format!("Start from {current}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_from(&current, window, cx)
                                })),
                        )
                    }),
            )
            .child(
                div().grid().grid_cols(2).gap_x_6().gap_y_1().children(
                    SLOTS
                        .iter()
                        .zip(self.pickers.iter())
                        .map(|((label, get, _), state)| {
                            h_flex()
                                .h(px(34.))
                                .justify_between()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(div().text_sm().child(*label))
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(theme.mono_font_family.clone())
                                                .text_color(theme.muted_foreground)
                                                .child(get(&s.custom_theme).to_uppercase()),
                                        )
                                        .child(ColorPicker::new(state).small()),
                                )
                        })
                        .collect::<Vec<_>>(),
                ),
            );

        let strength = match s.glass_strength.as_str() {
            "clear" => "clear",
            "tinted" => "tinted",
            _ => "frosted",
        };

        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.focus_handle)
            .bg(theme.background)
            .child(
                v_flex()
                    .max_w(px(820.))
                    .mx_auto()
                    .px_10()
                    .py_8()
                    .gap_8()
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(crate::i18n::tr("Settings")))
                    .child(
                        section("Theme", cx)
                            .child(div().pb_3().child(cards))
                            .child(row("Accent color", "Overrides the theme's accent", accents, cx))
                            .child(row(
                                "Code colors",
                                "Minimal colors only comments, strings and constants",
                                segmented(
                                    "syntax-colors",
                                    &[(false, "Full"), (true, "Minimal")],
                                    s.minimal_syntax(),
                                    |s, v| s.syntax_colors = if v { "minimal" } else { "full" }.to_string(),
                                ),
                                cx,
                            ))
                            .when(crate::settings::glass_supported(), |d| {
                                d.child(row(
                                    "Window",
                                    "Translucent glass or a solid background",
                                    segmented("material", &[(true, "Glass"), (false, "Solid")], s.glass, |s, v| s.glass = v),
                                    cx,
                                ))
                            })
                            .when(!crate::settings::glass_supported(), |d| {
                                d.child(row(
                                    "Window",
                                    "Glass needs a desktop that blurs the windows behind it, such as KDE Plasma on Wayland. This one doesn't, so QStar stays solid.",
                                    div(),
                                    cx,
                                ))
                            })
                            .when(s.glass_on(), |d| {
                                d.child(row(
                                    "Glass strength",
                                    "How much of your desktop shows through",
                                    segmented(
                                        "glass-strength",
                                        &[("clear", "Clear"), ("frosted", "Frosted"), ("tinted", "Tinted")],
                                        strength,
                                        |s, v| s.glass_strength = v.to_string(),
                                    ),
                                    cx,
                                ))
                            }),
                    )
                    .child(section("Custom theme", cx).child(editor))
                    .child(
                        section("Typography", cx)
                            .child(row("Language", "Menus, commands, Settings and the tour", language_menu(&s), cx))
                            .child(row(
                                "Interface size",
                                "Menus, panels and buttons",
                                stepper("ui-size", crate::settings::ui_size(&s), 13., 22., |s, v| s.ui_size = v, cx),
                                cx,
                            ))
                            .child(row("Editor font", "Used by the editor and terminal", fonts, cx))
                            .child(row(
                                "Editor font size",
                                "Points",
                                stepper("font-size", s.font_size, 10., 28., |s, v| s.font_size = v, cx),
                                cx,
                            ))
                            .child(row(
                                "Terminal font size",
                                "Points",
                                stepper("term-size", s.terminal_font_size, 10., 24., |s, v| s.terminal_font_size = v, cx),
                                cx,
                            ))
                            .child(font_preview(&s, cx)),
                    )
                    .child(
                        section("Editor", cx)
                            .child(row("Word wrap", crate::util::keys(crate::i18n::tr("Wrap long lines to the window  ⌥Z")), toggle("set-wrap", s.soft_wrap, |s, v| s.soft_wrap = v), cx))
                            .child(row("Minimap", "The whole file in miniature beside the editor; click or drag it to scroll", toggle("set-minimap", s.minimap, |s, v| s.minimap = v), cx))
                            .child(row("Sticky scroll", "Keep the lines that open the current function, class or block at the top", toggle("set-sticky", s.sticky_scroll, |s, v| s.sticky_scroll = v), cx))
                            .child(row("Semantic highlighting", "Color names by what the language server says they are: parameters, types, macros", toggle("set-semantic", s.semantic_highlighting, |s, v| s.semantic_highlighting = v), cx))
                            .child(row("Preview tabs", "A single click in the Explorer shows the file in a tab the next click reuses; edit it or double-click to keep it", toggle("set-preview-tabs", s.preview_tabs, |s, v| s.preview_tabs = v), cx))
                            .child(row("Open terminal on startup", "Start a shell with each window. Otherwise use the terminal shortcut when needed.",
                                toggle("set-start-terminal", s.terminal_on_startup, |s, v| s.terminal_on_startup = v), cx))
                            .child(row("Vim mode", "Vim keys in the editor: Esc for Normal mode, i to type, : for commands", toggle("set-vim", s.vim_mode, |s, v| { s.vim_mode = v; if v { s.helix_mode = false; } }), cx))
                            .child(row("Helix mode (preview)", "Select a word with w or a line with x, then d to delete or c to change. Press i to type.", toggle("set-helix", s.helix_mode, |s, v| { s.helix_mode = v; if v { s.vim_mode = false; } }), cx))
                            .child(row("Rainbow indent guides", "Color each indentation level", toggle("set-rainbow", s.rainbow_indent, |s, v| s.rainbow_indent = v), cx))
                            .child(row("Breadcrumbs", "The file's path and the function you're in, above the editor", toggle("set-breadcrumbs", s.breadcrumbs, |s, v| s.breadcrumbs = v), cx))
                            .child(row("Line numbers", "Show the gutter", toggle("set-lines", s.line_numbers, |s, v| s.line_numbers = v), cx))
                            .child(row(
                                "File badges",
                                "Colored type tags, or classic file-icon artwork",
                                segmented(
                                    "file-badges",
                                    &[("tags", "Tags"), ("icons", "Icons")],
                                    if s.file_icons == "icons" { "icons" } else { "tags" },
                                    |s, v| s.file_icons = v.to_string(),
                                ),
                                cx,
                            ))
                            .child(row(
                                "Default tab size",
                                "New files; existing files keep their own indentation",
                                segmented("tab", &[(2usize, "2"), (4, "4"), (8, "8")], s.tab_size, |s, v| s.tab_size = v),
                                cx,
                            ))
                            .child(row("Format on save", "Prettier and native formatters", toggle("set-fmt", s.format_on_save, |s, v| s.format_on_save = v), cx))
                            .child(row("Auto save", "Save shortly after you stop typing", toggle("set-autosave", s.auto_save, |s, v| s.auto_save = v), cx))
                            .child(row(
                                "Sleep inactive tabs",
                                "Free memory of saved tabs you haven't viewed for a while; they reopen instantly",
                                toggle("set-sleep", s.sleep_inactive_tabs, |s, v| s.sleep_inactive_tabs = v),
                                cx,
                            ))
                            .when(s.sleep_inactive_tabs, |d| {
                                d.child(row(
                                    "Sleep after",
                                    "Minutes without viewing a tab",
                                    stepper("sleep-mins", s.sleep_after_minutes.round(), 1., 60., |s, v| s.sleep_after_minutes = v, cx),
                                    cx,
                                ))
                            })
                            .child(row("Trim trailing whitespace", "On save", toggle("set-trim", s.trim_trailing_whitespace, |s, v| s.trim_trailing_whitespace = v), cx))
                            .child(row("Insert final newline", "On save", toggle("set-final-nl", s.insert_final_newline, |s, v| s.insert_final_newline = v), cx)),
                    )
                    .child(
                        section("Live Server", cx).child(row(
                            "Open pages in",
                            "QStar's built-in browser (with device previews) or your default browser",
                            segmented(
                                "live-browser",
                                &[("built-in", "Built-in"), ("external", "Default browser")],
                                if s.live_server_browser == "external" { "external" } else { "built-in" },
                                |s, v| s.live_server_browser = v.to_string(),
                            ),
                            cx,
                        )),
                    )
                    .child(
                        section("Extensions", cx)
                            .child(row("Error Lens", "Show errors and warnings at the end of their line", toggle("set-x-lens", s.extensions.error_lens, |s, v| s.extensions.error_lens = v), cx))
                            .child(row("Git blame", "Who changed the current line, and when", toggle("set-x-blame", s.extensions.git_blame, |s, v| s.extensions.git_blame = v), cx))
                            .child(row("Git gutter", "Mark added, changed and deleted lines", toggle("set-x-gutter", s.extensions.git_gutter, |s, v| s.extensions.git_gutter = v), cx))
                            .child(row("TODO highlight", "Highlight TODO, FIXME, BUG, HACK and NOTE; list them in the TODOs panel", toggle("set-x-todo", s.extensions.todo_highlight, |s, v| s.extensions.todo_highlight = v), cx))
                            .child(row("Color highlight", "Paint #hex, rgb() and hsl() colors in their own color", toggle("set-x-color", s.extensions.color_highlight, |s, v| s.extensions.color_highlight = v), cx))
                            .child(row("Bracket pair colors", "Color brackets by nesting depth; flag unmatched ones", toggle("set-x-brackets", s.extensions.bracket_colors, |s, v| s.extensions.bracket_colors = v), cx))
                            .child(row("Auto rename tag", "Rename the matching HTML/XML/JSX tag as you type", toggle("set-x-rename", s.extensions.auto_rename_tag, |s, v| s.extensions.auto_rename_tag = v), cx))
                            .child(row("Auto close tag", "Insert the closing tag when you type >", toggle("set-x-close", s.extensions.auto_close_tag, |s, v| s.extensions.auto_close_tag = v), cx))
                            .child(row("Path IntelliSense", "Complete file paths inside strings", toggle("set-x-paths", s.extensions.path_intellisense, |s, v| s.extensions.path_intellisense = v), cx))
                            .child(row("EditorConfig", "Follow .editorconfig indentation and whitespace rules", toggle("set-x-ec", s.extensions.editorconfig, |s, v| s.extensions.editorconfig = v), cx))
                            .child(row("Snippets", "Offer snippets as completions: QStar's and your own (Snippets: Configure User Snippets)", toggle("set-x-snip", s.extensions.snippets, |s, v| s.extensions.snippets = v), cx))
                            .child(row("Emmet", "Expand abbreviations like ul>li*3 or m10 in HTML, JSX and CSS", toggle("set-x-emmet", s.extensions.emmet, |s, v| s.extensions.emmet = v), cx))
                            .child(row("Inlay hints", "Types the language server infers, at the end of the line", toggle("set-x-hints", s.extensions.inlay_hints, |s, v| s.extensions.inlay_hints = v), cx))
                            .child(row("Highlight symbol uses", "Mark the other uses of the name under the cursor", toggle("set-x-symhl", s.extensions.symbol_highlight, |s, v| s.extensions.symbol_highlight = v), cx)),
                    )
                    .child(
                        section("Code Runner", cx)
                            .child(row("Save before running", crate::util::keys(crate::i18n::tr("Saves the file when you press ⌘R")), toggle("set-run-save", s.runner_save_before_run, |s, v| s.runner_save_before_run = v), cx))
                            .child(row("Clear terminal before running", "Start each run with a clean screen", toggle("set-run-clear", s.runner_clear_before_run, |s, v| s.runner_clear_before_run = v), cx)),
                    )
                    .child(
                        section("Sync", cx)
                            .child(row(
                                "Sync settings across your computers",
                                "Settings and custom themes, through iCloud Drive or a synced folder you choose (Dropbox, Nextcloud, OneDrive, Google Drive, Syncthing). API keys stay on each computer.",
                                Switch::new("set-sync").checked(s.sync).on_click(|value: &bool, _, cx| {
                                    let on = *value;
                                    Settings::update(cx, |s| s.sync = on);
                                    if on {
                                        crate::sync::enable(cx);
                                    }
                                }),
                                cx,
                            ))
                            .child(row(
                                "Sync folder",
                                if cfg!(target_os = "linux") { "Any folder your computers keep in sync; QStar keeps its settings in a QStar folder inside it" } else { "iCloud Drive, unless you choose another synced folder" },
                                h_flex()
                                    .gap_2()
                                    .when(crate::sync::chosen_folder().is_some() && cfg!(any(target_os = "macos", windows)), |d| {
                                        d.child(Button::new("set-sync-icloud").small().ghost().label(crate::i18n::tr("Use iCloud Drive")).on_click(|_, _, cx| crate::sync::use_folder(None, cx)))
                                    })
                                    .child(
                                        Button::new("set-sync-folder")
                                            .small()
                                            .label(crate::sync::chosen_folder().and_then(|d| d.file_name().map(|n| format!("{}…", n.to_string_lossy()))).unwrap_or_else(|| crate::i18n::tr("Choose…").into()))
                                            .on_click(|_, _, cx| crate::sync::choose_folder(cx)),
                                    ),
                                cx,
                            ))
                            .when(s.sync, |d| {
                                d.child(div().pt_1().text_xs().text_color(cx.theme().muted_foreground).child(crate::sync::status()))
                            }),
                    )
                    .child(
                        section("Updates", cx)
                            .child(row_translated(
                                "Check for updates automatically",
                                crate::util::intern(&crate::i18n::tr("You have QStar {}. Looks shortly after launch and every 6 hours.").replacen("{}", env!("CARGO_PKG_VERSION"), 1)),
                                toggle("set-updates", s.check_for_updates, |s, v| s.check_for_updates = v),
                                cx,
                            ))
                            .when(s.check_for_updates, |d| {
                                d.child(row(
                                    "Install updates automatically",
                                    "Downloads and installs new versions in the background (checksum verified). They take effect when QStar restarts.",
                                    toggle("set-auto-update", s.auto_update, |s, v| s.auto_update = v),
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        section("Assistant", cx)
                            .child(row(
                                "Enable AI assistant",
                                crate::util::keys(crate::i18n::tr("Optional. Claude, ChatGPT or Gemini with your own key  ⌘I")),
                                toggle("set-ai", s.ai.enabled, |s, v| s.ai.enabled = v),
                                cx,
                            ))
                            .when(s.ai.enabled, |d| {
                                d.child(row(
                                    "Inline suggestions",
                                    "Grey code at the cursor as you type; Tab accepts, Esc dismisses. Sends the code around the cursor when you pause.",
                                    toggle("set-ai-inline", s.ai.inline_suggestions, |s, v| s.ai.inline_suggestions = v),
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("open-json")
                                    .small()
                                    .ghost()
                                    .icon(Lucide::Braces)
                                    .label(crate::i18n::tr("Edit settings.json"))
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(crate::workspace::OpenSettingsJson), cx)
                                    }),
                            )
                            .child(
                                Button::new("open-themes")
                                    .small()
                                    .ghost()
                                    .icon(Lucide::FolderOpen)
                                    .label(crate::i18n::tr("Open themes folder"))
                                    .tooltip(crate::i18n::tr("Drop theme .json files here; they appear in the gallery"))
                                    .on_click(|_, _, cx| {
                                        let dir = themes::themes_dir();
                                        let _ = std::fs::create_dir_all(&dir);
                                        let _ = open::that(&dir);
                                        let s = Settings::get(cx).clone();
                                        crate::apply_theme(&s, cx);
                                    }),
                            ),
                    ),
            )
    }
}
