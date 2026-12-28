use super::snapshot::{
    MAX_SNAPSHOT_BYTES, MAX_SNAPSHOT_DEPTH, MAX_SNAPSHOT_ITEMS, MAX_WIRE_CHUNK_BYTES, MenuItemKind,
    MenuItemSnapshot, MenuSnapshot, SnapshotError, ToggleState, TopMenuSnapshot, decode, encode,
    wire_chunks,
};

fn action(id: u32, label: &str) -> MenuItemSnapshot {
    MenuItemSnapshot {
        id,
        label: label.to_owned(),
        mnemonic: None,
        kind: MenuItemKind::Action,
        enabled: true,
        destructive: false,
        toggle: ToggleState::None,
        icon: None,
        accelerator: None,
    }
}

fn nested_submenu(depth: usize, next_id: &mut u32) -> MenuItemSnapshot {
    let id = *next_id;
    *next_id += 1;
    if depth == 0 {
        return action(id, "Leaf");
    }
    MenuItemSnapshot {
        id,
        label: format!("Level {depth}"),
        mnemonic: None,
        kind: MenuItemKind::Submenu(vec![nested_submenu(depth - 1, next_id)]),
        enabled: true,
        destructive: false,
        toggle: ToggleState::None,
        icon: None,
        accelerator: None,
    }
}

#[test]
fn round_trip_all_item_variants_and_fields() {
    let snapshot = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "File".to_owned(),
            mnemonic: Some('F'),
            items: vec![
                MenuItemSnapshot {
                    id: 2,
                    label: "Save".to_owned(),
                    mnemonic: Some('S'),
                    kind: MenuItemKind::Action,
                    enabled: true,
                    destructive: false,
                    toggle: ToggleState::None,
                    icon: Some("document-save-symbolic".to_owned()),
                    accelerator: Some("Ctrl+S".to_owned()),
                },
                MenuItemSnapshot {
                    id: 0,
                    label: String::new(),
                    mnemonic: None,
                    kind: MenuItemKind::Separator,
                    enabled: false,
                    destructive: false,
                    toggle: ToggleState::None,
                    icon: None,
                    accelerator: None,
                },
                MenuItemSnapshot {
                    id: 0,
                    label: "Formatting".to_owned(),
                    mnemonic: None,
                    kind: MenuItemKind::Heading,
                    enabled: false,
                    destructive: false,
                    toggle: ToggleState::None,
                    icon: None,
                    accelerator: None,
                },
                MenuItemSnapshot {
                    id: 3,
                    label: "Word Wrap".to_owned(),
                    mnemonic: Some('W'),
                    kind: MenuItemKind::Action,
                    enabled: true,
                    destructive: false,
                    toggle: ToggleState::Checkbox(true),
                    icon: None,
                    accelerator: None,
                },
                MenuItemSnapshot {
                    id: 4,
                    label: "Sort by Name".to_owned(),
                    mnemonic: None,
                    kind: MenuItemKind::Action,
                    enabled: true,
                    destructive: false,
                    toggle: ToggleState::Radio(true),
                    icon: None,
                    accelerator: None,
                },
                MenuItemSnapshot {
                    id: 5,
                    label: "Recent".to_owned(),
                    mnemonic: Some('R'),
                    kind: MenuItemKind::Submenu(vec![MenuItemSnapshot {
                        id: 6,
                        label: "Delete All".to_owned(),
                        mnemonic: None,
                        kind: MenuItemKind::Action,
                        enabled: false,
                        destructive: true,
                        toggle: ToggleState::Radio(false),
                        icon: None,
                        accelerator: None,
                    }]),
                    enabled: true,
                    destructive: false,
                    toggle: ToggleState::None,
                    icon: None,
                    accelerator: None,
                },
            ],
        }],
    };

    let bytes = encode(&snapshot).expect("encode valid snapshot");
    let decoded = decode(&bytes).expect("decode valid snapshot");
    assert_eq!(decoded, snapshot);

    let ids = decoded.collect_ids();
    assert!(ids.top_menus.contains(&1));
    assert!(ids.submenus.contains(&1));
    assert!(ids.submenus.contains(&5));
    assert!(ids.actions.contains(&2));
    assert!(ids.actions.contains(&3));
    assert!(ids.actions.contains(&4));
    assert!(ids.actions.contains(&6));
    assert!(!ids.actions.contains(&0));
    assert!(!ids.actions.contains(&5));
}

#[test]
fn enforces_payload_size_limit() {
    let oversized = vec![0_u8; MAX_SNAPSHOT_BYTES + 1];
    assert_eq!(
        decode(&oversized),
        Err(SnapshotError::PayloadTooLarge {
            size: MAX_SNAPSHOT_BYTES + 1,
            limit: MAX_SNAPSHOT_BYTES,
        })
    );

    let huge = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "X".repeat(MAX_SNAPSHOT_BYTES),
            mnemonic: None,
            items: Vec::new(),
        }],
    };
    assert!(matches!(
        encode(&huge),
        Err(SnapshotError::PayloadTooLarge {
            limit: MAX_SNAPSHOT_BYTES,
            ..
        })
    ));
}

#[test]
fn enforces_item_count_limit_on_encode_and_decode() {
    let at_limit = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "Big".to_owned(),
            mnemonic: None,
            items: (2..=u32::try_from(MAX_SNAPSHOT_ITEMS).expect("fits u32"))
                .map(|id| action(id, "Item"))
                .collect(),
        }],
    };
    let encoded = encode(&at_limit).expect("exact item limit must encode");
    assert_eq!(
        decode(&encoded).expect("exact item limit must decode"),
        at_limit
    );

    let mut over_limit = at_limit;
    over_limit.menus[0].items.push(action(
        u32::try_from(MAX_SNAPSHOT_ITEMS + 1).expect("fits u32"),
        "Overflow",
    ));
    assert_eq!(
        encode(&over_limit),
        Err(SnapshotError::TooManyItems {
            limit: MAX_SNAPSHOT_ITEMS,
        })
    );

    // Crafted wire header declaring 501 top-level menus must fail before allocation.
    let mut forged = Vec::new();
    forged.extend_from_slice(b"MMNU");
    forged.extend_from_slice(&1_u16.to_le_bytes());
    forged.extend_from_slice(&0_u16.to_le_bytes());
    forged.extend_from_slice(&((MAX_SNAPSHOT_ITEMS + 1) as u16).to_le_bytes());
    assert_eq!(
        decode(&forged),
        Err(SnapshotError::TooManyItems {
            limit: MAX_SNAPSHOT_ITEMS,
        })
    );
}

#[test]
fn enforces_nesting_depth_limit() {
    let mut next_id = 2;
    let at_depth = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "Deep".to_owned(),
            mnemonic: None,
            items: vec![nested_submenu(MAX_SNAPSHOT_DEPTH - 1, &mut next_id)],
        }],
    };
    let encoded = encode(&at_depth).expect("depth 8 must encode");
    assert_eq!(decode(&encoded).expect("depth 8 must decode"), at_depth);

    let mut next_id = 2;
    let too_deep = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "TooDeep".to_owned(),
            mnemonic: None,
            items: vec![nested_submenu(MAX_SNAPSHOT_DEPTH, &mut next_id)],
        }],
    };
    assert_eq!(
        encode(&too_deep),
        Err(SnapshotError::MaxDepthExceeded {
            limit: MAX_SNAPSHOT_DEPTH,
        })
    );
}

#[test]
fn rejects_duplicate_zero_and_corrupt_fields() {
    let dup = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 10,
            label: "File".to_owned(),
            mnemonic: None,
            items: vec![action(10, "Clash")],
        }],
    };
    assert_eq!(encode(&dup), Err(SnapshotError::DuplicateItemId(10)));

    let zero_action = MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "File".to_owned(),
            mnemonic: None,
            items: vec![action(0, "Bad")],
        }],
    };
    assert_eq!(encode(&zero_action), Err(SnapshotError::InvalidItemId(0)));

    let valid = encode(&MenuSnapshot {
        menus: vec![TopMenuSnapshot {
            id: 1,
            label: "File".to_owned(),
            mnemonic: None,
            items: vec![action(2, "Open")],
        }],
    })
    .expect("valid");
    let mut with_trailing = valid.clone();
    with_trailing.push(0xFF);
    assert_eq!(decode(&with_trailing), Err(SnapshotError::TrailingBytes(1)));

    let mut bad_version = valid;
    bad_version[4] = 99;
    assert_eq!(
        decode(&bad_version),
        Err(SnapshotError::UnsupportedVersion(99))
    );
}

#[test]
fn wire_chunks_reassembles_all_boundary_sizes() {
    for size in [
        0,
        1,
        MAX_WIRE_CHUNK_BYTES - 1,
        MAX_WIRE_CHUNK_BYTES,
        MAX_WIRE_CHUNK_BYTES + 1,
        MAX_WIRE_CHUNK_BYTES * 2,
        MAX_WIRE_CHUNK_BYTES * 2 + 17,
    ] {
        let input: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let (chunks, last) = wire_chunks(&input);
        let mut rebuilt = Vec::new();
        for chunk in chunks {
            assert!(chunk.len() <= MAX_WIRE_CHUNK_BYTES);
            rebuilt.extend_from_slice(chunk);
        }
        assert!(last.len() <= MAX_WIRE_CHUNK_BYTES);
        rebuilt.extend_from_slice(last);
        assert_eq!(rebuilt, input, "failed round-trip for size {size}");
    }
}
