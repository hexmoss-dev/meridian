use super::*;

fn kept() -> Keyring {
    Keyring::fresh(
        "login".to_owned(),
        Some(PathBuf::from("/nonexistent/login.keyring")),
        "Login".to_owned(),
        Key::from_array(&[1; KEY_LEN]),
        Kdf::DEFAULT,
        [0; crypto::SALT_LEN],
        [0; KEY_LEN + crypto::SEAL_OVERHEAD],
    )
}

/// About 13 MiB, every part within its own bound: four fit in a file,
/// a fifth does not.
fn large(number: usize) -> Draft {
    let mut attributes: Attributes = (0..210)
        .map(|filler| (format!("filler{filler}"), "v".repeat(MAX_STRING)))
        .collect();
    attributes.insert("number".to_owned(), number.to_string());
    Draft {
        label: "Large".to_owned(),
        attributes,
        content_type: "text/plain".to_owned(),
        secret: Sealed::new(b"x"),
    }
}

fn small(number: usize) -> Draft {
    Draft {
        label: "Small".to_owned(),
        attributes: Attributes::from([("small".to_owned(), number.to_string())]),
        content_type: "text/plain".to_owned(),
        secret: Sealed::new(b"x"),
    }
}

fn file_len(keyring: &Keyring) -> usize {
    let opened = keyring.opened().unwrap();
    format::file_len(&opened.header.label, &opened.contents)
}

#[test]
fn an_item_the_file_has_no_room_for_is_refused_and_the_rest_kept() {
    let mut keyring = kept();
    for number in 0..4 {
        keyring.create_item(large(number), false).unwrap();
    }
    let before = (keyring.item_ids(), file_len(&keyring));
    assert!(matches!(
        keyring.create_item(large(4), false),
        Err(KeyringError::TooLarge(_))
    ));
    assert_eq!((keyring.item_ids(), file_len(&keyring)), before);
    assert!(before.1 <= format::MAX_FILE);
    let (id, new) = keyring.create_item(small(0), false).unwrap();
    assert!(new);
    assert!(!before.0.contains(&id));
}

#[test]
fn a_change_the_file_has_no_room_for_leaves_the_item_as_it_was() {
    let mut keyring = kept();
    let (id, _) = keyring.create_item(small(0), false).unwrap();
    for number in 0..4 {
        keyring.create_item(large(number), false).unwrap();
    }
    let grown = large(9).attributes;
    assert!(matches!(
        keyring.change_item(id, |item| item.attributes = grown),
        Err(KeyringError::TooLarge(_))
    ));
    assert_eq!(keyring.item(id).unwrap().attributes, small(0).attributes);
}

#[test]
fn the_session_collection_kept_in_memory_has_no_such_bound() {
    let mut keyring = Keyring::session();
    for number in 0..5 {
        keyring.create_item(large(number), false).unwrap();
    }
    assert!(file_len(&keyring) > format::MAX_FILE);
}
