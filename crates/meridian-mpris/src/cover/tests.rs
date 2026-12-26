use super::*;

#[test]
fn a_data_address_holds_its_bytes_unless_too_many() {
    assert_eq!(
        data("data:image/png;base64,iVBORw==").as_deref(),
        Some(&[0x89, b'P', b'N', b'G'][..])
    );
    assert_eq!(data("data:,a%20b").as_deref(), Some(&b"a b"[..]));
    assert_eq!(data("data:image/png;base64,"), None);
    assert_eq!(data("data:image/png;base64,!!!invalid!!!"), None);
    assert_eq!(data("data:,"), None);
    let large = format!("data:,{}", "a".repeat(LARGEST + 1));
    assert_eq!(data(&large), None);
    let oversized_percent = format!("data:,{}", "%41".repeat(LARGEST + 1));
    assert_eq!(data(&oversized_percent), None);
    let huge_base64 = format!("data:image/png;base64,{}", "A".repeat(LARGEST * 4 / 3 + 8));
    assert_eq!(data(&huge_base64), None);
    let inline_16k = format!("data:image/png;base64,{}", "AAAA".repeat(4 * 1024));
    assert_eq!(data(&inline_16k).map(|bytes| bytes.len()), Some(12 * 1024));
}

#[test]
fn touch_cached_rejects_empty_and_refreshes_valid_files() {
    let folder = tempfile::tempdir().expect("temp folder");
    let empty = folder.path().join("empty");
    std::fs::write(&empty, b"").expect("empty file");
    assert!(!touch_cached(&empty));

    let valid = folder.path().join("valid");
    std::fs::write(&valid, b"pngdata").expect("valid file");
    assert!(touch_cached(&valid));
    assert!(!touch_cached(&folder.path().join("missing")));
}

#[test]
fn a_cover_is_read_beneath_its_folder_alone() {
    let folder = tempfile::tempdir().expect("a folder");
    let shared = folder.path().join("shared");
    std::fs::create_dir(&shared).expect("the folder shared");
    std::fs::write(shared.join("cover.png"), b"cover").expect("a cover");
    std::fs::write(folder.path().join("secret"), b"secret").expect("a file beside");
    std::os::unix::fs::symlink(folder.path().join("secret"), shared.join("out"))
        .expect("a link out");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        shared.join("pipe"),
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("a pipe");
    assert_eq!(
        read_beneath(&shared, Path::new("cover.png")).expect("the cover"),
        b"cover"
    );
    for named in ["../secret", "out", "pipe"] {
        assert!(read_beneath(&shared, Path::new(named)).is_err(), "{named}");
    }

    let root_link = folder.path().join("shared-link");
    std::os::unix::fs::symlink(&shared, &root_link).expect("symlinked root");
    assert!(
        read_beneath(&root_link, Path::new("cover.png")).is_err(),
        "open_beneath must reject a symlinked root folder"
    );
}

#[test]
fn a_player_has_read_for_it_only_what_it_could_read_itself() {
    let folder = tempfile::tempdir().expect("a folder");
    let local = |url: &str, runs: Runs| zbus::block_on(local(url, &runs, folder.path()));
    assert_eq!(
        local("file:///home/someone/cover.png", Runs::Host),
        Some(PathBuf::from("/home/someone/cover.png"))
    );
    for (url, runs) in [
        ("http://example.org/cover.png", Runs::Host),
        ("smb://example.org/cover.png", Runs::Host),
        (
            "https://example.org/cover.png",
            Runs::Flatpak("org.example.Player".to_owned()),
        ),
        (
            "file:///home/someone/.ssh/id",
            Runs::Flatpak("org.example.Player".to_owned()),
        ),
        ("file:///home/someone/cover.png", Runs::Unknown),
    ] {
        assert_eq!(local(url, runs.clone()), None, "{url} from {runs:?}");
    }
}

#[test]
fn document_portal_access_is_scoped_to_each_app() {
    let folders = shared_folders("org.example.Player");
    if let Some(runtime) = meridian_dirs::runtime_dir() {
        assert!(
            !folders.contains(&runtime.join("doc")),
            "shared_folders must not expose host document-portal root"
        );
        assert!(
            folders.contains(&runtime.join("doc/by-app/org.example.Player")),
            "shared_folders must scope document-portal root to by-app/<app>"
        );
    }
    for bad in ["", ".", "..", "../org.other.App", "org.example/sub"] {
        assert!(
            shared_folders(bad).is_empty(),
            "invalid app id {bad:?} must have no shared folders"
        );
    }
}

#[test]
fn open_shared_file_enforces_per_app_document_portal_isolation() {
    let root = tempfile::tempdir().expect("temp root");
    let home = root.path().join("home");
    let runtime = root.path().join("runtime");

    let own_doc = runtime.join("doc/by-app/org.example.Player/doc-own");
    let other_doc = runtime.join("doc/by-app/org.other.App/doc-other");
    let host_other_doc = runtime.join("doc/doc-other");
    std::fs::create_dir_all(&own_doc).expect("own doc dir");
    std::fs::create_dir_all(&other_doc).expect("other doc dir");
    std::fs::create_dir_all(&host_other_doc).expect("host doc dir");

    std::fs::write(own_doc.join("cover.png"), b"own-cover").expect("own cover");
    std::fs::write(other_doc.join("secret.png"), b"other-secret").expect("other secret");
    std::fs::write(host_other_doc.join("secret.png"), b"other-secret").expect("host secret");
    std::os::unix::fs::symlink(other_doc.join("secret.png"), own_doc.join("escape.png"))
        .expect("escape symlink");

    let read = |app: &str, path: PathBuf| {
        open_shared_file_in(app, &path, Some(&home), Some(&runtime)).and_then(read_bounded)
    };

    assert_eq!(
        read("org.example.Player", runtime.join("doc/doc-own/cover.png"))
            .expect("remapped own document-portal file opens"),
        b"own-cover"
    );
    assert_eq!(
        read("org.example.Player", own_doc.join("cover.png"))
            .expect("direct by-app own document opens"),
        b"own-cover"
    );

    for forbidden in [
        runtime.join("doc/doc-other/secret.png"),
        other_doc.join("secret.png"),
        runtime.join("doc/./by-app/org.other.App/doc-other/secret.png"),
        runtime.join("doc/doc-own/../../org.other.App/doc-other/secret.png"),
        runtime.join("doc/doc-own/escape.png"),
    ] {
        assert!(
            read("org.example.Player", forbidden.clone()).is_err(),
            "must reject cross-app document path {}",
            forbidden.display()
        );
    }

    assert!(
        read("../org.other.App", runtime.join("doc/doc-other/secret.png")).is_err(),
        "must reject traversal app id"
    );
}
