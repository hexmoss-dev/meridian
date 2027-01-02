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
    let daemon: Rc<Daemon> = Daemon::start(bus.connect(), Store::open(&store_dir).expect("store"));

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

fn seed_quick_keyring(store: &Store, id: &str, password: &[u8]) {
    use crate::{
        crypto::{self, Kdf, Key},
        format::{self, Contents, Header},
    };

    const QUICK: Kdf = Kdf {
        memory_kib: 8,
        iterations: 1,
        lanes: 1,
    };
    let master = Key::random();
    let (salt, wrapped) = format::wrap(&master, password, QUICK).expect("wrap");
    let header = Header {
        kdf: QUICK,
        salt,
        wrapped,
        index_key: crypto::random(),
        label: "Login".to_owned(),
        created: 1,
        modified: 1,
        index: Vec::new(),
    };
    let contents = Contents {
        next_id: 1,
        items: Vec::new(),
    };
    let bytes = format::write(&header, &master, &contents);
    std::fs::write(store.path(id), bytes).expect("write quick keyring");
}

fn run_with_daemon<F, Fut>(seed_login_pw: Option<&[u8]>, body: F)
where
    F: FnOnce(Rc<Daemon>) -> Fut + 'static,
    Fut: std::future::Future<Output = ()> + 'static,
{
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = Bus::start(&dir.path().join("bus"));
    let address = bus.address().to_owned();
    let store_dir = dir.path().join("keyrings");
    if let Some(pw) = seed_login_pw {
        let seed_store = Store::open(&store_dir).expect("store");
        seed_quick_keyring(&seed_store, crate::service::LOGIN_ID, pw);
    }

    let mut main_loop = Loop::new().expect("main loop");
    meridian_loop::spawn(async move {
        let conn = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("connect");
        let daemon = Daemon::start(conn, Store::open(&store_dir).expect("store"));
        body(daemon).await;
        meridian_loop::quit();
    });
    main_loop.run().expect("run loop");
    drop(bus);
}

#[test]
fn unlock_slot_unlock_keyring_check_password_and_backoff_work() {
    use crate::{keyring::KeyringError, service::LOGIN_ID};

    run_with_daemon(Some(b"secret"), |daemon| async move {
        let (s1, s2) = (
            super::UnlockSlot::acquire(&daemon).expect("slot 1"),
            super::UnlockSlot::acquire(&daemon).expect("slot 2"),
        );
        assert!(super::UnlockSlot::acquire(&daemon).is_none());
        drop(s1);
        let s3 = super::UnlockSlot::acquire(&daemon).expect("slot 3 after drop");
        drop((s2, s3));

        for _ in 0..3 {
            let err = daemon
                .unlock_keyring(LOGIN_ID, Locked::from_slice(b"wrong"))
                .await
                .unwrap_err();
            assert!(matches!(err, KeyringError::WrongPassword));
        }
        assert_eq!(daemon.backoff(LOGIN_ID), Duration::from_secs(1));
        daemon
            .unlock_keyring(LOGIN_ID, Locked::from_slice(b"secret"))
            .await
            .expect("unlock");
        assert_eq!(daemon.backoff(LOGIN_ID), Duration::ZERO);

        for _ in 0..3 {
            let err = daemon
                .check_password(LOGIN_ID, Locked::from_slice(b"wrong"))
                .await
                .unwrap_err();
            assert!(matches!(err, KeyringError::WrongPassword));
        }
        assert_eq!(daemon.backoff(LOGIN_ID), Duration::from_secs(1));
        daemon
            .check_password(LOGIN_ID, Locked::from_slice(b"secret"))
            .await
            .expect("check_password");
        assert_eq!(daemon.backoff(LOGIN_ID), Duration::ZERO);
    });
}

#[test]
fn control_login_unlock_and_change_enforce_state_transitions() {
    use crate::{
        control::{self, Request},
        service::LOGIN_ID,
    };

    run_with_daemon(None, |daemon| async move {
        assert_eq!(daemon.control(Request::Start).await, control::DONE);
        assert_eq!(
            daemon
                .control(Request::Unlock(Locked::from_slice(b"pw")))
                .await,
            control::FAILED
        );
        assert_eq!(
            daemon
                .control(Request::Change {
                    old: Locked::from_slice(b"a"),
                    new: Locked::from_slice(b"b"),
                })
                .await,
            control::DONE
        );
        assert_eq!(
            daemon
                .control(Request::Login(Locked::from_slice(b"first")))
                .await,
            control::DONE
        );
        assert_eq!(
            daemon
                .control(Request::Unlock(Locked::from_slice(b"any")))
                .await,
            control::DONE
        );
        assert_eq!(
            daemon
                .control(Request::Change {
                    old: Locked::from_slice(b"wrong"),
                    new: Locked::from_slice(b"second"),
                })
                .await,
            control::WRONG_PASSWORD
        );

        daemon.with_keyring_mut(LOGIN_ID, crate::keyring::Keyring::lock);
        assert_eq!(
            daemon
                .control(Request::Login(Locked::from_slice(b"wrong")))
                .await,
            control::WRONG_PASSWORD
        );
        assert_eq!(
            daemon
                .control(Request::Unlock(Locked::from_slice(b"first")))
                .await,
            control::DONE
        );
    });
}
