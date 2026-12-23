//! After a late frame, a refresh is left out and the queue is short again.

#[path = "../src/fast/surface_queue.rs"]
mod surface_queue;

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use surface_queue::SurfaceQueue;

const REFRESH: Duration = Duration::from_micros(16_667);

/// Runs `refreshes` refreshes with `late` more surfaces waiting than there
/// should be. Returns how many were left out.
fn left_out(refreshes: u32, late: usize) -> usize {
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    queue.present()();
    let mut waiting: VecDeque<Box<dyn Fn()>> = VecDeque::new();
    for _ in 0..=late {
        waiting.push_back(Box::new(queue.present()));
    }
    let mut left_out = 0;
    for refresh in 0..refreshes {
        // This refresh shows one.
        if refresh > 0 {
            waiting.pop_front().unwrap()();
        }
        if queue.leave_out(start + REFRESH * refresh, true) {
            left_out += 1;
        } else {
            waiting.push_back(Box::new(queue.present()));
        }
    }
    left_out
}

#[test]
fn frames_shown_in_time_are_all_drawn() {
    assert_eq!(left_out(200, 0), 0);
}

#[test]
fn one_refresh_is_left_out_for_one_late_frame() {
    assert_eq!(left_out(200, 1), 1);
}

#[test]
fn a_full_queue_is_shortened_at_once() {
    // One so that frames needn't wait for surfaces, and later one for the delay.
    assert_eq!(left_out(20, 2), 1);
    assert_eq!(left_out(200, 2), 2);
}

#[test]
fn a_display_that_is_always_late_loses_ever_fewer_refreshes() {
    // Each surface shows a refresh later than it should, whatever is left
    // out. 35 seconds of scrolling.
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    queue.present()();
    let mut on_their_way: VecDeque<Option<Box<dyn Fn()>>> = VecDeque::from([None, None, None]);
    let mut left_out = Vec::new();
    for refresh in 0..2100 {
        if let Some(shown) = on_their_way.pop_front().unwrap() {
            shown();
        }
        if queue.leave_out(start + REFRESH * refresh, true) {
            left_out.push(refresh);
            on_their_way.push_back(None);
        } else {
            on_their_way.push_back(Some(Box::new(queue.present())));
        }
    }
    assert!((5..=8).contains(&left_out.len()), "{left_out:?}");
    assert!(left_out.windows(3).all(|w| w[2] - w[1] >= w[1] - w[0]), "{left_out:?}");
}

#[test]
fn a_window_whose_surfaces_are_never_reported_draws_all_frames() {
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    for refresh in 0..60 {
        assert!(!queue.leave_out(start + REFRESH * refresh, true), "refresh {refresh}");
        drop(queue.present());
    }
}

/// The window server shows one surface and then takes none. Returns the
/// refreshes at which a frame was drawn all the same.
fn drawn_while_stuck(in_a_row: bool) -> Vec<u32> {
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    queue.present()();
    (0..60)
        .filter(|refresh| {
            let draws = !queue.leave_out(start + REFRESH * *refresh, in_a_row);
            if draws {
                drop(queue.present());
            }
            draws
        })
        .collect()
}

#[test]
fn no_frame_waits_for_a_surface_that_nobody_gives_back() {
    // The layer has three: the one on screen and two more. After those, a
    // quarter of a second goes by in which the window can hear it is hidden.
    for in_a_row in [true, false] {
        let drawn = drawn_while_stuck(in_a_row);
        assert_eq!(drawn[..2], [0, 1]);
        assert!(drawn[2] >= 16, "{drawn:?}");
    }
}

#[test]
fn a_window_that_gets_stuck_after_a_late_frame_is_noticed_too() {
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    let mut waiting: VecDeque<Box<dyn Fn()>> = VecDeque::new();
    for _ in 0..3 {
        waiting.push_back(Box::new(queue.present()));
    }
    let mut drawn = Vec::new();
    for refresh in 0..40 {
        // Shows one at each refresh until the tenth.
        if refresh < 10
            && let Some(shown) = waiting.pop_front()
        {
            shown();
        }
        if !queue.leave_out(start + REFRESH * refresh, true) {
            waiting.push_back(Box::new(queue.present()));
            drawn.push(refresh);
        }
    }
    assert!(drawn.iter().filter(|r| (10..25).contains(*r)).count() <= 1, "{drawn:?}");
}

#[test]
fn a_frame_that_gets_ahead_is_drawn_while_a_surface_is_free() {
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    queue.present()();
    let first = queue.present();
    assert!(!queue.leave_out(start, false));
    let second = queue.present();
    // A key a few milliseconds later: neither has been shown, one is free.
    assert!(!queue.leave_out_early());
    let third = queue.present();
    // Now none is.
    assert!(queue.leave_out_early());
    // The refresh after that isn't taken for a stuck display.
    first();
    second();
    assert!(!queue.leave_out(start + REFRESH, false));
    third();
}

#[test]
fn a_frame_that_gets_ahead_does_not_wait_on_a_stuck_display() {
    let mut queue = SurfaceQueue::default();
    let start = Instant::now();
    queue.present()();
    let _never = (queue.present(), queue.present());
    queue.leave_out(start, false);
    assert!(queue.leave_out(start + REFRESH, false));
    assert!(queue.leave_out_early());
}

#[test]
fn a_window_that_shows_again_draws_at_once() {
    let mut queue = SurfaceQueue::default();
    let now = Instant::now();
    queue.present()();
    assert!(!queue.leave_out(now, true));
    drop(queue.present());
    drop(queue.present());
    assert!(queue.leave_out(now + REFRESH, true));
    queue.restart();
    assert_eq!(queue.waiting(), 0);
    assert!(!queue.leave_out(now + REFRESH * 2, true));
}
