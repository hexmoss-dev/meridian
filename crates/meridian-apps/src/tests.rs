use super::*;

#[test]
fn a_name_and_icon_are_read_as_kept() {
    let folder = std::env::temp_dir().join(format!("meridian-apps-{}", std::process::id()));
    let icon = folder.join("source.svg");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&icon, "<svg/>").unwrap();
    write(&folder, "org.example.Notes", "Notes", Some(&icon)).unwrap();
    std::fs::remove_file(&icon).unwrap();
    let kept = read(&folder, "org.example.Notes");
    write(&folder, "plain", "Plain", None).unwrap();
    let plain = read(&folder, "plain");
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        kept,
        Some(Kept {
            name: "Notes".to_owned(),
            icon: Some(folder.join("org.example.Notes.svg")),
            from: Some(icon),
        })
    );
    assert_eq!(plain.map(|plain| plain.icon), Some(None));
}

#[test]
fn an_icon_changed_since_it_was_kept_is_kept_again() {
    let folder = std::env::temp_dir().join(format!("meridian-apps-changed-{}", std::process::id()));
    let (icon, other) = (folder.join("source.svg"), folder.join("other.svg"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&icon, "<svg/>").unwrap();
    std::fs::write(&other, "<svg/>").unwrap();
    write(&folder, "notes", "Notes", Some(&icon)).unwrap();
    let kept = read(&folder, "notes").unwrap();
    let as_kept = kept.is_of(Some(&icon));
    let elsewhere = kept.is_of(Some(&other));
    let lost = kept.is_of(None);
    std::fs::File::options()
        .write(true)
        .open(&icon)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_mins(1))
        .unwrap();
    let updated = kept.is_of(Some(&icon));
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(as_kept);
    assert!(!elsewhere);
    assert!(!lost);
    assert!(!updated);
}

#[test]
fn only_an_id_that_can_name_a_file_is_kept() {
    assert_eq!(
        file_name("org.example.Notes.desktop").as_deref(),
        Some("org.example.Notes")
    );
    assert_eq!(file_name("../escape"), None);
    assert_eq!(file_name("a/b"), None);
    assert_eq!(file_name(".desktop"), None);
}

#[test]
fn keep_runs_off_thread_without_requiring_a_main_loop() {
    let dir = std::env::temp_dir().join(format!("meridian-apps-off-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let icon = dir.join("source.svg");
    std::fs::write(&icon, "<svg/>").expect("icon file");

    let id = format!("org.example.OffThread{}", std::process::id());
    let mut keyfile = KeyFile::new();
    keyfile.set_string("Desktop Entry", "Name", "OffThread");
    keyfile.set_string("Desktop Entry", "Icon", &icon.to_string_lossy());
    let entry = DesktopEntry::of(
        format!("{id}.desktop"),
        &dir.join(format!("{id}.desktop")),
        keyfile,
    )
    .expect("desktop entry");

    let cache = folder();
    let _ = std::fs::remove_file(cache.join(format!("{id}.ini")));
    let _ = std::fs::remove_file(cache.join(format!("{id}.svg")));

    keep(&id, &entry);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut saved = None;
    while std::time::Instant::now() < deadline {
        if let Some(found) = kept(&id) {
            saved = Some(found);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let _ = std::fs::remove_file(cache.join(format!("{id}.ini")));
    let _ = std::fs::remove_file(cache.join(format!("{id}.svg")));
    let _ = std::fs::remove_dir_all(&dir);

    let saved = saved.expect("keep writes metadata asynchronously on worker thread");
    assert_eq!(saved.name, "OffThread");
    assert_eq!(saved.icon, Some(cache.join(format!("{id}.svg"))));
}

#[test]
fn icon_cache_update_replaces_file_atomically_and_leaves_no_temp_files() {
    use std::{io::Read as _, os::unix::fs::MetadataExt as _};

    let folder = std::env::temp_dir().join(format!("meridian-apps-atomic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("temp dir");
    let original = folder.join("good.svg");
    std::fs::write(&original, "<svg>old</svg>").expect("original icon");
    write(&folder, "org.example.Atomic", "Atomic", Some(&original)).expect("initial write");

    let cached = folder.join("org.example.Atomic.svg");
    let old_ino = std::fs::metadata(&cached).expect("initial metadata").ino();
    let mut reader = std::fs::File::open(&cached).expect("open existing cached icon");

    let updated = folder.join("next.svg");
    std::fs::write(&updated, "<svg>updated-icon</svg>").expect("updated icon");
    write(&folder, "org.example.Atomic", "Atomic", Some(&updated)).expect("replacement write");

    let mut old_bytes = String::new();
    reader
        .read_to_string(&mut old_bytes)
        .expect("existing open reader sees original bytes");
    assert_eq!(old_bytes, "<svg>old</svg>");

    let new_ino = std::fs::metadata(&cached).expect("updated metadata").ino();
    assert_ne!(new_ino, old_ino, "cached icon must be replaced via rename");
    assert_eq!(
        std::fs::read_to_string(&cached).expect("updated cached icon"),
        "<svg>updated-icon</svg>"
    );

    let unreadable = folder.join("bad.svg");
    std::fs::create_dir_all(&unreadable).expect("directory posing as icon");
    assert!(write(&folder, "org.example.Atomic", "Atomic", Some(&unreadable)).is_err());
    assert_eq!(
        std::fs::read_to_string(&cached).expect("cached icon stays intact after error"),
        "<svg>updated-icon</svg>"
    );

    let temps: Vec<_> = std::fs::read_dir(&folder)
        .expect("read dir")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        })
        .collect();
    std::fs::remove_dir_all(&folder).expect("remove temp dir");
    assert!(temps.is_empty(), "leftover temp files: {temps:?}");
}

#[test]
fn write_rejects_fifo_and_oversized_icon_without_hanging_or_leaking_temp() {
    let dir = std::env::temp_dir().join(format!("meridian-apps-bounds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");

    // A FIFO posing as an icon must fail immediately instead of blocking the worker.
    let fifo = dir.join("trap.png");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo runs");
    assert!(status.success(), "mkfifo failed");
    let dir_clone = dir.clone();
    let fifo_clone = fifo.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let res = write(&dir_clone, "org.example.Fifo", "Fifo", Some(&fifo_clone));
        let _ = tx.send(res.is_err());
    });
    let outcome = rx.recv_timeout(std::time::Duration::from_millis(250));
    if outcome.is_err() {
        let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
        let _ = worker.join();
        let _ = std::fs::remove_dir_all(&dir);
        panic!("write must reject FIFO icon without blocking");
    }
    worker.join().expect("worker");
    assert!(outcome.expect("channel"), "FIFO icon must return Err");

    // An oversized regular file must fail without leaving target or temp files.
    let huge = dir.join("huge.png");
    let file = std::fs::File::create(&huge).expect("create huge file");
    file.set_len(16 * 1024 * 1024 + 1).expect("set_len");
    drop(file);
    assert!(
        write(&dir, "org.example.Huge", "Huge", Some(&huge)).is_err(),
        "icon past 16 MiB cap must return Err"
    );
    assert!(!dir.join("org.example.Huge.png").exists());
    let temps: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        })
        .collect();
    std::fs::remove_dir_all(&dir).expect("cleanup");
    assert!(temps.is_empty(), "leftover temp files: {temps:?}");
}

#[test]
fn write_removes_previous_cached_icon_when_extension_changes() {
    let dir = std::env::temp_dir().join(format!("meridian-apps-ext-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");

    let png = dir.join("icon.png");
    let svg = dir.join("icon.svg");
    std::fs::write(&png, b"png").expect("png");
    std::fs::write(&svg, b"<svg/>").expect("svg");

    write(&dir, "org.example.Swap", "Swap", Some(&png)).expect("first write");
    assert!(dir.join("org.example.Swap.png").is_file());

    write(&dir, "org.example.Swap", "Swap", Some(&svg)).expect("second write");
    assert!(dir.join("org.example.Swap.svg").is_file());
    assert!(
        !dir.join("org.example.Swap.png").exists(),
        "stale old-extension icon copy must be removed"
    );

    std::fs::remove_dir_all(&dir).expect("cleanup");
}
