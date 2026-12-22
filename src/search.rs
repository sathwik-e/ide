//! Find in files, and Replace All. Walks the folder in the background
//! (respecting .gitignore) and lists matching lines with the matches marked;
//! click a line to jump to it. Match Case, Whole Word and Regex toggles,
//! files to include / exclude, and a replace field whose result each line
//! previews. Replace All itself is the workspace's (it edits open tabs).

use std::path::PathBuf;

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{assets::IconName, base::Disableable as _, prelude::FluentBuilder as _, *};

use crate::{
    find::{self, LineHit, Options},
    i18n::tr,
};

pub enum SearchEvent {
    EditResults,
    Open(PathBuf, u32),
    ReplaceAll(ReplaceRequest),
}

/// Everything Replace All needs to find the same matches again.
#[derive(Clone, Debug)]
pub struct ReplaceRequest {
    pub pattern: String,
    pub options: Options,
    pub replacement: String,
    pub include: String,
    pub exclude: String,
}

impl EventEmitter<SearchEvent> for SearchPanel {}

#[derive(Clone)]
struct FileHits {
    path: PathBuf,
    rel: String,
    lines: Vec<LineHit>,
}

pub struct SearchPanel {
    root: Option<PathBuf>,
    /// Folders added to the workspace beside the root.
    extra: Vec<PathBuf>,
    query: Entity<InputState>,
    replace: Entity<InputState>,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
    options: Options,
    show_replace: bool,
    show_filters: bool,
    results: Vec<FileHits>,
    total: usize,
    searching: bool,
    /// A bad regex or glob, said under the field.
    error: Option<String>,
    _task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

const MAX_HITS: usize = 2000;

impl SearchPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Search in files")));
        let replace = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Replace")));
        let include = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Files to include (e.g. *.rs, src)")));
        let exclude = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Files to exclude")));
        let rerun = |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, _: &mut Window, cx: &mut Context<Self>| match event {
            InputEvent::Change | InputEvent::PressEnter { .. } => this.run(cx),
            _ => {}
        };
        let subs = vec![
            cx.subscribe_in(&query, window, rerun),
            cx.subscribe_in(&include, window, rerun),
            cx.subscribe_in(&exclude, window, rerun),
            // The replacement only changes the preview.
            cx.subscribe_in(&replace, window, |this, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { secondary: true, .. } => this.replace_all(window, cx),
                _ => {}
            }),
        ];
        Self {
            root: None,
            extra: Vec::new(),
            query,
            replace,
            include,
            exclude,
            options: Options::default(),
            show_replace: false,
            show_filters: false,
            results: Vec::new(),
            total: 0,
            searching: false,
            error: None,
            _task: None,
            _subscriptions: subs,
        }
    }

    pub fn set_extra(&mut self, extra: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.extra = extra;
        self.run(cx);
    }

    pub fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        self.results.clear();
        self.total = 0;
        cx.notify();
    }

    pub fn result_lines(&self) -> Vec<(PathBuf, usize)> {
        if self.searching || self.error.is_some() { return Vec::new(); }
        self.results.iter().flat_map(|f| f.lines.iter().map(|h| (f.path.clone(), h.line.saturating_sub(1) as usize))).collect()
    }

    /// Paths of the files with results, as shown.
    pub fn result_files(&self) -> Vec<String> {
        self.results.iter().map(|r| r.rel.clone()).collect()
    }

    /// How many matches are listed (at most the list's cap).
    pub fn total(&self) -> usize {
        self.total
    }

    pub fn is_searching(&self) -> bool {
        self.searching
    }

    pub fn input(&self) -> Entity<InputState> {
        self.query.clone()
    }

    pub fn replace_input(&self) -> Entity<InputState> {
        self.replace.clone()
    }

    pub fn set_options(&mut self, options: Options, cx: &mut Context<Self>) {
        self.options = options;
        self.run(cx);
    }

    pub fn set_filters(&mut self, include: &str, exclude: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.include.update(cx, |s, cx| s.set_value(include.to_string(), window, cx));
        self.exclude.update(cx, |s, cx| s.set_value(exclude.to_string(), window, cx));
        self.show_filters = !include.is_empty() || !exclude.is_empty();
        self.run(cx);
    }

    /// Show the replace field and put the cursor in it (Replace in Files).
    pub fn focus_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_replace = true;
        let target = if self.query.read(cx).value().is_empty() { &self.query } else { &self.replace };
        target.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// What Replace All would do now; None with nothing to search for.
    pub fn request(&self, cx: &App) -> Option<ReplaceRequest> {
        let pattern = self.query.read(cx).value().to_string();
        if pattern.is_empty() {
            return None;
        }
        Some(ReplaceRequest {
            pattern,
            options: self.options.clone(),
            replacement: self.replace.read(cx).value().to_string(),
            include: self.include.read(cx).value().to_string(),
            exclude: self.exclude.read(cx).value().to_string(),
        })
    }

    fn replace_all(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.request(cx) {
            cx.emit(SearchEvent::ReplaceAll(request));
        }
    }

    fn toggle(&mut self, which: fn(&mut Options) -> &mut bool, cx: &mut Context<Self>) {
        let flag = which(&mut self.options);
        *flag = !*flag;
        self.run(cx);
    }

    pub fn run(&mut self, cx: &mut Context<Self>) {
        let needle = self.query.read(cx).value().to_string();
        let Some(root) = self.root.clone() else { return };
        let extra = self.extra.clone();
        let filters = find::Globs::parse(&self.include.read(cx).value()).and_then(|i| Ok((i, find::Globs::parse(&self.exclude.read(cx).value())?)));
        let matcher = find::matcher(&needle, &self.options);
        let (re, (include, exclude)) = match (matcher, filters) {
            (Ok(re), Ok(f)) => {
                self.error = None;
                (re, f)
            }
            (Err(err), _) | (_, Err(err)) => {
                self.error = (!err.is_empty()).then_some(err);
                self.results.clear();
                self.total = 0;
                self._task = None;
                self.searching = false;
                cx.notify();
                return;
            }
        };
        self.searching = true;
        cx.notify();
        let work = cx.background_spawn(async move {
            // Small debounce so typing doesn't start a walk per keystroke.
            smol::Timer::after(std::time::Duration::from_millis(120)).await;
            let mut out = Vec::new();
            let mut total = 0;
            for (path, rel) in find::files(&root, &extra, &include, &exclude) {
                if total >= MAX_HITS {
                    break;
                }
                let Some((text, _)) = find::read_text(&path) else { continue };
                let (lines, n) = find::line_hits(&text, &re, MAX_HITS - total);
                total += n;
                if !lines.is_empty() {
                    out.push(FileHits { path, rel, lines });
                }
            }
            (out, total)
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (results, total) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.results = results;
                this.total = total;
                this.searching = false;
                cx.notify();
            });
        }));
    }
}

/// A small on/off button inside the search field.
fn toggle_button(id: &'static str, glyph: &'static str, label: &'static str, on: bool, underline: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(tr(label))
        .aria_toggled(if on { gpui::accesskit::Toggled::True } else { gpui::accesskit::Toggled::False })
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tr(label)).build(window, cx))
        .px_1()
        .h(px(18.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .text_xs()
        .font_family(theme.mono_font_family.clone())
        .cursor_pointer()
        .when(on, |d| d.bg(theme.primary.opacity(0.22)).text_color(theme.foreground))
        .when(!on, |d| d.text_color(theme.muted_foreground).hover(|d| d.bg(theme.list_hover)))
        .when(underline, |d| d.underline())
        .child(glyph)
}

impl Render for SearchPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let summary = if self.searching {
            tr("Searching…").to_string()
        } else if self.total > 0 {
            let count = format!("{}{}", self.total, if self.total >= MAX_HITS { "+" } else { "" });
            match (self.total, self.results.len()) {
                (1, _) => tr("1 result in 1 file").to_string(),
                (_, 1) => tr("{} results in 1 file").replacen("{}", &count, 1),
                (_, files) => tr("{} results in {} files").replacen("{}", &count, 1).replacen("{}", &files.to_string(), 1),
            }
        } else if !self.query.read(cx).value().is_empty() && self.error.is_none() {
            tr("No results").to_string()
        } else {
            String::new()
        };
        let replacement = self.replace.read(cx).value().to_string();
        let preview_replace = self.show_replace && !replacement.is_empty();
        // Each match's replacement, as it would be written (groups filled in
        // in regex mode).
        let compiled = (preview_replace && self.options.regex).then(|| find::matcher(&self.query.read(cx).value(), &self.options).ok()).flatten();
        let toggles = h_flex()
            .gap_0p5()
            .child(toggle_button("search-case", "Aa", "Match Case", self.options.match_case, false, cx).on_click(cx.listener(|this, _, _, cx| this.toggle(|o| &mut o.match_case, cx))))
            .child(toggle_button("search-word", "ab", "Match Whole Word", self.options.whole_word, true, cx).on_click(cx.listener(|this, _, _, cx| this.toggle(|o| &mut o.whole_word, cx))))
            .child(toggle_button("search-regex", ".*", "Use Regular Expression", self.options.regex, false, cx).on_click(cx.listener(|this, _, _, cx| this.toggle(|o| &mut o.regex, cx))));
        let can_replace = self.total > 0 && !self.searching;
        v_flex()
            .size_full()
            .child(
                v_flex()
                    .p_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .id("search-toggle-replace")
                                    .role(Role::Button)
                                    .aria_label(tr("Toggle Replace"))
                                    .aria_expanded(self.show_replace)
                                    .flex_none()
                                    .w(px(16.))
                                    .h(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .text_color(theme.muted_foreground)
                                    .hover(|d| d.bg(theme.list_hover))
                                    .child(gpui_kit::component::Icon::new(if self.show_replace { IconName::ChevronDown } else { IconName::ChevronRight }).size_3())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_replace = !this.show_replace;
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1().min_w_0().child(Input::new(&self.query).small().cleanable(true).suffix(toggles))),
                    )
                    .when(self.show_replace, |d| {
                        d.child(
                            h_flex()
                                .gap_1()
                                .pl(px(20.))
                                .child(div().flex_1().min_w_0().child(Input::new(&self.replace).small()))
                                .child(
                                    Button::new("search-replace-all")
                                        .icon(IconName::Replace)
                                        .ghost()
                                        .small()
                                        .disabled(!can_replace)
                                        .tooltip(crate::util::keys(tr("Replace All  ⌘⏎")))
                                        .on_click(cx.listener(|this, _, window, cx| this.replace_all(window, cx))),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .pl(px(20.))
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if self.error.is_some() { theme.danger } else { theme.muted_foreground })
                                    .child(self.error.clone().unwrap_or(summary)),
                            )
                            .child(
                                div()
                                    .id("search-toggle-filters")
                                    .role(Role::Button)
                                    .aria_label(tr("Toggle Search Details"))
                                    .aria_expanded(self.show_filters)
                                    .px_1()
                                    .rounded(px(4.))
                                    .text_xs()
                                    .cursor_pointer()
                                    .text_color(if self.show_filters { theme.foreground } else { theme.muted_foreground })
                                    .hover(|d| d.bg(theme.list_hover))
                                    .child("···")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_filters = !this.show_filters;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.total > 0 && !self.searching && self.error.is_none(), |d| {
                        d.child(Button::new("edit-results").small().ghost().label("Edit in one tab")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SearchEvent::EditResults))))
                    })
                    .when(self.show_filters, |d| {
                        d.child(div().pl(px(20.)).child(Input::new(&self.include).small().cleanable(true)))
                            .child(div().pl(px(20.)).child(Input::new(&self.exclude).small().cleanable(true)))
                    }),
            )
            .child(
                div()
                    .id("search-results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_4()
                    .children(self.results.iter().enumerate().map(|(fix, file)| {
                        let name = file.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let dir = std::path::Path::new(&file.rel).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                        let count: usize = file.lines.iter().map(|l| l.ranges.len().max(1)).sum();
                        v_flex()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3()
                                    .h(px(24.))
                                    .text_sm()
                                    .child(crate::ui::file_badge(&file.path, 14., cx))
                                    .child(div().flex_shrink_0().child(name))
                                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(dir))
                                    .child(div().flex_none().px_1p5().rounded(px(8.)).bg(theme.muted).text_xs().text_color(theme.muted_foreground).child(count.to_string())),
                            )
                            .children(file.lines.iter().enumerate().map(|(lix, hit)| {
                                let path = file.path.clone();
                                let line = hit.line;
                                // The line with its matches marked; with a
                                // replacement, the match struck out and the
                                // new text after it.
                                let mut shown = String::new();
                                let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
                                let mut at = 0;
                                for r in &hit.ranges {
                                    shown.push_str(&hit.preview[at..r.start]);
                                    let start = shown.len();
                                    shown.push_str(&hit.preview[r.clone()]);
                                    if preview_replace {
                                        marks.push((start..shown.len(), HighlightStyle {
                                            background_color: Some(theme.danger.opacity(0.22)),
                                            strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: Some(theme.muted_foreground) }),
                                            ..Default::default()
                                        }));
                                        let new = match &compiled {
                                            Some(re) => re
                                                .captures_at(&hit.preview, r.start)
                                                .filter(|c| c.get(0).is_some_and(|m| m.start() == r.start))
                                                .map(|c| {
                                                    let mut out = String::new();
                                                    c.expand(&replacement, &mut out);
                                                    out
                                                })
                                                .unwrap_or_else(|| replacement.clone()),
                                            None => replacement.clone(),
                                        };
                                        let s = shown.len();
                                        shown.push_str(&new);
                                        marks.push((s..shown.len(), HighlightStyle { background_color: Some(theme.success.opacity(0.25)), ..Default::default() }));
                                    } else {
                                        marks.push((start..shown.len(), HighlightStyle {
                                            background_color: Some(theme.warning.opacity(0.28)),
                                            font_weight: Some(FontWeight::SEMIBOLD),
                                            ..Default::default()
                                        }));
                                    }
                                    at = r.end;
                                }
                                shown.push_str(&hit.preview[at..]);
                                div()
                                    .id(("hit", fix * 100_000 + lix))
                                    .flex()
                                    .gap_2()
                                    .pl(px(32.))
                                    .pr_2()
                                    .h(px(22.))
                                    .items_center()
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme.list_hover))
                                    .child(div().w(px(28.)).flex_shrink_0().text_color(theme.muted_foreground).child(line.to_string()))
                                    .child(div().flex_1().min_w_0().truncate().child(StyledText::new(shown).with_highlights(marks)))
                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SearchEvent::Open(path.clone(), line))))
                            }))
                    })),
            )
    }
}
