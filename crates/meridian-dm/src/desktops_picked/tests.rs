use super::*;

#[test]
fn each_person_keeps_their_own_desktop() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("desktops");
    assert_eq!(read(&file), BTreeMap::default());
    remember(&file, "ada", "meridian").unwrap();
    remember(&file, "grace", "another").unwrap();
    remember(&file, "ada", "another").unwrap();
    let picked = read(&file);
    assert_eq!(picked.get("ada").map(String::as_str), Some("another"));
    assert_eq!(picked.get("grace").map(String::as_str), Some("another"));
}

#[test]
fn the_file_is_as_readable_as_one_written_plainly() {
    use std::os::unix::fs::MetadataExt;

    let directory = tempfile::tempdir().unwrap();
    let plain = directory.path().join("plain");
    fs::write(&plain, "").unwrap();
    let file = directory.path().join("desktops");
    remember(&file, "ada", "meridian").unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(mode(&file), mode(&plain));
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[test]
fn a_damaged_file_is_as_none() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("desktops");
    fs::write(&file, "{ada").unwrap();
    assert_eq!(read(&file), BTreeMap::default());
    remember(&file, "ada", "meridian").unwrap();
    assert_eq!(read(&file).len(), 1);
}
