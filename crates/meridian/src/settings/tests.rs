use super::*;

#[test]
fn button_layout_lists_each_side_from_its_edge() {
    let layout = ButtonLayout::parse("appmenu,minimize:maximize,close");
    assert_eq!(layout.left, [WindowButton::Minimize]);
    assert_eq!(layout.right, [WindowButton::Close, WindowButton::Maximize]);
    assert_eq!(
        ButtonLayout::default(),
        ButtonLayout::parse("appmenu:minimize,maximize,close")
    );
}

#[test]
fn button_layout_without_a_colon_is_all_left() {
    let layout = ButtonLayout::parse("close");
    assert_eq!(layout.left, [WindowButton::Close]);
    assert_eq!(layout.right, []);
}

#[test]
fn colours_are_read_from_hex() {
    assert_eq!(parse_color("#ff8000"), Some([1.0, 128.0 / 255.0, 0.0, 1.0]));
    assert_eq!(parse_color("ff8000"), None);
    assert_eq!(parse_color("#ff80"), None);
}

#[test]
fn the_dark_picture_is_the_light_one_unless_set() {
    let mut wallpaper = Wallpaper {
        picture: "file:///light.png".to_owned(),
        ..Wallpaper::default()
    };
    assert_eq!(wallpaper.picture_uri(true), Some("file:///light.png"));
    wallpaper.dark_picture = "file:///dark.png".to_owned();
    assert_eq!(wallpaper.picture_uri(true), Some("file:///dark.png"));
    assert_eq!(wallpaper.picture_uri(false), Some("file:///light.png"));
    wallpaper.placement = Placement::None;
    assert_eq!(wallpaper.picture_uri(false), None);
}

#[test]
fn layouts_and_their_variants_line_up() {
    let layout = KeyboardLayout::from_layouts(
        &["us".to_owned(), "de+nodeadkeys".to_owned()],
        &["caps:escape".to_owned()],
    );
    assert_eq!(layout.layouts, "us,de");
    assert_eq!(layout.variants, ",nodeadkeys");
    assert_eq!(layout.options, "caps:escape");
}

#[test]
fn layouts_without_variants_leave_the_variants_out() {
    let layout = KeyboardLayout::from_layouts(&["us".to_owned(), "ru".to_owned()], &[]);
    assert_eq!(layout.variants, "");
}

#[test]
fn the_system_keymap_needs_a_layout() {
    assert_eq!(
        KeyboardLayout::from_system("", "", "grp:alt_shift_toggle"),
        None
    );
    let layout = KeyboardLayout::from_system("us,ru", ",", "grp:alt_shift_toggle");
    assert_eq!(
        layout.map(|layout| layout.layouts),
        Some("us,ru".to_owned())
    );
}

#[test]
fn a_layout_is_short_for_its_language() {
    let names = ["English (US)", "Russian", "German"].map(str::to_owned);
    let layout = KeyboardLayout {
        layouts: "us,ru,de".to_owned(),
        ..KeyboardLayout::default()
    };
    assert_eq!(layout.short_names(&names), ["EN", "RU", "DE"]);
    let unknown = KeyboardLayout {
        layouts: "us".to_owned(),
        ..KeyboardLayout::default()
    };
    assert_eq!(unknown.short_names(&names), ["EN", "RU", "GE"]);
}

#[test]
fn repeat_is_counted_in_keys_a_second() {
    assert_eq!(
        KeyRepeat::from_settings(true, 50, 300),
        KeyRepeat {
            rate: 20,
            delay_ms: 300
        }
    );
    assert_eq!(KeyRepeat::from_settings(false, 30, 500).rate, 0);
}
