use super::*;

#[test]
fn an_app_s_settings_go_by_its_entry_or_its_name() {
    assert_eq!(
        settings_name("org.example.Chat", "Chat"),
        "org-example-chat"
    );
    assert_eq!(
        settings_name("org.example.Chat.desktop", ""),
        "org-example-chat"
    );
    assert_eq!(settings_name("", "Some Tool"), "some-tool");
}

fn hint_value<T: Into<zbus::zvariant::Value<'static>>>(value: T) -> zbus::zvariant::OwnedValue {
    zbus::zvariant::OwnedValue::try_from(value.into()).expect("a hint value")
}

#[test]
fn sound_selection_confines_sandboxed_files_and_validates_names() {
    let mut suppressed = Properties::new();
    suppressed.insert("suppress-sound".to_owned(), hint_value(true));
    suppressed.insert("sound-file".to_owned(), hint_value("/tmp/a.wav"));
    assert_eq!(choose(&suppressed, true), None);
    assert_eq!(choose(&suppressed, false), None);

    let mut file_only = Properties::new();
    file_only.insert("sound-file".to_owned(), hint_value("file:///tmp/a.wav"));
    assert_eq!(
        choose(&file_only, true),
        Some(SoundChoice::File(PathBuf::from("/tmp/a.wav")))
    );
    assert_eq!(
        choose(&file_only, false),
        Some(SoundChoice::Name(MESSAGE_SOUND.to_owned()))
    );

    let mut file_and_name = Properties::new();
    file_and_name.insert("sound-file".to_owned(), hint_value("/etc/hostname"));
    file_and_name.insert("sound-name".to_owned(), hint_value("message-new-email"));
    assert_eq!(
        choose(&file_and_name, false),
        Some(SoundChoice::Name("message-new-email".to_owned()))
    );

    for invalid in ["", ".", "..", "../secret", "/etc/hostname", "a\\b", "a\0b"] {
        let mut hints = Properties::new();
        hints.insert("sound-name".to_owned(), hint_value(invalid));
        assert_eq!(
            choose(&hints, true),
            Some(SoundChoice::Name(MESSAGE_SOUND.to_owned())),
            "invalid sound-name {invalid:?} should fall back"
        );
    }
}
