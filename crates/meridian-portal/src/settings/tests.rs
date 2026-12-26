use super::*;

#[test]
fn a_title_s_font_is_the_interface_s_in_bold() {
    assert_eq!(bold("Sans 11"), "Sans Bold 11");
    assert_eq!(bold("Noto Sans Italic 10.5"), "Noto Sans Italic Bold 10.5");
    assert_eq!(bold("Sans"), "Sans Bold");
}

#[test]
fn a_trailing_star_covers_a_subtree() {
    assert!(matches(
        "org.gnome.desktop.*",
        "org.gnome.desktop.interface"
    ));
    assert!(!matches(
        "org.gnome.desktop.*",
        "org.freedesktop.appearance"
    ));
    assert!(matches(
        "org.freedesktop.appearance",
        "org.freedesktop.appearance"
    ));
    assert!(!matches("org.freedesktop", "org.freedesktop.appearance"));
    assert!(matches("", "org.freedesktop.appearance"));
}

#[test]
fn validate_patterns_caps_read_all_pattern_count() {
    let ok = vec!["org.freedesktop.*".to_owned(); MAX_READ_ALL_PATTERNS];
    assert!(validate_patterns(&ok).is_ok());

    let over = vec!["org.freedesktop.*".to_owned(); MAX_READ_ALL_PATTERNS + 1];
    let (kind, _) = validate_patterns(&over).expect_err("excess ReadAll patterns must fail");
    assert_eq!(kind, error::LIMITS_EXCEEDED);
}
