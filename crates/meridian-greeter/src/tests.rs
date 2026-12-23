use std::{
    io::{BufRead, BufReader},
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use async_io::Async;
use meridian_dm::protocol::{self, Request};
use zeroize::Zeroizing;

use super::{SocketWriter, refusal_text, resolve_pictures, should_discard_queued_prompt};

#[test]
fn queued_prompt_check_only_keeps_matching_secret_reprompts() {
    let password = ("Password".to_owned(), true);
    assert!(!should_discard_queued_prompt(None, true, "Password", true));
    assert!(should_discard_queued_prompt(None, true, "Username", false));
    assert!(!should_discard_queued_prompt(
        Some(&password),
        true,
        "Password",
        true
    ));
    assert!(should_discard_queued_prompt(
        Some(&password),
        false,
        "Password",
        true
    ));
    assert!(should_discard_queued_prompt(
        Some(&password),
        true,
        "New password",
        true
    ));
    assert!(should_discard_queued_prompt(
        Some(&password),
        true,
        "Verification code",
        false
    ));
}

#[test]
fn empty_refusal_uses_localized_fallback() {
    assert_eq!(refusal_text(String::new()), "Authentication failed");
    assert_eq!(refusal_text("Wrong password".to_owned()), "Wrong password");
}

#[test]
fn queued_writes_over_nonblocking_socket_deliver_every_request_intact() {
    let mut running = meridian_loop::Loop::new().expect("event loop");
    let (client, server) = UnixStream::pair().expect("socket pair");
    let output = Async::new(client.try_clone().expect("cloned output")).expect("async output");
    let _input = Async::new(client).expect("async input");
    let writer = SocketWriter::new(output);

    let count = 128;
    let payload = "p".repeat(4096);
    for index in 0..count {
        let request = Request::Answer {
            text: format!("{index}:{payload}"),
        };
        let mut line = Zeroizing::new(Vec::new());
        protocol::send(&mut *line, &request).expect("request encodes");
        writer.send(line);
    }

    let seen = Arc::new(AtomicUsize::new(0));
    let reader_seen = Arc::clone(&seen);
    let reader = thread::spawn(move || {
        let mut lines = BufReader::new(server).lines();
        let mut received = 0usize;
        while received < count {
            let line = lines
                .next()
                .expect("expected line before eof")
                .expect("valid utf-8 line");
            let parsed: Request = serde_json::from_str(&line).expect("valid request json");
            match parsed {
                Request::Answer { text } => {
                    assert!(text.starts_with(&format!("{received}:")));
                }
                other => panic!("unexpected request: {other:?}"),
            }
            received += 1;
            reader_seen.store(received, Ordering::Release);
        }
        received
    });

    running.turn_until(|| seen.load(Ordering::Acquire) == count);
    drop(writer);
    assert_eq!(reader.join().expect("reader finished"), count);
}

#[test]
fn resolve_pictures_keeps_only_existing_regular_files() {
    let dir = std::env::temp_dir().join(format!(
        "meridian-greeter-avatars-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let existing = dir.join("avatar.png");
    let subdir = dir.join("folder");
    let missing = dir.join("missing.png");
    std::fs::write(&existing, b"png").expect("write avatar");
    std::fs::create_dir(&subdir).expect("create subdir");

    let resolved = resolve_pictures(vec![
        Some(existing.clone()),
        Some(subdir),
        Some(missing),
        None,
    ]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(resolved, vec![Some(existing), None, None, None]);
}
