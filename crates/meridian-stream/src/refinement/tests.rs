use super::*;

const PERIOD: Duration = Duration::from_micros(11_111);
const FINEST: i32 = 12;
const EMPTY: usize = 300;
const QUICK: Duration = Duration::from_millis(3);

fn changed(at: Instant) -> Refinement {
    let mut refinement = Refinement::default();
    refinement.changed(at, PERIOD, 90);
    refinement
}

#[test]
fn a_change_is_refined_until_the_encoder_has_nothing_finer_to_add() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(Some(27), FINEST, 30_000, EMPTY, QUICK);
    let mut at = start + PERIOD * 2;
    for (quantizer, bytes) in [(30, 80), (24, 4000), (14, 24_000), (12, 2000)] {
        assert!(refinement.is_due(at), "{quantizer} {bytes}");
        refinement.refined(at);
        refinement.coded(Some(quantizer), FINEST, bytes, EMPTY, QUICK);
        at += PERIOD;
    }
    assert!(refinement.is_due(at));
    refinement.refined(at);
    refinement.coded(Some(12), FINEST, 90, EMPTY, QUICK);
    assert_eq!(refinement.next(), None);
}

#[test]
fn a_frame_with_nothing_left_to_add_is_not_refined() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(Some(FINEST), FINEST, 120, EMPTY, QUICK);
    assert_eq!(refinement.next(), None);
}

#[test]
fn refinements_go_a_quarter_refresh_after_frames_would_have() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(Some(30), FINEST, 30_000, EMPTY, QUICK);
    assert!(!refinement.is_due(start + PERIOD));
    assert_eq!(refinement.next(), Some(start + PERIOD + PERIOD / 4));
    refinement.refined(start + PERIOD + PERIOD / 2);
    assert_eq!(refinement.next(), Some(start + PERIOD * 2 + PERIOD / 4));
}

#[test]
fn a_refinement_running_late_moves_the_next_to_a_later_refresh() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(Some(30), FINEST, 30_000, EMPTY, QUICK);
    refinement.refined(start + PERIOD * 3);
    assert_eq!(refinement.next(), Some(start + PERIOD * 3 + PERIOD / 4));
}

#[test]
fn without_a_quantizer_pictures_with_nothing_in_them_finish_it() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(None, FINEST, 30_000, EMPTY, QUICK);
    for _ in 0..EMPTY_IN_A_ROW - 1 {
        refinement.coded(None, FINEST, 100, EMPTY, QUICK);
        assert!(refinement.next().is_some());
    }
    refinement.coded(None, FINEST, 100, EMPTY, QUICK);
    assert_eq!(refinement.next(), None);
}

#[test]
fn a_picture_at_the_finest_quantizer_no_smaller_than_the_one_before_finishes_it() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(Some(27), FINEST, 60_000, EMPTY, QUICK);
    for bytes in [66_000, 33_000, 19_000, 10_700] {
        refinement.coded(Some(FINEST), FINEST, bytes, EMPTY, QUICK);
        assert!(refinement.next().is_some(), "{bytes}");
    }
    refinement.coded(Some(FINEST), FINEST, 10_710, EMPTY, QUICK);
    assert_eq!(refinement.next(), None);
}

#[test]
fn nothing_is_refined_where_the_encoder_would_hold_up_the_next_frame() {
    let start = Instant::now();
    let mut refinement = changed(start);
    refinement.coded(Some(30), FINEST, 30_000, EMPTY, PERIOD * 4 / 5);
    assert_eq!(refinement.next(), None);
}

#[test]
fn it_gives_up_after_the_most_it_may() {
    let start = Instant::now();
    let mut refinement = Refinement::default();
    refinement.changed(start, PERIOD, 2);
    refinement.coded(Some(30), FINEST, 30_000, EMPTY, QUICK);
    for at in 1..=2 {
        assert!(refinement.next().is_some());
        refinement.refined(start + PERIOD * at * 2);
        refinement.coded(Some(30), FINEST, 30_000, EMPTY, QUICK);
    }
    assert_eq!(refinement.next(), None);
}
