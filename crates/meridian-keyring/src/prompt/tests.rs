use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use zbus::{Connection, interface};

use super::{Action, Prompt, start_over, start_over_with};
use crate::{
    keyring::Keyring,
    prompter::NAME as PROMPTER_NAME,
    service::{Daemon, LOGIN_ID},
    store::Store,
    sys::Locked,
};

struct SilentPrompter {
    begun: Arc<Mutex<Vec<String>>>,
    stopped: Arc<Mutex<Vec<String>>>,
}

#[interface(name = "org.gnome.keyring.internal.Prompter")]
impl SilentPrompter {
    fn begin_prompting(&self, callback: zbus::zvariant::OwnedObjectPath) {
        self.begun
            .lock()
            .unwrap()
            .push(callback.into_inner().to_string());
    }

    fn stop_prompting(&self, callback: zbus::zvariant::OwnedObjectPath) {
        self.stopped
            .lock()
            .unwrap()
            .push(callback.into_inner().to_string());
    }
}

#[test]
fn start_over_restores_login_keyring_and_password_when_save_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(&dir.path().join("bus"));
    let address = bus.address().to_owned();
    let store_dir = dir.path().join("keyrings");

    let mut main_loop = meridian_loop::Loop::new().expect("main loop");
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .expect("bus address")
            .build()
            .await
            .expect("connect");
        let store = Store::open(&store_dir).expect("open store");
        let login_path = store.path(LOGIN_ID);
        let initial_pw = Locked::from_slice(b"old-secret");
        let existing = Keyring::create(
            LOGIN_ID.to_owned(),
            login_path.clone(),
            "Login".to_owned(),
            &initial_pw,
        )
        .expect("create login keyring");
        store.save(&existing).expect("save initial login keyring");
        drop(existing);

        let daemon = Daemon::start(connection, store);
        daemon
            .login_password
            .replace(Some(Locked::from_slice(b"new-secret")));

        let outcome = start_over_with(&daemon, async |_| {
            Err(std::io::Error::other("simulated save failure"))
        })
        .await;
        assert!(outcome.is_err(), "start_over should fail when save fails");
        assert!(
            login_path.is_file(),
            "original login.keyring must be restored after failed start_over"
        );
        assert!(
            daemon.has_keyring(LOGIN_ID),
            "login keyring must remain registered after failed start_over"
        );
        assert_eq!(
            daemon.login_password.borrow().as_deref(),
            Some(b"new-secret".as_slice()),
            "login_password must not be lost when start_over fails"
        );

        start_over(&daemon)
            .await
            .expect("start_over succeeds once save path is writable");
        assert!(daemon.has_keyring(LOGIN_ID));
        assert!(daemon.login_password.borrow().is_none());
        meridian_loop::quit();
    });
    main_loop.run().expect("run loop");
}

#[test]
fn dismiss_cancels_prompt_while_begin_prompting_waits_for_ready() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(&dir.path().join("bus"));
    let address = bus.address().to_owned();
    let store_dir = dir.path().join("keyrings");
    let begun = Arc::new(Mutex::new(Vec::new()));
    let stopped = Arc::new(Mutex::new(Vec::new()));

    let mut main_loop = meridian_loop::Loop::new().expect("main loop");
    let begun_check = Arc::clone(&begun);
    let stopped_check = Arc::clone(&stopped);
    meridian_loop::spawn(async move {
        let _prompter_conn: Connection = zbus::connection::Builder::address(address.as_str())
            .expect("bus address")
            .name(PROMPTER_NAME)
            .expect("prompter name")
            .serve_at(
                "/org/gnome/keyring/Prompter",
                SilentPrompter {
                    begun: Arc::clone(&begun_check),
                    stopped: Arc::clone(&stopped_check),
                },
            )
            .expect("serve prompter")
            .build()
            .await
            .expect("connect prompter");
        let connection = zbus::connection::Builder::address(address.as_str())
            .expect("bus address")
            .build()
            .await
            .expect("connect daemon");
        let store = Store::open(&store_dir).expect("open store");
        let daemon = Daemon::start(connection, store);
        let prompt = Prompt::new(
            "/org/freedesktop/secrets/prompt/p1".to_owned(),
            ":1.99".to_owned(),
            Action::Unlock {
                ids: vec![LOGIN_ID.to_owned()],
                objects: Vec::new(),
            },
        );
        prompt.start(&daemon);
        for _ in 0..50 {
            if !begun_check.lock().unwrap().is_empty() {
                break;
            }
            meridian_loop::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !begun_check.lock().unwrap().is_empty(),
            "BeginPrompting should have been called"
        );
        prompt.dismiss(&daemon);
        for _ in 0..50 {
            if !stopped_check.lock().unwrap().is_empty() {
                break;
            }
            meridian_loop::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            stopped_check.lock().unwrap().len(),
            1,
            "dismissing during BeginPrompting must send StopPrompting and cancel begin"
        );

        let stopper_slot = std::cell::RefCell::default();
        let cancelled = std::cell::Cell::new(false);
        let timed_out = crate::prompter::Prompter::begin_within(
            &daemon,
            daemon.fresh_number(),
            Some(&stopper_slot),
            Some(&cancelled),
            Duration::from_millis(50),
        )
        .await;
        assert!(
            matches!(timed_out, Err(crate::prompter::PrompterError::Stopped)),
            "begin_within must time out when the prompter never sends PromptReady"
        );
        meridian_loop::quit();
    });
    main_loop.run().expect("run loop");
}
