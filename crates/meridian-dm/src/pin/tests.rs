use std::{
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicBool, Ordering},
};

use super::*;

const UID: u32 = 1000;

fn secret(text: &str) -> Zeroizing<String> {
    Zeroizing::new(text.to_owned())
}

fn right(_: &str, password: &str) -> bool {
    password == "hunter2"
}

fn ask(pins: &Pins, request: Request) -> Reply {
    pins.answer(UID, "ada", request, right)
}

fn set(pins: &Pins, pin: &str) -> Reply {
    ask(
        pins,
        Request::Set {
            password: secret("hunter2"),
            pin: secret(pin),
        },
    )
}

fn check(pins: &Pins, pin: &str) -> Reply {
    ask(pins, Request::Check { pin: secret(pin) })
}

#[test]
fn a_pin_set_with_the_password_unlocks_and_another_does_not() {
    let directory = tempfile::tempdir().unwrap();
    let pins = Pins::new(directory.path().join("pins"));
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: None,
            left: 0
        }
    );
    assert_eq!(check(&pins, "1234"), Reply::Spent);
    assert_eq!(set(&pins, "4711"), Reply::Done);
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: Some(4),
            left: TRIES
        }
    );
    assert_eq!(check(&pins, "4711"), Reply::Right);
    assert_eq!(check(&pins, "4712"), Reply::Wrong { left: TRIES - 1 });
    assert_eq!(check(&pins, "4711"), Reply::Right);
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: Some(4),
            left: TRIES
        }
    );
}

#[test]
fn after_five_wrong_ones_only_the_password_lets_it_be_tried_again() {
    let directory = tempfile::tempdir().unwrap();
    let pins = Pins::new(directory.path());
    assert_eq!(set(&pins, "4711"), Reply::Done);
    for left in (1..TRIES).rev() {
        assert_eq!(check(&pins, "0000"), Reply::Wrong { left });
    }
    assert_eq!(check(&pins, "0000"), Reply::Spent);
    assert_eq!(
        check(&pins, "4711"),
        Reply::Spent,
        "the right one after all"
    );
    let reset = |password: &str| {
        ask(
            &pins,
            Request::Reset {
                password: secret(password),
            },
        )
    };
    assert_eq!(reset("guess"), Reply::WrongPassword);
    assert_eq!(check(&pins, "4711"), Reply::Spent);
    assert_eq!(reset("hunter2"), Reply::Done);
    assert_eq!(check(&pins, "4711"), Reply::Right);
}

#[test]
fn setting_and_removing_take_the_password_and_a_pin_of_four_to_twelve_digits() {
    let directory = tempfile::tempdir().unwrap();
    let pins = Pins::new(directory.path());
    for pin in ["123", "1234567890123", "12a4", "١٢٣٤", ""] {
        assert_eq!(set(&pins, pin), Reply::Invalid, "{pin:?}");
    }
    let wrongly = Request::Set {
        password: secret("guess"),
        pin: secret("4711"),
    };
    assert_eq!(ask(&pins, wrongly), Reply::WrongPassword);
    assert_eq!(check(&pins, "4711"), Reply::Spent);
    assert_eq!(set(&pins, "123456789012"), Reply::Done);
    let remove = |password: &str| {
        ask(
            &pins,
            Request::Remove {
                password: secret(password),
            },
        )
    };
    assert_eq!(remove("guess"), Reply::WrongPassword);
    assert_eq!(check(&pins, "123456789012"), Reply::Right);
    assert_eq!(remove("hunter2"), Reply::Done);
    assert_eq!(check(&pins, "123456789012"), Reply::Spent);
}

#[test]
fn a_pin_is_kept_hashed_for_root_alone() {
    let directory = tempfile::tempdir().unwrap();
    let pins = Pins::new(directory.path().join("pins"));
    assert_eq!(set(&pins, "4711"), Reply::Done);
    let file = directory.path().join("pins").join(UID.to_string());
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&directory.path().join("pins")), 0o700);
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("4711"), "{text}");
    assert!(
        !directory.path().join("pins").join("1000.new").exists(),
        "the file written along the way left behind"
    );
}

#[test]
fn each_uid_has_its_own() {
    let directory = tempfile::tempdir().unwrap();
    let pins = Pins::new(directory.path());
    assert_eq!(set(&pins, "4711"), Reply::Done);
    let other = pins.answer(
        UID + 1,
        "bob",
        Request::Check {
            pin: secret("4711"),
        },
        right,
    );
    assert_eq!(other, Reply::Spent);
}

#[test]
fn the_socket_answers_for_the_caller_s_own_uid() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("pin");
    let listener = UnixListener::bind(&socket).unwrap();
    let pins = Pins::new(directory.path().join("pins"));
    let me = own_uid();
    thread::spawn(move || {
        serve(
            &listener,
            &pins,
            move |uid| (uid == me).then(|| "me".to_owned()),
            right,
        );
    });
    let ask = |request: &Request| {
        let stream = UnixStream::connect(&socket).unwrap();
        protocol::send(&mut &stream, request).unwrap();
        protocol::receive::<Reply>(&mut BufReader::new(&stream))
            .unwrap()
            .unwrap()
    };
    let set = Request::Set {
        password: secret("hunter2"),
        pin: secret("4711"),
    };
    assert_eq!(ask(&set), Reply::Done);
    assert_eq!(
        ask(&Request::Check {
            pin: secret("4711")
        }),
        Reply::Right
    );
    assert!(directory.path().join("pins").join(me.to_string()).is_file());
    // A line past the limit is never read whole.
    let stream = UnixStream::connect(&socket).unwrap();
    let long = vec![b'x'; 64 * 1024];
    let _ = (&stream).write_all(&long);
    let _ = (&stream).write_all(b"\n");
    assert_eq!(
        ask(&Request::Check {
            pin: secret("4711")
        }),
        Reply::Right
    );
}

fn own_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

#[test]
fn non_login_uid_is_rejected_before_reading() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let socket = directory.path().join("pin");
    let listener = UnixListener::bind(&socket).expect("listener binds");
    let pins = Pins::new(directory.path().join("pins"));
    thread::spawn(move || {
        serve(&listener, &pins, |_| None, right);
    });

    let stream = UnixStream::connect(&socket).expect("client connects");
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout sets");
    let reply = protocol::receive::<Reply>(&mut BufReader::new(&stream))
        .expect("non-login caller must receive an immediate refusal without sending bytes");
    assert!(
        matches!(reply, Some(Reply::Failed { .. })),
        "expected Failed refusal, got {reply:?}"
    );
}

#[test]
fn idle_connection_does_not_starve_other_pin_requests() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let socket = directory.path().join("pin");
    let listener = UnixListener::bind(&socket).expect("listener binds");
    let pins = Pins::new(directory.path().join("pins"));
    let me = own_uid();
    thread::spawn(move || {
        serve(
            &listener,
            &pins,
            move |uid| (uid == me).then(|| "me".to_owned()),
            right,
        );
    });

    let _idle = UnixStream::connect(&socket).expect("idle client connects");
    thread::sleep(Duration::from_millis(50));

    let client = UnixStream::connect(&socket).expect("second client connects");
    client
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout sets");
    protocol::send(&mut &client, &Request::State).expect("State sends");
    let reply = protocol::receive::<Reply>(&mut BufReader::new(&client))
        .expect("State must not be starved by an idle connection");
    assert_eq!(
        reply,
        Some(Reply::State {
            length: None,
            left: 0,
        })
    );
}

#[test]
fn per_uid_limit_rejects_excess_connections_and_releases_on_close() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let socket = directory.path().join("pin");
    let listener = UnixListener::bind(&socket).expect("listener binds");
    let pins = Pins::new(directory.path().join("pins"));
    let me = own_uid();
    thread::spawn(move || {
        serve(
            &listener,
            &pins,
            move |uid| (uid == me).then(|| "me".to_owned()),
            right,
        );
    });

    let mut held: Vec<UnixStream> = (0..MAX_REQUESTS_PER_UID)
        .map(|_| UnixStream::connect(&socket).expect("idle client connects"))
        .collect();
    thread::sleep(Duration::from_millis(50));

    let extra = UnixStream::connect(&socket).expect("extra client connects");
    extra
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout sets");
    let refused = protocol::receive::<Reply>(&mut BufReader::new(&extra))
        .expect("excess connection must be refused promptly");
    assert!(
        matches!(refused, Some(Reply::Failed { .. })),
        "expected concurrency refusal, got {refused:?}"
    );

    held.pop();
    thread::sleep(Duration::from_millis(50));

    let client = UnixStream::connect(&socket).expect("client connects after slot freed");
    client
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout sets");
    protocol::send(&mut &client, &Request::State).expect("State sends");
    let reply = protocol::receive::<Reply>(&mut BufReader::new(&client))
        .expect("State succeeds once a slot is released");
    assert_eq!(
        reply,
        Some(Reply::State {
            length: None,
            left: 0,
        })
    );
}

fn assert_unwritable_counts_attempts(mut check_pin: impl FnMut(&str) -> Reply) {
    let check_correct = check_pin("123456");
    let check_wrong = check_pin("000000");
    for _ in 2..TRIES {
        let reply = check_pin("000000");
        assert!(matches!(reply, Reply::Failed { .. }), "{reply:?}");
    }
    let spent = check_pin("123456");
    assert!(
        matches!(check_correct, Reply::Failed { .. }),
        "unwritable store must not confirm correct PIN: {check_correct:?}"
    );
    assert!(
        matches!(check_wrong, Reply::Failed { .. }),
        "expected Failed on unwritable store: {check_wrong:?}"
    );
    assert_eq!(spent, Reply::Spent);
}

#[test]
fn unwritable_store_does_not_leak_correct_pin_and_counts_attempts() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let store = directory.path().join("pins");
    let pins = Pins::new(&store);
    assert_eq!(
        pins.answer(
            1000,
            "me",
            Request::Set {
                password: secret("pw"),
                pin: secret("123456"),
            },
            |_, _| true,
        ),
        Reply::Done
    );
    let lock = pins.uid_lock(1000);
    assert_unwritable_counts_attempts(|pin| {
        pins.check_pin_with(1000, pin, &lock, |_| {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        })
    });

    if !rustix::process::geteuid().is_root() {
        let os_directory = tempfile::tempdir().expect("tempdir creates");
        let os_store = os_directory.path().join("pins");
        let os_pins = Pins::new(&os_store);
        assert_eq!(
            os_pins.answer(
                1000,
                "me",
                Request::Set {
                    password: secret("pw"),
                    pin: secret("123456"),
                },
                |_, _| true,
            ),
            Reply::Done
        );
        fs::set_permissions(&os_store, fs::Permissions::from_mode(0o500))
            .expect("make store read-only");
        assert_unwritable_counts_attempts(|pin| {
            os_pins.answer(1000, "me", Request::Check { pin: secret(pin) }, |_, _| true)
        });
        fs::set_permissions(&os_store, fs::Permissions::from_mode(0o700))
            .expect("restore store perms");
    }
}

#[test]
fn ask_sets_read_and_write_timeouts_on_socket() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let socket = directory.path().join("pin");
    let _listener = UnixListener::bind(&socket).expect("listener binds");

    let stream = connect_ask(&socket).expect("client connects");
    assert_eq!(
        stream.read_timeout().expect("read timeout"),
        Some(PAM_PATIENCE + PATIENCE)
    );
    assert_eq!(
        stream.write_timeout().expect("write timeout"),
        Some(PATIENCE)
    );
}

#[test]
fn pin_read_rejects_fifo_and_oversized_files() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let store = directory.path().join("pins");
    fs::create_dir_all(&store).expect("store dir creates");
    let fifo_path = store.join(UID.to_string());
    let status = Command::new("mkfifo")
        .arg(&fifo_path)
        .status()
        .expect("spawn mkfifo");
    assert!(status.success(), "mkfifo failed");

    let (tx, rx) = std::sync::mpsc::channel();
    let pins = Pins::new(&store);
    let handle = thread::spawn(move || {
        let _ = tx.send(ask(&pins, Request::State));
    });
    let reply = if let Ok(outcome) = rx.recv_timeout(Duration::from_millis(500)) {
        handle.join().expect("reader thread");
        outcome
    } else {
        drop(fs::OpenOptions::new().write(true).open(&fifo_path));
        let _ = handle.join();
        panic!("reading a FIFO PIN file blocked instead of rejecting immediately");
    };
    assert_eq!(
        reply,
        Reply::State {
            length: None,
            left: 0,
        }
    );

    fs::remove_file(&fifo_path).expect("remove fifo");
    let kept = Kept::new("4711").expect("hash pin");
    let mut padded = serde_json::to_vec(&kept).expect("serialize kept");
    padded.resize(4 * 1024 + 64, b' ');
    fs::write(&fifo_path, padded).expect("write oversized pin");
    let pins = Pins::new(&store);
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: None,
            left: 0,
        },
        "oversized PIN file must be rejected"
    );
}

#[test]
fn pin_write_ignores_preexisting_dot_new_directory() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let store = directory.path().join("pins");
    fs::create_dir_all(store.join(format!("{UID}.new"))).expect("create .new dir");
    let pins = Pins::new(&store);
    assert_eq!(set(&pins, "4711"), Reply::Done);
    assert_eq!(check(&pins, "4711"), Reply::Right);
}
#[test]
fn pin_read_rejects_symlink() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let target_store = directory.path().join("target");
    let target_pins = Pins::new(&target_store);
    assert_eq!(set(&target_pins, "4711"), Reply::Done);

    let store = directory.path().join("pins");
    fs::create_dir_all(&store).expect("store dir creates");
    std::os::unix::fs::symlink(
        target_store.join(UID.to_string()),
        store.join(UID.to_string()),
    )
    .expect("symlink creates");

    let pins = Pins::new(&store);
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: None,
            left: 0,
        },
        "symlinked PIN file must be ignored"
    );
}

#[test]
fn pin_write_refuses_symlinked_directory_without_chmodding_target() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let target = directory.path().join("outside");
    fs::create_dir_all(&target).expect("outside dir creates");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).expect("set 0755");

    let store = directory.path().join("pins");
    std::os::unix::fs::symlink(&target, &store).expect("symlink dir creates");

    let pins = Pins::new(&store);
    let reply = set(&pins, "4711");
    assert!(
        matches!(reply, Reply::Failed { .. }),
        "writing through a symlinked PIN directory must fail, got {reply:?}"
    );
    let mode = fs::metadata(&target)
        .expect("stat target")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755, "symlink target directory mode must not change");
}

#[test]
fn sandboxed_peer_is_rejected_without_checking_user_or_mutating_pin() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let socket = directory.path().join("pin");
    let listener = UnixListener::bind(&socket).expect("listener binds");
    let pins = Pins::new(directory.path().join("pins"));
    let me = own_uid();
    assert_eq!(
        pins.answer(
            me,
            "me",
            Request::Set {
                password: secret("hunter2"),
                pin: secret("4711"),
            },
            right,
        ),
        Reply::Done
    );

    let person_called = Arc::new(AtomicBool::new(false));
    let person_flag = Arc::clone(&person_called);
    let server_pins = pins.clone();
    thread::spawn(move || {
        serve_with_gate(
            &listener,
            &server_pins,
            |_, _| false,
            move |_| {
                person_flag.store(true, Ordering::Relaxed);
                Some("me".to_owned())
            },
            right,
        );
    });

    let stream = UnixStream::connect(&socket).expect("client connects");
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout sets");
    let reply = protocol::receive::<Reply>(&mut BufReader::new(&stream))
        .expect("sandboxed peer gets refusal");
    assert!(
        matches!(reply, Some(Reply::Failed { .. })),
        "expected Failed refusal, got {reply:?}"
    );
    assert!(
        !person_called.load(Ordering::Relaxed),
        "person lookup must not run for a rejected sandboxed peer"
    );
    assert_eq!(
        pins.answer(me, "me", Request::State, right),
        Reply::State {
            length: Some(4),
            left: TRIES,
        }
    );
}

#[test]
fn answering_consumes_password_only_once() {
    let mut answering = Answering(Some(Zeroizing::new("hunter2".to_owned())));
    assert_eq!(
        answering
            .ask("Password:", true)
            .as_deref()
            .map(String::as_str),
        Some("hunter2")
    );
    assert_eq!(answering.ask("Verification code:", true), None);
    assert_eq!(answering.ask("Username:", false), None);
}

#[test]
fn serve_checks_slot_limit_before_looking_up_person() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let directory = tempfile::tempdir().expect("tempdir creates");
    let socket = directory.path().join("pin");
    let listener = UnixListener::bind(&socket).expect("listener binds");
    let pins = Pins::new(directory.path().join("pins"));
    let me = own_uid();
    let lookups = Arc::new(AtomicUsize::new(0));
    let worker_lookups = Arc::clone(&lookups);
    thread::spawn(move || {
        serve(
            &listener,
            &pins,
            move |uid| {
                worker_lookups.fetch_add(1, Ordering::SeqCst);
                (uid == me).then(|| "me".to_owned())
            },
            right,
        );
    });

    let _held: Vec<UnixStream> = (0..MAX_REQUESTS_PER_UID)
        .map(|_| UnixStream::connect(&socket).expect("idle client connects"))
        .collect();
    thread::sleep(Duration::from_millis(80));
    let before = lookups.load(Ordering::SeqCst);

    let extra = UnixStream::connect(&socket).expect("extra client connects");
    extra
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout sets");
    let refused =
        protocol::receive::<Reply>(&mut BufReader::new(&extra)).expect("excess connection refused");
    assert!(matches!(refused, Some(Reply::Failed { .. })));
    assert_eq!(
        lookups.load(Ordering::SeqCst),
        before,
        "rejected connection past slot limit must not invoke person() on the accept loop"
    );
}

#[test]
fn remove_without_pin_short_circuits_before_invoking_pam() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let directory = tempfile::tempdir().expect("tempdir creates");
    let pins = Pins::new(directory.path().join("pins"));
    let pam_calls = AtomicUsize::new(0);
    let reply = pins.answer(
        UID,
        "ada",
        Request::Remove {
            password: secret("guess"),
        },
        |_, _| {
            pam_calls.fetch_add(1, Ordering::SeqCst);
            false
        },
    );
    assert_eq!(reply, Reply::Done);
    assert_eq!(
        pam_calls.load(Ordering::SeqCst),
        0,
        "Remove with no PIN must return Done without invoking PAM"
    );
}

#[test]
fn password_verify_escalates_backoff_per_uid_and_resets_on_success() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let directory = tempfile::tempdir().expect("tempdir creates");
    let pins = Pins::new(directory.path().join("pins"));
    let clock = Mutex::new(Instant::now());
    let now = || *clock.lock().unwrap();
    let advance = |delta: Duration| {
        *clock.lock().unwrap() += delta;
    };
    let pam_calls = AtomicUsize::new(0);
    let check_pw = |_: &str, pw: &str| {
        pam_calls.fetch_add(1, Ordering::SeqCst);
        pw == "hunter2"
    };
    let try_set = |uid: u32, user: &str, pw: &str| {
        pins.answer_with_clock(
            uid,
            user,
            Request::Set {
                password: secret(pw),
                pin: secret("4711"),
            },
            check_pw,
            now,
        )
    };

    for _ in 0..PASSWORD_BACKOFF_THRESHOLD {
        assert_eq!(try_set(UID, "ada", "wrong"), Reply::WrongPassword);
    }
    assert_eq!(pam_calls.load(Ordering::SeqCst), 3);

    // During the 2s cooldown, even the right password is refused without calling PAM.
    advance(Duration::from_secs(1));
    assert!(matches!(
        try_set(UID, "ada", "hunter2"),
        Reply::Failed { .. }
    ));
    assert_eq!(
        pam_calls.load(Ordering::SeqCst),
        3,
        "cooldown must reject before invoking PAM"
    );

    // Another UID is unaffected by UID's cooldown.
    assert_eq!(try_set(UID + 1, "bob", "hunter2"), Reply::Done);
    assert_eq!(pam_calls.load(Ordering::SeqCst), 4);

    // After the 2s cooldown expires, a 4th wrong password doubles the wait to 4s.
    advance(Duration::from_secs(1));
    assert_eq!(try_set(UID, "ada", "wrong"), Reply::WrongPassword);
    assert_eq!(pam_calls.load(Ordering::SeqCst), 5);

    advance(Duration::from_secs(3));
    assert!(matches!(
        try_set(UID, "ada", "hunter2"),
        Reply::Failed { .. }
    ));
    assert_eq!(pam_calls.load(Ordering::SeqCst), 5);

    // Once the 4s cooldown passes, a right password succeeds and resets the counter.
    advance(Duration::from_secs(1));
    assert_eq!(try_set(UID, "ada", "hunter2"), Reply::Done);
    assert_eq!(pam_calls.load(Ordering::SeqCst), 6);

    let try_reset = |pw: &str| {
        pins.answer_with_clock(
            UID,
            "ada",
            Request::Reset {
                password: secret(pw),
            },
            check_pw,
            now,
        )
    };
    assert_eq!(try_reset("wrong"), Reply::WrongPassword);
    assert_eq!(try_reset("hunter2"), Reply::Done);
}

#[test]
fn password_verifying_operations_serialize_per_uid_without_blocking_state() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };

    let directory = tempfile::tempdir().expect("tempdir creates");
    let pins = Pins::new(directory.path().join("pins"));
    assert_eq!(set(&pins, "4711"), Reply::Done);

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();

    let pins_first = pins.clone();
    let in_flight_first = Arc::clone(&in_flight);
    let max_first = Arc::clone(&max_seen);
    let first = thread::spawn(move || {
        pins_first.answer(
            UID,
            "ada",
            Request::Reset {
                password: secret("hunter2"),
            },
            |_, _| {
                let current = in_flight_first.fetch_add(1, Ordering::SeqCst) + 1;
                max_first.fetch_max(current, Ordering::SeqCst);
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                in_flight_first.fetch_sub(1, Ordering::SeqCst);
                true
            },
        )
    });

    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("first worker entered PAM");

    // Request::State must not block while PAM runs under the password mutex.
    assert_eq!(
        pins.answer(UID, "ada", Request::State, right),
        Reply::State {
            length: Some(4),
            left: TRIES,
        }
    );

    let pins_second = pins.clone();
    let in_flight_second = Arc::clone(&in_flight);
    let max_second = Arc::clone(&max_seen);
    let second = thread::spawn(move || {
        pins_second.answer(
            UID,
            "ada",
            Request::Remove {
                password: secret("hunter2"),
            },
            |_, _| {
                let current = in_flight_second.fetch_add(1, Ordering::SeqCst) + 1;
                max_second.fetch_max(current, Ordering::SeqCst);
                in_flight_second.fetch_sub(1, Ordering::SeqCst);
                true
            },
        )
    });

    thread::sleep(Duration::from_millis(80));
    assert_eq!(
        max_seen.load(Ordering::SeqCst),
        1,
        "second password-verifying request for same UID must wait for first"
    );
    release_tx.send(()).expect("release first");
    assert_eq!(first.join().expect("first joins"), Reply::Done);
    assert_eq!(second.join().expect("second joins"), Reply::Done);
    assert_eq!(max_seen.load(Ordering::SeqCst), 1);
}

#[test]
fn stored_pin_keeps_owasp_argon2_memory_cost_and_enforces_exact_file_size_bound() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let store = directory.path().join("pins");
    let pins = Pins::new(&store);
    assert_eq!(set(&pins, "4711"), Reply::Done);

    let file = store.join(UID.to_string());
    let raw = fs::read(&file).expect("read pin file");
    let kept: Kept = serde_json::from_slice(&raw).expect("parse kept");
    assert_eq!(kept.memory_kib, 19 * 1024);
    assert_eq!(MAX_PIN_FILE_BYTES, 4 * 1024);

    let max_bytes = usize::try_from(MAX_PIN_FILE_BYTES).expect("fits usize");
    let mut exact = vec![b' '; max_bytes - raw.len()];
    exact.extend_from_slice(&raw);
    assert_eq!(exact.len(), max_bytes);
    fs::write(&file, &exact).expect("write exact-limit pin");
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: Some(4),
            left: TRIES,
        }
    );
    assert_eq!(check(&pins, "4711"), Reply::Right);

    let mut over = vec![b' '; max_bytes + 1 - raw.len()];
    over.extend_from_slice(&raw);
    fs::write(&file, &over).expect("write over-limit pin");
    assert_eq!(
        ask(&pins, Request::State),
        Reply::State {
            length: None,
            left: 0,
        }
    );
}

#[test]
fn pin_verification_rejects_hash_with_canceling_xor_differences() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let store = directory.path().join("pins");
    let pins = Pins::new(&store);
    assert_eq!(set(&pins, "4711"), Reply::Done);

    let file = store.join(UID.to_string());
    let mut kept: Kept = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    kept.hash[0] ^= 0x01;
    kept.hash[1] ^= 0x01;
    fs::write(&file, serde_json::to_vec(&kept).unwrap()).expect("write tampered hash");

    assert_eq!(
        check(&pins, "4711"),
        Reply::Wrong { left: TRIES - 1 },
        "two bytes with canceling XOR delta must still fail comparison"
    );
}

#[test]
fn remove_ignores_missing_pin_and_propagates_storage_errors() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let store = directory.path().join("pins");
    let pins = Pins::new(&store);
    assert_eq!(
        ask(
            &pins,
            Request::Remove {
                password: secret("hunter2"),
            }
        ),
        Reply::Done
    );

    if !rustix::process::geteuid().is_root() {
        assert_eq!(set(&pins, "4711"), Reply::Done);
        fs::set_permissions(&store, fs::Permissions::from_mode(0o500)).expect("make read-only");
        let reply = ask(
            &pins,
            Request::Remove {
                password: secret("hunter2"),
            },
        );
        fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).expect("restore perms");
        assert!(
            matches!(reply, Reply::Failed { .. }),
            "non-NotFound unlink error must fail, got {reply:?}"
        );
    }
}

#[test]
fn slots_enforce_global_limit_and_keep_per_uid_count_on_partial_drop() {
    let slots = Arc::new(Mutex::new(Slots::default()));
    let mut held = Vec::new();
    let uids_needed = MAX_CONCURRENT_REQUESTS / MAX_REQUESTS_PER_UID;
    for uid in 0..u32::try_from(uids_needed).unwrap() {
        for _ in 0..MAX_REQUESTS_PER_UID {
            held.push(Slots::acquire(&slots, uid).expect("slot available"));
        }
    }
    assert!(
        Slots::acquire(&slots, 999).is_none(),
        "global concurrent slot cap must reject new UIDs when full"
    );
    held.pop();
    let freed = Slots::acquire(&slots, 999).expect("freed global slot");
    drop(freed);
    drop(held);

    let first = Slots::acquire(&slots, 42).expect("first");
    let second = Slots::acquire(&slots, 42).expect("second");
    drop(second);
    let mut more = Vec::new();
    for _ in 1..MAX_REQUESTS_PER_UID {
        more.push(Slots::acquire(&slots, 42).expect("remaining per-uid slot"));
    }
    assert!(
        Slots::acquire(&slots, 42).is_none(),
        "dropping one of two slots must not clear the UID's active count"
    );
    drop(more);
    drop(first);
    assert!(slots.lock().unwrap().per_uid.is_empty());
}

#[test]
fn password_right_waits_for_helper_and_verify_rejects_bad_arity() {
    let directory = tempfile::tempdir().expect("tempdir creates");
    let helper = directory.path().join("check-pw.sh");
    fs::write(
        &helper,
        "#!/bin/sh\nsleep 0.05\nread pw\n[ \"$1\" = \"--verify\" ] && [ \"$2\" = \"ada\" ] && [ \"$pw\" = \"hunter2\" ]\n",
    )
    .expect("write helper");
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).expect("chmod helper");

    assert!(password_right(&helper, "ada", "hunter2"));
    assert!(!password_right(&helper, "ada", "wrong"));
    assert!(!password_right(&helper, "bob", "hunter2"));

    let expected_fail = format!("{:?}", ExitCode::FAILURE);
    assert_eq!(format!("{:?}", verify(&[])), expected_fail);
    assert_eq!(
        format!("{:?}", verify(&["a".to_owned(), "b".to_owned()])),
        expected_fail
    );
}
