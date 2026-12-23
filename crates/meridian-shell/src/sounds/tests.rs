use super::*;

#[test]
fn the_network_is_heard_going_and_coming_but_not_through_sleep() {
    let sounds = |states: &[u32]| {
        let mut before = None;
        let mut heard = Vec::new();
        for &state in states {
            if let Some(now) = network_of(state) {
                heard.extend(network_sound(before, now));
                before = Some(now);
            }
        }
        heard
    };
    assert_eq!(
        sounds(&[70, 30, 20, 40, 70]),
        [
            "network-connectivity-lost",
            "network-connectivity-established"
        ]
    );
    assert_eq!(sounds(&[70, 30, 10, 40, 70]), [""; 0]);
    assert_eq!(sounds(&[70, 40, 70]), [""; 0]);
    assert_eq!(sounds(&[20]), [""; 0]);
}

#[test]
fn sound_name_validation_accepts_only_single_path_entries() {
    assert!(is_valid_name("message-new-instant"));
    assert!(is_valid_name(&"a".repeat(MAX_NAME_BYTES)));
    for rejected in [
        "",
        ".",
        "..",
        "../secret",
        "/etc/hostname",
        "a/b",
        "a\\b",
        "a\0b",
    ] {
        assert!(!is_valid_name(rejected), "should reject {rejected:?}");
    }
    assert!(!is_valid_name(&"a".repeat(MAX_NAME_BYTES + 1)));
}
