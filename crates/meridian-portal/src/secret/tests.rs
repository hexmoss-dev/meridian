use std::{sync::mpsc, time::Duration};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

use super::*;

#[test]
fn a_secret_is_not_waited_on_by_a_pipe_never_read() {
    let (read, write) = rustix::pipe::pipe().expect("a pipe");
    let flags = fcntl_getfl(&write).expect("its flags");
    fcntl_setfl(&write, flags | OFlags::NONBLOCK).expect("it filled at once");
    let mut file = std::fs::File::from(write);
    while file.write(&[0; 4096]).is_ok() {}
    fcntl_setfl(&file, flags).expect("it blocking, as an app hands it");
    let (handed, outcome) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = handed.send(hand_over(file.into(), &[1; 64]).is_ok());
    });
    assert_eq!(
        outcome.recv_timeout(Duration::from_secs(5)),
        Ok(false),
        "the secret was waited on"
    );
    drop(read);
}

#[test]
fn secret_request_concurrency_cap_rejects_excess_without_queuing_fds() {
    let limit = ConcurrencyLimit::new(MAX_SECRET_REQUESTS);
    let mut guards = Vec::with_capacity(MAX_SECRET_REQUESTS);
    for _ in 0..MAX_SECRET_REQUESTS {
        guards.push(limit.acquire("secret").expect("within cap"));
    }
    let (kind, _) = limit
        .acquire("secret")
        .expect_err("request beyond MAX_SECRET_REQUESTS must fail synchronously");
    assert_eq!(kind, meridian_loop::bus::error::LIMITS_EXCEEDED);
    guards.pop();
    assert!(limit.acquire("secret").is_ok());
}
