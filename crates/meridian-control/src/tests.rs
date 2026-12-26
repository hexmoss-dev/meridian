use std::{
    cell::RefCell,
    io::{BufRead, BufReader},
    os::unix::net::UnixListener,
    rc::Rc,
};

use super::*;

#[test]
fn lines_cut_across_reads_come_whole_after_the_answer() {
    let mut lines = Lines::default();
    assert_eq!(lines.push(b"{\"ok\":true}\n{\"a\""), Ok(Vec::new()));
    assert_eq!(
        lines.push(b":1}\n{}\n{"),
        Ok(vec![b"{\"a\":1}".to_vec(), b"{}".to_vec()])
    );
}

#[test]
fn lines_rejects_error_response_and_caps_partial_buffer() {
    let mut rejected = Lines::default();
    assert_eq!(
        rejected.push(b"{\"ok\":false,\"error\":\"no events bogus\"}\n"),
        Err(LineError::Rejected("no events bogus".to_owned()))
    );

    let mut capped = Lines::default();
    assert_eq!(capped.push(b"{\"ok\":true}\n"), Ok(Vec::new()));
    let oversized = vec![b'a'; MAX_PARTIAL + 1];
    assert_eq!(capped.push(&oversized), Err(LineError::TooLong));
    assert_eq!(capped.partial, b"");
}

#[test]
fn events_followed_are_told_as_they_come_and_the_request_says_which() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("followed");
        let mut reader = BufReader::new(stream.try_clone().expect("a clone"));
        let mut request = String::new();
        reader.read_line(&mut request).expect("a request");
        let mut stream = stream;
        stream
            .write_all(b"{\"ok\":true}\n{\"event\":\"keyboard-layout\",\"layouts\":[\"English (US)\"],\"short\":[\"en\"],\"active\":1}\n")
            .expect("an event");
        request
    });
    let heard: Rc<RefCell<Vec<Layouts>>> = Rc::default();
    let kept = Rc::clone(&heard);
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let _follower = follow_at(&path, &["keyboard-layout"], move |told| {
        kept.borrow_mut().push(Layouts::told(told));
    })
    .expect("valid follower");
    running.turn_until(|| !heard.borrow().is_empty());
    assert_eq!(
        server.join().expect("the server"),
        "event\u{1f}--state\u{1f}keyboard-layout\n"
    );
    assert_eq!(
        *heard.borrow(),
        [Layouts {
            names: vec!["English (US)".to_owned()],
            short: vec!["en".to_owned()],
            active: 1,
        }]
    );
}

#[test]
fn ask_joins_words_and_reads_json_answers() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("asked");
        let mut request = String::new();
        BufReader::new(stream.try_clone().expect("a clone"))
            .read_line(&mut request)
            .expect("a request");
        stream
            .write_all(b"{\"ok\":true,\"value\":7}\n")
            .expect("an answer");
        request
    });
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let answer: Rc<RefCell<Option<Result<serde_json::Value, AskError>>>> = Rc::default();
    let kept = Rc::clone(&answer);
    let socket = path.clone();
    meridian_loop::spawn(async move {
        kept.replace(Some(ask_json_at(&socket, &["get", "two words"]).await));
    });
    running.turn_until(|| answer.borrow().is_some());
    assert_eq!(server.join().expect("the server"), "get\u{1f}two words\n");
    let value = answer.take().expect("answered").expect("valid json");
    assert_eq!(value["value"], 7);

    let missing = directory.path().join("missing");
    let failed: Rc<RefCell<Option<Result<String, AskError>>>> = Rc::default();
    let kept = Rc::clone(&failed);
    meridian_loop::spawn(async move {
        kept.replace(Some(ask_at(&missing, &["ping"]).await));
    });
    running.turn_until(|| failed.borrow().is_some());
    assert!(matches!(
        failed.take().expect("answered"),
        Err(AskError::Unanswered(_))
    ));
}

#[test]
fn tell_sends_a_line_off_the_loop() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("told");
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).expect("a line");
        line
    });
    let mut running = meridian_loop::Loop::new().expect("a loop");
    tell_at(&path, "overview off");
    let mut line = None;
    running.turn_until(|| {
        if server.is_finished() {
            true
        } else {
            std::thread::sleep(std::time::Duration::from_millis(2));
            false
        }
    });
    line.replace(server.join().expect("the server"));
    assert_eq!(line.as_deref(), Some("overview off\n"));
}

#[test]
fn tell_rejects_newline_and_nul_injection() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    listener.set_nonblocking(true).expect("nonblocking");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = std::sync::Arc::clone(&done);
    let server = std::thread::spawn(move || {
        let mut received = Vec::new();
        while !stop.load(std::sync::atomic::Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
                    let mut text = String::new();
                    let mut reader = BufReader::new(stream);
                    let _ = reader.read_to_string(&mut text);
                    received.push(text);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(error) => panic!("accept failed: {error}"),
            }
        }
        received
    });

    let mut running = meridian_loop::Loop::new().expect("a loop");
    tell_at(&path, "tray-item\nspawn\u{1f}sh");
    tell_at(&path, "ok\r\nquit");
    tell_at(&path, "bad\0cmd");
    let wait_until = std::time::Instant::now() + std::time::Duration::from_millis(100);
    running.turn_until(|| {
        if std::time::Instant::now() >= wait_until {
            true
        } else {
            std::thread::sleep(std::time::Duration::from_millis(2));
            false
        }
    });
    done.store(true, std::sync::atomic::Ordering::Release);
    let received = server.join().expect("server thread");
    assert!(
        received.is_empty(),
        "commands containing control bytes must not reach socket: {received:?}"
    );
}

#[test]
fn ask_and_follow_reject_separator_and_control_characters_in_words() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    listener.set_nonblocking(true).expect("nonblocking");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = std::sync::Arc::clone(&done);
    let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&accepted);
    let server = std::thread::spawn(move || {
        while !stop.load(std::sync::atomic::Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    let _ = stream.write_all(b"{\"ok\":true}\n");
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(error) => panic!("accept failed: {error}"),
            }
        }
    });

    let mut running = meridian_loop::Loop::new().expect("a loop");
    for words in [
        &[][..],
        &["tray-item", "bad\nspawn"][..],
        &["tray-item", "bad\rquit"][..],
        &["tray-item", "bad\0nul"][..],
        &["tray-item", "bad\u{1f}arg"][..],
    ] {
        tell_words_at(&path, words);
        let answer: Rc<RefCell<Option<Result<String, AskError>>>> = Rc::default();
        let kept = Rc::clone(&answer);
        let socket = path.clone();
        let owned: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        meridian_loop::spawn(async move {
            let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
            kept.replace(Some(ask_at(&socket, &refs).await));
        });
        running.turn_until(|| answer.borrow().is_some());
        assert!(
            matches!(answer.take().expect("answered"), Err(AskError::InvalidWord)),
            "ask_at must reject invalid words: {words:?}"
        );
    }

    assert!(follow_at(&path, &["keyboard-layout\nspawn"], |_| {}).is_none());
    assert!(follow_at(&path, &["keyboard-layout\u{1f}arg"], |_| {}).is_none());
    let wait_until = std::time::Instant::now() + std::time::Duration::from_millis(100);
    running.turn_until(|| {
        if std::time::Instant::now() >= wait_until {
            true
        } else {
            std::thread::sleep(std::time::Duration::from_millis(2));
            false
        }
    });
    done.store(true, std::sync::atomic::Ordering::Release);
    server.join().expect("server thread");
    assert_eq!(
        accepted.load(std::sync::atomic::Ordering::Acquire),
        0,
        "invalid words must never connect to the control socket"
    );
}

#[test]
fn tell_words_joins_valid_words_with_unit_separator() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("told");
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).expect("a line");
        line
    });
    let mut running = meridian_loop::Loop::new().expect("a loop");
    tell_words_at(&path, &["tray-item", "remove", ":1.42/item"]);
    running.turn_until(|| {
        if server.is_finished() {
            true
        } else {
            std::thread::sleep(std::time::Duration::from_millis(2));
            false
        }
    });
    assert_eq!(
        server.join().expect("the server"),
        "tray-item\u{1f}remove\u{1f}:1.42/item\n"
    );
}

#[test]
fn keys_event_parses_optional_placed_coordinates() {
    let with_placed = serde_json::json!({
        "shown": true,
        "available": true,
        "height": 0,
        "floating": true,
        "placed": [120, 48]
    });
    assert_eq!(Keys::told(&with_placed).placed, Some((120, 48)));

    let without_placed = serde_json::json!({
        "shown": false,
        "available": true,
        "height": 0,
        "floating": false
    });
    assert_eq!(Keys::told(&without_placed).placed, None);
}

#[test]
fn ask_rejects_oversized_answer_without_unbounded_allocation() {
    let directory = tempfile::tempdir().expect("a directory");
    let path = directory.path().join("socket");
    let listener = UnixListener::bind(&path).expect("a socket");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("asked");
        let mut request = String::new();
        BufReader::new(stream.try_clone().expect("a clone"))
            .read_line(&mut request)
            .expect("a request");
        let mut oversized = vec![b'a'; MAX_PARTIAL + 16];
        oversized.push(b'\n');
        let _ = stream.write_all(&oversized);
    });
    let mut running = meridian_loop::Loop::new().expect("a loop");
    let answer: Rc<RefCell<Option<Result<String, AskError>>>> = Rc::default();
    let kept = Rc::clone(&answer);
    meridian_loop::spawn(async move {
        kept.replace(Some(ask_at(&path, &["ping"]).await));
    });
    running.turn_until(|| answer.borrow().is_some());
    server.join().expect("the server");
    let result = answer.take().expect("answered");
    assert!(
        matches!(
            result,
            Err(AskError::Unanswered(ref error)) if error.kind() == ErrorKind::InvalidData
        ),
        "expected InvalidData on oversized control answer, got {result:?}"
    );

    assert_eq!(
        read_bounded_line(std::io::Cursor::new(b"abcd\n"), 4).unwrap(),
        "abcd\n"
    );
    assert_eq!(
        read_bounded_line(std::io::Cursor::new(b"abcde\n"), 4)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
}
