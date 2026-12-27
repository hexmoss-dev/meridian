use std::rc::Rc;

use super::{MAX_TRACKED_NOTICES, Posted};
use crate::notify;

#[test]
fn hear_retries_after_error_and_stream_eof() {
    let mut running = meridian_loop::Loop::new().expect("loop");
    let posted = Rc::new(Posted::default());
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = Rc::clone(&done);
    let target = Rc::clone(&posted);
    meridian_loop::spawn(async move {
        target
            .hear_with(|| async {
                Err::<futures_util::stream::Empty<notify::Event>, _>(zbus::Error::Failure(
                    "not ready".into(),
                ))
            })
            .await;
        assert!(
            !target.hearing.get(),
            "hearing flag must reset when notify::follow fails"
        );

        target
            .hear_with(|| async { Ok(futures_util::stream::empty::<notify::Event>()) })
            .await;
        finished.set(true);
    });
    running.turn_until(|| done.get() && !posted.hearing.get());
    assert!(
        !posted.hearing.get(),
        "hearing flag must reset when the notification event stream ends"
    );
}

#[test]
fn record_prunes_dead_and_superseded_entries_and_enforces_cap() {
    let posted = Posted::default();
    let dead: std::rc::Weak<crate::program::Program> = std::rc::Weak::new();
    for id in 0..u32::try_from(MAX_TRACKED_NOTICES + 20).expect("fits u32") {
        posted
            .told
            .borrow_mut()
            .insert(id + 1, (dead.clone(), format!("n-{id}")));
    }
    posted.record(999, dead, "fresh".to_owned());
    assert_eq!(
        posted.told.borrow().len(),
        1,
        "dead weak entries must be pruned on record"
    );
    assert!(posted.told.borrow().contains_key(&999));
}
