use std::{os::unix::net::UnixListener, thread};

use super::*;

#[test]
fn a_question_is_answered() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("askpass");
    let listener = UnixListener::bind(&path).unwrap();
    let daemon = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let question = read_question(&mut stream).unwrap();
        stream.write_all(&encode_answer(Some(b"hunter2"))).unwrap();
        question
    });
    let answer = ask(&path, "Enter passphrase for id_ed25519:", "").unwrap();
    assert_eq!(answer.as_deref().map(Vec::as_slice), Some(&b"hunter2"[..]));
    let question = daemon.join().unwrap();
    assert_eq!(question.prompt, "Enter passphrase for id_ed25519:");
    assert_eq!(question.kind, "");
}

#[test]
fn no_is_no() {
    assert_eq!(*encode_answer(None), [NO]);
    assert_eq!(*encode_answer(Some(&[0; MAX_ANSWER + 1])), [NO]);
    assert_eq!(*encode_answer(Some(b"")), [YES, 0, 0, 0, 0]);
}

#[test]
fn other_requests_are_refused() {
    assert!(read_question(&mut &b"MKC1"[..]).is_err());
    let mut long = MAGIC.to_vec();
    long.extend_from_slice(&(MAX_PROMPT as u32 + 1).to_le_bytes());
    assert!(read_question(&mut &long[..]).is_err());
}
