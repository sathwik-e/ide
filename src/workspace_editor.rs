//! Editor commands VS Code has built in: folding, whitespace, selections
//! (all occurrences, carets at line ends, expand / shrink), join lines,
//! transpose, block comments, go to bracket, indentation, and Go Back /
//! Go Forward through the places you've been.

use std::{ops::Range, path::PathBuf};

use gpui_kit::{assets::IconName, component::input::EditorState, *};

use super::{BufferKind, Workspace, prompt_glue::Answer};
use crate::{edit_ops, i18n::tr, palette::Prompt, settings::Settings};

actions!(
    editor_extra,
    [
        FoldAll,
        UnfoldAll,
        Fold,
        Unfold,
        ToggleFold,
        FoldLevel1,
        FoldLevel2,
        FoldLevel3,
        FoldLevel4,
        FoldLevel5,
        ToggleRenderWhitespace,
        SelectAllOccurrences,
        AddCursorsToLineEnds,
        ExpandSelection,
        ShrinkSelection,
        JoinLines,
        Transpose,
        ToggleBlockComment,
        GoToBracket,
        ConvertIndentationToSpaces,
        ConvertIndentationToTabs,
        ChangeIndentation,
        TrimTrailingWhitespace,
        NavigateBack,
        NavigateForward,
    ]
);

pub fn key_bindings() -> Vec<KeyBinding> {
    let ed = Some(super::EDITOR_CTX);
    let s = crate::util::shortcut;
    #[allow(unused_mut)]
    let mut keys = vec![
        KeyBinding::new(&s("cmd-k cmd-0"), FoldAll, ed),
        KeyBinding::new(&s("cmd-k cmd-j"), UnfoldAll, ed),
        KeyBinding::new(&s("cmd-alt-["), Fold, ed),
        KeyBinding::new(&s("cmd-alt-]"), Unfold, ed),
        KeyBinding::new(&s("cmd-k cmd-l"), ToggleFold, ed),
        KeyBinding::new(&s("cmd-k cmd-1"), FoldLevel1, ed),
        KeyBinding::new(&s("cmd-k cmd-2"), FoldLevel2, ed),
        KeyBinding::new(&s("cmd-k cmd-3"), FoldLevel3, ed),
        KeyBinding::new(&s("cmd-k cmd-4"), FoldLevel4, ed),
        KeyBinding::new(&s("cmd-k cmd-5"), FoldLevel5, ed),
        KeyBinding::new(&s("cmd-shift-l"), SelectAllOccurrences, ed),
        KeyBinding::new("shift-alt-i", AddCursorsToLineEnds, ed),
        KeyBinding::new(if cfg!(target_os = "macos") { "ctrl-shift-cmd-right" } else { "shift-alt-right" }, ExpandSelection, ed),
        KeyBinding::new(if cfg!(target_os = "macos") { "ctrl-shift-cmd-left" } else { "shift-alt-left" }, ShrinkSelection, ed),
        KeyBinding::new("shift-alt-a", ToggleBlockComment, ed),
        KeyBinding::new(&s("cmd-shift-\\"), GoToBracket, ed),
        KeyBinding::new(if cfg!(target_os = "macos") { "ctrl--" } else { "alt-left" }, NavigateBack, None),
        KeyBinding::new(if cfg!(target_os = "macos") { "ctrl-shift--" } else { "alt-right" }, NavigateForward, None),
    ];
    // Emacs-style keys, as on a Mac text field; Windows and Linux have none
    // (Ctrl+Alt+T opens a terminal on most Linux desktops).
    #[cfg(target_os = "macos")]
    keys.extend([KeyBinding::new("ctrl-j", JoinLines, ed), KeyBinding::new("ctrl-t", Transpose, ed)]);
    keys
}

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    let mac = cfg!(target_os = "macos");
    vec![
        ("Fold All", Some("cmd-k cmd-0"), Box::new(FoldAll)),
        ("Unfold All", Some("cmd-k cmd-j"), Box::new(UnfoldAll)),
        ("Fold", Some("cmd-alt-["), Box::new(Fold)),
        ("Unfold", Some("cmd-alt-]"), Box::new(Unfold)),
        ("Toggle Fold", Some("cmd-k cmd-l"), Box::new(ToggleFold)),
        ("Fold Level 1", Some("cmd-k cmd-1"), Box::new(FoldLevel1)),
        ("Fold Level 2", Some("cmd-k cmd-2"), Box::new(FoldLevel2)),
        ("Fold Level 3", Some("cmd-k cmd-3"), Box::new(FoldLevel3)),
        ("Fold Level 4", Some("cmd-k cmd-4"), Box::new(FoldLevel4)),
        ("Fold Level 5", Some("cmd-k cmd-5"), Box::new(FoldLevel5)),
        ("View: Toggle Render Whitespace", None, Box::new(ToggleRenderWhitespace)),
        ("Select All Occurrences", Some("cmd-shift-l"), Box::new(SelectAllOccurrences)),
        ("Add Cursors to Line Ends", Some("shift-alt-i"), Box::new(AddCursorsToLineEnds)),
        ("Expand Selection", Some(if mac { "ctrl-shift-cmd-right" } else { "shift-alt-right" }), Box::new(ExpandSelection)),
        ("Shrink Selection", Some(if mac { "ctrl-shift-cmd-left" } else { "shift-alt-left" }), Box::new(ShrinkSelection)),
        ("Join Lines", if mac { Some("ctrl-j") } else { None }, Box::new(JoinLines)),
        ("Transpose Characters", if mac { Some("ctrl-t") } else { None }, Box::new(Transpose)),
        ("Toggle Block Comment", Some("shift-alt-a"), Box::new(ToggleBlockComment)),
        ("Go to Bracket", Some("cmd-shift-\\"), Box::new(GoToBracket)),
        ("Convert Indentation to Spaces", None, Box::new(ConvertIndentationToSpaces)),
        ("Convert Indentation to Tabs", None, Box::new(ConvertIndentationToTabs)),
        ("Change Indentation…", None, Box::new(ChangeIndentation)),
        ("Trim Trailing Whitespace", None, Box::new(TrimTrailingWhitespace)),
        ("Go Back", Some(if mac { "ctrl--" } else { "alt-left" }), Box::new(NavigateBack)),
        ("Go Forward", Some(if mac { "ctrl-shift--" } else { "alt-right" }), Box::new(NavigateForward)),
    ]
}

/// A place to come back to: a file and a position in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub line: usize,
    pub offset: usize,
}

/// Go Back / Go Forward history, and what Expand Selection grew from.
#[derive(Default)]
pub struct EditorExtras {
    back: Vec<Place>,
    forward: Vec<Place>,
    seen: Option<Place>,
    expanded: Vec<(u64, Range<usize>)>,
}

/// A jump of at least this many lines in one file is worth coming back to.
const JUMP_LINES: usize = 10;

impl Workspace {
    pub(super) fn editor_extra_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &FoldAll, _, cx| this.with_editor(cx, |e, _, cx| e.fold_all(cx))))
            .on_action(cx.listener(|this, _: &UnfoldAll, _, cx| this.with_editor(cx, |e, _, cx| e.unfold_all(cx))))
            .on_action(cx.listener(|this, _: &Fold, _, cx| this.with_editor(cx, |e, _, cx| fold_here(e, Some(true), cx))))
            .on_action(cx.listener(|this, _: &Unfold, _, cx| this.with_editor(cx, |e, _, cx| fold_here(e, Some(false), cx))))
            .on_action(cx.listener(|this, _: &ToggleFold, _, cx| this.with_editor(cx, |e, _, cx| fold_here(e, None, cx))))
            .on_action(cx.listener(|this, _: &FoldLevel1, _, cx| this.with_editor(cx, |e, _, cx| e.fold_at_level(1, cx))))
            .on_action(cx.listener(|this, _: &FoldLevel2, _, cx| this.with_editor(cx, |e, _, cx| e.fold_at_level(2, cx))))
            .on_action(cx.listener(|this, _: &FoldLevel3, _, cx| this.with_editor(cx, |e, _, cx| e.fold_at_level(3, cx))))
            .on_action(cx.listener(|this, _: &FoldLevel4, _, cx| this.with_editor(cx, |e, _, cx| e.fold_at_level(4, cx))))
            .on_action(cx.listener(|this, _: &FoldLevel5, _, cx| this.with_editor(cx, |e, _, cx| e.fold_at_level(5, cx))))
            .on_action(cx.listener(|_, _: &ToggleRenderWhitespace, _, cx| Settings::update(cx, |s| s.render_whitespace = !s.render_whitespace)))
            .on_action(cx.listener(|this, _: &SelectAllOccurrences, window, cx| this.with_editor_in(window, cx, |e, _, cx| select_all_occurrences(e, cx))))
            .on_action(cx.listener(|this, _: &AddCursorsToLineEnds, window, cx| {
                this.with_editor_in(window, cx, |e, _, cx| {
                    let ends = edit_ops::line_ends(&e.value(), e.selected_range());
                    set_carets(e, &ends.iter().map(|o| *o..*o).collect::<Vec<_>>(), cx);
                })
            }))
            .on_action(cx.listener(|this, _: &ExpandSelection, window, cx| this.expand_selection(true, window, cx)))
            .on_action(cx.listener(|this, _: &ShrinkSelection, window, cx| this.expand_selection(false, window, cx)))
            .on_action(cx.listener(|this, _: &JoinLines, window, cx| {
                this.with_editor_in(window, cx, |e, window, cx| {
                    let edit = edit_ops::join_lines(&e.value(), e.selected_range());
                    apply(e, edit, window, cx);
                })
            }))
            .on_action(cx.listener(|this, _: &Transpose, window, cx| {
                this.with_editor_in(window, cx, |e, window, cx| {
                    let edit = edit_ops::transpose(&e.value(), e.cursor());
                    apply(e, edit, window, cx);
                })
            }))
            .on_action(cx.listener(|this, _: &ToggleBlockComment, window, cx| this.toggle_block_comment(window, cx)))
            .on_action(cx.listener(|this, _: &GoToBracket, window, cx| {
                this.with_editor_in(window, cx, |e, _, cx| {
                    if let Some(at) = edit_ops::matching_bracket(&e.value(), e.cursor()) {
                        e.set_selected_range(at..at, cx);
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &ConvertIndentationToSpaces, window, cx| this.convert_indentation(false, window, cx)))
            .on_action(cx.listener(|this, _: &ConvertIndentationToTabs, window, cx| this.convert_indentation(true, window, cx)))
            .on_action(cx.listener(|this, _: &ChangeIndentation, window, cx| this.pick_indentation(window, cx)))
            .on_action(cx.listener(|this, _: &TrimTrailingWhitespace, window, cx| {
                this.with_editor_in(window, cx, |e, window, cx| {
                    let edits = crate::editing::tidy_edits(&e.value(), true, false);
                    if !edits.is_empty() {
                        let caret = crate::editing::shift_offset(e.cursor(), &edits);
                        e.replace_text_in_ranges(&edits, window, cx);
                        e.set_selected_range(caret..caret, cx);
                    }
                })
            }))
            .on_action(cx.listener(|this, _: &NavigateBack, window, cx| this.navigate(true, window, cx)))
            .on_action(cx.listener(|this, _: &NavigateForward, window, cx| this.navigate(false, window, cx)))
    }

    /// Run `f` on the active code editor.
    fn with_editor(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut EditorState, &mut (), &mut Context<EditorState>)) {
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |e, cx| f(e, &mut (), cx));
        }
    }

    /// Run `f` on the active code editor, with the window (for edits).
    fn with_editor_in(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut EditorState, &mut Window, &mut Context<EditorState>)) {
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |e, cx| f(e, window, cx));
        }
    }

    fn expand_selection(&mut self, grow: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let id = self.buffers[ix].id;
        let Some(editor) = self.active_editor() else { return };
        let (text, sel) = editor.read_with(cx, |e, _| (e.value().to_string(), e.selected_range()));
        let stack = &mut self.editor_extra.expanded;
        stack.retain(|(b, _)| *b == id);
        let next = if grow {
            let bigger = edit_ops::expand_selection(&text, sel.clone());
            if bigger != sel {
                stack.push((id, sel));
            }
            bigger
        } else {
            match stack.pop() {
                Some((_, smaller)) if smaller.start >= sel.start && smaller.end <= sel.end => smaller,
                _ => {
                    stack.clear();
                    sel.start..sel.start
                }
            }
        };
        let _ = window;
        editor.update(cx, |e, cx| e.set_selected_range(next, cx));
    }

    fn toggle_block_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let language = self.buffers[ix].language.clone();
        if edit_ops::block_tokens(&language).is_none() {
            // No block comments in this language: comment the lines instead.
            window.dispatch_action(Box::new(super::ToggleComment), cx);
            return;
        }
        self.with_editor_in(window, cx, |e, window, cx| {
            let edit = edit_ops::toggle_block_comment(&e.value(), e.selected_range(), &language);
            apply(e, edit, window, cx);
        });
    }

    fn convert_indentation(&mut self, to_tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active.filter(|ix| matches!(self.buffers[*ix].kind, BufferKind::Text(_))) else { return };
        let mut tab = self.buffers[ix].tab;
        let Some(editor) = self.active_editor() else { return };
        editor.update(cx, |e, cx| {
            let old = e.value().to_string();
            let new = edit_ops::convert_indentation(&old, tab.tab_size, to_tabs);
            if new != old {
                let caret = e.cursor().min(new.len());
                e.replace_text_in_ranges(&[(0..old.len(), new)], window, cx);
                e.set_selected_range(caret..caret, cx);
            }
        });
        tab.hard_tabs = to_tabs;
        self.set_indentation(ix, tab, cx);
    }

    fn set_indentation(&mut self, ix: usize, tab: gpui_kit::component::input::TabSize, cx: &mut Context<Self>) {
        let Some(b) = self.buffers.get_mut(ix) else { return };
        b.tab = tab;
        if let Some(editor) = b.editor().cloned() {
            editor.update(cx, |e, cx| e.set_tab_size(tab, cx));
        }
        cx.notify();
    }

    /// Spaces or tabs, and how wide, for this file (the status bar item).
    fn pick_indentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active.filter(|ix| matches!(self.buffers[*ix].kind, BufferKind::Text(_))) else { return };
        let current = self.buffers[ix].tab;
        let mut items: Vec<(String, String)> = Vec::new();
        for size in [2usize, 4, 8] {
            items.push((tr("Indent Using Spaces: {}").replacen("{}", &size.to_string(), 1), format!("spaces {size}")));
        }
        for size in [2usize, 4, 8] {
            items.push((tr("Indent Using Tabs: width {}").replacen("{}", &size.to_string(), 1), format!("tabs {size}")));
        }
        items.push((tr("Convert Indentation to Spaces").to_string(), "convert spaces".into()));
        items.push((tr("Convert Indentation to Tabs").to_string(), "convert tabs".into()));
        let now = if current.hard_tabs { tr("Tabs, width {}") } else { tr("{} spaces") }.replacen("{}", &current.tab_size.to_string(), 1);
        let prompt = Prompt { placeholder: tr("Indentation for this file (now: {})").replacen("{}", &now, 1), icon: Some(IconName::Menu), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |this, answer, window, cx| {
                let Answer::Picked(v) = answer else { return };
                match v.split_once(' ') {
                    Some(("convert", "spaces")) => this.convert_indentation(false, window, cx),
                    Some(("convert", "tabs")) => this.convert_indentation(true, window, cx),
                    Some((kind, size)) => {
                        let Ok(size) = size.parse::<usize>() else { return };
                        let tab = gpui_kit::component::input::TabSize { tab_size: size, hard_tabs: kind == "tabs" };
                        this.set_indentation(ix, tab, cx);
                    }
                    None => {}
                }
            },
            window,
            cx,
        );
    }

    /// The active file and caret, as a place.
    fn here(&self, cx: &App) -> Option<Place> {
        let b = self.buffers.get(self.active?)?;
        let path = b.path.clone()?;
        let e = b.editor()?.read(cx);
        Some(Place { path, line: e.cursor_position().line as usize, offset: e.cursor() })
    }

    /// The active file and caret as the cursor observer last stored them, so
    /// drawing needn't read the editor (see workspace_cursor.rs).
    fn here_stored(&self) -> Option<Place> {
        let b = self.buffers.get(self.active?)?;
        b.editor()?;
        let path = b.path.clone()?;
        Some(Place { path, line: self.cursor_line(b.id) as usize, offset: self.cursor_offset(b.id) })
    }

    /// Called on every render, with the caret the observer stored: a switch
    /// to another file leaves the old place in the Go Back history.
    pub(super) fn nav_track_stored(&mut self) {
        if let Some(now) = self.here_stored() {
            self.nav_track_at(now);
        }
    }

    /// Called as the caret moves and before navigating: a switch to another
    /// file, or a jump of many lines, leaves the old place in the Go Back
    /// history.
    pub(super) fn nav_track(&mut self, cx: &App) {
        let Some(now) = self.here(cx) else { return };
        self.nav_track_at(now);
    }

    fn nav_track_at(&mut self, now: Place) {
        let extras = &mut self.editor_extra;
        match &extras.seen {
            Some(seen) if seen.path == now.path && seen.line.abs_diff(now.line) < JUMP_LINES => {}
            Some(seen) => {
                if extras.back.last() != Some(seen) {
                    extras.back.push(seen.clone());
                    if extras.back.len() > 100 {
                        extras.back.remove(0);
                    }
                }
                extras.forward.clear();
            }
            None => {}
        }
        extras.seen = Some(now);
    }

    fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.nav_track(cx);
        let here = self.here(cx);
        let extras = &mut self.editor_extra;
        let target = if back { extras.back.pop() } else { extras.forward.pop() };
        let Some(target) = target else { return };
        if let Some(here) = here {
            if back {
                extras.forward.push(here);
            } else {
                extras.back.push(here);
            }
        }
        extras.seen = Some(target.clone());
        self.open_path(target.path.clone(), window, cx);
        if let Some(editor) = self.active_editor().filter(|_| self.active_path().as_deref() == Some(target.path.as_path())) {
            editor.update(cx, |e, cx| {
                let at = target.offset.min(e.value().len());
                e.set_selected_range(at..at, cx);
                let pos = e.cursor_position();
                e.set_cursor_position(pos, window, cx);
            });
        }
        cx.notify();
    }
}

/// Fold (`Some(true)`), unfold (`Some(false)`) or toggle the innermost
/// foldable block around the caret.
fn fold_here(e: &mut EditorState, fold: Option<bool>, cx: &mut Context<EditorState>) {
    let line = e.cursor_position().line as usize;
    let candidates: Vec<(usize, usize)> = e.fold_candidates().iter().map(|f| (f.start_line, f.end_line)).collect();
    let mut around: Vec<(usize, usize)> = candidates.into_iter().filter(|(s, end)| *s <= line && line <= *end).collect();
    around.sort_by_key(|(s, end)| end - s);
    let folded = |e: &EditorState, s: usize| e.display_map().is_folded_at(s);
    let target = match fold {
        // Fold the innermost open block; unfold the innermost folded one.
        Some(true) => around.iter().find(|(s, _)| !folded(e, *s)),
        Some(false) => around.iter().find(|(s, _)| folded(e, *s)),
        None => around.first(),
    };
    if let Some(&(start, _)) = target {
        let to = fold.unwrap_or_else(|| !folded(e, start));
        e.set_folded(start, to, cx);
    }
}

fn set_carets(e: &mut EditorState, ranges: &[Range<usize>], cx: &mut Context<EditorState>) {
    let Some((first, rest)) = ranges.split_first() else { return };
    e.set_selected_range(first.clone(), cx);
    for r in rest {
        e.add_selection(r.clone(), cx);
    }
}

fn select_all_occurrences(e: &mut EditorState, cx: &mut Context<EditorState>) {
    let all = edit_ops::all_occurrences(&e.value(), e.selected_range());
    set_carets(e, &all, cx);
}

fn apply(e: &mut EditorState, edit: Option<edit_ops::Edit>, window: &mut Window, cx: &mut Context<EditorState>) {
    let Some(edit) = edit else { return };
    e.replace_text_in_ranges(&[(edit.range, edit.text)], window, cx);
    let len = e.value().len();
    e.set_selected_range(edit.select.start.min(len)..edit.select.end.min(len), cx);
}

impl Workspace {
    /// `--selftest-editor`: the shortcuts above, pressed for real. Writes
    /// `$TMPDIR/qstar-editor-report.txt`.
    pub(super) fn editor_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-editor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let mut src = String::from("fn main() {\n    let total = add(1, 2);\n    if total > 2 {\n        println!(\"{total}\");\n    }\n}\n\nfn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n");
        for i in 0..40 {
            src.push_str(&format!("// filler {i}\n"));
        }
        std::fs::write(dir.join("main.rs"), &src).unwrap();
        std::fs::write(dir.join("other.rs"), "fn other() {}\n").unwrap();
        let saved = (Settings::get(cx).render_whitespace, Settings::get(cx).rulers.clone());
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
            let key = |cx: &mut AsyncWindowContext, keys: &str| {
                for k in keys.split(' ') {
                    let Ok(k) = Keystroke::parse(crate::util::intern(&crate::util::shortcut_in(k))) else { continue };
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
            };
            let main = dir.join("main.rs");
            let m = main.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(m, window, cx));
            let opened = until(&this, cx, 10, |w, _| w.active_path().as_deref() == Some(main.as_path())).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(e) = w.active_editor() {
                    e.update(cx, |e, cx| e.focus(window, cx));
                }
            });
            wait(400).await;
            report.push((opened, "main.rs opens".into()));
            let ed = |w: &Workspace| w.active_editor();
            let set = |cx: &mut AsyncWindowContext, range: Range<usize>| {
                let _ = this.update(cx, |w, cx| {
                    if let Some(e) = ed(w) {
                        e.update(cx, |e, cx| e.set_selected_range(range, cx));
                    }
                });
            };
            let state = |cx: &mut AsyncWindowContext| {
                this.update(cx, |w, cx| ed(w).map(|e| {
                    let e = e.read(cx);
                    (e.value().to_string(), e.selection_ranges())
                }))
                .ok()
                .flatten()
                .unwrap_or_default()
            };
            let folded_count = |cx: &mut AsyncWindowContext| {
                this.update(cx, |w, cx| {
                    ed(w).map_or(0, |e| {
                        let e = e.read(cx);
                        e.fold_candidates().iter().filter(|f| e.display_map().is_folded_at(f.start_line)).count()
                    })
                })
                .unwrap_or(0)
            };
            // Folding.
            let candidates = this.update(cx, |w, cx| ed(w).map_or(0, |e| e.read(cx).fold_candidates().len())).unwrap_or(0);
            key(cx, "cmd-k cmd-0");
            wait(200).await;
            let all = folded_count(cx);
            report.push((candidates >= 3 && all >= 2, format!("⌘K ⌘0 folds every block ({all} of {candidates})")));
            key(cx, "cmd-k cmd-j");
            wait(200).await;
            report.push((folded_count(cx) == 0, "⌘K ⌘J unfolds them all".into()));
            let inside = src.find("println").unwrap();
            set(cx, inside..inside);
            key(cx, "cmd-alt-[");
            wait(200).await;
            let one = folded_count(cx);
            key(cx, "cmd-alt-]");
            wait(200).await;
            report.push((one == 1 && folded_count(cx) == 0, format!("⌥⌘[ folds the block around the caret, ⌥⌘] opens it ({one})")));

            // Select All Occurrences.
            let at = src.find("total").unwrap() + 1;
            set(cx, at..at);
            key(cx, "cmd-shift-l");
            wait(200).await;
            let (_, sels) = state(cx);
            report.push((sels.len() == 3, format!("⇧⌘L selects all 3 \u{201c}total\u{201d}s ({} selections)", sels.len())));

            // Add Cursors to Line Ends.
            set(cx, 0..src.find("    if").unwrap());
            key(cx, "shift-alt-i");
            wait(200).await;
            let (_, sels) = state(cx);
            report.push((sels.len() == 2 && sels.iter().all(|r| r.is_empty()), format!("⇧⌥I puts a caret at the end of each selected line ({sels:?})")));

            // Expand / shrink selection.
            let at = src.find("1, 2").unwrap();
            set(cx, at..at);
            let (grow_key, shrink_key) = if cfg!(target_os = "macos") { ("ctrl-shift-cmd-right", "ctrl-shift-cmd-left") } else { ("shift-alt-right", "shift-alt-left") };
            key(cx, grow_key);
            key(cx, grow_key);
            wait(150).await;
            let (text, sels) = state(cx);
            let grown = sels.first().map(|r| text[r.clone()].to_string()).unwrap_or_default();
            key(cx, shrink_key);
            wait(150).await;
            let (text, sels) = state(cx);
            let shrunk = sels.first().map(|r| text[r.clone()].to_string()).unwrap_or_default();
            report.push((grown == "1, 2" && shrunk == "1", format!("expand selection grows to {grown:?}, shrink goes back to {shrunk:?}")));

            // Go to Bracket.
            let open = src.find("{\n    let").unwrap();
            set(cx, open..open);
            key(cx, "cmd-shift-\\");
            wait(150).await;
            let (_, sels) = state(cx);
            let close = src.find("}\n\nfn add").unwrap();
            report.push((sels.first() == Some(&(close..close)), format!("⇧⌘\\ jumps to the matching brace ({sels:?}, want {close})")));

            // Block comment, join, transpose: each one undoable edit.
            let one = src.find("add(1, 2)").unwrap();
            set(cx, one..one + "add(1, 2)".len());
            key(cx, "shift-alt-a");
            wait(150).await;
            let (text, _) = state(cx);
            report.push((text.contains("let total = /* add(1, 2) */;"), "⇧⌥A wraps the selection in a block comment".into()));
            key(cx, "cmd-z");
            wait(150).await;
            let (text, _) = state(cx);
            report.push((text == src, "⌘Z undoes it in one step".into()));
            set(cx, 0..0);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(JoinLines), cx));
            if cfg!(target_os = "macos") {
                key(cx, "cmd-z");
                key(cx, "ctrl-j");
            }
            wait(150).await;
            let (text, _) = state(cx);
            report.push((text.starts_with("fn main() { let total = add(1, 2);\n"), format!("⌃J joins the next line onto this one ({:?})", text.lines().next())));
            key(cx, "cmd-z");
            set(cx, 2..2);
            if cfg!(target_os = "macos") {
                key(cx, "ctrl-t");
            } else {
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(Transpose), cx));
            }
            wait(150).await;
            let (text, _) = state(cx);
            report.push((text.starts_with("f nmain"), format!("⌃T swaps the letters around the caret ({:?})", text.lines().next())));
            key(cx, "cmd-z");
            wait(150).await;

            // Render whitespace and rulers come from settings.
            let _ = this.update(cx, |_, cx| Settings::update(cx, |s| s.rulers = vec![80, 100]));
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ToggleRenderWhitespace), cx));
            let ok = until(&this, cx, 3, |w, cx| Settings::get(cx).render_whitespace && ed(w).is_some_and(|e| e.read(cx).rulers() == [80, 100])).await;
            report.push((ok, "View: Toggle Render Whitespace turns it on; rulers reach the editor".into()));

            // Go Back / Go Forward.
            let _ = this.update(cx, |w, cx| w.nav_track(cx));
            let far = src.find("// filler 30").unwrap();
            set(cx, far..far);
            let _ = this.update(cx, |w, cx| w.nav_track(cx));
            let o = dir.join("other.rs");
            let _ = this.update_in(cx, |w, window, cx| w.open_path(o, window, cx));
            until(&this, cx, 10, |w, _| w.active_path().is_some_and(|p| p.ends_with("other.rs"))).await;
            let _ = this.update(cx, |w, cx| w.nav_track(cx));
            let (back_key, fwd_key) = if cfg!(target_os = "macos") { ("ctrl--", "ctrl-shift--") } else { ("alt-left", "alt-right") };
            key(cx, back_key);
            let back1 = until(&this, cx, 3, |w, cx| w.active_path().as_deref() == Some(main.as_path()) && ed(w).is_some_and(|e| e.read(cx).cursor() == far)).await;
            key(cx, back_key);
            let back2 = until(&this, cx, 3, |w, cx| ed(w).is_some_and(|e| e.read(cx).cursor_position().line < 10)).await;
            key(cx, fwd_key);
            let fwd = until(&this, cx, 3, |w, cx| ed(w).is_some_and(|e| e.read(cx).cursor() == far)).await;
            report.push((back1 && back2 && fwd, format!("⌃- goes back to the far line, then to the top; ⌃⇧- goes forward ({back1}, {back2}, {fwd})")));

            // Indentation.
            let _ = this.update_in(cx, |w, window, cx| w.convert_indentation(true, window, cx));
            wait(150).await;
            let (text, _) = state(cx);
            let tabs = this.update(cx, |w, _| w.active.map(|ix| w.buffers[ix].tab.hard_tabs)).ok().flatten();
            report.push((text.contains("\n\tlet total") && text.contains("\n\t\tprintln!") && tabs == Some(true), "Convert Indentation to Tabs rewrites the indents and switches the file to tabs".into()));

            // A file too large to parse at each key: comments and strings in
            // it are still known, and Return doesn't wait for a parse.
            let filler = "pub fn filler(a: u32) -> u32 { a + 1 }\n".repeat(10_000);
            let large = format!("{filler}// if this {{\nlet s = \"text \";\n    if that {{\n{filler}");
            let path = dir.join("large.rs");
            std::fs::write(&path, &large).unwrap();
            let p = path.clone();
            let _ = this.update_in(cx, |w, window, cx| w.open_path(p, window, cx));
            until(&this, cx, 10, |w, _| w.active_path().as_deref() == Some(path.as_path())).await;
            wait(1500).await;
            for (after, typed, want) in [
                ("// if this {", "enter", "\n"),
                ("    if that {", "enter", "\n        "),
                ("// if this", "(", "("),
                ("\"text ", "(", "("),
                ("\"text \";", "(", "()"),
            ] {
                let at = large.find(after).unwrap() + after.len();
                set(cx, at..at);
                wait(100).await;
                let editor = this.update(cx, |w, _| ed(w)).ok().flatten();
                let took = cx
                    .update(|window, cx| {
                        let started = Instant::now();
                        if typed == "enter" {
                            window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                        } else if let Some(e) = &editor {
                            e.update(cx, |e, cx| gpui_kit::EntityInputHandler::replace_text_in_range(e, None, typed, window, cx));
                        }
                        started.elapsed()
                    })
                    .unwrap_or_default();
                let (text, _) = state(cx);
                let got = text.get(at..at + text.len().saturating_sub(large.len())).unwrap_or_default().to_string();
                report.push((got == want, format!("large file: {typed:?} after {after:?} gives {got:?}, in {:.1} ms", took.as_secs_f64() * 1e3)));
                key(cx, "cmd-z");
                wait(300).await;
            }

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                out.push_str(&format!("{} {line}\n", if *ok { "PASS" } else { "FAIL" }));
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-editor-report.txt"), out);
            let _ = cx.update(|_, cx| {
                Settings::update(cx, |s| {
                    s.render_whitespace = saved.0;
                    s.rulers = saved.1.clone();
                })
            });
            // Leave nothing unsaved behind, so Quit doesn't stop to ask.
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
