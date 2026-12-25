use std::os::unix::fs::MetadataExt;

use super::*;

#[test]
fn a_file_saved_is_as_readable_as_one_written_plainly() {
    let directory = tempfile::tempdir().unwrap();
    let plain = directory.path().join("plain");
    fs::write(&plain, "").unwrap();
    let saved = directory.path().join("saved.desktop");
    KeyFile::parse("[Desktop Entry]\nName=Files\n")
        .save(&saved)
        .unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(mode(&saved), mode(&plain));
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
}

const ENTRY: &str = "# An app\n\
        [Desktop Entry]\n\
        Name=Files\n\
        Name[de]=Dateien\n\
        Name[sr@latin]=Datoteke\n\
        Name[pt_BR]=Arquivos\n\
        Comment = \\sLeading,\\tTabbed\\nand\\\\more\n\
        Keywords=one;two\\;three;four;\n\
        Terminal=true\n\
        Broken\n\
        \n\
        [Desktop Action new]\n\
        Name=New\n";

#[test]
fn values_are_read_as_written_and_unescaped() {
    let file = KeyFile::parse(ENTRY);
    let group = "Desktop Entry";
    assert_eq!(file.string(group, "Name").as_deref(), Some("Files"));
    assert_eq!(
        file.string(group, "Comment").as_deref(),
        Some(" Leading,\tTabbed\nand\\more")
    );
    assert_eq!(
        file.strings(group, "Keywords"),
        Some(vec![
            "one".to_owned(),
            "two;three".to_owned(),
            "four".to_owned()
        ])
    );
    assert_eq!(file.boolean(group, "Terminal"), Some(true));
    assert_eq!(file.boolean(group, "Name"), None);
    assert_eq!(
        file.string("Desktop Action new", "Name").as_deref(),
        Some("New")
    );
    assert_eq!(
        file.groups().collect::<Vec<_>>(),
        [group, "Desktop Action new"]
    );
    assert_eq!(
        file.keys(group),
        ["Name", "Comment", "Keywords", "Terminal"]
    );
}

#[test]
fn a_localized_key_falls_back_as_the_spec_orders() {
    let file = KeyFile::parse(ENTRY);
    let name = |variable: &str| {
        file.locale_string_in("Desktop Entry", "Name", &locales_of(variable))
            .unwrap()
    };
    assert_eq!(name("de_AT.UTF-8"), "Dateien");
    assert_eq!(name("sr_RS@latin"), "Datoteke");
    assert_eq!(name("pt_BR.UTF-8"), "Arquivos");
    assert_eq!(name("pt_PT"), "Files");
    assert_eq!(name("fr_FR:de_DE"), "Dateien");
    assert_eq!(name("C.UTF-8"), "Files");
    assert_eq!(
        locales_of("sr_RS.UTF-8@latin"),
        ["sr_RS@latin", "sr_RS", "sr@latin", "sr"]
    );
}

#[test]
fn a_change_keeps_every_other_line() {
    let mut file = KeyFile::parse(ENTRY);
    file.set_boolean("Desktop Entry", "Terminal", false);
    file.set_string("Desktop Entry", "Hidden", "true");
    file.set_strings(
        "Added Associations",
        "text/plain",
        &["a.desktop", "b;c.desktop"],
    );
    file.remove("Desktop Entry", "Name");
    let written = file.to_string();
    let expected = "# An app\n\
            [Desktop Entry]\n\
            Comment = \\sLeading,\\tTabbed\\nand\\\\more\n\
            Keywords=one;two\\;three;four;\n\
            Terminal=false\n\
            Broken\n\
            Hidden=true\n\
            \n\
            [Desktop Action new]\n\
            Name=New\n\
            \n\
            [Added Associations]\n\
            text/plain=a.desktop;b\\;c.desktop;\n";
    assert_eq!(written, expected);
    let read = KeyFile::parse(&written);
    assert_eq!(
        read.strings("Added Associations", "text/plain"),
        Some(vec!["a.desktop".to_owned(), "b;c.desktop".to_owned()])
    );
}

#[test]
fn a_saved_file_replaces_the_old_one() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("deep/mimeapps.list");
    let mut file = KeyFile::new();
    file.set_string("Default Applications", "text/plain", "editor.desktop");
    file.save(&path).unwrap();
    let read = KeyFile::load(&path).unwrap();
    assert_eq!(
        read.string("Default Applications", "text/plain").as_deref(),
        Some("editor.desktop")
    );
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn integers_and_trailing_spaces_round_trip() {
    let mut file = KeyFile::new();
    file.set_integer("org.example.App", "width", 1280);
    file.set_integer("org.example.App", "offset", -42);
    file.set_uint64("2026-09-27", "total", u64::from(u32::MAX) + 7);
    file.set_string("org.example.App", "note", " leading and trailing ");
    let parsed = KeyFile::parse(&file.to_string());
    assert_eq!(parsed.integer("org.example.App", "width"), Some(1280));
    assert_eq!(parsed.integer("org.example.App", "offset"), Some(-42));
    assert_eq!(
        parsed.uint64("2026-09-27", "total"),
        Some(u64::from(u32::MAX) + 7)
    );
    assert_eq!(
        parsed.string("org.example.App", "note").as_deref(),
        Some(" leading and trailing ")
    );
}

#[test]
fn load_rejects_oversized_files_and_directories() {
    let folder = tempfile::tempdir().unwrap();
    let oversized = folder.path().join("huge.desktop");
    let file = fs::File::create(&oversized).unwrap();
    file.set_len(MAX_KEYFILE_BYTES + 1).unwrap();
    drop(file);
    let err = KeyFile::load(&oversized).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);

    let exact = folder.path().join("exact.desktop");
    let file = fs::File::create(&exact).unwrap();
    file.set_len(MAX_KEYFILE_BYTES).unwrap();
    drop(file);
    assert!(KeyFile::load(&exact).is_ok());

    let dir_err = KeyFile::load(folder.path()).unwrap_err();
    assert_eq!(dir_err.kind(), io::ErrorKind::InvalidInput);

    let zero_err = KeyFile::load(Path::new("/dev/zero")).unwrap_err();
    assert_eq!(zero_err.kind(), io::ErrorKind::InvalidData);
}

fn make_fifo(path: &Path) {
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        path,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .unwrap();
}

#[test]
fn load_reads_fifo_within_limit_and_rejects_oversized_fifo() {
    use std::io::Write as _;

    let folder = tempfile::tempdir().unwrap();
    let readable = folder.path().join("readable.desktop");
    make_fifo(&readable);
    let writer_path = readable.clone();
    let writer = std::thread::spawn(move || {
        let mut pipe = fs::OpenOptions::new()
            .write(true)
            .open(&writer_path)
            .unwrap();
        pipe.write_all(b"[Desktop Entry]\nName=Piped\n").unwrap();
    });
    let loaded = KeyFile::load(&readable).unwrap();
    writer.join().unwrap();
    assert_eq!(
        loaded.string("Desktop Entry", "Name").as_deref(),
        Some("Piped")
    );

    let huge = folder.path().join("huge.desktop");
    make_fifo(&huge);
    let huge_writer_path = huge.clone();
    let huge_writer = std::thread::spawn(move || {
        let mut pipe = fs::OpenOptions::new()
            .write(true)
            .open(&huge_writer_path)
            .unwrap();
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..=(MAX_KEYFILE_BYTES / chunk.len() as u64) {
            if pipe.write_all(&chunk).is_err() {
                break;
            }
        }
    });
    let err = KeyFile::load(&huge).unwrap_err();
    huge_writer.join().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn duplicate_keys_and_repeated_groups_keep_last_value() {
    let file = KeyFile::parse(
        "[Desktop Entry]\n\
         Name=First\n\
         Name[de]=Erste\n\
         Name=Second\n\
         [Other]\n\
         Name=Other\n\
         [Desktop Entry]\n\
         Name[de]=Zweite\n",
    );
    assert_eq!(
        file.string("Desktop Entry", "Name").as_deref(),
        Some("Second")
    );
    assert_eq!(
        file.locale_string_in("Desktop Entry", "Name", &locales_of("de_DE"))
            .as_deref(),
        Some("Zweite")
    );
    assert_eq!(file.keys("Desktop Entry"), ["Name"]);
}
