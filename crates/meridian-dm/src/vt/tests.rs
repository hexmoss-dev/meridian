use std::{io::Read, sync::atomic::AtomicU32};

use super::*;

fn login_screen() -> (Arc<UnixStream>, UnixStream) {
    let (kept, other) = UnixStream::pair().unwrap();
    (Arc::new(kept), other)
}

fn ended(mut other: &UnixStream) -> bool {
    other
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    matches!(other.read(&mut [0; 1]), Ok(0))
}

#[test]
fn the_login_screen_ends_once_another_terminal_is_in_front() {
    let (kept, other) = login_screen();
    let front = Arc::new(AtomicU32::new(1));
    let read = Arc::clone(&front);
    let starting = Arc::new(AtomicBool::new(false));
    let left = watch_leaving(
        1,
        &kept,
        &starting,
        move || Ok(read.load(Ordering::Acquire)),
        || thread::sleep(Duration::from_millis(10)),
    );
    thread::sleep(Duration::from_millis(100));
    assert!(!left.load(Ordering::Acquire), "ended in front");
    front.store(2, Ordering::Release);
    assert!(ended(&other));
    assert!(left.load(Ordering::Acquire));
}

#[test]
fn a_session_it_started_coming_to_the_front_does_not_end_it() {
    let (kept, other) = login_screen();
    let starting = Arc::new(AtomicBool::new(true));
    let left = watch_leaving(
        1,
        &kept,
        &starting,
        || Ok(2),
        || thread::sleep(Duration::from_millis(10)),
    );
    thread::sleep(Duration::from_millis(100));
    assert!(!left.load(Ordering::Acquire));
    other.set_nonblocking(true).unwrap();
    assert_eq!(
        (&other).read(&mut [0; 1]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock,
        "the stream was shut"
    );
    // Started no session after all, the login screen goes as it is left.
    starting.store(false, Ordering::Release);
    other.set_nonblocking(false).unwrap();
    assert!(ended(&other));
}

#[test]
fn hand_over_skips_switching_when_session_ended_early() {
    let switched = AtomicBool::new(false);
    hand_over_with(
        Instant::now() + Duration::from_secs(1),
        Instant::now() + Duration::from_secs(5),
        || true,
        || false,
        || {},
        || {
            switched.store(true, Ordering::Release);
            Ok(())
        },
    )
    .expect("hand_over returns Ok");
    assert!(
        !switched.load(Ordering::Acquire),
        "must not switch to the session VT after the session already exited"
    );
}

#[test]
fn hand_over_switches_once_ready_and_taken() {
    let switched = AtomicBool::new(false);
    let now = Instant::now();
    hand_over_with(
        now,
        now + Duration::from_secs(5),
        || false,
        || true,
        || {},
        || {
            switched.store(true, Ordering::Release);
            Ok(())
        },
    )
    .expect("hand_over returns Ok");
    assert!(switched.load(Ordering::Acquire));
}
