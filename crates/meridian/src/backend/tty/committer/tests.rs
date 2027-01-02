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

#[test]
fn committer_notifies_done_only_when_opted_in_and_never_blocks_submit() {
    use std::sync::Barrier;

    let crtc: crtc::Handle = from_u32(42).expect("crtc handle");
    let (tx, rx) = calloop::channel::channel();
    let gate = Arc::new(Barrier::new(2));
    let worker_gate = Arc::clone(&gate);
    let order = Arc::new(Mutex::new(Vec::<bool>::new()));
    let worker_order = Arc::clone(&order);

    let committer = Committer::with_runner(
        Arc::new(move |_, how| {
            if how.modeset {
                worker_gate.wait();
            }
            worker_order.lock().expect("order lock").push(how.modeset);
            Ok(())
        }),
        crtc,
        tx,
    );

    // Normal commit (e.g. 120 Hz frame or cursor_off) sends zero Done wakeups.
    let first = committer
        .commit(Request::new(), Commit::default(), (), None)
        .expect("normal commit");
    committer.idle();
    assert!(committer.made_by(first).is_some());
    assert!(
        rx.try_recv().is_err(),
        "normal commits must not wake the main loop on success"
    );

    // Modeset turn_off with notify_done returns immediately while worker waits at barrier.
    let second = committer
        .commit_notifying(
            Request::new(),
            Commit {
                modeset: true,
                ..Commit::default()
            },
            (),
            None,
        )
        .expect("notifying commit");
    assert!(
        rx.try_recv().is_err(),
        "Done must not fire before the commit finishes"
    );
    gate.wait();
    committer.idle();

    match rx.try_recv() {
        Ok(CommitEvent::Done {
            crtc: got_crtc,
            serial,
        }) => {
            assert_eq!(got_crtc, crtc);
            assert_eq!(serial, second);
        }
        other => panic!("expected Done for serial {second}, got {}", other.is_ok()),
    }
    assert_eq!(*order.lock().expect("order lock"), vec![false, true]);
}

#[test]
fn committer_reports_failed_notifying_commit_with_serial_and_crtc() {
    let crtc: crtc::Handle = from_u32(77).expect("crtc handle");
    let (tx, rx) = calloop::channel::channel();
    let committer = Committer::with_runner(
        Arc::new(|_, _| {
            Err(KmsError::Call(
                "atomic commit",
                std::io::Error::from_raw_os_error(libc::EBUSY),
            ))
        }),
        crtc,
        tx,
    );

    let serial = committer
        .commit_notifying(
            Request::new(),
            Commit {
                modeset: true,
                ..Commit::default()
            },
            (),
            None,
        )
        .expect("queued notifying commit");
    committer.idle();

    match rx.try_recv() {
        Ok(CommitEvent::Failed(failed)) => {
            assert_eq!(failed.crtc, crtc);
            assert_eq!(failed.serial, serial);
            assert_eq!(failed.error.os_error(), Some(libc::EBUSY));
        }
        _ => panic!("expected Failed event for serial {serial}"),
    }
}

#[test]
fn idle_returns_only_after_commit_events_are_queued() {
    let crtc: crtc::Handle = from_u32(99).expect("crtc handle");
    let (tx, rx) = calloop::channel::channel();
    let committer = Committer::with_runner(
        Arc::new(|_, how| {
            if how.modeset {
                Ok(())
            } else {
                Err(KmsError::Call(
                    "atomic commit",
                    std::io::Error::from_raw_os_error(libc::EBUSY),
                ))
            }
        }),
        crtc,
        tx,
    );

    for step in 0..200_u32 {
        let modeset = step % 2 == 0;
        let serial = committer
            .commit_notifying(
                Request::new(),
                Commit {
                    modeset,
                    ..Commit::default()
                },
                (),
                None,
            )
            .expect("queued notifying commit");
        committer.idle();
        match (modeset, rx.try_recv()) {
            (
                true,
                Ok(CommitEvent::Done {
                    crtc: got,
                    serial: got_serial,
                }),
            ) => {
                assert_eq!(got, crtc);
                assert_eq!(got_serial, serial);
            }
            (false, Ok(CommitEvent::Failed(failed))) => {
                assert_eq!(failed.crtc, crtc);
                assert_eq!(failed.serial, serial);
                assert_eq!(failed.error.os_error(), Some(libc::EBUSY));
            }
            (_, other) => {
                panic!(
                    "step {step}: event must be queued before idle() returns, got {}",
                    other.is_ok()
                )
            }
        }
    }
}
