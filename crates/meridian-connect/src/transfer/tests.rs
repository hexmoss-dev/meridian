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
