use super::*;
use crate::crypto::DIGEST_LEN;

/// Cheap costs, for tests only.
pub(crate) const QUICK: Kdf = Kdf {
    memory_kib: 8,
    iterations: 1,
    lanes: 1,
};

fn keyring() -> (Header, Key, Contents) {
    let master = Key::random();
    let (salt, wrapped) = wrap(&master, b"password", QUICK).unwrap();
    let header = Header {
        kdf: QUICK,
        salt,
        wrapped,
        index_key: crypto::random(),
        label: "Login".to_owned(),
        created: 10,
        modified: 20,
        index: Vec::new(),
    };
    let contents = Contents {
        next_id: 3,
        items: vec![Item {
            id: 2,
            label: "Mail".to_owned(),
            created: 11,
            modified: 12,
            attributes: BTreeMap::from([
                ("user".to_owned(), "me".to_owned()),
                ("server".to_owned(), "mail.example".to_owned()),
            ]),
            content_type: "text/plain".to_owned(),
            secret: Sealed::new(b"hunter2"),
        }],
    };
    (header, master, contents)
}

#[test]
fn a_keyring_reads_back_as_written() {
    let (header, master, contents) = keyring();
    let file = write(&header, &master, &contents);
    let (read, _) = read_header(&file).unwrap();
    assert_eq!(read.label, "Login");
    assert_eq!(read.index.len(), 1);
    assert_eq!(read.index[0].id, 2);
    let unwrapped = unwrap(&read, b"password").unwrap();
    assert_eq!(&*unwrapped, &*master);
    let (_, back) = read_contents(&file, &unwrapped).unwrap();
    assert_eq!(back.next_id, 3);
    let item = &back.items[0];
    assert_eq!(item.label, "Mail");
    assert_eq!(item.attributes, contents.items[0].attributes);
    assert_eq!(&*item.secret.reveal(), b"hunter2");
    assert_eq!((item.created, item.modified), (11, 12));
}

#[test]
fn the_length_of_a_file_is_known_before_writing_it() {
    let (header, master, mut contents) = keyring();
    assert_eq!(
        file_len(&header.label, &contents),
        write(&header, &master, &contents).len()
    );
    contents.items.clear();
    assert_eq!(
        file_len(&header.label, &contents),
        write(&header, &master, &contents).len()
    );
}

#[test]
fn a_wrong_password_says_so() {
    let (header, master, contents) = keyring();
    let file = write(&header, &master, &contents);
    let (read, _) = read_header(&file).unwrap();
    assert_eq!(
        unwrap(&read, b"wrong").unwrap_err(),
        FormatError::WrongPassword
    );
}

#[test]
fn a_locked_keyring_finds_items_by_their_attributes() {
    let (header, master, contents) = keyring();
    let file = write(&header, &master, &contents);
    let (read, _) = read_header(&file).unwrap();
    let wanted = |pairs: &[(&str, &str)]| {
        let attributes = pairs
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        digests(&read.index_key, &attributes)
    };
    assert!(index_matches(
        &read.index[0].digests,
        &wanted(&[("user", "me")])
    ));
    assert!(!index_matches(
        &read.index[0].digests,
        &wanted(&[("user", "you")])
    ));
    assert!(index_matches(&read.index[0].digests, &wanted(&[])));
}

#[test]
fn every_flipped_bit_or_cut_fails_and_never_panics() {
    let (header, master, contents) = keyring();
    let file = write(&header, &master, &contents);
    for bit in 0..file.len() * 8 {
        let mut changed = file.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        assert!(read_contents(&changed, &master).is_err(), "bit {bit}");
    }
    for len in 0..file.len() {
        assert!(
            read_contents(&file[..len], &master).is_err(),
            "cut at {len}"
        );
    }
}

#[test]
fn counts_larger_than_the_file_are_caught_before_reserving() {
    let (header, master, contents) = keyring();
    let file = write(&header, &master, &contents);
    let (_, body) = read_header(&file).unwrap();
    // The index count, before the one entry: its id, count and two digests.
    let at = body - (4 + 4 + 2 * DIGEST_LEN) - 4;
    let mut changed = file.clone();
    changed[at..at + 4].copy_from_slice(&50_000u32.to_le_bytes());
    assert_eq!(read_header(&changed).unwrap_err(), FormatError::Truncated);
}

#[test]
fn other_files_are_not_keyrings() {
    assert_eq!(read_header(b"").unwrap_err(), FormatError::NotKeyring);
    assert_eq!(
        read_header(b"[keyring]\nlabel=Login\n").unwrap_err(),
        FormatError::NotKeyring
    );
    let mut later = MAGIC.to_vec();
    later.extend_from_slice(&2u16.to_le_bytes());
    assert_eq!(read_header(&later).unwrap_err(), FormatError::Version(2));
}

#[test]
fn read_contents_rejects_duplicate_item_ids_and_handles_large_keyrings() {
    let (header, master, _) = keyring();
    let items: Vec<Item> = (1..=2_000)
        .map(|id| Item {
            id,
            label: format!("item-{id}"),
            created: 1,
            modified: 1,
            attributes: BTreeMap::new(),
            content_type: "text/plain".to_owned(),
            secret: Sealed::new(b"x"),
        })
        .collect();
    let large = Contents {
        next_id: 2_001,
        items,
    };
    let file = write(&header, &master, &large);
    let (_, back) = read_contents(&file, &master).unwrap();
    assert_eq!(back.items.len(), 2_000);

    let dup = Contents {
        next_id: 5,
        items: vec![
            Item {
                id: 1,
                label: "a".to_owned(),
                created: 1,
                modified: 1,
                attributes: BTreeMap::new(),
                content_type: "text/plain".to_owned(),
                secret: Sealed::new(b"x"),
            },
            Item {
                id: 1,
                label: "b".to_owned(),
                created: 1,
                modified: 1,
                attributes: BTreeMap::new(),
                content_type: "text/plain".to_owned(),
                secret: Sealed::new(b"y"),
            },
        ],
    };
    let dup_file = write(&header, &master, &dup);
    assert!(matches!(
        read_contents(&dup_file, &master),
        Err(FormatError::Malformed(_))
    ));
}

#[test]
fn wrap_aad_binds_header_params_and_bounds_and_item_len_hold() {
    let (header, master, contents) = keyring();
    let kek = QUICK.derive(b"password", &header.salt).unwrap();
    let mut expected_aad = Vec::new();
    expected_aad.extend_from_slice(MAGIC);
    expected_aad.extend_from_slice(&VERSION.to_le_bytes());
    expected_aad.extend_from_slice(&QUICK.memory_kib.to_le_bytes());
    expected_aad.extend_from_slice(&QUICK.iterations.to_le_bytes());
    expected_aad.extend_from_slice(&QUICK.lanes.to_le_bytes());
    expected_aad.extend_from_slice(&header.salt);
    assert_eq!(
        &*crypto::open(&kek, &header.wrapped, &expected_aad).unwrap(),
        &*master
    );
    assert!(crypto::open(&kek, &header.wrapped, b"").is_err());

    let empty = Contents {
        next_id: 1,
        items: Vec::new(),
    };
    assert_eq!(
        item_len(&contents.items[0]),
        file_len(&header.label, &contents) - file_len(&header.label, &empty)
    );

    let mut max_label_header = header;
    max_label_header.label = "a".repeat(MAX_STRING);
    let max_label_file = write(&max_label_header, &master, &empty);
    let (read, _) = read_header(&max_label_file).unwrap();
    assert_eq!(read.label.len(), MAX_STRING);

    let mut buf = vec![0_u8; 14];
    buf[10..14].copy_from_slice(&5_u32.to_le_bytes());
    let mut reader = Reader {
        bytes: &buf,
        at: 10,
    };
    assert_eq!(reader.count(MAX_ITEMS).unwrap_err(), FormatError::Truncated);

    let at_limit = vec![0_u8; MAX_FILE];
    assert_eq!(read_header(&at_limit).unwrap_err(), FormatError::NotKeyring);
    let over_limit = vec![0_u8; MAX_FILE + 1];
    assert_eq!(read_header(&over_limit).unwrap_err(), FormatError::TooLarge);
}
