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
    let blocker = store.join("1000.new");
    fs::create_dir(&blocker).expect("blocker dir creates");
    let check_correct = pins.answer(
        1000,
        "me",
        Request::Check {
            pin: secret("123456"),
        },
        |_, _| true,
    );
    let check_wrong = pins.answer(
        1000,
        "me",
        Request::Check {
            pin: secret("000000"),
        },
        |_, _| true,
    );
    for _ in 2..TRIES {
        let reply = pins.answer(
            1000,
            "me",
            Request::Check {
                pin: secret("000000"),
            },
            |_, _| true,
        );
        assert!(matches!(reply, Reply::Failed { .. }), "{reply:?}");
    }
    let spent = pins.answer(
        1000,
        "me",
        Request::Check {
            pin: secret("123456"),
        },
        |_, _| true,
    );
    fs::remove_dir(&blocker).expect("blocker dir removes");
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
