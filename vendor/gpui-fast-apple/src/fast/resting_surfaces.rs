//! When a window's surfaces go back to the system.
//!
//! While frames follow one another, a `CAMetalDisplayLink` uses up to four
//! full-window surfaces, 20 MB each for a 1440 × 900 window at 2x, and lets go
//! of none of them afterwards. A window at rest needs the one on screen. This
//! decides when to give the others back; `display_link` does it, by changing
//! the layer's drawable size and changing it back.

use std::time::{Duration, Instant};

/// Frames this close together are typing, scrolling or an animation. A
/// blinking cursor's are half a second apart.
const BUSY_GAP: Duration = Duration::from_millis(400);
/// A run of more frames than this is one of those too: a blink takes one
/// frame, and one more to find that nothing else changed.
const BLINK_UPDATES: u32 = 3;
/// What a blinking cursor uses. Given back, the next blink would ask for them
/// again.
const BLINK_SURFACES: usize = 3;
/// How long it has to be quiet first.
const REST: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq, Eq)]
pub enum Quiet {
    GiveBack,
    /// Too soon: look again after this long.
    Wait(Duration),
    /// Only the surface on screen is left.
    Done,
}

#[derive(Debug)]
pub struct RestingSurfaces {
    /// The surfaces used since the last were given back, by address.
    used: Vec<usize>,
    /// The layer may hold surfaces from before this began.
    held_before: bool,
    resumed: Option<Instant>,
    updates: u32,
    last_update: Instant,
    busy: Instant,
}

impl RestingSurfaces {
    pub fn new(now: Instant) -> Self {
        Self {
            used: Vec::new(),
            held_before: true,
            resumed: None,
            updates: 0,
            last_update: now,
            busy: now,
        }
    }

    /// Frames are asked for again after a pause.
    pub fn resume(&mut self, now: Instant) {
        if self.resumed.is_some_and(|before| now - before < BUSY_GAP) {
            self.busy = now;
        }
        self.resumed = Some(now);
        self.updates = 0;
    }

    /// The display asked for a frame and handed out `surface` for it.
    pub fn update(&mut self, now: Instant, surface: usize) {
        if !self.used.contains(&surface) {
            self.used.push(surface);
        }
        self.updates += 1;
        if self.updates > BLINK_UPDATES {
            self.busy = now;
        }
        self.last_update = now;
    }

    /// What to do while no frames are asked for.
    pub fn quiet(&self, now: Instant) -> Quiet {
        if self.used.is_empty() && !self.held_before {
            return Quiet::Done;
        }
        // With more than a blinking cursor needs, blinks don't count.
        let since = if self.held_before || self.used.len() > BLINK_SURFACES {
            self.busy
        } else {
            self.busy.max(self.last_update)
        };
        match REST.checked_sub(now - since) {
            Some(left) if !left.is_zero() => Quiet::Wait(left),
            _ => Quiet::GiveBack,
        }
    }

    pub fn given_back(&mut self) {
        self.used.clear();
        self.held_before = false;
    }
}
