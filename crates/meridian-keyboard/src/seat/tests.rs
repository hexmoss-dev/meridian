use super::*;

fn told(edited: &mut Edited, text: &str) -> String {
    edited.told(text.to_owned());
    edited.before().expect("a text told")
}

#[test]
fn a_field_telling_its_text_with_the_edits_taken_in_is_as_it_tells() {
    let mut edited = Edited::default();
    assert_eq!(told(&mut edited, "say "), "say ");
    edited.edit(0, "hello ");
    assert_eq!(edited.before().as_deref(), Some("say hello "));
    assert_eq!(told(&mut edited, "say hello "), "say hello ");
    edited.edit(1, ",");
    assert_eq!(told(&mut edited, "say hello,"), "say hello,");
    assert!(edited.edits.is_empty());
}

#[test]
fn a_field_telling_its_text_as_the_last_edit_came_has_that_edit_laid_over() {
    let mut edited = Edited::default();
    edited.edit(0, "Hello ");
    assert_eq!(told(&mut edited, ""), "Hello ");
    edited.edit(1, ",");
    assert_eq!(told(&mut edited, "Hello "), "Hello,");
    edited.edit(0, " world ");
    assert_eq!(told(&mut edited, "Hello,"), "Hello, world ");
    edited.edit(7, "");
    assert_eq!(told(&mut edited, "Hello, world "), "Hello,");
}

#[test]
fn a_change_of_the_app_s_own_is_taken_in_and_the_edits_since_kept() {
    let mut edited = Edited::default();
    assert_eq!(told(&mut edited, "one two"), "one two");
    edited.edit(0, "x");
    // The cursor went back over "two" as the edit came.
    assert_eq!(told(&mut edited, "one "), "one x");
    edited.edit(0, "y");
    assert_eq!(told(&mut edited, "one x"), "one xy");
    assert_eq!(edited.edits.len(), 1);
}

#[test]
fn a_field_telling_the_text_round_the_cursor_fits_by_its_end() {
    let mut edited = Edited::default();
    assert_eq!(
        told(&mut edited, "a long line of text"),
        "a long line of text"
    );
    edited.edit(0, "s");
    assert_eq!(told(&mut edited, "line of texts"), "line of texts");
    assert!(edited.edits.is_empty());
}

#[test]
fn pending_edits_stay_bounded_and_preserve_text_when_field_lags() {
    let mut edited = Edited::default();
    assert_eq!(told(&mut edited, "start "), "start ");
    for _ in 0..100 {
        edited.edit(0, "a");
    }
    assert!(edited.edits.len() <= 16);
    let typed = format!("start {}", "a".repeat(100));
    assert_eq!(edited.before().as_deref(), Some(typed.as_str()));

    edited.edit(1, "b");
    assert!(edited.edits.len() <= 16);
    let expected = format!("start {}b", "a".repeat(99));
    assert_eq!(edited.before().as_deref(), Some(expected.as_str()));
    assert_eq!(told(&mut edited, &expected), expected);
    assert!(edited.edits.is_empty());
}

#[test]
fn partial_catchup_after_overflow_drains_acknowledged_edits() {
    let mut edited = Edited::default();
    assert_eq!(told(&mut edited, "p:"), "p:");
    for i in 0..24 {
        let digit = (i % 10).to_string();
        edited.edit(0, &digit);
    }
    assert!(edited.edits.len() <= 16);
    assert_eq!(
        told(&mut edited, "p:012345678901"),
        "p:012345678901234567890123"
    );
    assert_eq!(edited.edits.len(), 12);
}

#[test]
fn mid_character_surrounding_cursor_clamps_to_char_boundary() {
    assert_eq!(surrounding_prefix("café", 4), "caf");
    assert_eq!(surrounding_prefix("привіт", 3), "п");
    assert_eq!(surrounding_prefix("hello", 99), "hello");
}

#[test]
fn commit_chunks_preserves_utf8_boundaries_and_reconstructs_large_text() {
    assert_eq!(commit_chunks(""), vec![""]);
    assert_eq!(commit_chunks("short"), vec!["short"]);

    let large = "привіт 🌍 ".repeat(400);
    assert!(large.len() > MAX_COMMIT_BYTES * 2);
    let chunks = commit_chunks(&large);
    assert!(chunks.len() >= 3);
    assert!(
        chunks
            .iter()
            .all(|chunk| !chunk.is_empty() && chunk.len() <= MAX_COMMIT_BYTES)
    );
    assert_eq!(chunks.concat(), large);
}

struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn read_keymap_rejects_zero_and_oversized_keymap() {
    use std::io::Write as _;

    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(
        &context,
        "evdev",
        "pc105",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("compile us keymap");
    let raw = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);

    let dir = TempDir(std::env::temp_dir().join(format!(
        "meridian-keyboard-seat-test-{}",
        std::process::id()
    )));
    std::fs::create_dir_all(&dir.0).expect("create temp dir");
    let path = dir.0.join("keymap");

    let valid_bytes = raw.as_bytes();
    let mut file = std::fs::File::create(&path).expect("create valid keymap");
    file.write_all(valid_bytes).expect("write valid keymap");
    let fd: OwnedFd = std::fs::File::open(&path).expect("open valid").into();
    assert!(read_keymap(fd, valid_bytes.len()).is_some());

    let oversized = MAX_KEYMAP_BYTES + 1;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("reopen keymap");
    file.set_len(oversized as u64).expect("pad keymap");
    let fd: OwnedFd = std::fs::File::open(&path).expect("open oversized").into();
    assert!(
        read_keymap(fd, oversized).is_none(),
        "keymap larger than 2 MiB must be rejected"
    );

    let fd: OwnedFd = std::fs::File::open(&path).expect("open zero").into();
    assert!(read_keymap(fd, 0).is_none());

    let (pipe_read, _pipe_write) = std::io::pipe().expect("pipe");
    assert!(read_keymap(pipe_read.into(), 16).is_none());
}
