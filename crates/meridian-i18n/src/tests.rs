use std::path::PathBuf;

use super::{Catalog, languages};

const ENGLISH: &str = "\
saved-name = Saved { $name }
files-left =
{ $count ->
    [one] One file left
   *[other] { $count } files left
}
quit = Quit
";

fn with_german(german: &str) -> (Catalog, tempfile::TempDir) {
    let data = tempfile::tempdir().expect("a folder");
    let folder = data.path().join("locale/de");
    std::fs::create_dir_all(&folder).expect("the language's folder");
    std::fs::write(folder.join("test.ftl"), german).expect("the translation");
    let catalog = Catalog::new("test", ENGLISH);
    let chosen = languages(Some("de_DE.UTF-8"), None);
    let loaded = catalog.load(&chosen, &[PathBuf::from(data.path())]);
    assert!(catalog.bundles.set(loaded).is_ok());
    (catalog, data)
}

#[test]
fn a_message_is_taken_from_the_translation_and_english_where_it_has_none() {
    let (catalog, _data) = with_german("saved-name = { $name } gespeichert\n");
    assert_eq!(
        crate::tr!(@ catalog, "saved-name", name = "notes.txt"),
        "notes.txt gespeichert"
    );
    assert_eq!(crate::tr!(@ catalog, "quit"), "Quit");
    assert_eq!(crate::tr!(@ catalog, "quit",), "Quit");
    assert_eq!(crate::tr!(@ catalog, "nowhere"), "nowhere");
}

#[test]
fn tr_accepts_catalog_expressions_and_borrowed_numbers() {
    struct Holder {
        catalog: Catalog,
    }
    let (catalog, _data) = with_german("");
    let holder = Holder { catalog };
    let one = 1_u32;
    let three = 3_usize;
    assert_eq!(crate::tr!(@ &holder.catalog, "quit"), "Quit");
    assert_eq!(
        crate::tr!(@ holder.catalog, "saved-name"; &[("name", "a.txt")]),
        "Saved a.txt"
    );
    assert_eq!(
        crate::tr!(@ holder.catalog, "files-left", count = &one),
        "One file left"
    );
    assert_eq!(
        crate::tr!(@ holder.catalog, "files-left", count = &three,),
        "3 files left"
    );
}

#[test]
fn a_count_chooses_the_form_its_language_has_for_it() {
    let (catalog, _data) = with_german("");
    assert_eq!(
        crate::tr!(@ catalog, "files-left", count = 1),
        "One file left"
    );
    assert_eq!(
        crate::tr!(@ catalog, "files-left", count = 3_usize),
        "3 files left"
    );
}

#[test]
fn languages_are_tried_as_listed_then_the_locale_s_each_then_alone() {
    let names = |chosen: Vec<unic_langid::LanguageIdentifier>| {
        chosen.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(
        names(languages(Some("pt_BR.UTF-8"), Some("fr_CA:de"))),
        ["fr-CA", "fr", "de", "pt-BR", "pt"]
    );
    assert_eq!(languages(Some("C.UTF-8"), Some("de")), [""; 0]);
    assert_eq!(languages(None, None), [""; 0]);
    assert_eq!(
        names(languages(Some("sr_RS.UTF-8@latin"), None)),
        ["sr-Latn-RS", "sr-Latn", "sr"]
    );
}

#[test]
fn duplicate_message_does_not_discard_the_rest_of_a_translation() {
    let (catalog, _data) =
        with_german("quit = Erste\nquit = Zweite\nsaved-name = { $name } gespeichert\n");
    assert_eq!(
        crate::tr!(@ catalog, "saved-name", name = "doc.txt"),
        "doc.txt gespeichert",
        "a single duplicate key must not drop the whole locale bundle"
    );
    assert_ne!(crate::tr!(@ catalog, "quit"), "Quit");
}

#[test]
fn ftl_reader_rejects_fifo_and_oversized_files() {
    let data = tempfile::tempdir().expect("temp dir");
    let fifo = data.path().join("test.ftl");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
    )
    .expect("fifo");
    assert!(super::read_ftl_file(&fifo).is_err());

    let big = data.path().join("big.ftl");
    std::fs::write(&big, "a".repeat(super::MAX_FTL_BYTES as usize + 1)).expect("write big");
    assert!(super::read_ftl_file(&big).is_err());
}

#[test]
fn region_qualified_locales_resolve_on_disk_and_in_builtins() {
    let data = tempfile::tempdir().expect("temp dir");
    let pt_dir = data.path().join("locale/pt-BR");
    std::fs::create_dir_all(&pt_dir).expect("pt-BR dir");
    std::fs::write(pt_dir.join("test.ftl"), "quit = Sair\n").expect("write pt-BR");

    let disk_catalog = Catalog::new("test", ENGLISH);
    let chosen = languages(Some("pt_BR.UTF-8"), None);
    let loaded = disk_catalog.load(&chosen, &[PathBuf::from(data.path())]);
    assert!(disk_catalog.bundles.set(loaded).is_ok());
    assert_eq!(crate::tr!(@ disk_catalog, "quit"), "Sair");

    let builtins: &[(&str, &str)] = &[("pt-BR", "quit = Sair\n"), ("zh-CN", "quit = 退出\n")];
    for (posix, expected) in [("pt_BR.UTF-8", "Sair"), ("zh_CN.UTF-8", "退出")] {
        let builtin_catalog = Catalog::with_builtins("test", ENGLISH, builtins);
        let chosen = languages(Some(posix), None);
        let loaded = builtin_catalog.load(&chosen, &[]);
        assert!(builtin_catalog.bundles.set(loaded).is_ok());
        assert_eq!(crate::tr!(@ builtin_catalog, "quit"), expected);
    }
}
