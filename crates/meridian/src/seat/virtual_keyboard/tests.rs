use std::io::Write;

use super::*;

fn keymap_file(text: &[u8]) -> OwnedFd {
    let mut file = tempfile::tempfile().expect("a file");
    file.write_all(text).expect("the keymap written");
    file.into()
}

fn us_keymap() -> String {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_names(
        &context,
        "",
        "",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("a US keymap")
    .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
}

#[test]
fn a_keymap_is_read_to_its_nul() {
    let mut text = us_keymap().into_bytes();
    text.push(0);
    let size = u32::try_from(text.len()).expect("a small keymap");
    let keymap = read_keymap(&keymap_file(&text), size).expect("the keymap");
    assert_eq!(keymap.layout_get_name(0), "English (US)");
}

#[test]
fn a_keymap_shorter_than_said_is_read_as_far_as_it_goes() {
    let text = us_keymap().into_bytes();
    let size = u32::try_from(text.len() + 4096).expect("a small keymap");
    assert!(read_keymap(&keymap_file(&text), size).is_ok());
}

#[test]
fn a_socket_is_no_keymap() {
    let (ours, _theirs) = std::os::unix::net::UnixStream::pair().expect("a socket");
    assert!(read_keymap(&OwnedFd::from(ours), 64).is_err());
}

#[test]
fn a_huge_keymap_is_refused() {
    let size = u32::try_from(LARGEST_KEYMAP + 1).expect("a size");
    assert!(read_keymap(&keymap_file(b"x"), size).is_err());
}
