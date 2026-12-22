//! When a window's surfaces are given back (`src/fast/resting_surfaces.rs`).

#[path = "../src/fast/resting_surfaces.rs"]
mod resting_surfaces;

use resting_surfaces::{Quiet, RestingSurfaces};
use std::time::{Duration, Instant};

/// A window whose clock the test moves. Surfaces are handed out in turn.
struct Window {
    now: Instant,
    surfaces: RestingSurfaces,
    pool: usize,
    next: usize,
    given_back: Vec<u64>,
    start: Instant,
}

impl Window {
    fn new() -> Self {
        let now = Instant::now();
        Self { now, surfaces: RestingSurfaces::new(now), pool: 3, next: 0, given_back: Vec::new(), start: now }
    }

    /// Let `ms` pass without frames, looking whenever asked to.
    fn wait(&mut self, ms: u64) {
        let until = self.now + Duration::from_millis(ms);
        loop {
            match self.surfaces.quiet(self.now) {
                Quiet::GiveBack => {
                    self.surfaces.given_back();
                    self.given_back.push((self.now - self.start).as_millis() as u64);
                }
                Quiet::Wait(left) if self.now + left <= until => self.now += left,
                _ => break,
            }
        }
        self.now = until;
    }

    /// `n` frames in a row, 16 ms apart, over `pool` surfaces.
    fn frames(&mut self, n: usize) {
        self.surfaces.resume(self.now);
        for _ in 0..n {
            self.surfaces.update(self.now, 1 + self.next % self.pool);
            self.next += 1;
            self.now += Duration::from_millis(16);
        }
    }

    /// The cursor blinks for `seconds`: two updates every half second.
    fn blink(&mut self, seconds: u64) {
        for _ in 0..seconds * 2 {
            self.frames(2);
            self.wait(468);
        }
    }
}

#[test]
fn surfaces_go_back_a_second_after_scrolling() {
    let mut w = Window::new();
    w.pool = 4;
    w.frames(60);
    let end = (w.now - w.start).as_millis() as u64;
    w.wait(5_000);
    assert_eq!(w.given_back.len(), 1, "{:?}", w.given_back);
    assert!((900..=1_050).contains(&(w.given_back[0] - end)), "{:?} after {end}", w.given_back);
}

#[test]
fn a_blinking_cursor_gives_them_back_once_and_keeps_its_own() {
    let mut w = Window::new();
    w.pool = 4;
    w.frames(60);
    w.pool = 3;
    w.blink(30);
    assert_eq!(w.given_back.len(), 1, "{:?}", w.given_back);
    // The window goes to the back and its cursor stops blinking.
    w.wait(5_000);
    assert_eq!(w.given_back.len(), 2, "{:?}", w.given_back);
}

#[test]
fn typing_and_scrolling_keep_them() {
    let mut w = Window::new();
    w.pool = 4;
    // Someone typing, 40 to 380 ms between keys, for 40 seconds.
    for key in 0..200u64 {
        w.frames(2 + (key % 3) as usize);
        w.wait(20 + key * 37 % 320);
    }
    w.frames(300);
    assert_eq!(w.given_back, Vec::<u64>::new());
}

#[test]
fn a_new_link_gives_back_what_the_layer_held_before() {
    let mut w = Window::new();
    w.blink(5);
    assert_eq!(w.given_back.len(), 1, "{:?}", w.given_back);
}
