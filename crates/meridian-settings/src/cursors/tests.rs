use super::*;

fn xcursor(images: &[(u32, u32)]) -> Vec<u8> {
    let mut file = Vec::new();
    let header = 16u32;
    let count = u32::try_from(images.len()).unwrap();
    for word in [u32::from_le_bytes(*MAGIC), header, 0x1_0000, count] {
        file.extend(word.to_le_bytes());
    }
    let mut position = header + count * 12;
    for &(size, _) in images {
        for word in [IMAGE, size, position] {
            file.extend(word.to_le_bytes());
        }
        position += 36 + size * size * 4;
    }
    for &(size, pixel) in images {
        for word in [36, IMAGE, size, 1, size, size, 0, 0, 0] {
            file.extend(u32::to_le_bytes(word));
        }
        for _ in 0..size * size {
            file.extend(pixel.to_le_bytes());
        }
    }
    file
}

#[test]
fn the_image_nearest_the_size_asked_for_is_read() {
    let file = xcursor(&[(24, 0xff00_00ff), (48, 0xffff_0000), (96, 0xff00_ff00)]);
    let picture = picture(&file, 64).unwrap();
    assert_eq!((picture.width, picture.height), (48, 48));
    assert_eq!(picture.pixels[..4], [0x00, 0x00, 0xff, 0xff]);
    assert_eq!(picture.pixels.len(), 48 * 48 * 4);
}

#[test]
fn a_file_cut_short_or_of_another_kind_is_no_picture() {
    let file = xcursor(&[(24, 0xffff_ffff)]);
    assert_eq!(picture(&file[..file.len() - 1], 24), None);
    assert_eq!(picture(b"#!/bin/sh\n", 24), None);
    assert_eq!(picture(&[], 24), None);
}

#[test]
fn the_cursors_a_theme_has_are_found_by_any_of_their_names() {
    let folder = std::env::temp_dir().join(format!("meridian-cursors-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("left_ptr"), xcursor(&[(24, 1)])).unwrap();
    std::fs::write(folder.join("xterm"), xcursor(&[(32, 2)])).unwrap();
    let found = pictures(&folder, 32);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        found
            .iter()
            .map(|picture| picture.width)
            .collect::<Vec<_>>(),
        [24, 32]
    );
}

#[test]
fn zero_or_overflowing_xcursor_dimensions_are_rejected() {
    let mut zero = Vec::new();
    for word in [u32::from_le_bytes(*MAGIC), 16, 0x1_0000, 1] {
        zero.extend(word.to_le_bytes());
    }
    for word in [IMAGE, 24, 28] {
        zero.extend(word.to_le_bytes());
    }
    for word in [36, IMAGE, 24, 1, 0, 0, 0, 0, 0] {
        zero.extend(word.to_le_bytes());
    }
    assert_eq!(picture(&zero, 24), None);

    let mut huge = zero;
    huge[28 + 16..28 + 20].copy_from_slice(&0x4000_0001_u32.to_le_bytes());
    huge[28 + 20..28 + 24].copy_from_slice(&1_u32.to_le_bytes());
    assert_eq!(picture(&huge, 24), None);
}

#[test]
fn pictures_skips_fifo_and_oversized_cursor_files() {
    use std::{fs, os::unix::fs::OpenOptionsExt as _, sync::mpsc, time::Duration};

    let fifo_dir = tempfile::tempdir().unwrap();
    let fifo = fifo_dir.path().join("default");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    fs::write(fifo_dir.path().join("left_ptr"), xcursor(&[(24, 1)])).unwrap();

    let (tx, rx) = mpsc::channel();
    let folder = fifo_dir.path().to_path_buf();
    let handle = std::thread::spawn(move || {
        let widths: Vec<u32> = pictures(&folder, 24)
            .into_iter()
            .map(|picture| picture.width)
            .collect();
        let _ = tx.send(widths);
    });
    let received = rx.recv_timeout(Duration::from_millis(300));
    if received.is_err() {
        let _ = fs::OpenOptions::new()
            .write(true)
            .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
            .open(&fifo);
    }
    let _ = handle.join();
    assert_eq!(
        received.expect("pictures must not block on FIFO cursor file"),
        vec![24]
    );

    let oversized_dir = tempfile::tempdir().unwrap();
    let mut huge = xcursor(&[(24, 1)]);
    huge.resize(16 * 1024 * 1024 + 64, 0);
    fs::write(oversized_dir.path().join("default"), huge).unwrap();
    assert_eq!(pictures(oversized_dir.path(), 24), Vec::new());
}
