use std::collections::HashMap;

use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use super::*;

fn owned_variant(value: impl Into<Variant<'static>>) -> OwnedVariant {
    OwnedVariant::try_from(value.into()).expect("owned variant")
}

fn obj_path(raw: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(raw).expect("valid object path")
}

#[test]
fn shortcut_spec_encoding_includes_optional_trigger_and_validates_bounds() {
    let specs = vec![
        ShortcutSpec::new("play-pause", "Play or pause").preferred_trigger("CTRL+SHIFT+p"),
        ShortcutSpec::new("next", "Next track").preferred_trigger(""),
    ];
    let encoded = encode_shortcuts(&specs).expect("valid shortcuts encode");
    assert_eq!(encoded.len(), 2);
    assert_eq!(encoded[0].0, "play-pause");
    assert_eq!(
        encoded[0].1.get("description"),
        Some(&Variant::from("Play or pause"))
    );
    assert_eq!(
        encoded[0].1.get("preferred_trigger"),
        Some(&Variant::from("CTRL+SHIFT+p"))
    );
    assert_eq!(encoded[1].0, "next");
    assert!(!encoded[1].1.contains_key("preferred_trigger"));

    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new("", "Empty id")]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new("bad\nid", "Control char")]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new(
            "id",
            "x".repeat(MAX_DESCRIPTION_BYTES + 1)
        )]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    assert!(matches!(
        encode_shortcuts(&[ShortcutSpec::new("id", "desc").preferred_trigger("CTRL+\0a")]),
        Err(GlobalShortcutsError::Failed(_))
    ));
    let too_many: Vec<ShortcutSpec> = (0..=MAX_SHORTCUTS)
        .map(|i| ShortcutSpec::new(format!("s{i}"), "desc"))
        .collect();
    assert!(matches!(
        encode_shortcuts(&too_many),
        Err(GlobalShortcutsError::Failed(_))
    ));
}

#[test]
fn parse_session_handle_accepts_string_and_object_path_and_rejects_invalid() {
    let as_string = Results::from([(
        "session_handle".to_owned(),
        owned_variant("/org/freedesktop/portal/desktop/session/s1/tok"),
    )]);
    assert_eq!(
        parse_session_handle(&as_string)
            .expect("string handle")
            .as_str(),
        "/org/freedesktop/portal/desktop/session/s1/tok"
    );

    let as_path = Results::from([(
        "session_handle".to_owned(),
        owned_variant(obj_path("/org/freedesktop/portal/desktop/session/s2/tok")),
    )]);
    assert_eq!(
        parse_session_handle(&as_path)
            .expect("object path handle")
            .as_str(),
        "/org/freedesktop/portal/desktop/session/s2/tok"
    );

    let invalid = Results::from([("session_handle".to_owned(), owned_variant("not-a-path"))]);
    assert!(matches!(
        parse_session_handle(&invalid),
        Err(GlobalShortcutsError::Failed(_))
    ));

    let missing = Results::new();
    assert!(matches!(
        parse_session_handle(&missing),
        Err(GlobalShortcutsError::Failed(_))
    ));
}

#[test]
fn parse_shortcuts_results_and_activation_tokens_enforce_types_and_bounds() {
    let valid_wire = vec![
        (
            "play".to_owned(),
            HashMap::from([
                ("description", Variant::from("Play")),
                ("trigger_description", Variant::from("Ctrl+Shift+P")),
            ]),
        ),
        (
            String::new(),
            HashMap::from([("description", Variant::from("Ignored empty id"))]),
        ),
    ];
    let results = Results::from([("shortcuts".to_owned(), owned_variant(valid_wire))]);
    let parsed = parse_shortcuts_results(&results).expect("parses shortcuts");
    assert_eq!(
        parsed,
        vec![BoundShortcut::new("play", "Play", "Ctrl+Shift+P")]
    );

    let empty_results = Results::new();
    assert_eq!(
        parse_shortcuts_results(&empty_results).unwrap(),
        Vec::<BoundShortcut>::new()
    );

    let malformed = Results::from([("shortcuts".to_owned(), owned_variant(42_u32))]);
    assert!(matches!(
        parse_shortcuts_results(&malformed),
        Err(GlobalShortcutsError::Failed(_))
    ));

    let good_opts = HashMap::from([("activation_token".to_owned(), owned_variant("tok-1"))]);
    assert_eq!(parse_activation_token(&good_opts).as_deref(), Some("tok-1"));

    let bad_ctrl = HashMap::from([("activation_token".to_owned(), owned_variant("tok\n1"))]);
    assert_eq!(parse_activation_token(&bad_ctrl), None);

    let bad_len = HashMap::from([(
        "activation_token".to_owned(),
        owned_variant("x".repeat(MAX_ACTIVATION_TOKEN_BYTES + 1)),
    )]);
    assert_eq!(parse_activation_token(&bad_len), None);

    assert!(
        configure_options(Some("tok-ok"))
            .unwrap()
            .contains_key("activation_token")
    );
    assert!(configure_options(Some("")).unwrap().is_empty());
    assert!(matches!(
        configure_options(Some("bad\rtoken")),
        Err(GlobalShortcutsError::Failed(_))
    ));

    // Multibyte UTF-8 truncation steps back to a valid char boundary.
    assert_eq!(truncate_utf8("éé", 3), "é");
    assert_eq!(truncate_utf8("abc", 3), "abc");
}
