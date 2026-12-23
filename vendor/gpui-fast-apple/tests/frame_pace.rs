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
    fn drew(&mut self, at: f64, took: f64) {
        self.pace.drew(self.start + ms(at), self.start + ms(at + took), REFRESH);
    }
    fn nothing(&mut self, at: f64, again: bool) {
        self.pace.drew_nothing(self.start + ms(at), again);
    }
}

#[test]
fn typed_letters_are_drawn_at_once_without_the_link() {
    // After each letter GPUI asks for two more frames that draw nothing: one
    // for the position of the input method's window, one to find out that
    // nothing is left. Up to key repeat at its fastest.
    for every in [200., 80., 50., 40., 34.] {
        let mut w = Window::new();
        for letter in 0..100 {
            let at = letter as f64 * every;
            assert_eq!(w.next(at), Next::Now, "letter {letter}, every {every} ms");
            w.drew(at, 3.);
            let Next::After(wait) = w.next(at + 3.) else { panic!("letter {letter}, every {every} ms") };
            assert!(wait > ms(13.) && wait < ms(14.), "{wait:?}");
            w.nothing(at + 16.7, true);
            assert_ne!(w.next(at + 16.8), Next::Link);
            w.nothing(at + 33.4, false);
        }
    }
}

#[test]
fn a_frame_that_is_held_back_is_asked_for_once_a_refresh() {
    // GPUI draws at 30 frames a second to save power, and says "later" at the
    // refreshes in between.
    let mut w = Window::new();
    w.drew(0., 3.);
    for refresh in 1..20 {
        let at = refresh as f64 * 8.4 + 20.;
        w.nothing(at, true);
        assert_eq!(w.next(at + 0.4), Next::After(REFRESH - ms(0.4)), "refresh {refresh}");
    }
}

#[test]
fn an_animation_moves_to_the_link() {
    let mut w = Window::new();
    let mut at = 0.;
    for frame in 1..=3 {
        assert_ne!(w.next(at), Next::Link, "frame {frame}");
        w.drew(at, 3.);
        at += 16.7;
    }
    assert_eq!(w.next(at - 13.), Next::Link);
    // Nothing changed at a refresh: a later change is drawn at once again.
    w.pace.rest();
    assert_ne!(w.next(at), Next::Link);
    assert_eq!(w.next(at + 100.), Next::Now);
}

#[test]
fn a_key_does_not_wait_for_the_frame_before_it() {
    let mut w = Window::new();
    // Something else is drawn, and a key comes 2 ms later.
    w.drew(0., 1.);
    assert!(matches!(w.next(2.), Next::After(_)));
    w.pace.typed(w.start + ms(2.));
    assert_eq!(w.next(2.5), Next::Now);
    w.drew(2.5, 1.);
    // What follows it waits its turn, and so does a second key that soon.
    assert!(matches!(w.next(4.), Next::After(_)));
    w.pace.typed(w.start + ms(5.));
    assert_eq!(w.next(5.), Next::After(REFRESH - ms(2.5)));
    assert_eq!(w.next(19.5), Next::Now);
}

#[test]
fn only_frames_ahead_of_the_refresh_interval_are_early() {
    let mut w = Window::new();
    assert!(!w.pace.is_early(w.start, REFRESH));
    w.drew(0., 1.);
    assert!(w.pace.is_early(w.start + ms(5.), REFRESH));
    assert!(!w.pace.is_early(w.start + REFRESH - ms(0.5), REFRESH));
}

#[test]
fn frames_while_typing_follow_one_another_too() {
    // By the clock, not the link. With too many surfaces waiting one of them
    // is left out, or each letter's frame would wait for one until a pause.
    let mut w = Window::new();
    assert!(!w.pace.follows(w.start, REFRESH));
    w.pace.typed(w.start);
    w.drew(0., 1.);
    assert_ne!(w.next(17.), Next::Link);
    assert!(w.pace.follows(w.start + ms(17.), REFRESH));
    assert!(!w.pace.follows(w.start + ms(40.), REFRESH));
}

#[test]
fn a_key_that_cannot_be_drawn_yet_asks_once_a_refresh() {
    let mut w = Window::new();
    w.drew(0., 1.);
    w.pace.typed(w.start + ms(2.));
    assert_eq!(w.next(2.), Next::Now);
    // No surface is free, or frames are held back to save power.
    w.nothing(2., true);
    assert_eq!(w.next(2.), Next::After(REFRESH));
}

#[test]
fn frames_that_follow_letters_are_no_animation() {
    // Three or four frames per letter, 50 ms apart: never a pause between them.
    let mut w = Window::new();
    let mut at = 0.;
    for letter in 0..40 {
        w.pace.typed(w.start + ms(at));
        for frame in 0..3 {
            assert_ne!(w.next(at), Next::Link, "letter {letter}, frame {frame}");
            w.drew(at, 1.);
            at += 16.7;
        }
    }
    // An animation goes on after the last letter: it gets the link, later.
    for _ in 0..16 {
        w.drew(at, 1.);
        at += 16.7;
    }
    assert_eq!(w.next(at - 15.), Next::Link);
}

#[test]
fn frames_slower_than_the_display_move_to_the_link_too() {
    let mut w = Window::new();
    let mut at = 0.;
    for _ in 0..3 {
        w.drew(at, 30.);
        at += 30.;
    }
    assert_eq!(w.next(at), Next::Link);
}

#[test]
fn changes_within_a_refresh_share_a_frame() {
    let mut w = Window::new();
    w.drew(0., 1.);
    assert_eq!(w.next(5.), Next::After(REFRESH - ms(5.)));
    assert_eq!(w.next(17.), Next::Now);
}

#[test]
fn a_resize_step_is_a_frame_of_its_refresh() {
    let mut w = Window::new();
    let (began, ended) = (w.start + ms(100.), w.start + ms(104.));
    w.pace.drew_directly(began, ended);
    assert_eq!(w.next(104.), Next::After(REFRESH - ms(4.)));
}
