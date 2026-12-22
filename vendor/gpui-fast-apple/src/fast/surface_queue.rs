//! How many drawn surfaces wait to be shown.
//!
//! A layer has three. As a refresh begins, the one drawn during the last is
//! about to be shown and still counts. After a late frame, ours or the window
//! server's, more are waiting, and while frames follow one another nothing
//! shortens that queue again: every frame is shown a refresh later than it
//! could be, and with all three waiting it also spends most of a refresh
//! waiting for a surface, on the main thread. Leaving a refresh out shortens
//! the queue by one.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// All of them: the next frame would have to wait for one.
const ALL: usize = 3;
/// One more than there should be: only a delay.
const LATE: usize = 2;
/// Refreshes left out for a delay are at least this many frames apart, for a
/// display or a GPU that always has two waiting.
const APART: usize = 30;
/// Never more than this many in a row, in case Metal doesn't tell that a
/// surface was shown.
const IN_A_ROW: usize = 2;

#[derive(Default)]
pub struct SurfaceQueue {
    presented: usize,
    /// The latest one shown. Set by Metal, on a thread of its own.
    shown: Arc<AtomicUsize>,
    /// What `presented` was when a refresh was last left out.
    left_out_at: Option<usize>,
    left_out_in_a_row: usize,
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
        self.presented - self.shown.load(Ordering::Relaxed)
    }

    /// Whether to leave out the refresh that begins now.
    pub fn leave_out(&mut self) -> bool {
        let recently = self
            .left_out_at
            .is_some_and(|at| self.presented - at < APART);
        let leave_out = match self.waiting() {
            ALL.. => self.left_out_in_a_row < IN_A_ROW,
            LATE => !recently,
            _ => false,
        };
        if leave_out {
            self.left_out_at = Some(self.presented);
            self.left_out_in_a_row += 1;
        } else {
            self.left_out_in_a_row = 0;
        }
        leave_out
    }
}
