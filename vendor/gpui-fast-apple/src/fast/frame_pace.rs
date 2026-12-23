//! When a window's next frame is drawn, and by what.
//!
//! A display link paces frames that follow one another. A single one, such as
//! a typed letter's or a blink of the cursor, is better off without it: drawn
//! as soon as the change is made, it shows up to a refresh sooner. And for
//! 100 to 200 ms after an app has used a display link, macOS hands it its key
//! events only at each refresh, so using one per letter would hold up the next
//! letter too. A letter often has a few frames after it, for what the language
//! server says about it, so frames in a row are no animation while someone types.

use std::time::{Duration, Instant};

/// This many frames in a row are an animation, scrolling or dragging.
const IN_A_ROW: u32 = 3;
/// Whoever typed this recently is likely to type again. Longer than between two
/// letters at a brisk pace. Until then frames keep to the refresh interval, but
/// by the clock.
const TYPING: Duration = Duration::from_millis(250);

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Now,
    After(Duration),
    /// At each refresh from now on.
    Link,
}

#[derive(Debug, Default)]
pub struct FramePace {
    /// When the last frame that drew something began and ended.
    last: Option<(Instant, Instant)>,
    /// When one since then drew nothing but asked to be called again: GPUI
    /// holding a frame back to save power, or a surface not being free.
    put_off: Option<Instant>,
    /// Frames that drew something, each right after the other.
    in_a_row: u32,
    /// When a key was last pressed.
    typed: Option<Instant>,
    /// No frame has shown what that key did yet.
    unanswered: bool,
    /// When the last frame that did so for a key began.
    answered: Option<Instant>,
}

impl FramePace {
    /// When a frame wanted at `now` is drawn.
    pub fn next(&self, now: Instant, refresh: Duration) -> Next {
        let Some(began) = self.last.map(|(began, _)| began).max(self.put_off) else {
            return Next::Now;
        };
        if self.is_due_for_key(now, refresh) {
            return Next::Now;
        }
        if self.in_a_row >= IN_A_ROW && self.follows(now, refresh) && !self.is_typing(now) {
            return Next::Link;
        }
        match refresh.checked_sub(now.saturating_duration_since(began)) {
            Some(left) if !left.is_zero() => Next::After(left),
            _ => Next::Now,
        }
    }

    /// A key was pressed.
    pub fn typed(&mut self, now: Instant) {
        self.typed = Some(now);
        self.unanswered = true;
    }

    /// A key doesn't wait because some other change was drawn just before it.
    /// Only one frame per refresh gets ahead like this, and not one that was
    /// put off since the key.
    fn is_due_for_key(&self, now: Instant, refresh: Duration) -> bool {
        self.unanswered
            && self.is_typing(now)
            && self.put_off.is_none_or(|put_off| Some(put_off) < self.typed)
            && self
                .answered
                .is_none_or(|began| now.saturating_duration_since(began) >= refresh)
    }

    /// Whether a frame at `now` gets ahead of the refresh interval. Timers can
    /// be a little off.
    pub fn is_early(&self, now: Instant, refresh: Duration) -> bool {
        self.last
            .is_some_and(|(began, _)| now.saturating_duration_since(began) < refresh * 7 / 8)
    }

    fn is_typing(&self, now: Instant) -> bool {
        self.typed
            .is_some_and(|typed| now.saturating_duration_since(typed) < TYPING)
    }

    /// A frame drew something.
    pub fn drew(&mut self, began: Instant, ended: Instant, refresh: Duration) {
        self.in_a_row = if self.follows(began, refresh) { self.in_a_row + 1 } else { 1 };
        self.last = Some((began, ended));
        self.put_off = None;
        if self.unanswered && self.typed <= Some(began) {
            self.unanswered = false;
            self.answered = Some(began);
        }
    }

    /// A frame was drawn outside the frame source, for AppKit during a resize.
    pub fn drew_directly(&mut self, began: Instant, ended: Instant) {
        self.last = Some((began, ended));
    }

    /// A frame drew nothing. GPUI asks for one or two such after each it
    /// draws, so they are no sign that something moves. `again`: it wants to
    /// be called again.
    pub fn drew_nothing(&mut self, began: Instant, again: bool) {
        if again {
            self.put_off = Some(began);
        }
    }

    /// The display link stopped: nothing changed at a refresh.
    pub fn rest(&mut self) {
        self.in_a_row = 0;
    }

    /// Whether a frame at `now` comes right after the last one.
    pub fn follows(&self, now: Instant, refresh: Duration) -> bool {
        self.last
            .is_some_and(|(_, ended)| now.saturating_duration_since(ended) < refresh * 5 / 4)
    }
}
