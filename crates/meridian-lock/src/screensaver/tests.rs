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

#[test]
fn concurrent_inhibit_and_un_inhibit_keep_event_order() {
    use std::sync::{Arc, Barrier, Mutex, atomic::AtomicBool};

    const ROUNDS: u32 = 5_000;
    let (events_tx, events_rx) = async_channel::unbounded();
    let shared = Arc::new(super::Shared {
        state: Mutex::default(),
        locked: Arc::new(AtomicBool::new(false)),
        events: events_tx,
    });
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
