use std::os::unix::fs::MetadataExt as _;

use super::*;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o777
}

#[test]
fn default_mode_matches_plain_write_and_replaces_whole() {
    let root = tempfile::tempdir().unwrap();
    let plain = root.path().join("plain");
    fs::write(&plain, "").unwrap();

    let target = root.path().join("nested/data");
    for (bytes, how) in [
        ("first", WriteOptions::DEFAULT),
        ("second", WriteOptions::DEFAULT_SYNCED),
    ] {
        write_whole(&target, bytes.as_bytes(), how).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), bytes);
        assert_eq!(mode(&target), mode(&plain));
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    }
}

#[test]
fn private_mode_restricts_file_and_created_folders_to_owner() {
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("state/meridian/kept");
    for (bytes, how) in [
        ("first", WriteOptions::PRIVATE),
        ("second", WriteOptions::PRIVATE_SYNCED),
    ] {
        write_whole(&target, bytes.as_bytes(), how).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), bytes);
        assert_eq!(mode(&target), 0o600);
        assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);
    }
    assert_eq!(mode(&root.path().join("state")), 0o700);
    assert_eq!(mode(&root.path().join("state/meridian")), 0o700);
}

#[test]
fn failed_replace_keeps_target_and_leaves_no_temp_file() {
    let root = tempfile::tempdir().unwrap();
    let target_dir = root.path().join("existing");
    fs::create_dir(&target_dir).unwrap();
    let marker = target_dir.join("kept");
    fs::write(&marker, "intact").unwrap();

    assert!(write_whole(&target_dir, b"new", WriteOptions::DEFAULT_SYNCED).is_err());
    assert_eq!(fs::read_to_string(&marker).unwrap(), "intact");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn copy_whole_replaces_atomically_and_leaves_no_temp_files() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source.bin");
    let target = root.path().join("copies/target.bin");
    fs::write(&source, b"wallpaper-bytes").unwrap();

    copy_whole(&source, &target, WriteOptions::DEFAULT_SYNCED).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"wallpaper-bytes");
    assert_eq!(fs::read_dir(target.parent().unwrap()).unwrap().count(), 1);

    let missing = root.path().join("missing.bin");
    let untouched = root.path().join("not-created/out.bin");
    assert!(copy_whole(&missing, &untouched, WriteOptions::DEFAULT_SYNCED).is_err());
    assert!(!untouched.parent().unwrap().exists());
}
