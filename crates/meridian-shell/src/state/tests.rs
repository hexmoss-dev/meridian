use super::{read_from_path, remove_from_path};
use serde::Deserialize;

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
struct Sample {
    #[serde(default)]
    count: u32,
}

#[test]
fn missing_file_returns_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loaded: Sample = read_from_path(&dir.path().join("absent.json"));
    assert_eq!(loaded, Sample::default());
}

#[test]
fn corrupt_json_returns_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("corrupt.json");
    std::fs::write(&path, "{not valid json").expect("write");
    let loaded: Sample = read_from_path(&path);
    assert_eq!(loaded, Sample::default());
}

#[test]
fn valid_json_deserializes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ok.json");
    std::fs::write(&path, r#"{"count":7}"#).expect("write");
    let loaded: Sample = read_from_path(&path);
    assert_eq!(loaded, Sample { count: 7 });
}

#[test]
fn removing_existing_and_missing_files_succeeds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("kept.json");
    std::fs::write(&path, "{}").expect("write");
    remove_from_path(&path).expect("remove existing");
    assert!(!path.exists());
    remove_from_path(&path).expect("remove missing");
}
