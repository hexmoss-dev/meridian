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
