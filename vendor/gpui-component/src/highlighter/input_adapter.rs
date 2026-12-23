use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{HighlightStyle, SharedString, Task};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit as BaseInputEdit, InputHighlighter,
    InputHighlighterFactory, SyntaxContext,
};
use ropey::Rope;
use tree_sitter::{InputEdit, Point};

use super::{LanguageRegistry, SyntaxHighlighter};

pub(crate) fn input_highlighter_factory() -> InputHighlighterFactory {
    Rc::new(|language| {
        LanguageRegistry::singleton().has_parser(language).then(|| {
            Box::new(TreeSitterInputHighlighter::new(language)) as Box<dyn InputHighlighter>
        })
    })
}

/// QStar patch: what a parse may take of the frame that shows the edit.
const SYNC_PARSE_TIMEOUT: Duration = Duration::from_millis(2);
const SYNC_PARSE_MAX_BYTES: usize = 256 * 1024;
/// QStar patch: once nothing was typed for this long, the lines that fold and
/// the injections are worked out over the whole text.
const REST: Duration = Duration::from_millis(150);

struct TreeSitterInputHighlighter {
    inner: Rc<RefCell<SyntaxHighlighter>>,
    parse_task: Option<Task<()>>,
    rest_task: Option<Task<()>>,
    /// QStar patch: the tree is that of the text as it is now, not an earlier
    /// one with the places of its nodes moved along.
    parsed: Rc<Cell<bool>>,
    /// QStar patch: a background parse is under way. Edits don't stop it, or
    /// there would be no colors until the typing does.
    parsing: Rc<Cell<bool>>,
}

/// Stops the parse its task waits for when that task is dropped.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Run one background parse, and `also` with its tree. Gives what `also` found
/// and whether the text is still the one that was parsed.
async fn parse_in_background<T: Send + 'static>(
    inner: &Rc<RefCell<SyntaxHighlighter>>,
    whole: bool,
    also: impl FnOnce(&tree_sitter::Tree) -> T + Send + 'static,
    cx: &gpui::AsyncWindowContext,
) -> Option<(T, bool)> {
    let parse = inner.borrow_mut().background_parse(whole)?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel_guard = CancelOnDrop(cancelled.clone());
    let parsed = cx
        .background_executor()
        .spawn(async move {
            let parsed = parse.run(&|| cancelled.load(Ordering::Relaxed))?;
            let also = also(&parsed.tree);
            Some((parsed, also))
        })
        .await;
    let mut inner = inner.borrow_mut();
    let Some((parsed, also)) = parsed else {
        inner.abandon();
        return None;
    };
    Some((also, inner.install(parsed)))
}

impl TreeSitterInputHighlighter {
    fn new(language: &str) -> Self {
        Self {
            inner: Rc::new(RefCell::new(SyntaxHighlighter::new(language))),
            parse_task: None,
            rest_task: None,
            parsed: Rc::default(),
            parsing: Rc::default(),
        }
    }

    /// Bring the colors up to `text`, which `edits` led to: at once if that is
    /// quick, or else in the background. No edits means they are unknown.
    fn follow(
        &mut self,
        edits: &[InputEdit],
        text: &Rope,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        let large = text.len() > SYNC_PARSE_MAX_BYTES;
        let (completed, injections) = {
            let mut highlighter = self.inner.borrow_mut();
            if edits.is_empty() {
                self.parse_task = None;
                self.parsing.set(false);
                highlighter.start_over(text);
            }
            for edit in edits {
                highlighter.edit_tree(Some(*edit), text);
            }
            let from_nothing = highlighter.tree().is_none();
            let completed = !self.parsing.get()
                && !(large && from_nothing)
                && highlighter.catch_up(SYNC_PARSE_TIMEOUT);
            (completed, highlighter.has_injections())
        };
        self.parsed.set(completed);
        if !completed && !self.parsing.get() {
            self.parse(window, cx);
        }
        // A small file that was parsed at once has its folds from the edit.
        let folding = folding && (large || !completed);
        if folding || injections {
            self.settle_at_rest(folding, window, cx);
        } else {
            self.rest_task = None;
        }
    }

    /// Parse in the background, again for as long as there were edits
    /// meanwhile.
    fn parse(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<EditorState>) {
        self.parsing.set(true);
        let inner = self.inner.clone();
        let parsed = self.parsed.clone();
        let parsing = self.parsing.clone();
        self.parse_task = Some(cx.spawn_in(window, async move |entity, cx| {
            loop {
                let done = parse_in_background(&inner, false, |_| (), cx).await;
                let current = done.is_none_or(|(_, current)| current);
                if current {
                    parsed.set(done.is_some());
                    parsing.set(false);
                }
                if entity.update(cx, |_, cx| cx.notify()).is_err() || current {
                    break;
                }
            }
        }));
    }

    fn settle_at_rest(
        &mut self,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        let inner = self.inner.clone();
        let parsed = self.parsed.clone();
        let parsing = self.parsing.clone();
        // An edit replaces this task, and with it a pass that is under way.
        self.rest_task = Some(cx.spawn_in(window, async move |entity, cx| {
            loop {
                cx.background_executor().timer(REST).await;
                if !parsing.get() {
                    break;
                }
            }
            if !parsed.get() {
                return;
            }
            let folds = move |tree: &tree_sitter::Tree| folding.then(|| extract_fold_ranges(tree));
            let done = parse_in_background(&inner, true, folds, cx).await;
            if let Some((folds, true)) = done {
                let _ = entity.update(cx, |state, cx| match folds {
                    Some(folds) => state.apply_highlighter_fold_candidates(folds, cx),
                    None => cx.notify(),
                });
            }
        }));
    }
}

impl SyntaxHighlighter {
    pub(crate) fn update_input(
        &mut self,
        edit: Option<BaseInputEdit>,
        text: &Rope,
        timeout: Option<Duration>,
    ) -> bool {
        self.update(edit.map(to_tree_sitter_edit), text, timeout)
    }
}

impl InputHighlighter for TreeSitterInputHighlighter {
    fn language(&self) -> SharedString {
        self.inner.borrow().language().clone()
    }

    fn update(
        &mut self,
        edit: Option<BaseInputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        let edit = edit.map(to_tree_sitter_edit);
        self.follow(edit.as_slice(), text, folding, window, cx);
    }

    fn update_batch(
        &mut self,
        edits: &[(BaseInputEdit, Rope)],
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        let Some((_, text)) = edits.last() else {
            return;
        };
        let edits: Vec<InputEdit> = edits
            .iter()
            .map(|(edit, _)| to_tree_sitter_edit(*edit))
            .collect();
        self.follow(&edits, text, folding, window, cx);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.inner.borrow().styles(range, resolver)
    }

    fn prepare(&self, range: &Range<usize>) {
        self.inner.borrow().prepare(range);
    }

    /// A file too large to parse on each key was also too large to parse for
    /// this: it took 5 ms at every Return and then counted as code throughout,
    /// comments and strings included. Its tree a moment ago knows better.
    fn context_at(&self, text: &Rope, offset: usize) -> Option<SyntaxContext> {
        if !self.parsed.get() && text.len() <= SYNC_PARSE_MAX_BYTES {
            return None;
        }
        let highlighter = self.inner.borrow();
        let tree = highlighter.tree()?;
        if tree.root_node().end_byte() > text.len() {
            return None;
        }
        Some(crate::input::syntax_context::context_in(
            tree,
            text,
            offset.min(text.len()),
        ))
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.inner
            .borrow()
            .tree()
            .map(extract_fold_ranges)
            .unwrap_or_default()
    }

    fn fold_ranges_for_edit(&self, range: Range<usize>, _: &Rope) -> Vec<FoldRange> {
        self.inner
            .borrow()
            .tree()
            .map(|tree| extract_fold_ranges_in_range(tree, range))
            .unwrap_or_default()
    }
}

fn to_tree_sitter_edit(edit: BaseInputEdit) -> InputEdit {
    InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: Point::new(edit.start_position.row, edit.start_position.column),
        old_end_position: Point::new(edit.old_end_position.row, edit.old_end_position.column),
        new_end_position: Point::new(edit.new_end_position.row, edit.new_end_position.column),
    }
}

fn extract_fold_ranges(tree: &tree_sitter::Tree) -> Vec<FoldRange> {
    extract_fold_ranges_in_range(tree, 0..usize::MAX)
}

fn extract_fold_ranges_in_range(
    tree: &tree_sitter::Tree,
    byte_range: Range<usize>,
) -> Vec<FoldRange> {
    super::fold_scan::fold_lines(tree, byte_range)
        .into_iter()
        .map(|(start, end)| FoldRange::new(start, end))
        .collect()
}
