use std::io::BufReader;

use super::*;

#[test]
fn messages_go_a_line_each_and_come_back_the_same() {
    let mut wire = Vec::new();
    let sent = [
        Request::Users,
        Request::LogIn {
            user: "ada".to_owned(),
        },
        Request::Answer {
            text: "a \"quoted\"\npassword".to_owned(),
        },
    ];
    for request in &sent {
        send(&mut wire, request).unwrap();
    }
    assert_eq!(wire.split(|&byte| byte == b'\n').count(), 4);
    let mut reader = BufReader::new(wire.as_slice());
    for request in sent {
        assert_eq!(receive::<Request>(&mut reader).unwrap(), Some(request));
    }
    assert_eq!(receive::<Request>(&mut reader).unwrap(), None);
}

#[test]
fn requests_are_plain_json() {
    let mut wire = Vec::new();
    send(
        &mut wire,
        &Request::Start {
            session: "meridian".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(wire, b"{\"start\":{\"session\":\"meridian\"}}\n");
    let mut wire = Vec::new();
    send(&mut wire, &Reply::Authenticated).unwrap();
    assert_eq!(wire, b"\"authenticated\"\n");
}

#[test]
fn a_line_of_something_else_is_refused() {
    let mut reader = BufReader::new(&b"{\"reboot\":null}\n"[..]);
    assert_eq!(
        receive::<Request>(&mut reader).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn receive_accepts_exact_line_limit_and_rejects_oversized_line() {
    let prefix = b"\"users\"";
    let mut exact = prefix.to_vec();
    exact.resize(MAX_LINE_BYTES - 1, b' ');
    exact.push(b'\n');
    assert_eq!(exact.len(), MAX_LINE_BYTES);
    let mut reader = BufReader::new(exact.as_slice());
    assert_eq!(
        receive::<Request>(&mut reader).unwrap(),
        Some(Request::Users)
    );

    let mut over = prefix.to_vec();
    over.resize(MAX_LINE_BYTES, b' ');
    over.push(b'\n');
    assert_eq!(over.len(), MAX_LINE_BYTES + 1);
    let mut reader = BufReader::new(over.as_slice());
    assert_eq!(
        receive::<Request>(&mut reader).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}
