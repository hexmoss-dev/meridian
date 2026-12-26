use super::{State, disconnected_sender};

#[test]
fn cookies_track_ownership_and_sender_exit() {
    let mut state = State::default();
    let (first, started) = state.add(":1.10".to_owned()).unwrap();
    assert!(started);
    let (second, started_again) = state.add(":1.10".to_owned()).unwrap();
    assert!(!started_again);
    assert_ne!(first, second);
    assert!(state.remove(first, ":1.99").is_err());
    assert!(!state.remove(first, ":1.10").unwrap());
    assert!(state.remove_sender(":1.10"));
    assert!(!state.remove_sender(":1.10"));
}

#[test]
fn releasing_well_known_name_keeps_unique_sender_inhibitions() {
    let mut state = State::default();
    let (cookie, started) = state.add(":1.42".to_owned()).unwrap();
    assert!(started);

    assert_eq!(
        disconnected_sender("org.mpris.MediaPlayer2.player", ":1.42", ""),
        None
    );
    assert_eq!(disconnected_sender(":1.42", ":1.42", ""), Some(":1.42"));
    assert_eq!(disconnected_sender(":1.42", ":1.42", ":1.99"), None);

    // Cookie remains intact after well-known name release and is dropped on disconnect.
    assert!(state.remove(cookie, ":1.99").is_err());
    assert!(state.remove_sender(":1.42"));
}

#[test]
fn overflow_reconciliation_prunes_only_disconnected_senders() {
    let mut state = State::default();
    let _ = state.add(":1.10".to_owned()).unwrap();
    let _ = state.add(":1.20".to_owned()).unwrap();

    let tracked = state.tracked_senders();
    let gone: Vec<String> = tracked
        .into_iter()
        .filter(|sender| sender == ":1.10")
        .collect();
    assert!(!state.prune_senders(&gone));
    assert_eq!(state.tracked_senders(), vec![":1.20".to_owned()]);

    assert!(state.prune_senders(&[":1.20".to_owned()]));
    assert_eq!(state.tracked_senders(), [""; 0]);
}

fn test_message(member: &str, sender: &str) -> zbus::Message {
    zbus::Message::method_call(super::PRIMARY_PATH, member)
        .expect("method call builder")
        .sender(sender)
        .expect("sender")
        .build(&())
        .expect("message")
}

fn allow_all() -> super::CallerAllowed {
    std::sync::Arc::new(|_| Box::pin(std::future::ready(true)))
}

#[test]
fn concurrent_inhibit_and_un_inhibit_keep_event_order() {
    use std::sync::{Arc, Barrier, atomic::AtomicBool};

    const ROUNDS: u32 = 5_000;
    let (shared, events_rx) = super::Shared::new(Arc::new(AtomicBool::new(false)), allow_all());
    let iface_inhibit = super::ScreenSaverIface(Arc::clone(&shared));
    let iface_release = super::ScreenSaverIface(Arc::clone(&shared));
    let start = Arc::new(Barrier::new(2));
    let finish = Arc::new(Barrier::new(2));
    let (peer_start, peer_finish) = (Arc::clone(&start), Arc::clone(&finish));

    let uninhibitor = std::thread::spawn(move || {
        let msg = test_message("UnInhibit", ":1.10");
        for round in 1..=ROUNDS {
            peer_start.wait();
            while iface_release.un_inhibit(msg.header(), round).is_err() {
                std::hint::spin_loop();
            }
            peer_finish.wait();
        }
    });

    let msg = test_message("Inhibit", ":1.10");
    for round in 1..=ROUNDS {
        start.wait();
        let cookie = iface_inhibit
            .inhibit(msg.header(), "video", "playback")
            .expect("inhibit succeeds");
        assert_eq!(cookie, round);
        finish.wait();

        let mut last = None;
        while let Ok(event) = events_rx.try_recv() {
            if let super::Event::Inhibited(on) = event {
                last = Some(on);
            }
        }
        assert_eq!(
            last,
            Some(false),
            "round {round} left final event {last:?} while entries are empty"
        );
    }
    uninhibitor.join().expect("uninhibitor thread exits");
}

#[test]
fn simulate_user_activity_coalesces_bursts_and_enforces_min_interval() {
    use std::{
        sync::{Arc, atomic::AtomicBool},
        time::{Duration, Instant},
    };

    let (shared, events_rx) = super::Shared::new(Arc::new(AtomicBool::new(false)), allow_all());
    let start = Instant::now();

    for _ in 0..100 {
        shared.request_activity_at(start);
    }
    let first = events_rx.try_recv().expect("first activity queued");
    assert_eq!(first, super::Event::Activity);
    assert!(events_rx.try_recv().is_err());

    // Even after the interval elapses, an undispatched activity stays coalesced.
    assert!(!shared.request_activity_at(start + Duration::from_secs(2)));
    assert_eq!(shared.clear_dispatched(first), super::Event::Activity);

    // Within ACTIVITY_MIN_INTERVAL after start, activity is dropped.
    assert!(!shared.request_activity_at(start + Duration::from_millis(500)));
    assert!(events_rx.try_recv().is_err());

    // Once ACTIVITY_MIN_INTERVAL elapses after dispatch, a second event queues.
    assert!(shared.request_activity_at(start + Duration::from_secs(1)));
    assert_eq!(events_rx.try_recv(), Ok(super::Event::Activity));
    assert!(events_rx.try_recv().is_err());
}

#[test]
fn lock_burst_coalesces_to_single_pending_event_and_channel_is_bounded() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let (shared, events_rx) = super::Shared::new(Arc::new(AtomicBool::new(false)), allow_all());
    let iface = super::ScreenSaverIface(Arc::clone(&shared));
    let msg = test_message("Lock", ":1.10");

    for _ in 0..100 {
        zbus::block_on(iface.lock(msg.header())).expect("lock allowed");
    }
    assert_eq!(events_rx.len(), 1);
    let event = events_rx.try_recv().expect("single lock event");
    assert_eq!(event, super::Event::Lock);
    assert!(events_rx.try_recv().is_err());
    assert_eq!(shared.clear_dispatched(event), super::Event::Lock);

    // Filling the bounded queue caps memory at MAX_EVENTS and records inhibit_dirty.
    for _ in 0..super::MAX_EVENTS + 16 {
        shared.emit_inhibited(true);
    }
    assert_eq!(events_rx.len(), super::MAX_EVENTS);
    assert!(shared.inhibit_dirty.load(Ordering::Acquire));
}

#[test]
fn simulate_user_activity_is_ignored_while_locked_and_rate_limited() {
    use std::sync::{Arc, atomic::AtomicBool};

    let locked = Arc::new(AtomicBool::new(true));
    let (shared, events_rx) = super::Shared::new(Arc::clone(&locked), allow_all());
    let iface = super::ScreenSaverIface(shared);
    let msg = test_message("SimulateUserActivity", ":1.10");

    zbus::block_on(iface.simulate_user_activity(msg.header())).expect("unsandboxed allowed");
    assert!(
        events_rx.try_recv().is_err(),
        "SimulateUserActivity must be ignored while locked"
    );

    locked.store(false, std::sync::atomic::Ordering::Release);
    zbus::block_on(iface.simulate_user_activity(msg.header())).expect("first allowed");
    zbus::block_on(iface.simulate_user_activity(msg.header())).expect("second rate-limited ok");
    assert_eq!(events_rx.try_recv().ok(), Some(super::Event::Activity));
    assert!(
        events_rx.try_recv().is_err(),
        "second immediate SimulateUserActivity must be rate-limited"
    );
}

#[test]
fn sandboxed_caller_is_denied_lock_and_activity() {
    use std::sync::{Arc, atomic::AtomicBool};

    let (shared, events_rx) = super::Shared::new(
        Arc::new(AtomicBool::new(false)),
        Arc::new(|sender| Box::pin(std::future::ready(sender == ":1.trusted"))),
    );
    let iface = super::ScreenSaverIface(shared);

    let sandboxed_lock = test_message("Lock", ":1.sandboxed");
    assert!(matches!(
        zbus::block_on(iface.lock(sandboxed_lock.header())),
        Err(zbus::fdo::Error::AccessDenied(_))
    ));
    let sandboxed_activity = test_message("SimulateUserActivity", ":1.sandboxed");
    assert!(matches!(
        zbus::block_on(iface.simulate_user_activity(sandboxed_activity.header())),
        Err(zbus::fdo::Error::AccessDenied(_))
    ));
    assert!(events_rx.try_recv().is_err());

    let trusted_lock = test_message("Lock", ":1.trusted");
    zbus::block_on(iface.lock(trusted_lock.header())).expect("trusted lock allowed");
    assert_eq!(events_rx.try_recv().ok(), Some(super::Event::Lock));
}

#[test]
fn poisoned_mutex_recovers_without_panicking() {
    use std::sync::{Arc, atomic::AtomicBool};

    let (shared, _events_rx) = super::Shared::new(Arc::new(AtomicBool::new(false)), allow_all());
    let poison_target = Arc::clone(&shared);
    let _ = std::thread::spawn(move || {
        let _guard = poison_target.state.lock().unwrap();
        panic!("poison mutex");
    })
    .join();

    let cookie = shared.add(":1.50".to_owned()).expect("add recovers poison");
    assert!(shared.is_inhibited());
    shared
        .remove(cookie, ":1.50")
        .expect("remove recovers poison");
    assert!(!shared.is_inhibited());
    shared.remove_sender(":1.50");
    shared.prune_senders(&[":1.50".to_owned()]);
}
