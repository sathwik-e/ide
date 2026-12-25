use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{HighlightStyle, SharedString, Task};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit as BaseInputEdit, InputHighlighter,
    InputHighlighterFactory, SyntaxContext,
};
use ropey::Rope;
use tree_sitter::{InputEdit, Point};

use super::{
    LanguageRegistry, SyntaxHighlighter,
    highlighter::{ParsedInBackground, Search},
};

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
/// QStar patch: where the last parse took longer than this, the next one runs
/// beside the thread that draws, from the key on, and the frame picks it up. A
/// processor slows down between two keys, which makes a parse of 2 ms one of 4.
const BESIDE_FROM: Duration = Duration::from_micros(500);
/// QStar patch: once nothing was typed for this long, the lines that fold are
/// worked out over the whole text, and the injections where it was typed.
const REST: Duration = Duration::from_millis(150);
/// QStar patch: the injections are looked for over the whole text once nothing
/// was typed for this many times as long as that takes. Keys come further apart
/// than [`REST`], so in a large file it ran after nearly every one of them.
const WHOLE_REST: u32 = 100;
const WHOLE_REST_MAX: Duration = Duration::from_secs(2);

/// How long to go on resting before the whole text is searched, which took
/// `cost` the last time.
fn whole_rest(cost: Duration) -> Duration {
    (cost * WHOLE_REST).min(WHOLE_REST_MAX).saturating_sub(REST)
}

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
    /// QStar patch: how long the last search of the whole text took.
    whole_cost: Rc<Cell<Duration>>,
    /// QStar patch: there was an edit whose folds could not be read from its
    /// own parse, as that was not done in time.
    folds_late: Rc<Cell<bool>>,
    /// QStar patch: the last parse took longer than [`BESIDE_FROM`].
    slow: Arc<AtomicBool>,
    /// QStar patch: the parse under way, for the frame that wants its colors.
    beside: RefCell<Option<Arc<Beside>>>,
    /// QStar patch: that frame has yet to be drawn, and may wait for them.
    may_wait: Cell<bool>,
}

/// QStar patch: a parse that runs beside the thread that draws. What it finds
/// goes to the frame that shows the edit, or if that is drawn before it is done,
/// to the task that waits for it.
#[derive(Default)]
struct Beside {
    progress: Mutex<Progress>,
    changed: Condvar,
}

#[derive(Default)]
struct Progress {
    /// There before the rest, for the colors of all but the injections.
    tree: Option<tree_sitter::Tree>,
    /// A frame was drawn with it.
    tree_shown: bool,
    end: End,
}

#[derive(Default)]
enum End {
    #[default]
    Working,
    /// `None`: the language has no parser.
    Done(Option<ParsedInBackground>),
    /// A frame has it. Whether the text was still the one that was parsed.
    Taken(bool),
}

/// What a frame got from a parse.
#[derive(Debug, PartialEq)]
enum Met {
    Nothing,
    /// The tree alone. Whether it is that of the text as it is.
    Tree(bool),
    /// All of it. The same.
    All(bool),
}

impl Beside {
    fn progress(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn found_tree(&self, tree: &tree_sitter::Tree) {
        self.progress().tree = Some(tree.clone());
        self.changed.notify_all();
    }

    fn finish(&self, parsed: Option<ParsedInBackground>) {
        self.progress().end = End::Done(parsed);
        self.changed.notify_all();
    }

    /// For a frame: give `highlighter` what was found, waiting up to `wait` for
    /// what it needs.
    fn meet(&self, wait: Duration, highlighter: &RefCell<SyntaxHighlighter>) -> Met {
        let all = highlighter.borrow().typed_into_injection();
        let (mut progress, _) = self
            .changed
            .wait_timeout_while(self.progress(), wait, |progress| {
                matches!(progress.end, End::Working) && (all || progress.tree.is_none())
            })
            .unwrap_or_else(PoisonError::into_inner);
        if let End::Done(parsed) = &mut progress.end
            && let Some(parsed) = parsed.take()
        {
            let current = highlighter.borrow_mut().install(parsed);
            progress.end = End::Taken(current);
            return Met::All(current);
        }
        match progress.tree.take() {
            Some(tree) if matches!(progress.end, End::Working) => {
                progress.tree_shown = true;
                Met::Tree(highlighter.borrow_mut().show_tree(tree))
            }
            _ => Met::Nothing,
        }
    }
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
    search: Search,
    also: impl FnOnce(&tree_sitter::Tree) -> T + Send + 'static,
    cx: &gpui::AsyncWindowContext,
) -> Option<(T, bool)> {
    let parse = inner.borrow_mut().background_parse(search)?;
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
            whole_cost: Rc::default(),
            folds_late: Rc::default(),
            slow: Arc::default(),
            beside: RefCell::default(),
            may_wait: Cell::default(),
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
        if !self.parsing.get() {
            // A frame took what it waits for, and where it would look for folds
            // is about to move.
            self.parse_task = None;
        }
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
            let at_once = !self.parsing.get()
                && !(large && from_nothing)
                && (from_nothing || !self.slow.load(Ordering::Relaxed));
            let started = Instant::now();
            let completed = at_once && highlighter.catch_up(SYNC_PARSE_TIMEOUT);
            if at_once && !from_nothing {
                self.slow.store(started.elapsed() > BESIDE_FROM, Ordering::Relaxed);
            }
            (completed, highlighter.has_injections())
        };
        self.parsed.set(completed);
        // Where the folds may have changed, if nowhere else.
        let edited = match edits {
            [edit] if !self.folds_late.get() => Some(edit.start_byte..edit.new_end_byte),
            _ => None,
        };
        if !completed {
            self.folds_late.set(true);
        }
        self.may_wait.set(false);
        if !completed && !self.parsing.get() {
            self.may_wait.set(true);
            self.parse(edited, window, cx);
        }
        // A small file that was parsed at once has its folds from the edit.
        let folding = folding && (large || self.folds_late.get());
        if folding || injections {
            self.settle_at_rest(folding, window, cx);
        } else {
            self.rest_task = None;
        }
    }

    /// Parse in the background, again for as long as there were edits
    /// meanwhile. `edited` is where the folds may have changed.
    fn parse(
        &mut self,
        edited: Option<Range<usize>>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        self.parsing.set(true);
        // Not that of an earlier text, should this one have no parser.
        *self.beside.borrow_mut() = None;
        let inner = self.inner.clone();
        let parsed = self.parsed.clone();
        let parsing = self.parsing.clone();
        let folds_late = self.folds_late.clone();
        // It starts now, not once this task has its turn after the frame.
        let first = self.parse_beside(cx);
        self.parse_task = Some(cx.spawn_in(window, async move |entity, cx| {
            let mut edited = edited;
            let mut shown = false;
            let mut taken = false;
            let current = match first {
                Some((beside, done, _cancel_guard)) => {
                    done.await;
                    let progress = std::mem::take(&mut *beside.progress());
                    match progress.end {
                        End::Taken(current) => {
                            shown = true;
                            taken = true;
                            current
                        }
                        End::Done(Some(found)) => {
                            let (current, same) = inner.borrow_mut().install_rest(found);
                            shown = same && progress.tree_shown;
                            parsed.set(current);
                            current
                        }
                        End::Done(None) | End::Working => {
                            inner.borrow_mut().abandon();
                            edited = None;
                            true
                        }
                    }
                }
                None => {
                    edited = None;
                    true
                }
            };
            if current {
                // The frame that took it said so itself.
                if !taken {
                    parsing.set(false);
                }
                let _ = entity.update(cx, |state, cx| {
                    if let Some(edited) = edited {
                        folds_late.set(false);
                        state.refresh_fold_candidates_in(edited, cx);
                    }
                    if !shown {
                        cx.notify();
                    }
                });
                return;
            }
            loop {
                if entity.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                let done = parse_in_background(&inner, Search::Changed, |_| (), cx).await;
                let current = done.is_none_or(|(_, current)| current);
                if current {
                    parsed.set(done.is_some());
                    parsing.set(false);
                    let _ = entity.update(cx, |_, cx| cx.notify());
                    break;
                }
            }
        }));
    }

    /// Start a parse for the frame that shows the edit just made.
    fn parse_beside(
        &self,
        cx: &mut gpui::Context<EditorState>,
    ) -> Option<(Arc<Beside>, Task<()>, CancelOnDrop)> {
        let parse = self.inner.borrow_mut().background_parse(Search::Changed)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_guard = CancelOnDrop(cancelled.clone());
        let beside = Arc::new(Beside::default());
        *self.beside.borrow_mut() = Some(beside.clone());
        let slow = self.slow.clone();
        let done = cx.background_executor().spawn_with_priority(gpui::Priority::High, {
            let beside = beside.clone();
            async move {
                let started = Instant::now();
                let parsed = parse.run_telling(
                    &|| cancelled.load(Ordering::Relaxed),
                    |tree| beside.found_tree(tree),
                );
                slow.store(started.elapsed() > BESIDE_FROM, Ordering::Relaxed);
                beside.finish(parsed);
            }
        });
        Some((beside, done, cancel_guard))
    }

    /// Before colors are asked for: take those of the edit this frame shows, if
    /// they are there or will be in a moment.
    fn meet_parse(&self) {
        if !self.parsing.get() {
            return;
        }
        let wait = if self.may_wait.replace(false) { SYNC_PARSE_TIMEOUT } else { Duration::ZERO };
        let Some(beside) = self.beside.borrow().clone() else {
            return;
        };
        match beside.meet(wait, &self.inner) {
            Met::Nothing => {}
            Met::Tree(current) => self.parsed.set(current),
            Met::All(current) => {
                self.parsed.set(current);
                self.parsing.set(!current);
                *self.beside.borrow_mut() = None;
            }
        }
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
        let whole_cost = self.whole_cost.clone();
        let folds_late = self.folds_late.clone();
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
            let wait = whole_rest(whole_cost.get());
            // First what the edits touched, if a large file has something left
            // there, and the whole of it after a longer rest.
            let late = folding && folds_late.get();
            let first = (!wait.is_zero() && (late || !inner.borrow().settled()))
                .then_some((Search::Continued, late));
            for (search, folding) in first.into_iter().chain([(Search::Whole, folding)]) {
                if search == Search::Whole && !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                let folds =
                    move |tree: &tree_sitter::Tree| folding.then(|| extract_fold_ranges(tree));
                let started = Instant::now();
                let done = parse_in_background(&inner, search, folds, cx).await;
                let Some((folds, true)) = done else {
                    return;
                };
                if search == Search::Whole {
                    whole_cost.set(started.elapsed());
                }
                if folds.is_some() {
                    folds_late.set(false);
                }
                let shown = entity.update(cx, |state, cx| match folds {
                    Some(folds) => state.apply_highlighter_fold_candidates(folds, cx),
                    None => cx.notify(),
                });
                if shown.is_err() {
                    return;
                }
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
        self.meet_parse();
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

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::highlighter::HighlightTheme;

    /// The adapter of an editor whose last parse was slow, so that the next one
    /// runs beside it.
    struct Typing {
        adapter: TreeSitterInputHighlighter,
        editor: Entity<EditorState>,
        text: Rope,
        notified: Rc<Cell<usize>>,
    }

    impl Typing {
        fn new(cx: &mut VisualTestContext) -> Self {
            let text = Rope::from("[\n  1,\n  {\n    \"a\": 2\n  }\n]\n");
            let adapter = TreeSitterInputHighlighter::new("json".into());
            let shown = text.to_string();
            let editor = cx.update(|window, cx| {
                cx.new(|cx| EditorState::new(window, cx).language("json").default_value(shown))
            });
            let notified = Rc::new(Cell::new(0));
            cx.update(|_, cx| {
                let notified = notified.clone();
                cx.observe(&editor, move |_, _| notified.set(notified.get() + 1)).detach();
            });
            let mut typing = Self { adapter, editor, text, notified };
            typing.follow(&[], cx);
            cx.run_until_parked();
            assert!(typing.adapter.parsed.get());
            typing.adapter.folds_late.set(false);
            typing.notified.set(0);
            typing
        }

        fn follow(&mut self, edits: &[InputEdit], cx: &mut VisualTestContext) {
            let Self { adapter, editor, text, .. } = self;
            cx.update(|window, cx| {
                editor.update(cx, |_, cx| adapter.follow(edits, text, true, window, cx));
            });
        }

        /// Type `new` before the first `1`.
        fn type_in(&mut self, new: &str, cx: &mut VisualTestContext) {
            self.type_after(new, true, cx);
            assert!(self.adapter.parsing.get() && !self.adapter.parsed.get());
        }

        /// The same, with the last parse a `slow` one or not.
        fn type_after(&mut self, new: &str, slow: bool, cx: &mut VisualTestContext) {
            let at = self.text.to_string().find("1,").unwrap();
            self.text.insert(at, new);
            let editor = self.editor.clone();
            cx.update(|window, cx| {
                editor.update(cx, |state, cx| state.set_value(self.text.to_string(), window, cx));
            });
            self.adapter.slow.store(slow, Ordering::Relaxed);
            let column = at - 2;
            self.follow(
                &[InputEdit {
                    start_byte: at,
                    old_end_byte: at,
                    new_end_byte: at + new.len(),
                    start_position: Point::new(1, column),
                    old_end_position: Point::new(1, column),
                    new_end_position: Point::new(1, column + new.len()),
                }],
                cx,
            );
            self.notified.set(0);
        }

        /// What a frame drawn now shows.
        fn colors(&self) -> Vec<(Range<usize>, HighlightStyle)> {
            self.adapter.styles(&(0..self.text.len()), &*HighlightTheme::default_dark())
        }

        fn right_colors(&self) -> Vec<(Range<usize>, HighlightStyle)> {
            let mut fresh = SyntaxHighlighter::new("json");
            fresh.update(None, &self.text, None);
            fresh.styles(&(0..self.text.len()), &*HighlightTheme::default_dark())
        }

        /// The parse is over, and the task that waits for it has not had its turn.
        fn parse_ends(&self, cx: &VisualTestContext) {
            while cx.dispatcher.tick(true) {}
        }
    }

    #[gpui::test(iterations = 20)]
    fn a_frame_takes_the_parse_that_is_done(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut typing = Typing::new(cx);
        typing.type_in("\"b\", ", cx);
        typing.parse_ends(cx);
        assert_eq!(typing.colors(), typing.right_colors());
        assert!(typing.adapter.parsed.get() && !typing.adapter.parsing.get());
        assert!(typing.adapter.folds_late.get());
        let shown = typing.notified.get();
        while cx.dispatcher.tick(false) {}
        assert!(!typing.adapter.folds_late.get(), "read from that parse");
        assert_eq!(typing.notified.get(), shown, "the frame had it all");
        assert_eq!(typing.colors(), typing.right_colors());
    }

    #[gpui::test(iterations = 20)]
    fn a_key_after_that_frame_starts_over(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut typing = Typing::new(cx);
        typing.type_in("\"b\", ", cx);
        typing.parse_ends(cx);
        typing.colors();
        // Before the task that waited for the parse had its turn, and quick
        // enough to be parsed on the spot.
        typing.type_after("true, ", false, cx);
        assert!(typing.adapter.parsed.get() && !typing.adapter.parsing.get());
        while cx.dispatcher.tick(false) {}
        assert!(typing.adapter.folds_late.get(), "not those of the first key");
        assert_eq!(typing.colors(), typing.right_colors());
    }

    #[gpui::test(iterations = 20)]
    fn a_parse_no_frame_took_is_shown_after(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut typing = Typing::new(cx);
        typing.type_in("\"b\", ", cx);
        // This frame waits in vain.
        typing.colors();
        assert!(typing.adapter.parsing.get());
        // Nor does it hold up the next one.
        assert!(!typing.adapter.may_wait.get());
        while cx.dispatcher.tick(false) {}
        assert!(typing.adapter.parsed.get() && !typing.adapter.parsing.get());
        assert!(!typing.adapter.folds_late.get());
        assert!(typing.notified.get() > 0);
        assert_eq!(typing.colors(), typing.right_colors());
    }

    #[gpui::test(iterations = 20)]
    fn a_key_during_the_parse_has_another_follow(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut typing = Typing::new(cx);
        typing.type_in("\"b\", ", cx);
        typing.type_in("true, ", cx);
        // The first parse, for the text before the second key.
        typing.parse_ends(cx);
        typing.colors();
        assert!(typing.adapter.parsing.get() && !typing.adapter.parsed.get());
        while cx.dispatcher.tick(false) {}
        assert!(typing.adapter.parsed.get() && !typing.adapter.parsing.get());
        assert!(typing.notified.get() > 0);
        assert_eq!(typing.colors(), typing.right_colors());
    }

    #[test]
    fn a_frame_waits_for_what_it_needs_and_no_longer() {
        let text = Rope::from("[1, 2]");
        let highlighter = RefCell::new(SyntaxHighlighter::new("json"));
        highlighter.borrow_mut().update(None, &text, None);
        let text = Rope::from("[1, 22]");
        let edit = InputEdit {
            start_byte: 5,
            old_end_byte: 5,
            new_end_byte: 6,
            start_position: Point::new(0, 5),
            old_end_position: Point::new(0, 5),
            new_end_position: Point::new(0, 6),
        };
        highlighter.borrow_mut().edit_tree(Some(edit), &text);
        let parse = highlighter.borrow_mut().background_parse(Search::Changed).unwrap();
        let beside = Arc::new(Beside::default());
        assert_eq!(beside.meet(Duration::from_millis(2), &highlighter), Met::Nothing);
        let (go_on, held) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn({
            let beside = beside.clone();
            move || {
                let parsed = parse.run_telling(&|| false, |tree| {
                    beside.found_tree(tree);
                    held.recv().unwrap();
                });
                beside.finish(parsed);
            }
        });
        // Long enough for any machine: it goes on once there is something.
        let long = Duration::from_secs(20);
        assert_eq!(beside.meet(long, &highlighter), Met::Tree(true));
        assert_eq!(beside.meet(Duration::ZERO, &highlighter), Met::Nothing);
        go_on.send(()).unwrap();
        worker.join().unwrap();
        assert_eq!(beside.meet(long, &highlighter), Met::All(true));
        assert_eq!(beside.meet(Duration::ZERO, &highlighter), Met::Nothing);
    }
}
