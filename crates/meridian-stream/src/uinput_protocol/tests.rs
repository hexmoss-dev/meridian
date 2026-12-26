use super::*;

fn basic_pad() -> PadConfig {
    PadConfig {
        name: "Test Pad".to_owned(),
        ids: (3, 0x045e, 0x028e, 0x0110),
        keys: vec![KeyCode::BTN_SOUTH.0, KeyCode::KEY_A.0, KeyCode::BTN_LEFT.0],
        axes: vec![
            AxisConfig {
                code: AbsoluteAxisCode::ABS_X.0,
                value: 0,
                minimum: -32768,
                maximum: 32767,
                fuzz: 0,
                flat: 0,
                resolution: 0,
            },
            AxisConfig {
                code: AbsoluteAxisCode::ABS_MT_POSITION_X.0,
                value: 0,
                minimum: 0,
                maximum: 1000,
                fuzz: 0,
                flat: 0,
                resolution: 0,
            },
        ],
        rumble: true,
    }
}

#[test]
fn validate_pad_strips_non_gamepad_keys_and_axes() {
    let valid = validate_pad(&basic_pad()).expect("gamepad accepted");
    assert_eq!(valid.keys, vec![KeyCode::BTN_SOUTH.0]);
    assert!(!valid.key_set.contains(&KeyCode::KEY_A.0));
    assert!(!valid.key_set.contains(&KeyCode::BTN_LEFT.0));
    assert_eq!(valid.axes.len(), 1);
    assert_eq!(valid.axes[0].code, AbsoluteAxisCode::ABS_X.0);
}

#[test]
fn validate_pad_rejects_keyboard_and_touchscreen() {
    let keyboard = PadConfig {
        name: "Keyboard".to_owned(),
        ids: (3, 1, 1, 1),
        keys: vec![KeyCode::KEY_A.0, KeyCode::KEY_ENTER.0],
        axes: Vec::new(),
        rumble: false,
    };
    assert!(validate_pad(&keyboard).is_err());

    let mut touch = basic_pad();
    touch.keys.push(KeyCode::BTN_TOUCH.0);
    assert!(validate_pad(&touch).is_err());
}

#[test]
fn validate_pad_caps_name_bytes_for_evdev_limit() {
    let mut ascii = basic_pad();
    ascii.name = "a".repeat(79);
    let valid_ascii = validate_pad(&ascii).expect("79-byte ascii accepted");
    assert!(
        valid_ascii.name.len() <= 78,
        "name must stay <= 78 bytes for evdev UINPUT_MAX_NAME_SIZE assertion, got {}",
        valid_ascii.name.len()
    );

    let mut utf8 = basic_pad();
    utf8.name = "é".repeat(45);
    let valid_utf8 = validate_pad(&utf8).expect("multi-byte utf8 accepted");
    assert!(
        valid_utf8.name.len() <= 78,
        "utf8 name must stay <= 78 bytes, got {}",
        valid_utf8.name.len()
    );
}

#[test]
fn validate_pad_rejects_inverted_axis_range_and_negative_tolerances() {
    let mut inverted = basic_pad();
    inverted.axes[0].minimum = 100;
    inverted.axes[0].maximum = -100;
    assert!(
        validate_pad(&inverted).is_err(),
        "minimum > maximum must be rejected"
    );

    let mut neg_fuzz = basic_pad();
    neg_fuzz.axes[0].fuzz = -1;
    assert!(
        validate_pad(&neg_fuzz).is_err(),
        "negative fuzz must be rejected"
    );

    let mut neg_flat = basic_pad();
    neg_flat.axes[0].flat = -1;
    assert!(
        validate_pad(&neg_flat).is_err(),
        "negative flat must be rejected"
    );

    let mut neg_res = basic_pad();
    neg_res.axes[0].resolution = -1;
    assert!(
        validate_pad(&neg_res).is_err(),
        "negative resolution must be rejected"
    );
}
