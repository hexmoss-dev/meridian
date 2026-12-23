use super::*;

#[test]
fn keyfile_roundtrips_escaped_values_and_window_sizes() {
    let mut written = KeyFile::new();
    written.set_string("Sample", "escaped", " leading\tand\nlines\\slash ");
    written.set_raw("Sample", "list", r"one;two\;three;four\\five;\ssix\tseven;");
    written.set_integer("org.example.App", "width", 1200);
    written.set_integer("org.example.App", "height", 800);
    written.set_boolean("org.example.App", "maximized", false);
    written.set_boolean("org.example.Wide", "maximized", true);
    written.set_uint64("Sample", "seconds", 987_654_321_012);

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("window-sizes");
    written.save(&path).expect("keyfile saved");

    let parsed = KeyFile::load(&path).expect("keyfile loaded");
    assert_eq!(
        parsed.string("Sample", "escaped").as_deref(),
        Some(" leading\tand\nlines\\slash ")
    );
    assert_eq!(
        parsed.strings("Sample", "list"),
        Some(vec![
            "one".to_owned(),
            "two;three".to_owned(),
            "four\\five".to_owned(),
            " six\tseven".to_owned(),
        ])
    );
    assert_eq!(parsed.uint64("Sample", "seconds"), Some(987_654_321_012));

    let loaded = WindowSizes::load(Some(path));
    assert_eq!(
        loaded.get("org.example.App"),
        Some(&Kept {
            size: Some(Size::from((1200, 800))),
            maximized: false,
        })
    );
    assert_eq!(
        loaded.get("org.example.Wide"),
        Some(&Kept {
            size: None,
            maximized: true,
        })
    );
}

#[test]
fn window_sizes_evict_least_recently_used_beyond_cap() {
    let mut sizes = WindowSizes::default();
    let kept = Kept {
        size: Some(Size::from((800, 600))),
        maximized: false,
    };
    for i in 0..MAX_APPS {
        sizes.insert(format!("org.example.App{i}"), kept);
    }
    // Refresh App0 so App1 becomes the least recently used entry.
    sizes.insert("org.example.App0".to_owned(), kept);
    sizes.insert("org.example.Newest".to_owned(), kept);
    assert_eq!(sizes.by_app.len(), MAX_APPS);
    assert!(sizes.get("org.example.App0").is_some());
    assert!(sizes.get("org.example.App1").is_none());
    assert!(sizes.get("org.example.Newest").is_some());
}

#[test]
fn kept_key_scopes_valid_tags_and_rejects_invalid_ones() {
    assert_eq!(
        kept_key("org.example.App", "").as_deref(),
        Some("org.example.App")
    );
    assert_eq!(
        kept_key("org.example.App", "inspector").as_deref(),
        Some("org.example.App:inspector")
    );
    assert_eq!(
        kept_key("org.example.App", "main window").as_deref(),
        Some("org.example.App:main window")
    );
    assert_eq!(kept_key("org.example.App", "bad]tag"), None);
    assert_eq!(kept_key("org.example.App", "bad[tag"), None);
    assert_eq!(kept_key("org.example.App", "bad\ntag"), None);
    assert_eq!(kept_key("org.example.App", "bad\0tag"), None);
    assert_eq!(kept_key("", "inspector"), None);
    assert_eq!(kept_key("bad]app", "inspector"), None);

    let mut written = KeyFile::new();
    let key = kept_key("org.example.App", "inspector").expect("tagged key");
    written.set_integer(&key, "width", 420);
    written.set_integer(&key, "height", 310);
    written.set_boolean(&key, "maximized", false);

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("window-sizes");
    written.save(&path).expect("keyfile saved");

    let loaded = WindowSizes::load(Some(path));
    assert_eq!(
        loaded.get(&key),
        Some(&Kept {
            size: Some(Size::from((420, 310))),
            maximized: false,
        })
    );
}
