use super::*;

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
    assert_eq!(at(Folder::Templates), Some(home.to_owned()));
    assert_eq!(at(Folder::Videos), None);
    assert_eq!(at(Folder::Documents), None);
    assert_eq!(at(Folder::Desktop), Some(home.join("Desktop")));
}

#[test]
fn user_dirs_cache_reuses_entries_and_invalidates_on_file_change() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("user-dirs.dirs");
    let home = dir.path().join("home");
    fs::write(&config, "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n").unwrap();

    let reads = std::cell::Cell::new(0_usize);
    let read = |path: &Path| {
        reads.set(reads.get() + 1);
        fs::read_to_string(path).unwrap_or_default()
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
