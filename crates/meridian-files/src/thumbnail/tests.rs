#[test]
fn a_thumbnail_is_named_for_its_file_s_address() {
    // The specification's own example.
    assert_eq!(
        super::name_of("file:///home/jens/photos/me.png"),
        "c6ee772d9e49320e97ec29a7eb5b1697.png"
    );
}
