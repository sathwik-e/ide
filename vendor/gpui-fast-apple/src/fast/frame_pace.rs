//! When a window's next frame is drawn, and by what.
//!
//! A display link paces frames that follow one another. A single one, such as
//! a typed letter's or a blink of the cursor, is better off without it: drawn
//! as soon as the change is made, it shows up to a refresh sooner. And for
//! 100 to 200 ms after an app has used a display link, macOS hands it its key
//! events only at each refresh, so using one per letter would hold up the next
//! letter too.

use std::time::{Duration, Instant};

/// This many frames in a row are an animation, scrolling or dragging.
const IN_A_ROW: u32 = 3;

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Now,
    After(Duration),
    /// At each refresh from now on.
    Link,
}

#[derive(Debug, Default)]
pub struct FramePace {
    /// When the last frame began and ended.
    last: Option<(Instant, Instant)>,
    in_a_row: u32,
}

impl FramePace {
    /// A frame wanted at `now` is drawn then.
    pub fn next(&self, now: Instant, refresh: Duration) -> Next {
        let Some((began, _)) = self.last else {
            return Next::Now;
        };
        if self.in_a_row >= IN_A_ROW && self.follows(now, refresh) {
            return Next::Link;
        }
        match refresh.checked_sub(now - began) {
            Some(left) if !left.is_zero() => Next::After(left),
            _ => Next::Now,
        }
    }

    pub fn ran(&mut self, began: Instant, ended: Instant, refresh: Duration) {
        self.in_a_row = if self.follows(began, refresh) { self.in_a_row + 1 } else { 1 };
        self.last = Some((began, ended));
    }

    /// The display link stopped: nothing changed at a refresh.
    pub fn rest(&mut self) {
        self.in_a_row = 0;
    }

    /// Whether a frame at `now` comes right after the last one.
    fn follows(&self, now: Instant, refresh: Duration) -> bool {
        self.last.is_some_and(|(_, ended)| now - ended < refresh * 5 / 4)
    }
}
