//! When a window's frames are drawn (`src/fast/frame_pace.rs`), without a
//! window: this crate's own unit tests need files its package leaves out.

use std::time::{Duration, Instant};

#[path = "../src/fast/frame_pace.rs"]
mod frame_pace;
use frame_pace::{FramePace, Next};

const REFRESH: Duration = Duration::from_micros(16_667);

fn ms(ms: f64) -> Duration {
    Duration::from_secs_f64(ms / 1000.)
}

struct Window {
    pace: FramePace,
    start: Instant,
}

impl Window {
    fn new() -> Self {
        Self { pace: FramePace::default(), start: Instant::now() }
    }
    fn next(&self, at: f64) -> Next {
        self.pace.next(self.start + ms(at), REFRESH)
    }
    fn ran(&mut self, at: f64, took: f64) {
        self.pace.ran(self.start + ms(at), self.start + ms(at + took), REFRESH);
    }
}

#[test]
fn typed_letters_are_drawn_at_once_without_the_link() {
    // Each letter's frame asks for one more, which updates the position of the
    // input method's window. 25 letters a second, faster than anyone types.
    let mut w = Window::new();
    for letter in 0..100 {
        let at = letter as f64 * 40.;
        assert_eq!(w.next(at), Next::Now, "letter {letter}");
        w.ran(at, 2.);
        let Next::After(wait) = w.next(at + 2.) else { panic!("letter {letter}'s second frame") };
        assert!(wait > ms(14.) && wait < ms(15.), "{wait:?}");
        w.ran(at + 16.7, 0.1);
    }
}

#[test]
fn an_animation_moves_to_the_link() {
    let mut w = Window::new();
    let mut at = 0.;
    for frame in 1..=3 {
        assert_ne!(w.next(at), Next::Link, "frame {frame}");
        w.ran(at, 3.);
        at += 16.7;
    }
    assert_eq!(w.next(at - 13.), Next::Link);
    // Nothing changed at a refresh: a later change is drawn at once again.
    w.pace.rest();
    assert_ne!(w.next(at), Next::Link);
    assert_eq!(w.next(at + 100.), Next::Now);
}

#[test]
fn frames_slower_than_the_display_move_to_the_link_too() {
    let mut w = Window::new();
    let mut at = 0.;
    for _ in 0..3 {
        w.ran(at, 30.);
        at += 30.;
    }
    assert_eq!(w.next(at), Next::Link);
}

#[test]
fn changes_within_a_refresh_share_a_frame() {
    let mut w = Window::new();
    w.ran(0., 1.);
    assert_eq!(w.next(5.), Next::After(REFRESH - ms(5.)));
    assert_eq!(w.next(17.), Next::Now);
}
