use std::{fs::File, io};

use super::*;

#[test]
fn open_import_card_falls_back_to_primary_on_permission_denied() {
    let base = std::env::temp_dir().join(format!("meridian-kms-test-{}", std::process::id()));
    std::fs::create_dir_all(&base).expect("tempdir");

    let primary_file = File::open("/dev/null").expect("primary fd");
    let fallback = Arc::new(Card(OwnedFd::from(primary_file)));
    let chosen = open_import_card_with(&fallback, || {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    })
    .expect("permission denied falls back");
    assert!(Arc::ptr_eq(&chosen, &fallback));

    let missing = base.join("does-not-exist");
    assert!(
        open_import_card(&missing, &fallback).is_err(),
        "non-EACCES errors must still fail"
    );

    let _ = std::fs::remove_dir_all(&base);
}
