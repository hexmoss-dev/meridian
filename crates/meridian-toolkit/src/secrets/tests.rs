use std::io::Write;

use super::*;

#[test]
fn read_pipe_bounded_returns_secret_and_rejects_oversized_payload() {
    let state = AtomicU8::new(PIPE_DONE);
    let (read_fd, write_fd) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC).unwrap();
    let mut writer = File::from(write_fd);
    writer.write_all(b"top-secret-key").unwrap();
    drop(writer);
    let secret = read_pipe_bounded(read_fd, &state).unwrap();
    assert_eq!(&*secret, b"top-secret-key");

    let (read_fd, write_fd) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC).unwrap();
    let big = vec![0xAB_u8; MAX_SECRET_BYTES + 16];
    let writer_thread = std::thread::spawn(move || {
        let mut writer = File::from(write_fd);
        let _ = writer.write_all(&big);
    });
    let err = read_pipe_bounded(read_fd, &state).unwrap_err();
    let _ = writer_thread.join();
    assert!(matches!(err, SecretError::Failed(_)));
}

#[test]
fn object_path_rejects_malformed_paths() {
    assert!(object_path("/org/freedesktop/secrets/session/s1").is_ok());
    assert!(matches!(
        object_path("not-a-valid-path"),
        Err(SecretError::Failed(_))
    ));
}

#[test]
fn random_secret_produces_requested_length() {
    let a = random_secret(64).unwrap();
    let b = random_secret(64).unwrap();
    assert_eq!(a.len(), 64);
    assert_ne!(&*a, &*b);
}
