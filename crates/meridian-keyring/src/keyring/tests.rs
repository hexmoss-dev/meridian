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
fn the_session_collection_is_bounded_to_max_session_bytes() {
    let mut keyring = Keyring::session();
    keyring.create_item(large(0), false).unwrap();
    let before = (keyring.item_ids(), file_len(&keyring));
    assert!(before.1 <= MAX_SESSION_BYTES);
    assert!(matches!(
        keyring.create_item(large(1), false),
        Err(KeyringError::TooLarge(_))
    ));
    assert_eq!((keyring.item_ids(), file_len(&keyring)), before);
}

#[test]
fn sandboxed_app_items_are_capped_at_max_app_bytes() {
    let mut keyring = kept();
    let payload = vec![b'a'; format::MAX_SECRET];
    let make_app_draft = |app: &str, number: usize| Draft {
        label: format!("{app}-{number}"),
        attributes: Attributes::from([
            (crate::service::APP_ATTRIBUTE.to_owned(), app.to_owned()),
            ("n".to_owned(), number.to_string()),
        ]),
        content_type: "application/octet-stream".to_owned(),
        secret: Sealed::new(&payload),
    };
    for number in 0..3 {
        keyring
            .create_item(make_app_draft("org.example.AppA", number), false)
            .unwrap();
    }
    assert!(matches!(
        keyring.create_item(make_app_draft("org.example.AppA", 3), false),
        Err(KeyringError::TooLarge(_))
    ));
    assert!(
        keyring
            .create_item(make_app_draft("org.example.AppB", 0), false)
            .is_ok()
    );
    assert!(keyring.create_item(small(0), false).is_ok());
}

#[test]
fn open_and_load_reject_symlink_and_fifo_without_blocking() {
    use std::{
        fs,
        os::unix::fs::{OpenOptionsExt as _, symlink},
        sync::mpsc,
        time::Duration,
    };

    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.keyring");
    let keyring = Keyring::create(
        "real".to_owned(),
        real.clone(),
        "Real".to_owned(),
        b"password",
    )
    .unwrap();
    fs::write(&real, keyring.encode().unwrap()).unwrap();

    let link = dir.path().join("link.keyring");
    symlink(&real, &link).unwrap();
    assert!(
        matches!(open(&link, b"password"), Err(KeyringError::Broken { .. })),
        "open must reject symlinked keyring files"
    );
    assert!(
        Keyring::load("link".to_owned(), link).is_broken(),
        "Keyring::load must mark symlinked keyring files broken"
    );

    let fifo = dir.path().join("pipe.keyring");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let fifo_for_thread = fifo.clone();
    let handle = std::thread::spawn(move || {
        let is_broken = matches!(
            open(&fifo_for_thread, b"password"),
            Err(KeyringError::Broken { .. })
        );
        let _ = tx.send(is_broken);
    });
    let received = rx.recv_timeout(Duration::from_millis(300));
    if received.is_err() {
        let _ = fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
    }
    let _ = handle.join();
    assert!(
        received.expect("open must not block on FIFO"),
        "FIFO keyring file must return Broken"
    );
}
