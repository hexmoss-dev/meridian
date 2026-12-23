use super::*;

#[test]
fn percent_decode_path_decodes_hex_and_rejects_nul() {
    assert_eq!(
        percent_decode_path("/tmp/hello%20world%25.txt"),
        Some(PathBuf::from("/tmp/hello world%.txt"))
    );
    assert_eq!(
        percent_decode_path("/tmp/invalid%ZZescape"),
        Some(PathBuf::from("/tmp/invalid%ZZescape"))
    );
    assert_eq!(percent_decode_path("/tmp/bad%00path"), None);
    assert_eq!(percent_decode_path("/tmp/raw\0path"), None);
}
