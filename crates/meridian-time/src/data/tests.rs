use super::*;

#[test]
fn empty_override_falls_through_instead_of_returning_empty_path() {
    assert_ne!(file_from(Some(OsString::new())), Some(PathBuf::new()));
    assert_eq!(
        file_from(Some(OsString::from("/tmp/locale.postcard"))),
        Some(PathBuf::from("/tmp/locale.postcard"))
    );
}

#[test]
fn corrupt_locale_blob_returns_error() {
    assert!(load_provider(b"not a postcard blob".to_vec()).is_err());
}
