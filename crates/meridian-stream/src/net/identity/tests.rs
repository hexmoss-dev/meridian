use std::{fs, io::ErrorKind, sync::mpsc, time::Duration};

use super::*;

#[test]
fn load_in_rejects_oversized_and_fifo_identity_files() {
    let dir = tempfile::tempdir().unwrap();
    let oversized = dir.path().join("identity");
    fs::write(&oversized, vec![0xab; KEY + 16]).unwrap();
    assert!(matches!(
        Identity::load_in(dir.path().to_path_buf()),
        Err(IdentityError::NotAKey(_))
    ));

    let fifo_dir = tempfile::tempdir().unwrap();
    let fifo = fifo_dir.path().join("identity");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let path = fifo_dir.path().to_path_buf();
    let handle = std::thread::spawn(move || {
        let kind = match Identity::load_in(path) {
            Err(IdentityError::Files(_, error)) => Some(error.kind()),
            _ => None,
        };
        let _ = tx.send(kind);
    });
    let result = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("Identity::load_in must not block on FIFO");
    handle.join().unwrap();
    assert_eq!(result, Some(ErrorKind::InvalidInput));
}
