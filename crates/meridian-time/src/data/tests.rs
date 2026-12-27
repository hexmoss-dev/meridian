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

#[test]
fn locale_data_reader_rejects_fifo_and_oversized_without_blocking() {
    let dir = std::env::temp_dir().join(format!("meridian-time-data-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let oversized = dir.join("oversized.postcard");
    let file = std::fs::File::create(&oversized).unwrap();
    file.set_len(MAX_LOCALE_DATA_BYTES + 1).unwrap();
    assert_eq!(
        read_locale_data(&oversized).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    let fifo = dir.join("locale-data.postcard");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    assert_eq!(
        read_locale_data(&fifo).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );

    let valid = dir.join("valid.postcard");
    std::fs::write(&valid, b"hello").unwrap();
    assert_eq!(read_locale_data(&valid).unwrap(), b"hello");

    let link = dir.join("link.postcard");
    std::os::unix::fs::symlink(&valid, &link).unwrap();
    assert_eq!(read_locale_data(&link).unwrap(), b"hello");

    let _ = std::fs::remove_dir_all(&dir);
}
