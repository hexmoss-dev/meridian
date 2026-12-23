use super::*;

const TEST_ATTR: &str = "user.meridian.test_xattr";

#[test]
fn save_once_preserves_first_value_and_remove_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    assert!(!has(path, TEST_ATTR));
    assert_eq!(read_u64(path, TEST_ATTR), None);

    save_once(path, TEST_ATTR, "42").unwrap();
    assert!(has(path, TEST_ATTR));
    assert_eq!(read_text(path, TEST_ATTR).as_deref(), Some("42"));
    assert_eq!(read_u64(path, TEST_ATTR), Some(42));

    save_once(path, TEST_ATTR, "99").unwrap();
    assert_eq!(read_u64(path, TEST_ATTR), Some(42));

    remove(path, TEST_ATTR);
    assert!(!has(path, TEST_ATTR));
    assert_eq!(read_u64(path, TEST_ATTR), None);
}

#[test]
fn read_u64_returns_none_for_non_numeric_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();

    save_once(path, TEST_ATTR, "12.50").unwrap();
    assert_eq!(read_text(path, TEST_ATTR).as_deref(), Some("12.50"));
    assert_eq!(read_u64(path, TEST_ATTR), None);

    remove(path, TEST_ATTR);
}
