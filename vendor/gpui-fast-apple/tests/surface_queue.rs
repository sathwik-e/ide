//! After a late frame, a refresh is left out and the queue is short again.

#[path = "../src/fast/surface_queue.rs"]
mod surface_queue;

use std::collections::VecDeque;
use surface_queue::SurfaceQueue;

/// Runs `refreshes` refreshes with `late` more surfaces waiting than there
/// should be. Returns how many were left out.
fn left_out(refreshes: usize, late: usize, always: bool) -> usize {
    let mut queue = SurfaceQueue::default();
    let mut waiting: VecDeque<Box<dyn Fn()>> = VecDeque::new();
    for _ in 0..=late {
        waiting.push_back(Box::new(queue.present()));
    }
    let mut left_out = 0;
    for _ in 0..refreshes {
        if queue.leave_out() {
            left_out += 1;
        } else {
            waiting.push_back(Box::new(queue.present()));
        }
        // This refresh shows one, unless it always takes that long.
        if !always || waiting.len() > late + 1 {
            waiting.pop_front().unwrap()();
        }
    }
    left_out
}

#[test]
fn frames_shown_in_time_are_all_drawn() {
    assert_eq!(left_out(200, 0, false), 0);
}

#[test]
fn one_refresh_is_left_out_for_one_late_frame() {
    assert_eq!(left_out(200, 1, false), 1);
}

#[test]
fn a_full_queue_is_shortened_at_once() {
    // One so that frames needn't wait for surfaces, and later one for the delay.
    assert_eq!(left_out(20, 2, false), 1);
    assert_eq!(left_out(200, 2, false), 2);
}

#[test]
fn a_display_that_is_always_late_loses_few_refreshes() {
    let left_out = left_out(310, 1, true);
    assert!((9..=11).contains(&left_out), "{left_out}");
}

#[test]
fn a_window_whose_surfaces_are_never_reported_still_draws() {
    let mut queue = SurfaceQueue::default();
    for _ in 0..5 {
        drop(queue.present());
    }
    let drawn = (0..30).filter(|_| !queue.leave_out()).count();
    assert_eq!(drawn, 10);
    queue.present()();
    assert_eq!(queue.waiting(), 0);
    assert!(!queue.leave_out());
}
