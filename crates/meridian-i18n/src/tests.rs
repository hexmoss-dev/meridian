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
}
