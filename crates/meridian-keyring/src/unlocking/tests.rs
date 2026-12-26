use std::{rc::Rc, time::Duration};

use meridian_loop::Loop;
use meridian_testing::Bus;

use crate::{
    service::{ChangeError, Daemon},
    store::Store,
    sys::Locked,
};

#[test]
fn wrong_passwords_wait_longer_each_time_up_to_half_a_minute() {
    let waits: Vec<u64> = (0..10)
        .map(|failures| super::backoff(failures).as_secs())
        .collect();
    assert_eq!(waits, [0, 0, 0, 1, 2, 4, 8, 16, 30, 30]);
    assert_eq!(super::backoff(u32::MAX), Duration::from_secs(30));
}

#[test]
fn create_keyring_and_rewrap_respect_unlock_slot_cap() {
    let _looping = Loop::new().expect("event loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let bus_dir = dir.path().join("bus");
    let store_dir = dir.path().join("keyrings");
    std::fs::create_dir(&bus_dir).expect("bus dir");
    let bus = Bus::start(&bus_dir);
    let daemon: Rc<Daemon> = Daemon::start(
        bus.connect().inner().clone(),
        Store::open(&store_dir).expect("store"),
    );

    daemon.unlocking.set(super::MAX_CONCURRENT_UNLOCKS);
    let create = zbus::block_on(daemon.create_keyring(
        "extra".to_owned(),
        "Extra".to_owned(),
        Locked::from_slice(b"pw"),
    ));
    assert!(matches!(create, Err(ChangeError::Busy)));

    let rewrap = zbus::block_on(daemon.rewrap("session", Locked::from_slice(b"pw")));
    assert!(matches!(rewrap, Err(ChangeError::Busy)));
}
