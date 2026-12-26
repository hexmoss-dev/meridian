use super::*;

struct Fake;

impl Login for Fake {
    type Session = String;

    fn authenticate(
        &mut self,
        user: &str,
        conversation: &mut dyn Conversation,
    ) -> Result<(), LoginError> {
        conversation.tell("hello", false);
        let answer = conversation
            .ask("Password:", true)
            .ok_or_else(|| LoginError::Refused("given up".to_owned()))?;
        if user == "ada" && *answer == "secret" {
            Ok(())
        } else {
            Err(LoginError::Refused("Wrong password".to_owned()))
        }
    }

    fn start(&mut self, desktop: &Desktop) -> Result<String, LoginError> {
        Ok(desktop.exec.clone())
    }
}

struct Screen {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    mdm: JoinHandle<io::Result<Option<String>>>,
}

impl Screen {
    fn connect() -> Self {
        let (screen, mdm) = UnixStream::pair().unwrap();
        let offer = Offer {
            users: vec![User {
                name: "ada".to_owned(),
                real_name: None,
                icon: None,
                last_session: None,
            }],
            desktops: vec![Desktop {
                id: "meridian".to_owned(),
                name: "Meridian".to_owned(),
                exec: "meridian --session".to_owned(),
                desktop_names: None,
            }],
        };
        let mdm = thread::spawn(move || serve(&mdm, &offer, || Fake));
        Self {
            reader: BufReader::new(screen.try_clone().unwrap()),
            stream: screen,
            mdm,
        }
    }

    fn ask(&mut self, request: &Request) {
        protocol::send(&mut self.stream, request).unwrap();
    }

    fn hear(&mut self) -> Reply {
        protocol::receive(&mut self.reader).unwrap().unwrap()
    }

    fn log_in(&mut self, user: &str, password: &str) -> Reply {
        self.ask(&Request::LogIn {
            user: user.to_owned(),
        });
        assert_eq!(
            self.hear(),
            Reply::Message {
                text: "hello".to_owned(),
                error: false
            }
        );
        assert_eq!(
            self.hear(),
            Reply::Prompt {
                text: "Password:".to_owned(),
                secret: true
            }
        );
        self.ask(&Request::Answer {
            text: password.to_owned(),
        });
        self.hear()
    }

    fn start(&mut self) -> Reply {
        self.ask(&Request::Start {
            session: "meridian".to_owned(),
        });
        self.hear()
    }
}

#[test]
fn a_person_logged_in_starts_their_session() {
    let mut screen = Screen::connect();
    screen.ask(&Request::Sessions);
    assert!(matches!(screen.hear(), Reply::Sessions { sessions } if sessions[0].id == "meridian"));
    assert_eq!(screen.log_in("ada", "secret"), Reply::Authenticated);
    assert_eq!(screen.start(), Reply::Started);
    let started = screen.mdm.join().unwrap().unwrap();
    assert_eq!(started.as_deref(), Some("meridian --session"));
}

#[test]
fn a_wrong_password_starts_nothing_and_can_be_tried_again() {
    let mut screen = Screen::connect();
    assert_eq!(
        screen.log_in("ada", "guess"),
        Reply::Refused {
            text: "Wrong password".to_owned()
        }
    );
    assert!(matches!(screen.start(), Reply::Failed { .. }));
    assert_eq!(screen.log_in("ada", "secret"), Reply::Authenticated);
    assert_eq!(screen.start(), Reply::Started);
}

#[test]
fn only_the_people_offered_are_asked_for_a_password() {
    let mut screen = Screen::connect();
    screen.ask(&Request::LogIn {
        user: "root".to_owned(),
    });
    assert!(matches!(screen.hear(), Reply::Refused { .. }));
    assert_eq!(screen.log_in("ada", "secret"), Reply::Authenticated);
}

#[test]
fn a_login_given_up_says_nothing_more() {
    let mut screen = Screen::connect();
    screen.ask(&Request::LogIn {
        user: "ada".to_owned(),
    });
    screen.hear();
    screen.hear();
    screen.ask(&Request::Cancel);
    screen.ask(&Request::Users);
    assert!(matches!(screen.hear(), Reply::Users { .. }));
    assert!(matches!(screen.start(), Reply::Failed { .. }));
}

#[test]
fn the_screen_going_ends_it_with_no_session() {
    let mut screen = Screen::connect();
    screen.ask(&Request::LogIn {
        user: "ada".to_owned(),
    });
    screen.hear();
    screen.stream.shutdown(std::net::Shutdown::Both).unwrap();
    assert_eq!(screen.mdm.join().unwrap().unwrap(), None);
}

#[test]
fn a_line_past_the_limit_is_refused_and_a_fresh_connection_still_works() {
    use std::io::Write as _;

    let mut bad = Screen::connect();
    let oversized = format!(
        "{{\"log_in\":{{\"user\":\"{}\"}}}}\n",
        "a".repeat(protocol::MAX_LINE_BYTES)
    );
    bad.stream.write_all(oversized.as_bytes()).unwrap();
    bad.stream.shutdown(std::net::Shutdown::Write).unwrap();
    let error = bad
        .mdm
        .join()
        .unwrap()
        .expect_err("oversized line should be refused");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);

    let mut fresh = Screen::connect();
    fresh.ask(&Request::Users);
    assert!(matches!(fresh.hear(), Reply::Users { .. }));
}

#[test]
fn unsolicited_answer_before_prompt_is_rejected_and_not_fed_to_next_prompt() {
    use std::sync::{Arc, Barrier};

    struct DelayedAsk(Arc<Barrier>);

    impl Login for DelayedAsk {
        type Session = String;

        fn authenticate(
            &mut self,
            _: &str,
            conversation: &mut dyn Conversation,
        ) -> Result<(), LoginError> {
            self.0.wait();
            let answer = conversation
                .ask("Password:", true)
                .ok_or_else(|| LoginError::Refused("given up".to_owned()))?;
            if *answer == "secret" {
                Ok(())
            } else {
                Err(LoginError::Refused(format!(
                    "got wrong answer: {}",
                    *answer
                )))
            }
        }

        fn start(&mut self, desktop: &Desktop) -> Result<String, LoginError> {
            Ok(desktop.exec.clone())
        }
    }

    let (mut screen, mdm_stream) = UnixStream::pair().unwrap();
    screen
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(screen.try_clone().unwrap());
    let gate = Arc::new(Barrier::new(2));
    let worker_gate = Arc::clone(&gate);
    let offer = Offer {
        users: vec![User {
            name: "ada".to_owned(),
            real_name: None,
            icon: None,
            last_session: None,
        }],
        desktops: vec![Desktop {
            id: "meridian".to_owned(),
            name: "Meridian".to_owned(),
            exec: "meridian --session".to_owned(),
            desktop_names: None,
        }],
    };
    let mdm =
        thread::spawn(move || serve(&mdm_stream, &offer, || DelayedAsk(Arc::clone(&worker_gate))));

    protocol::send(
        &mut screen,
        &Request::LogIn {
            user: "ada".to_owned(),
        },
    )
    .unwrap();
    // Send Answer while no prompt is active yet.
    protocol::send(
        &mut screen,
        &Request::Answer {
            text: "prequeued".to_owned(),
        },
    )
    .unwrap();
    let reply = protocol::receive::<Reply>(&mut reader).unwrap().unwrap();
    assert!(
        matches!(reply, Reply::Failed { .. }),
        "expected Failed for unsolicited Answer before Prompt, got {reply:?}"
    );

    gate.wait();
    assert_eq!(
        protocol::receive::<Reply>(&mut reader).unwrap().unwrap(),
        Reply::Prompt {
            text: "Password:".to_owned(),
            secret: true,
        }
    );
    protocol::send(
        &mut screen,
        &Request::Answer {
            text: "secret".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        protocol::receive::<Reply>(&mut reader).unwrap().unwrap(),
        Reply::Authenticated
    );
    screen.shutdown(std::net::Shutdown::Both).unwrap();
    assert_eq!(mdm.join().unwrap().unwrap(), None);
}

#[test]
fn failed_start_resets_state_to_idle() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct FailStart(Arc<AtomicUsize>);

    impl Login for FailStart {
        type Session = String;

        fn authenticate(&mut self, _: &str, _: &mut dyn Conversation) -> Result<(), LoginError> {
            Ok(())
        }

        fn start(&mut self, _: &Desktop) -> Result<String, LoginError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(LoginError::Refused("boom".to_owned()))
        }
    }

    let starts = Arc::new(AtomicUsize::new(0));
    let worker_starts = Arc::clone(&starts);
    let (mut screen, mdm_stream) = UnixStream::pair().unwrap();
    screen
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(screen.try_clone().unwrap());
    let offer = Offer {
        users: vec![User {
            name: "ada".to_owned(),
            real_name: None,
            icon: None,
            last_session: None,
        }],
        desktops: vec![Desktop {
            id: "meridian".to_owned(),
            name: "Meridian".to_owned(),
            exec: "meridian --session".to_owned(),
            desktop_names: None,
        }],
    };
    let mdm = thread::spawn(move || {
        serve(&mdm_stream, &offer, || {
            FailStart(Arc::clone(&worker_starts))
        })
    });

    protocol::send(
        &mut screen,
        &Request::LogIn {
            user: "ada".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        protocol::receive::<Reply>(&mut reader).unwrap().unwrap(),
        Reply::Authenticated
    );
    protocol::send(
        &mut screen,
        &Request::Start {
            session: "meridian".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        protocol::receive::<Reply>(&mut reader).unwrap().unwrap(),
        Reply::Failed {
            text: "boom".to_owned(),
        }
    );
    protocol::send(
        &mut screen,
        &Request::Start {
            session: "meridian".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        protocol::receive::<Reply>(&mut reader).unwrap().unwrap(),
        Reply::Failed {
            text: "no one is logged in".to_owned(),
        }
    );
    assert_eq!(
        starts.load(Ordering::SeqCst),
        1,
        "second Start should not invoke start() after state reset to Idle"
    );
    screen.shutdown(std::net::Shutdown::Both).unwrap();
    assert_eq!(mdm.join().unwrap().unwrap(), None);
}
