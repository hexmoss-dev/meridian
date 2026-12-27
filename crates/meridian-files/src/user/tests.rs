use super::*;

static CACHE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn the_user_s_folders_are_read_as_the_shell_would_their_names() {
    let named = r#"# written by xdg-user-dirs-update
XDG_DOWNLOAD_DIR="$HOME/Down loads"
XDG_MUSIC_DIR="/srv/music"
XDG_PICTURES_DIR="$HOME/My \"Pictures\""
XDG_TEMPLATES_DIR="$HOME/"
XDG_VIDEOS_DIR="Videos"
"#;
    let home = Path::new("/home/someone");
    let at = |folder| folder_in(named, folder, home);
    assert_eq!(at(Folder::Downloads), Some(home.join("Down loads")));
    assert_eq!(at(Folder::Music), Some(PathBuf::from("/srv/music")));
    assert_eq!(at(Folder::Pictures), Some(home.join("My \"Pictures\"")));
    assert_eq!(at(Folder::Templates), None);
    assert_eq!(at(Folder::Videos), None);
    assert_eq!(at(Folder::Documents), None);
    assert_eq!(at(Folder::Desktop), Some(home.join("Desktop")));
}

#[test]
fn user_dirs_honors_home_boundary_disabled_entries_and_last_wins() {
    let named = r#"
XDG_DOCUMENTS_DIR="$HOME_BACKUP/Docs"
XDG_DOWNLOAD_DIR="$HOME"
XDG_DESKTOP_DIR="$HOME/"
XDG_PICTURES_DIR="$HOME/First"
XDG_PICTURES_DIR="$HOME/Second"
"#;
    let home = Path::new("/home/someone");
    assert_eq!(
        folder_in(named, Folder::Documents, home),
        None,
        "$HOME_BACKUP must not match $HOME prefix"
    );
    assert_eq!(
        folder_in(named, Folder::Downloads, home),
        None,
        "$HOME disables the user directory"
    );
    assert_eq!(
        folder_in(named, Folder::Desktop, home),
        None,
        "explicit $HOME/ disables Desktop instead of falling back to default"
    );
    assert_eq!(
        folder_in(named, Folder::Pictures, home),
        Some(home.join("Second")),
        "later assignment in user-dirs.dirs must win"
    );
}

#[test]
fn user_dirs_cache_reuses_entries_and_invalidates_on_file_change() {
    let _guard = CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("user-dirs.dirs");
    let home = dir.path().join("home");
    fs::write(&config, "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n").unwrap();

    let reads = std::cell::Cell::new(0_usize);
    let read = |file: fs::File| {
        reads.set(reads.get() + 1);
        read_bounded_user_dirs(file)
    };

    let first = with_cached_reader(&config, &home, read, |f| {
        f[Folder::Downloads.index()].clone()
    });
    let cached = with_cached_reader(&config, &home, read, |f| {
        f[Folder::Downloads.index()].clone()
    });
    assert_eq!(first, Some(home.join("Downloads")));
    assert_eq!(cached, first);
    assert_eq!(reads.get(), 1, "unchanged file must be served from cache");

    // Atomic replacement with identical byte length still changes inode and invalidates.
    let replacement = dir.path().join("user-dirs.dirs.new");
    fs::write(&replacement, "XDG_DOWNLOAD_DIR=\"$HOME/Grabbed00\"\n").unwrap();
    fs::rename(&replacement, &config).unwrap();

    let updated = with_cached_reader(&config, &home, read, |f| {
        f[Folder::Downloads.index()].clone()
    });
    assert_eq!(updated, Some(home.join("Grabbed00")));
    assert_eq!(reads.get(), 2, "replaced file must invalidate cached entry");
}

#[test]
fn user_dirs_rejects_fifo_and_oversized_files() {
    let _guard = CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");

    let fifo = dir.path().join("user-dirs.dirs.fifo");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let fifo_for_read = fifo.clone();
    let home_for_read = home.clone();
    let worker = std::thread::spawn(move || {
        let got = with_cached(&fifo_for_read, &home_for_read, |f| {
            f[Folder::Downloads.index()].clone()
        });
        let _ = tx.send(got);
    });
    let fifo_result = rx.recv_timeout(std::time::Duration::from_millis(250));
    if fifo_result.is_err() {
        let _ = fs::OpenOptions::new().write(true).open(&fifo);
        let _ = worker.join();
        panic!("user-dirs.dirs FIFO must not block");
    }
    worker.join().unwrap();
    assert_eq!(fifo_result.unwrap(), None);

    let oversized = dir.path().join("user-dirs.dirs.oversized");
    let mut text = String::from("XDG_DOWNLOAD_DIR=\"$HOME/Oversized\"\n");
    text.push_str(&"#".repeat(64 * 1024));
    fs::write(&oversized, text).unwrap();
    let got = with_cached(&oversized, &home, |f| f[Folder::Downloads.index()].clone());
    assert_eq!(got, None, "user-dirs.dirs past 64 KiB cap must be rejected");
}
