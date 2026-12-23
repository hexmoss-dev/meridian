use super::{Setting, XSettings, valid_name};

#[test]
fn settings_are_laid_out_as_the_spec_has_them() {
    let mut settings = XSettings {
        window: 0,
        values: std::collections::BTreeMap::new(),
        serial: 3,
    };
    settings
        .values
        .insert("Xft/DPI".to_owned(), (Setting::Integer(98_304), 2));
    let data = settings.serialized();
    let mut expected = vec![u8::from(cfg!(target_endian = "big")), 0, 0, 0];
    expected.extend(3_u32.to_ne_bytes());
    expected.extend(1_u32.to_ne_bytes());
    expected.extend([0, 0]);
    expected.extend(7_u16.to_ne_bytes());
    expected.extend(b"Xft/DPI\0");
    expected.extend(2_u32.to_ne_bytes());
    expected.extend(98_304_i32.to_ne_bytes());
    assert_eq!(data, expected);
}

#[test]
fn a_string_is_told_by_its_length_and_padded() {
    let mut settings = XSettings {
        window: 0,
        values: std::collections::BTreeMap::new(),
        serial: 1,
    };
    settings
        .values
        .insert("Net/ThemeName".to_owned(), (Setting::from("Adwaita"), 0));
    let data = settings.serialized();
    let mut expected = vec![u8::from(cfg!(target_endian = "big")), 0, 0, 0];
    expected.extend(1_u32.to_ne_bytes());
    expected.extend(1_u32.to_ne_bytes());
    expected.extend([1, 0]);
    expected.extend(13_u16.to_ne_bytes());
    expected.extend(b"Net/ThemeName\0\0\0");
    expected.extend(0_u32.to_ne_bytes());
    expected.extend(7_u32.to_ne_bytes());
    expected.extend(b"Adwaita\0");
    assert_eq!(data, expected);
}

#[test]
fn names_are_checked() {
    assert!(valid_name("Gdk/WindowScalingFactor"));
    assert!(!valid_name("Gdk//Scale"));
    assert!(!valid_name("/Gdk"));
    assert!(!valid_name("Net/3D"));
}
