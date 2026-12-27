use super::*;

fn make_theme_tree(base: &Path) {
    let write_file = |rel: &str, text: &str| {
        let path = base.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write_file(
        "Sample/index.theme",
        "[Icon Theme]\nDirectories=16x16/apps,scalable/apps\n\
         [16x16/apps]\nSize=16\nType=Fixed\n\
         [scalable/apps]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n",
    );
    write_file("Sample/16x16/apps/alpha.png", "");
    write_file("Sample/scalable/apps/beta.svg", "<svg/>");
    write_file("Sample/scalable/apps/ignored.xpm", "");
}

#[test]
fn disk_cache_hits_on_reload_with_restricted_permissions() {
    let root = tempfile::tempdir().unwrap();
    let icons = root.path().join("icons");
    let cache_dir = root.path().join("cache/meridian");
    make_theme_tree(&icons);

    let bases = vec![icons.clone()];
    assert!(read(&cache_dir, "Sample", &bases, 0).is_none());

    let first = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
    assert_eq!(
        first.find("alpha", 16, 1),
        Some(icons.join("Sample/16x16/apps/alpha.png"))
    );
    assert_eq!(
        first.find("beta", 48, 1),
        Some(icons.join("Sample/scalable/apps/beta.svg"))
    );

    let cached_file = file_path(&cache_dir, "Sample");
    assert!(cached_file.is_file());
    assert_eq!(
        fs::metadata(&cache_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&cached_file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let hit = read(&cache_dir, "Sample", &bases, 7).expect("warm cache hit");
    assert_eq!(hit.loaded_revision(), 7);
    assert!(
        hit.themes[0].directories[0].folders[0]
            .entries
            .get()
            .is_some(),
        "cache hit pre-populates folder filename sets without read_dir"
    );
    assert_eq!(
        hit.find("alpha", 16, 1),
        Some(icons.join("Sample/16x16/apps/alpha.png"))
    );
    assert_eq!(
        hit.find("beta", 48, 1),
        Some(icons.join("Sample/scalable/apps/beta.svg"))
    );
    assert_eq!(hit.find("ignored", 48, 1), None);
}

#[test]
fn disk_cache_invalidates_on_mtime_and_base_paths_mismatch() {
    let root = tempfile::tempdir().unwrap();
    let icons = root.path().join("icons");
    let cache_dir = root.path().join("cache/meridian");
    make_theme_tree(&icons);

    let bases = vec![icons.clone()];
    let _ = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
    assert!(read(&cache_dir, "Sample", &bases, 0).is_some());

    let other_bases = vec![icons.clone(), root.path().join("extra")];
    assert!(read(&cache_dir, "Sample", &other_bases, 0).is_none());

    let scalable = icons.join("Sample/scalable/apps");
    let prev_mtime = modified(&scalable);
    fs::write(scalable.join("gamma.svg"), "<svg/>").unwrap();
    if modified(&scalable) == prev_mtime {
        let later = SystemTime::now() + Duration::from_secs(2);
        File::open(&scalable).unwrap().set_modified(later).unwrap();
    }
    assert!(
        read(&cache_dir, "Sample", &bases, 0).is_none(),
        "modified folder mtime must invalidate cached index"
    );

    let reloaded = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
    assert_eq!(
        reloaded.find("gamma", 48, 1),
        Some(scalable.join("gamma.svg"))
    );
    let rewritten = read(&cache_dir, "Sample", &bases, 0).expect("rewritten cache hit");
    assert_eq!(
        rewritten.find("gamma", 48, 1),
        Some(scalable.join("gamma.svg"))
    );
}

#[test]
fn disk_cache_falls_back_on_corrupt_truncated_wrong_version_and_oversized() {
    let root = tempfile::tempdir().unwrap();
    let icons = root.path().join("icons");
    let cache_dir = root.path().join("cache/meridian");
    make_theme_tree(&icons);
    let bases = vec![icons.clone()];

    let _ = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
    let path = file_path(&cache_dir, "Sample");
    let valid = fs::read(&path).unwrap();

    let mut wrong_version = valid.clone();
    wrong_version[8..12].copy_from_slice(&(SCHEMA_VERSION + 1).to_le_bytes());

    let mut huge_count = Vec::new();
    huge_count.extend_from_slice(MAGIC);
    push_u32(&mut huge_count, SCHEMA_VERSION);
    push_bytes(&mut huge_count, b"Sample");
    push_u32(&mut huge_count, u32::MAX);

    let truncated = valid[..valid.len() / 2].to_vec();
    let mut with_trailing = valid;
    with_trailing.push(0xAA);

    for bad in [
        b"not-a-cache".to_vec(),
        wrong_version,
        huge_count,
        truncated,
        with_trailing,
    ] {
        fs::write(&path, &bad).unwrap();
        assert!(read(&cache_dir, "Sample", &bases, 0).is_none());
        let fallback = IconTheme::load_in_cached(bases.clone(), "Sample", &cache_dir);
        assert_eq!(
            fallback.find("alpha", 16, 1),
            Some(icons.join("Sample/16x16/apps/alpha.png"))
        );
        assert!(
            read(&cache_dir, "Sample", &bases, 0).is_some(),
            "fallback must rewrite a valid cache"
        );
    }
}

#[test]
fn ensure_cache_dir_warns_when_set_permissions_fails_and_tightens_existing_dir() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct WarningCounter(Arc<AtomicUsize>);

    impl tracing::Subscriber for WarningCounter {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            *metadata.level() == tracing::Level::WARN
        }

        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            if *event.metadata().level() == tracing::Level::WARN {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        fn enter(&self, _span: &tracing::span::Id) {}

        fn exit(&self, _span: &tracing::span::Id) {}
    }

    let root = tempfile::tempdir().unwrap();
    let owned_dir = root.path().join("existing");
    fs::create_dir(&owned_dir).unwrap();
    fs::set_permissions(&owned_dir, Permissions::from_mode(0o755)).unwrap();

    let warnings = Arc::new(AtomicUsize::new(0));
    tracing::subscriber::with_default(WarningCounter(Arc::clone(&warnings)), || {
        ensure_cache_dir(&owned_dir).unwrap();
    });
    assert_eq!(
        fs::metadata(&owned_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(warnings.load(Ordering::Relaxed), 0);

    let unowned = Path::new("/");
    if fs::set_permissions(unowned, Permissions::from_mode(0o700)).is_err() {
        tracing::subscriber::with_default(WarningCounter(Arc::clone(&warnings)), || {
            ensure_cache_dir(unowned).unwrap();
        });
        assert!(
            warnings.load(Ordering::Relaxed) >= 1,
            "ensure_cache_dir must emit a warning when set_permissions fails"
        );
    }
}

#[test]
fn decode_rejects_traversal_entries_and_spec_paths_in_cache() {
    let root = tempfile::tempdir().unwrap();
    let icons = root.path().join("icons");
    let outside = root.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("escape.png"), "png").unwrap();
    make_theme_tree(&icons);
    let bases = vec![icons.clone()];

    // Craft a cache with a traversal filename in a cached folder's entries.
    let mut poisoned_entry = Vec::new();
    poisoned_entry.extend_from_slice(MAGIC);
    push_u32(&mut poisoned_entry, SCHEMA_VERSION);
    push_bytes(&mut poisoned_entry, b"Sample");
    push_len(&mut poisoned_entry, 1);
    push_bytes(&mut poisoned_entry, icons.as_os_str().as_bytes());
    push_len(&mut poisoned_entry, 0); // watched
    push_len(&mut poisoned_entry, 0); // themes
    push_len(&mut poisoned_entry, 1); // bases
    push_bytes(&mut poisoned_entry, icons.as_os_str().as_bytes());
    push_len(&mut poisoned_entry, 1);
    push_bytes(&mut poisoned_entry, b"../outside/escape.png");
    assert!(
        decode(&poisoned_entry, "Sample", &bases, 0).is_none(),
        "cache with traversal entry filename must be rejected"
    );

    // Craft a cache with a traversal Spec::path.
    let mut poisoned_spec = Vec::new();
    poisoned_spec.extend_from_slice(MAGIC);
    push_u32(&mut poisoned_spec, SCHEMA_VERSION);
    push_bytes(&mut poisoned_spec, b"Sample");
    push_len(&mut poisoned_spec, 1);
    push_bytes(&mut poisoned_spec, icons.as_os_str().as_bytes());
    push_len(&mut poisoned_spec, 0); // watched
    push_len(&mut poisoned_spec, 1); // themes
    push_len(&mut poisoned_spec, 1); // specs
    encode_spec(
        &mut poisoned_spec,
        &Spec {
            path: "../outside".to_owned(),
            size: 16,
            scale: 1,
            kind: Kind::Fixed,
            min: 16,
            max: 16,
            threshold: 2,
        },
    );
    push_len(&mut poisoned_spec, 0); // directories
    push_len(&mut poisoned_spec, 0); // bases
    assert!(
        decode(&poisoned_spec, "Sample", &bases, 0).is_none(),
        "cache with traversal Spec::path must be rejected"
    );

    // Craft a cache with a folder path outside expected_bases.
    let mut poisoned_folder = Vec::new();
    poisoned_folder.extend_from_slice(MAGIC);
    push_u32(&mut poisoned_folder, SCHEMA_VERSION);
    push_bytes(&mut poisoned_folder, b"Sample");
    push_len(&mut poisoned_folder, 1);
    push_bytes(&mut poisoned_folder, icons.as_os_str().as_bytes());
    push_len(&mut poisoned_folder, 0); // watched
    push_len(&mut poisoned_folder, 0); // themes
    push_len(&mut poisoned_folder, 1); // bases
    push_bytes(&mut poisoned_folder, outside.as_os_str().as_bytes());
    push_len(&mut poisoned_folder, 1);
    push_bytes(&mut poisoned_folder, b"escape.png");
    assert!(
        decode(&poisoned_folder, "Sample", &bases, 0).is_none(),
        "cache with folder path outside base_paths must be rejected"
    );
}

#[test]
fn cache_read_rejects_fifo_and_write_atomic_retries_stale_temp() {
    let root = tempfile::tempdir().unwrap();
    let cache_dir = root.path().join("cache");
    fs::create_dir_all(&cache_dir).unwrap();
    let fifo = file_path(&cache_dir, "PipeTheme");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let dir_for_read = cache_dir.clone();
    let worker = std::thread::spawn(move || {
        let got = read(&dir_for_read, "PipeTheme", &[], 0);
        let _ = tx.send(got.is_some());
    });
    let outcome = rx.recv_timeout(Duration::from_millis(250));
    if outcome.is_err() {
        let _ = OpenOptions::new().write(true).open(&fifo);
        let _ = worker.join();
        panic!("cache::read blocked on FIFO");
    }
    worker.join().unwrap();
    assert!(!outcome.unwrap());

    let pid = std::process::id();
    let seq = TEMP_SEQ.load(Ordering::Relaxed);
    let stale = cache_dir.join(format!(".icon-theme-{pid}-{seq}.tmp"));
    fs::write(&stale, b"stale").unwrap();
    let target = cache_dir.join("target.cache");
    write_atomic(&cache_dir, &target, b"fresh").expect("write_atomic must retry past stale temp");
    assert_eq!(fs::read(&target).unwrap(), b"fresh");
}
