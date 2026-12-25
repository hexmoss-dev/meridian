use std::{
    cell::{Cell, RefCell},
    fs, io,
    os::unix::fs::symlink,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::*;

fn sample_kept(id: u32) -> Kept {
    (
        id,
        format!("App {id}"),
        format!("org.example.app{id}"),
        format!("Summary {id}"),
        format!("Body {id}"),
        "mail-unread".to_owned(),
        Vec::new(),
        i64::from(id) * 1_000,
        false,
    )
}

#[test]
fn load_kept_rejects_fifo_without_blocking() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fifo = dir.path().join("notifications");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("mkfifo");

    let path = fifo.clone();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let result = read_kept_bytes(&path, MAX_STORE_BYTES);
        let _ = tx.send(result);
    });

    let Ok(result) = rx.recv_timeout(Duration::from_millis(300)) else {
        drop(fs::OpenOptions::new().write(true).open(&fifo));
        let _ = reader.join();
        panic!("read_kept_bytes blocked on FIFO");
    };
    reader.join().expect("reader thread");

    let err = result.expect_err("FIFO store must be rejected");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    assert!(load_kept(&fifo, MAX_STORE_BYTES).is_none());
}

#[test]
fn read_kept_bytes_rejects_non_regular_device() {
    let dir = tempfile::tempdir().expect("tempdir");
    let link = dir.path().join("notifications");
    symlink("/dev/null", &link).expect("symlink /dev/null");

    let err = read_kept_bytes(&link, MAX_STORE_BYTES).expect_err("device store must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn load_kept_rejects_file_over_store_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notifications");
    let encoded = encode_kept(&[sample_kept(1), sample_kept(2), sample_kept(3)]);
    fs::write(&path, &encoded).expect("write store");

    let exact_limit = encoded.len() as u64;
    assert_eq!(
        load_kept(&path, exact_limit).map(|kept| kept.len()),
        Some(3)
    );

    let smaller_limit = exact_limit - 1;
    let err = read_kept_bytes(&path, smaller_limit).expect_err("oversized store must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(load_kept(&path, smaller_limit).is_none());
}

#[test]
fn decode_kept_caps_entries_at_max_kept() {
    let total = u32::try_from(MAX_KEPT + 25).expect("fits u32");
    let many: Vec<Kept> = (1..=total).map(sample_kept).collect();
    let encoded = encode_kept(&many);

    let decoded = decode_kept(&encoded).expect("decode kept");
    assert_eq!(decoded.len(), MAX_KEPT);
    let ids: Vec<u32> = decoded.iter().map(|entry| entry.0).collect();
    let expected: Vec<u32> = (26..=total).collect();
    assert_eq!(ids, expected);
}

#[test]
fn spawn_restore_runs_off_thread_without_blocking_main_loop() {
    let mut looping = meridian_loop::Loop::new().expect("event loop");
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notifications");
    let expected = vec![sample_kept(7), sample_kept(9)];
    fs::write(&path, encode_kept(&expected)).expect("write store");

    let received = Rc::new(RefCell::new(None));
    let capture = Rc::clone(&received);
    spawn_restore(path, move |kept| {
        capture.replace(Some(kept));
    });

    assert!(
        received.borrow().is_none(),
        "restore must run off-thread and not deliver synchronously on the main loop"
    );

    let deadline = Instant::now() + Duration::from_secs(2);
    while received.borrow().is_none() && Instant::now() < deadline {
        looping
            .turn(Some(Duration::from_millis(5)))
            .expect("loop turn");
    }
    assert_eq!(*received.borrow(), Some(expected));
}

#[test]
fn merge_restored_preserves_live_notifications_and_caps_at_max_kept() {
    let mut live = vec![notification_from_kept(sample_kept(1))];
    let last_id = Cell::new(1);

    let total = u32::try_from(MAX_KEPT).expect("fits u32");
    let restored: Vec<Notification> = (1..=total)
        .map(sample_kept)
        .map(notification_from_kept)
        .collect();

    let kept_restored = merge_restored(&mut live, &last_id, restored);
    assert_eq!(live.len(), MAX_KEPT);
    assert_eq!(kept_restored.len(), MAX_KEPT - 1);
    assert_eq!(
        live.last().map(|n| n.id),
        Some(1),
        "live notification stays newest with its assigned id"
    );
    assert!(last_id.get() >= total);
    let mut unique_ids: Vec<u32> = live.iter().map(|n| n.id).collect();
    unique_ids.sort_unstable();
    unique_ids.dedup();
    assert_eq!(unique_ids.len(), live.len(), "merged ids must stay unique");
}

#[test]
fn merge_restored_reassigns_colliding_restored_ids() {
    let mut live = vec![notification_from_kept(sample_kept(1))];
    let last_id = Cell::new(1);
    let restored = vec![
        notification_from_kept(sample_kept(1)),
        notification_from_kept(sample_kept(2)),
    ];

    let kept_restored = merge_restored(&mut live, &last_id, restored);
    assert_eq!(kept_restored.len(), 2);
    assert_eq!(live.iter().map(|n| n.id).collect::<Vec<_>>(), vec![3, 2, 1]);
    assert_eq!(last_id.get(), 3);
}
