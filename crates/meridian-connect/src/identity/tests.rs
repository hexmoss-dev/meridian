use std::{fs, os::unix::fs::PermissionsExt as _};

use super::*;

#[test]
fn identity_generates_persists_with_0600_and_derives_consistent_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = PairedStore::in_directory(dir.path().to_path_buf());
    let first = Identity::load(&store).unwrap();
    let second = Identity::load(&store).unwrap();

    assert_eq!(first.public_key(), second.public_key());
    assert_eq!(first.device_id(), second.device_id());
    assert_eq!(first.device_id().len(), 64);

    let key_path = dir.path().join("identity");
    assert_eq!(
        fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn identity_rejects_short_oversized_and_fifo_files() {
    let short_dir = tempfile::tempdir().unwrap();
    fs::write(short_dir.path().join("identity"), [1_u8; 16]).unwrap();
    assert!(matches!(
        Identity::load_in(short_dir.path()),
        Err(IdentityError::InvalidKey(_))
    ));

    let long_dir = tempfile::tempdir().unwrap();
    fs::write(long_dir.path().join("identity"), [2_u8; 48]).unwrap();
    assert!(matches!(
        Identity::load_in(long_dir.path()),
        Err(IdentityError::InvalidKey(_))
    ));

    let fifo_dir = tempfile::tempdir().unwrap();
    let fifo = fifo_dir.path().join("identity");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    assert!(matches!(
        Identity::load_in(fifo_dir.path()),
        Err(IdentityError::Io(_, _))
    ));
}

#[test]
fn effective_device_name_falls_back_to_hostname_and_strips_control_chars() {
    let fallback = effective_device_name("   ");
    assert_ne!(fallback, "");
    assert_eq!(effective_device_name("Desk\u{7}top"), "Desktop");
}
