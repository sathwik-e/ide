//! How many drawn surfaces wait to be shown.
//!
//! A layer has three. As a refresh begins, the one drawn during the last is
//! about to be shown and still counts. After a late frame, ours or the window
//! server's, more are waiting, and while frames follow one another nothing
//! shortens that queue again: every frame is shown a refresh later than it
//! could be, and with all three waiting it also spends most of a refresh
//! waiting for a surface, on the main thread. Leaving a refresh out shortens
//! the queue by one.
//!
//! When the window server stops taking surfaces, say because the display goes
//! to sleep, waiting for one would hold the main thread up for good, and with
//! it the message that the window is hidden. So frames are left out for a
//! moment, in which that message can come.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// All of them: the next frame would have to wait for one.
const ALL: usize = 3;
/// One more than there should be: only a delay.
const LATE: usize = 2;
/// Refreshes left out for a delay are at least this many frames apart. Where
/// that doesn't help, because the display or the GPU always takes that long,
/// the distance doubles each time.
const APART: usize = 30;
const FAR_APART: usize = 2000;
/// Frames after which leaving one out must have helped.
const SETTLED: usize = 3;
/// Never more than this many in a row for a queue that does move.
const IN_A_ROW: usize = 2;
/// How long to leave frames out when no surface is taken at all.
const STUCK: Duration = Duration::from_millis(250);

pub struct SurfaceQueue {
    presented: usize,
    /// The latest one shown. Set by Metal, on a thread of its own.
    shown: Arc<AtomicUsize>,
    /// Those up to this one no longer count, whatever Metal says.
    forgotten: usize,
    /// The latest one shown when last looked at.
    shown_before: usize,
    /// Since when none has been taken though some are waiting.
    stuck_since: Option<Instant>,
    /// A frame was left out, so at one of the next refreshes nothing new is
    /// shown. That doesn't mean that surfaces aren't taken.
    gap: bool,
    /// What `presented` was when a refresh was last left out.
    left_out_at: Option<usize>,
    left_out_in_a_row: usize,
    apart: usize,
    /// Whether the queue got shorter after that.
    helped: bool,
}

impl Default for SurfaceQueue {
    fn default() -> Self {
        Self {
            presented: 0,
            shown: Default::default(),
            forgotten: 0,
            shown_before: 0,
            stuck_since: None,
            gap: false,
            left_out_at: None,
            left_out_in_a_row: 0,
            apart: APART,
            helped: true,
        }
    }
}

impl SurfaceQueue {
    /// A surface is about to be presented. Call the result once it is shown.
    pub fn present(&mut self) -> impl Fn() + Send + Sync + 'static {
        self.presented += 1;
        let (this, shown) = (self.presented, self.shown.clone());
        move || {
            shown.fetch_max(this, Ordering::Relaxed);
        }
    }

    pub fn waiting(&self) -> usize {
        self.presented - self.shown.load(Ordering::Relaxed).max(self.forgotten)
    }

    /// The window shows again, or its surfaces were replaced: what waited
    /// before says nothing about now.
    pub fn restart(&mut self) {
        self.forgotten = self.presented;
        self.stuck_since = None;
    }

    /// Whether to leave out a frame less than a refresh after the last. That is
    /// too soon to tell from the queue whether surfaces are being taken, so it
    /// is drawn unless it would have to wait for one.
    pub fn leave_out_early(&self) -> bool {
        self.shown.load(Ordering::Relaxed) != 0
            && (self.stuck_since.is_some() || self.waiting() >= ALL)
    }

    /// Whether to leave out the frame that is due at `now`, at least a refresh
    /// after the last. `in_a_row`: frames are following one another.
    pub fn leave_out(&mut self, now: Instant, in_a_row: bool) -> bool {
        let shown = self.shown.load(Ordering::Relaxed);
        let moved = shown != std::mem::replace(&mut self.shown_before, shown);
        let in_gap = !moved && self.stuck_since.is_none() && std::mem::take(&mut self.gap);
        let waiting = self.waiting();
        // Until Metal has told of one, it may be that it never does.
        let leave_out = if shown == 0 || waiting < LATE {
            self.stuck_since = None;
            false
        } else if !moved && !in_gap {
            if now - *self.stuck_since.get_or_insert(now) < STUCK {
                true
            } else {
                self.restart();
                false
            }
        } else {
            self.stuck_since = None;
            in_a_row
                && if waiting >= ALL {
                    self.left_out_in_a_row < IN_A_ROW
                } else {
                    self.is_worth_it()
                }
        };
        let since = self.left_out_at.map(|at| self.presented - at);
        if waiting < LATE && since.is_some_and(|since| since >= SETTLED) {
            self.helped = true;
        }
        if leave_out {
            self.gap = true;
            self.left_out_at = Some(self.presented);
            self.left_out_in_a_row += 1;
        } else {
            self.left_out_in_a_row = 0;
        }
        leave_out
    }

    /// Whether leaving one out would do anything about a delay.
    fn is_worth_it(&mut self) -> bool {
        if self
            .left_out_at
            .is_some_and(|at| self.presented - at < self.apart)
        {
            return false;
        }
        self.apart = if self.helped { APART } else { (self.apart * 2).min(FAR_APART) };
        self.helped = false;
        true
    }
}
