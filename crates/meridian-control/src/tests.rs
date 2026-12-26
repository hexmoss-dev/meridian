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
    });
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
