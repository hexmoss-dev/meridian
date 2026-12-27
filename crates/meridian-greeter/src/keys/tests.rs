use super::*;

#[test]
fn keyboard_program_uses_find_binary_with_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let libexec = dir.path().join("libexec");
    std::fs::create_dir_all(&libexec).expect("create libexec");
    let binary = libexec.join("meridian-keyboard");
    std::fs::write(&binary, b"").expect("create binary");

    assert_eq!(keyboard_program(libexec.to_str().expect("utf8")), binary);
}
