use super::*;

#[test]
fn prompts_and_messages_are_told_apart() {
    assert_eq!(
        Said::parse("PAM_PROMPT_ECHO_OFF Password: "),
        Said::Prompt {
            text: "Password: ".into(),
            echo: false
        }
    );
    assert_eq!(
        Said::parse("PAM_PROMPT_ECHO_ON Login:"),
        Said::Prompt {
            text: "Login:".into(),
            echo: true
        }
    );
    assert_eq!(
        Said::parse("PAM_ERROR_MSG Account locked"),
        Said::Error("Account locked".into())
    );
    assert_eq!(
        Said::parse("PAM_TEXT_INFO Touch the key"),
        Said::Info("Touch the key".into())
    );
    assert_eq!(Said::parse("SUCCESS"), Said::Done(true));
    assert_eq!(Said::parse("FAILURE"), Said::Done(false));
}

#[test]
fn a_helper_run_is_answered_until_it_is_done() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("a folder");
    let program = folder.path().join("helper");
    std::fs::write(
        &program,
        "#!/bin/sh\nread cookie\necho 'PAM_PROMPT_ECHO_OFF Password\\072'\nread answer\n\
         [ \"$answer\" = \"$1 $cookie\" ] && echo SUCCESS || echo FAILURE\n",
    )
    .expect("the stand-in helper");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("the stand-in runs");
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let heard = Rc::new(RefCell::new(Vec::new()));
    let told = Rc::clone(&heard);
    let helper = Helper::run(&program, "someone", "c00k1e", move |said| {
        told.borrow_mut().push(said);
    })
    .expect("the helper runs");
    running.turn_until(|| !heard.borrow().is_empty());
    helper.answer("someone c00k1e");
    running.turn_until(|| heard.borrow().len() == 2);
    assert_eq!(
        *heard.borrow(),
        [
            Said::Prompt {
                text: "Password:".into(),
                echo: false
            },
            Said::Done(true)
        ]
    );
}

#[test]
fn a_helper_let_go_of_ends_though_the_loop_takes_the_signals() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().expect("a folder");
    let program = folder.path().join("helper");
    let pid_file = folder.path().join("pid");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 30\n",
            pid_file.display()
        ),
    )
    .expect("the stand-in helper");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("the stand-in runs");
    let _running = meridian_loop::Loop::new().expect("a loop");
    meridian_loop::quit_on_termination().expect("the signals taken");
    let helper = Helper::run(&program, "someone", "c00k1e", |_| {}).expect("the helper runs");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let pid = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|pid| pid.trim().parse::<u32>().ok())
        {
            break pid;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the helper did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    drop(helper);
    let running = Path::new("/proc").join(pid.to_string());
    while running.exists() {
        assert!(std::time::Instant::now() < deadline, "the helper goes on");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn escapes_are_undone() {
    assert_eq!(
        unescape(r#"a\tb\\c\ncaf\303\251\"d\""#),
        "a\tb\\c\ncafé\"d\""
    );
    assert_eq!(unescape(r"trailing\"), "trailing");
}

#[test]
fn said_parse_requires_exact_success_and_unescape_rejects_overflow_octal() {
    assert_eq!(Said::parse("SUCCESS"), Said::Done(true));
    assert_eq!(Said::parse("SUCCESS\r"), Said::Done(true));
    assert_eq!(Said::parse("SUCCESS_ERROR"), Said::Done(false));
    assert_eq!(Said::parse("SUCCESSFUL"), Said::Done(false));
    assert_eq!(unescape(r"\441"), "\u{FFFD}");
}

#[test]
fn helper_path_prefers_override_then_existing_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("missing");
    let existing = dir.path().join("polkit-agent-helper-1");
    std::fs::write(&existing, b"").expect("file");
    let missing_s = missing.to_str().expect("utf8");
    let existing_s = existing.to_str().expect("utf8");

    assert_eq!(
        resolve_helper(Some("/custom/helper"), &[missing_s, existing_s]),
        PathBuf::from("/custom/helper")
    );
    assert_eq!(resolve_helper(None, &[missing_s, existing_s]), existing);
    assert_eq!(resolve_helper(Some(""), &[missing_s]), missing);
}

#[test]
fn socket_helper_delivers_queued_answers_over_nonblocking_socket() {
    use std::{
        io::{BufRead, BufReader},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
    };

    let mut running = meridian_loop::Loop::new().expect("a loop");
    let (client, server) = UnixStream::pair().expect("socket pair");
    let helper =
        Helper::from_socket(client, "alice", "c00k1e", |_| {}).expect("socket helper starts");

    let count = 128usize;
    let payload = "p".repeat(4096);
    for index in 0..count {
        helper.answer(&format!("{index}:{payload}"));
    }

    let seen = Arc::new(AtomicUsize::new(0));
    let reader_seen = Arc::clone(&seen);
    let reader = thread::spawn(move || {
        let mut lines = BufReader::new(server).lines();
        assert_eq!(lines.next().expect("user").expect("utf8"), "alice");
        assert_eq!(lines.next().expect("cookie").expect("utf8"), "c00k1e");
        let mut received = 0usize;
        while received < count {
            let line = lines
                .next()
                .expect("expected answer line")
                .expect("valid utf8");
            assert_eq!(line, format!("{received}:{payload}"));
            received += 1;
            reader_seen.store(received, Ordering::Release);
        }
        received
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let timed_out = Rc::new(Cell::new(false));
    let mark_timeout = Rc::clone(&timed_out);
    let _timer = meridian_loop::after(std::time::Duration::from_secs(2), move || {
        mark_timeout.set(true);
    });
    running.turn_until(|| {
        seen.load(Ordering::Acquire) == count
            || timed_out.get()
            || std::time::Instant::now() >= deadline
    });
    drop(helper);
    assert_eq!(
        seen.load(Ordering::Acquire),
        count,
        "all queued answers must be delivered over a non-blocking socket"
    );
    assert_eq!(reader.join().expect("reader finished"), count);
}

#[test]
fn dropping_helper_closes_stdin_so_term_ignoring_child_exits() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().expect("a folder");
    let program = folder.path().join("helper");
    let pid_file = folder.path().join("pid");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\ntrap '' TERM\necho $$ > '{}'\n\
             IFS= read -r _ || exit 0\n\
             echo 'PAM_PROMPT_ECHO_OFF Password\\072'\n\
             IFS= read -r _ || exit 0\n",
            pid_file.display()
        ),
    )
    .expect("stand-in helper");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("executable");

    let mut running = meridian_loop::Loop::new().expect("a loop");
    let prompted = Rc::new(Cell::new(false));
    let mark_prompted = Rc::clone(&prompted);
    let helper = Helper::run(&program, "someone", "c00k1e", move |said| {
        if matches!(said, Said::Prompt { .. }) {
            mark_prompted.set(true);
        }
    })
    .expect("helper runs");
    running.turn_until(|| prompted.get());
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("pid written")
        .trim()
        .parse()
        .expect("numeric pid");
    drop(helper);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let proc_dir = Path::new("/proc").join(pid.to_string());
    while proc_dir.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "term-ignoring helper did not exit after stdin closed"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn helper_rejects_control_bytes_and_leading_dash_in_user_and_cookie() {
    let _running = meridian_loop::Loop::new().expect("a loop");
    for (user, cookie) in [
        ("alice\nbob", "c00k1e"),
        ("alice\rbob", "c00k1e"),
        ("alice\0bob", "c00k1e"),
        ("-alice", "c00k1e"),
        ("", "c00k1e"),
        ("alice", "bad\ncookie"),
        ("alice", "bad\rcookie"),
        ("alice", "bad\0cookie"),
        ("alice", ""),
    ] {
        let (client, _server) = UnixStream::pair().expect("socket pair");
        let Err(err) = Helper::from_socket(client, user, cookie, |_| {}) else {
            panic!("expected InvalidInput for ({user:?}, {cookie:?})");
        };
        assert_eq!(
            err.kind(),
            io::ErrorKind::InvalidInput,
            "for ({user:?}, {cookie:?})"
        );
    }
}

#[test]
fn helper_answer_does_not_inject_multiple_lines() {
    use std::io::{BufRead, BufReader};

    let mut running = meridian_loop::Loop::new().expect("a loop");
    let (client, server) = UnixStream::pair().expect("socket pair");
    let helper =
        Helper::from_socket(client, "alice", "c00k1e", |_| {}).expect("socket helper starts");
    helper.answer("first\nsecond");
    helper.answer("one\rtwo");
    helper.answer("nul\0byte");

    let reader = std::thread::spawn(move || {
        BufReader::new(server)
            .lines()
            .map(|line| line.expect("utf8 line"))
            .collect::<Vec<_>>()
    });
    let done = Rc::new(Cell::new(false));
    let mark = Rc::clone(&done);
    let _timer = meridian_loop::after(std::time::Duration::from_millis(100), move || {
        mark.set(true);
    });
    running.turn_until(|| done.get());
    drop(helper);
    let lines = reader.join().expect("reader finished");
    assert_eq!(
        lines,
        vec!["alice".to_owned(), "c00k1e".to_owned()],
        "multiline or control-char answers must never be written to the helper"
    );
}

#[test]
fn helper_caps_oversized_stdout_line() {
    use std::io::Write as _;

    let mut running = meridian_loop::Loop::new().expect("a loop");
    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let heard = Rc::new(RefCell::new(Vec::new()));
    let told = Rc::clone(&heard);
    let _helper = Helper::from_socket(client, "alice", "c00k1e", move |said| {
        told.borrow_mut().push(said);
    })
    .expect("socket helper starts");

    let writer = std::thread::spawn(move || {
        let mut oversized = b"PAM_TEXT_INFO ".to_vec();
        oversized.resize(8192 + 64, b'A');
        oversized.push(b'\n');
        let _ = server.write_all(&oversized);
    });
    running.turn_until(|| !heard.borrow().is_empty());
    let _ = writer.join();
    assert_eq!(
        *heard.borrow(),
        vec![Said::Done(false)],
        "oversized helper stdout line must fail closed as Said::Done(false)"
    );
}

#[test]
fn helper_socket_peer_check_accepts_only_root() {
    assert!(is_root_peer_uid(0));
    assert!(!is_root_peer_uid(1000));
    assert!(!is_root_peer_uid(u32::MAX));
}
