use std::{
    fs,
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _, symlink},
    sync::mpsc,
    time::Duration,
};

use super::*;

#[test]
fn aliases_rejects_oversized_symlink_and_fifo_without_blocking() {
    let oversized_dir = tempfile::tempdir().unwrap();
    let oversized_store = Store::open(oversized_dir.path()).unwrap();
    let mut oversized = "# ".to_owned();
    oversized.push_str(&"a".repeat(64 * 1024 + 64));
    oversized.push_str("\ndefault=login\n");
    fs::write(oversized_dir.path().join(ALIASES), oversized).unwrap();
    assert!(
        oversized_store.aliases().is_empty(),
        "oversized aliases file must be rejected"
    );

    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("aliases");
    fs::write(&target, "default=login\n").unwrap();
    let link_dir = tempfile::tempdir().unwrap();
    let link_store = Store::open(link_dir.path()).unwrap();
    symlink(&target, link_dir.path().join(ALIASES)).unwrap();
    assert!(
        link_store.aliases().is_empty(),
        "symlinked aliases file must be rejected"
    );

    let fifo_dir = tempfile::tempdir().unwrap();
    let fifo_store = Store::open(fifo_dir.path()).unwrap();
    let fifo = fifo_dir.path().join(ALIASES);
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _ = tx.send(fifo_store.aliases());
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
        received.expect("Store::aliases must not block on FIFO"),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn save_and_save_aliases_do_not_follow_planted_new_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();

    let aliases_victim = outside.path().join("aliases_victim");
    fs::write(&aliases_victim, "untouched").unwrap();
    symlink(&aliases_victim, dir.path().join(format!("{ALIASES}.new"))).unwrap();

    let entries = vec![("default".to_owned(), "login".to_owned())];
    store.save_aliases(&entries).unwrap();
    assert_eq!(
        fs::read_to_string(&aliases_victim).unwrap(),
        "untouched",
        "save_aliases must not follow planted aliases.new symlink"
    );
    assert!(
        !fs::symlink_metadata(dir.path().join(ALIASES))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(store.aliases(), entries);

    let keyring_victim = outside.path().join("keyring_victim");
    fs::write(&keyring_victim, "untouched").unwrap();
    let path = store.path("login");
    symlink(
        &keyring_victim,
        path.with_extension(format!("{EXTENSION}.new")),
    )
    .unwrap();
    let keyring =
        Keyring::create("login".to_owned(), path.clone(), "Login".to_owned(), b"pw").unwrap();
    store.save(&keyring).unwrap();
    assert_eq!(
        fs::read_to_string(&keyring_victim).unwrap(),
        "untouched",
        "save must not follow planted login.keyring.new symlink"
    );
    assert!(
        !fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .all(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.starts_with('.') || !name.ends_with(".new")
            }),
        "no hidden .new temp files should remain after save"
    );
}

#[test]
fn open_rejects_symlinked_directory_without_changing_target_mode() {
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

    let parent = tempfile::tempdir().unwrap();
    let link = parent.path().join("keyrings");
    symlink(&target, &link).unwrap();

    assert!(
        matches!(Store::open(&link), Err(StoreError::Directory { .. })),
        "Store::open must refuse a symlinked keyring directory"
    );
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o755,
        "symlink target permissions must stay untouched"
    );

    let real = parent.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
    let _store = Store::open(&real).unwrap();
    assert_eq!(
        fs::metadata(&real).unwrap().permissions().mode() & 0o777,
        0o700,
        "Store::open must tighten an existing real directory to 0700"
    );
}
