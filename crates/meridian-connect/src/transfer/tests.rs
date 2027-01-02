use std::{fs, os::unix::fs::symlink};

use sha2::{Digest as _, Sha256};

use super::*;
use crate::protocol::TransferOffer;

#[test]
fn sanitize_relative_path_blocks_traversal_absolute_and_control_chars() {
    assert_eq!(
        sanitize_relative_path("Photos/2026/beach.png").unwrap(),
        PathBuf::from("Photos/2026/beach.png")
    );
    for bad in [
        "",
        "/etc/passwd",
        "../secret.txt",
        "Photos/../../escape",
        "Photos/./file.txt",
        "Photos//file.txt",
        "C:/drive/file.txt",
        "dir\\evil.txt",
        "bad\0name.txt",
        "bad\nname.txt",
    ] {
        assert!(
            sanitize_relative_path(bad).is_err(),
            "expected {bad:?} to be rejected"
        );
    }
}

#[test]
fn unique_destination_path_appends_suffixes_and_respects_component_limit() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("report.pdf"), b"1").unwrap();
    let second = unique_destination_path(dir.path(), "report.pdf").unwrap();
    assert_eq!(second, dir.path().join("report (2).pdf"));
    fs::write(&second, b"2").unwrap();
    let third = unique_destination_path(dir.path(), "report.pdf").unwrap();
    assert_eq!(third, dir.path().join("report (3).pdf"));

    fs::write(dir.path().join("README"), b"1").unwrap();
    assert_eq!(
        unique_destination_path(dir.path(), "README").unwrap(),
        dir.path().join("README (2)")
    );

    // 255-byte UTF-8 filename must truncate stem cleanly on collision.
    let long_name = format!("{}.txt", "é".repeat(125));
    assert!(long_name.len() <= MAX_COMPONENT_BYTES);
    fs::write(dir.path().join(&long_name), b"1").unwrap();
    let suffixed = unique_destination_path(dir.path(), &long_name).unwrap();
    let suffixed_name = suffixed.file_name().unwrap().to_str().unwrap();
    assert!(suffixed_name.len() <= MAX_COMPONENT_BYTES);
    assert!(suffixed_name.ends_with(" (2).txt"));
}

#[test]
fn incoming_file_writer_persists_atomically_and_rejects_bad_checksum() {
    let dir = tempfile::tempdir().unwrap();
    let root_fd = open_receive_root(dir.path()).unwrap();
    let data = b"hello meridian connect!";
    let digest = hex::encode(Sha256::digest(data));

    let mut writer = IncomingFileWriter::create(
        &root_fd,
        dir.path(),
        Path::new("note.txt"),
        data.len() as u64,
    )
    .unwrap();
    writer.write_chunk(0, &data[..5]).unwrap();
    writer.write_chunk(5, &data[5..]).unwrap();
    let saved = writer.finish(&digest).unwrap();
    assert_eq!(saved, dir.path().join("note.txt"));
    assert_eq!(fs::read(&saved).unwrap(), data);

    // Bad checksum deletes the .part file and never writes destination.
    let mut writer = IncomingFileWriter::create(
        &root_fd,
        dir.path(),
        Path::new("corrupt.txt"),
        data.len() as u64,
    )
    .unwrap();
    writer.write_chunk(0, data).unwrap();
    assert!(matches!(
        writer.finish(&"00".repeat(32)),
        Err(TransferError::ChecksumMismatch(_))
    ));
    assert!(!dir.path().join("corrupt.txt").exists());
    let leftover_parts: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
        .collect();
    assert_eq!(leftover_parts.len(), 0);
}

#[test]
fn symlink_escape_and_toctou_swap_are_blocked_via_pinned_fds() {
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, b"top-secret").unwrap();

    // Sender blocks symlinks inside recursive folders.
    let src = tempfile::tempdir().unwrap();
    let folder = src.path().join("Album");
    fs::create_dir(&folder).unwrap();
    symlink(&secret, folder.join("leak.txt")).unwrap();
    assert!(matches!(
        collect_send_plan(&[folder]),
        Err(TransferError::UnsafeSymlink(_))
    ));

    // Receiver blocks symlinked receive_dir itself before creating anything.
    let recv_parent = tempfile::tempdir().unwrap();
    let symlinked_root = recv_parent.path().join("recv-link");
    symlink(outside.path(), &symlinked_root).unwrap();
    assert!(matches!(
        open_receive_root(&symlinked_root),
        Err(TransferError::UnsafeSymlink(_))
    ));

    // Receiver blocks symlink subdirectory via openat(O_NOFOLLOW).
    let recv = tempfile::tempdir().unwrap();
    symlink(outside.path(), recv.path().join("Album")).unwrap();
    let root_fd = open_receive_root(recv.path()).unwrap();
    let err = IncomingFileWriter::create(&root_fd, recv.path(), Path::new("Album/pwn.txt"), 4);
    assert!(matches!(err, Err(TransferError::UnsafeSymlink(_))));

    // Even if an attacker swaps the parent path to a symlink mid-transfer,
    // an already-open writer remains pinned to its original directory inode.
    let real_sub = recv.path().join("RealSub");
    let moved_sub = recv.path().join("MovedSub");
    let payload = b"stay-inside";
    let digest = hex::encode(Sha256::digest(payload));
    let mut writer = IncomingFileWriter::create(
        &root_fd,
        recv.path(),
        Path::new("RealSub/safe.txt"),
        payload.len() as u64,
    )
    .unwrap();
    fs::rename(&real_sub, &moved_sub).unwrap();
    symlink(outside.path(), &real_sub).unwrap();
    writer.write_chunk(0, payload).unwrap();
    let _ = writer.finish(&digest).unwrap();
    assert!(!outside.path().join("safe.txt").exists());
    assert_eq!(fs::read(moved_sub.join("safe.txt")).unwrap(), payload);
}

#[test]
fn folder_collision_remaps_and_rejects_duplicate_or_conflicting_entries() {
    let recv = tempfile::tempdir().unwrap();
    fs::create_dir(recv.path().join("Photos")).unwrap();
    let offer = TransferOffer {
        transfer_id: "tx-1".to_owned(),
        kind: WireTransferKind::Folder,
        title: "Photos".to_owned(),
        total_bytes: 15,
        entries: vec![
            OfferEntry {
                relative_path: "Photos".to_owned(),
                size: 0,
                is_dir: true,
            },
            OfferEntry {
                relative_path: "Photos/a.txt".to_owned(),
                size: 5,
                is_dir: false,
            },
            OfferEntry {
                relative_path: "Photos/sub/b.txt".to_owned(),
                size: 10,
                is_dir: false,
            },
        ],
        link_url: None,
        link_text: None,
    };

    let planned = plan_receive_destinations(recv.path(), &offer).unwrap();
    assert_eq!(planned.entries[0].0, PathBuf::from("Photos (2)"));
    assert_eq!(planned.entries[1].0, PathBuf::from("Photos (2)/a.txt"));
    assert_eq!(planned.entries[2].0, PathBuf::from("Photos (2)/sub/b.txt"));

    // Duplicate relative_path must be rejected.
    let dup_offer = TransferOffer {
        transfer_id: "tx-dup".to_owned(),
        kind: WireTransferKind::Files,
        title: "dup".to_owned(),
        total_bytes: 10,
        entries: vec![
            OfferEntry {
                relative_path: "a.txt".to_owned(),
                size: 5,
                is_dir: false,
            },
            OfferEntry {
                relative_path: "a.txt".to_owned(),
                size: 5,
                is_dir: false,
            },
        ],
        link_url: None,
        link_text: None,
    };
    assert!(matches!(
        plan_receive_destinations(recv.path(), &dup_offer),
        Err(TransferError::InvalidPath(_))
    ));
}

#[test]
fn validate_link_payload_validates_both_url_and_text_strictly() {
    let ok =
        validate_link_payload(Some("https://example.org/docs"), Some("Notes\t1\nline 2")).unwrap();
    assert_eq!(ok.title, "example.org");
    assert_eq!(ok.url.as_deref(), Some("https://example.org/docs"));
    assert_eq!(ok.text.as_deref(), Some("Notes\t1\nline 2"));

    // Disallowed control chars in text MUST be rejected even when url is valid.
    assert!(validate_link_payload(Some("https://example.org/docs"), Some("evil\x1b[31m")).is_err());
    assert!(validate_link_payload(Some("https://example.org/docs"), Some("bad\0text")).is_err());

    // Untrimmed control chars on URL must be rejected.
    assert!(validate_link_payload(Some("https://example.org/docs\n"), None).is_err());
    assert!(validate_link_payload(Some("\thttps://example.org/docs"), None).is_err());

    // Unsafe schemes and empty payloads are rejected.
    assert!(validate_link_payload(Some("file:///etc/passwd"), None).is_err());
    assert!(validate_link_payload(Some("javascript:alert(1)"), None).is_err());
    assert!(validate_link_payload(None, None).is_err());

    let text_only = validate_link_payload(None, Some("Quick note\nsecond line")).unwrap();
    assert_eq!(text_only.title, "Quick note");
    assert_eq!(text_only.url, None);
    assert_eq!(text_only.text.as_deref(), Some("Quick note\nsecond line"));
}

#[test]
fn receive_root_subdir_and_pinned_dirs_handle_nested_creation_and_reject_non_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a/b/c");
    let root_fd = open_receive_root(&nested).expect("creates missing nested root");
    assert!(nested.is_dir());

    let pinned_entries = vec![(
        PathBuf::from("sub/empty"),
        OfferEntry {
            relative_path: "sub/empty".to_owned(),
            size: 0,
            is_dir: true,
        },
    )];
    create_pinned_dirs(&root_fd, &pinned_entries).expect("create_pinned_dirs");
    assert!(nested.join("sub/empty").is_dir());

    let file = dir.path().join("regular");
    fs::write(&file, b"x").unwrap();
    assert!(matches!(
        open_receive_root(&file),
        Err(TransferError::Io(_))
    ));
    assert!(matches!(
        open_receive_root(&file.join("child")),
        Err(TransferError::Io(_))
    ));
    let parent_fd = open_receive_root(dir.path()).unwrap();
    assert!(matches!(
        ensure_subdir_fd(&parent_fd, Path::new("regular")),
        Err(TransferError::Io(_))
    ));

    let outside = tempfile::tempdir().unwrap();
    let link = dir.path().join("sym");
    symlink(outside.path(), &link).unwrap();
    assert!(matches!(
        open_receive_root(&link.join("child")),
        Err(TransferError::UnsafeSymlink(_))
    ));
}

#[test]
fn unique_names_preserve_stem_handle_dotfiles_and_exhaust_at_exact_limit() {
    let dir = tempfile::tempdir().unwrap();
    for special in [".hidden", "trailing."] {
        fs::write(dir.path().join(special), b"1").unwrap();
        let next = unique_destination_path(dir.path(), special).unwrap();
        assert_eq!(next, dir.path().join(format!("{special} (2)")));
    }

    let long_ascii = format!("{}.txt", "a".repeat(MAX_COMPONENT_BYTES - 4));
    fs::write(dir.path().join(&long_ascii), b"1").unwrap();
    let suffixed = unique_destination_path(dir.path(), &long_ascii).unwrap();
    let name = suffixed.file_name().unwrap().to_str().unwrap();
    assert_eq!(name.len(), MAX_COMPONENT_BYTES);
    assert!(name.starts_with("aaaa"));
    assert!(name.ends_with(" (2).txt"));

    // Extension whose suffix ` (2).<ext>` is exactly MAX_COMPONENT_BYTES falls back to plain suffix.
    let ext_250 = format!("a.{}", "x".repeat(MAX_COMPONENT_BYTES - 5));
    let dir_fd = open_receive_root(dir.path()).unwrap();
    fs::write(dir.path().join(&ext_250), b"1").unwrap();
    let chosen = unique_name_in_dir(&dir_fd, &ext_250).unwrap();
    assert_eq!(chosen.len(), MAX_COMPONENT_BYTES);
    assert!(chosen.starts_with("a.x"));
    assert!(chosen.ends_with(" (2)"));

    let exhaust = tempfile::tempdir().unwrap();
    let ex_fd = open_receive_root(exhaust.path()).unwrap();
    fs::write(exhaust.path().join("f"), b"").unwrap();
    for i in 2..=MAX_COLLISION_ATTEMPTS {
        fs::write(exhaust.path().join(format!("f ({i})")), b"").unwrap();
    }
    let last = unique_name_in_dir(&ex_fd, "f").expect("MAX_COLLISION_ATTEMPTS + 1 succeeds");
    assert_eq!(last, format!("f ({})", MAX_COLLISION_ATTEMPTS + 1));
    fs::write(exhaust.path().join(&last), b"").unwrap();
    assert!(matches!(
        unique_name_in_dir(&ex_fd, "f"),
        Err(TransferError::CollisionExhausted(_))
    ));
}

fn file_offer(id: &str, entries: Vec<OfferEntry>, total_bytes: u64) -> TransferOffer {
    TransferOffer {
        transfer_id: id.to_owned(),
        kind: WireTransferKind::Files,
        title: id.to_owned(),
        total_bytes,
        entries,
        link_url: None,
        link_text: None,
    }
}

#[test]
fn plan_receive_enforces_empty_and_max_transfer_entry_bounds() {
    let recv = tempfile::tempdir().unwrap();
    assert!(matches!(
        plan_receive_destinations(recv.path(), &file_offer("empty", Vec::new(), 0)),
        Err(TransferError::LimitExceeded(_))
    ));

    let mut entries: Vec<OfferEntry> = (0..MAX_TRANSFER_ENTRIES)
        .map(|i| OfferEntry {
            relative_path: format!("f{i}.txt"),
            size: 1,
            is_dir: false,
        })
        .collect();
    let max_offer = file_offer("max", entries.clone(), MAX_TRANSFER_ENTRIES as u64);
    assert_eq!(
        plan_receive_destinations(recv.path(), &max_offer)
            .expect("exact MAX_TRANSFER_ENTRIES")
            .entries
            .len(),
        MAX_TRANSFER_ENTRIES
    );

    entries.push(OfferEntry {
        relative_path: "overflow.txt".to_owned(),
        size: 1,
        is_dir: false,
    });
    let over = file_offer("over", entries, (MAX_TRANSFER_ENTRIES + 1) as u64);
    assert!(matches!(
        plan_receive_destinations(recv.path(), &over),
        Err(TransferError::LimitExceeded(_))
    ));
}

#[test]
fn plan_receive_rejects_ancestor_conflict_and_enforces_total_byte_bounds() {
    let recv = tempfile::tempdir().unwrap();
    let conflict = file_offer(
        "conflict",
        vec![
            OfferEntry {
                relative_path: "same".to_owned(),
                size: 1,
                is_dir: false,
            },
            OfferEntry {
                relative_path: "same/child".to_owned(),
                size: 1,
                is_dir: false,
            },
        ],
        2,
    );
    assert!(matches!(
        plan_receive_destinations(recv.path(), &conflict),
        Err(TransferError::InvalidPath(_))
    ));

    let mismatch = file_offer(
        "mismatch",
        vec![OfferEntry {
            relative_path: "one.bin".to_owned(),
            size: 10,
            is_dir: false,
        }],
        99,
    );
    assert!(matches!(
        plan_receive_destinations(recv.path(), &mismatch),
        Err(TransferError::LimitExceeded(_))
    ));

    let exact_bytes = file_offer(
        "exact-bytes",
        vec![OfferEntry {
            relative_path: "huge.bin".to_owned(),
            size: MAX_TRANSFER_BYTES,
            is_dir: false,
        }],
        MAX_TRANSFER_BYTES,
    );
    assert!(plan_receive_destinations(recv.path(), &exact_bytes).is_ok());
}

#[test]
fn collect_send_plan_walks_files_folders_deduplicates_roots_and_enforces_depth() {
    assert!(matches!(
        collect_send_plan(&[]),
        Err(TransferError::LimitExceeded(_))
    ));

    let root = tempfile::tempdir().unwrap();
    let d1 = root.path().join("d1");
    let d2 = root.path().join("d2");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();
    let f1 = d1.join("doc.txt");
    let f2 = d2.join("doc.txt");
    fs::write(&f1, b"hello").unwrap();
    fs::write(&f2, b"world!").unwrap();

    let single_file = collect_send_plan(std::slice::from_ref(&f1)).unwrap();
    assert_eq!(single_file.kind, TransferKind::Files);
    assert_eq!(single_file.title, "doc.txt");
    assert_eq!(single_file.total_bytes, 5);
    assert_eq!(single_file.files_total, 1);

    let single_folder = collect_send_plan(std::slice::from_ref(&d1)).unwrap();
    assert_eq!(single_folder.kind, TransferKind::Folder);
    assert_eq!(single_folder.title, "d1");
    assert_eq!(single_folder.entries.len(), 2);

    let multi = collect_send_plan(&[f1, f2, d1]).unwrap();
    assert_eq!(multi.kind, TransferKind::Files);
    assert_eq!(multi.title, "3 items");
    let rels: Vec<&str> = multi
        .entries
        .iter()
        .map(|e| e.relative_path.as_str())
        .collect();
    assert!(rels.contains(&"doc.txt"));
    assert!(rels.contains(&"doc (2).txt"));

    // Exact MAX_PATH_DEPTH succeeds; one deeper fails.
    let depth_root = tempfile::tempdir().unwrap();
    let mut cur = depth_root.path().join("l1");
    for level in 2..=MAX_PATH_DEPTH {
        cur = cur.join(format!("l{level}"));
    }
    fs::create_dir_all(&cur).unwrap();
    let top = depth_root.path().join("l1");
    assert_eq!(
        collect_send_plan(std::slice::from_ref(&top))
            .unwrap()
            .entries
            .len(),
        MAX_PATH_DEPTH
    );
    fs::create_dir(cur.join("too_deep")).unwrap();
    assert!(matches!(
        collect_send_plan(&[top]),
        Err(TransferError::LimitExceeded(_))
    ));
}

#[test]
fn collect_send_plan_enforces_entry_count_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let sample = dir.path().join("doc.txt");
    fs::write(&sample, b"x").unwrap();

    let exact = vec![sample; MAX_TRANSFER_ENTRIES];
    let plan = collect_send_plan(&exact).unwrap();
    assert_eq!(plan.entries.len(), MAX_TRANSFER_ENTRIES);

    let missing = dir.path().join("missing.txt");
    let over = vec![missing; MAX_TRANSFER_ENTRIES + 1];
    assert!(matches!(
        collect_send_plan(&over),
        Err(TransferError::LimitExceeded(
            "invalid number of paths to send"
        ))
    ));
}
