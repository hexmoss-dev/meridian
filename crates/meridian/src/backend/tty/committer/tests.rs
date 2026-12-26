use meridian_kms::drm::control::from_u32;

use super::*;

fn hold(until: Instant, feed: &Arc<CursorFeed>) -> Hold {
    Hold {
        until,
        cursor: Some(CursorHold {
            plane: RawResourceHandle::new(31).expect("a handle"),
            x: from_u32(7).expect("a property"),
            y: from_u32(8).expect("a property"),
            feed: Arc::clone(feed),
        }),
    }
}

#[test]
fn a_held_commit_waits_for_its_time_and_puts_the_cursor_where_the_pointer_went_last() {
    let feed = Arc::new(CursorFeed::default());
    let until = Instant::now() + Duration::from_millis(5);
    let hold = hold(until, &feed);
    feed.hold();
    feed.moved(Point::from((10, 20)));
    feed.moved(Point::from((12, 21)));
    assert!(feed.waiting());
    hold.wait_and_move(&mut Request::new());
    assert!(Instant::now() >= until);
    assert!(!feed.waiting());
    let made = feed.take_made().expect("made");
    assert!(made.at >= until);
    assert_eq!(made.cursor, Some(Point::from((12, 21))));
    assert!(feed.take_made().is_none());
}

#[test]
fn a_held_commit_keeps_its_frame_s_cursor_where_the_pointer_did_not_move() {
    let feed = Arc::new(CursorFeed::default());
    feed.moved(Point::from((3, 4)));
    let hold = hold(Instant::now(), &feed);
    feed.hold();
    hold.wait_and_move(&mut Request::new());
    assert_eq!(feed.take_made().map(|made| made.cursor), Some(None));
}

#[test]
fn a_held_commit_refused_tells_of_nothing_made() {
    let feed = Arc::new(CursorFeed::default());
    let hold = hold(Instant::now(), &feed);
    feed.hold();
    feed.moved(Point::from((3, 4)));
    hold.wait_and_move(&mut Request::new());
    hold.forget();
    assert!(!feed.waiting());
    assert!(feed.take_made().is_none());
}

#[test]
fn timed_hold_without_cursor_waits_until_due_and_merges_with_cursor_hold() {
    let until = Instant::now() + Duration::from_millis(5);
    let timed = merge_hold(None, Some(until)).expect("timed hold without cursor");
    assert!(timed.cursor.is_none());
    timed.wait_and_move(&mut Request::new());
    assert!(Instant::now() >= until);

    let feed = Arc::new(CursorFeed::default());
    let earlier = Instant::now() + Duration::from_millis(2);
    let later = earlier + Duration::from_millis(4);
    let merged = merge_hold(Some(hold(earlier, &feed)), Some(later)).expect("merged hold");
    assert_eq!(merged.until, later);
    assert!(merged.cursor.is_some());

    let kept_cursor = merge_hold(Some(hold(later, &feed)), Some(earlier)).expect("merged hold");
    assert_eq!(kept_cursor.until, later);
    assert!(kept_cursor.cursor.is_some());
}
