use meridian_toolkit::testing::AppDriver;

use super::*;

fn open_notes(folder: &Path) -> AppDriver<NotesApp> {
    let settings = Settings::in_folder(&folder.join("settings"));
    let mut app = AppDriver::new(|sender| NotesApp::new(&sender, folder, settings));
    app.run_until("notes loaded", |app| app.with(|a| a.loaded));
    app
}

#[test]
fn creating_and_editing_a_note_persists_to_disk() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = open_notes(folder.path());
    assert!(app.shows("No Notes"));

    app.press_nth("New Note", 0);
    app.type_into("Title", "Grocery List");
    app.run_until("saved to disk", |app| app.with(|a| a.saving.is_none()));

    let saved = fs::read_to_string(notes_file(folder.path())).unwrap();
    assert!(saved.contains("Grocery List"));
}

#[test]
fn deleting_a_note_can_be_undone() {
    let folder = tempfile::tempdir().unwrap();
    write_notes(&notes_file(folder.path()), "1\tMeeting\tAgenda\n").unwrap();
    let mut app = open_notes(folder.path());
    assert!(app.shows("Meeting"));

    app.press("Delete Note");
    assert!(app.shows("Meeting removed"));

    app.press("Undo");
    assert!(app.shows("Meeting"));
}

#[test]
fn storage_errors_surface_typed_error_banner() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(notes_file(folder.path())).unwrap();
    let app = open_notes(folder.path());
    assert!(
        matches!(app.with(|a| a.error.clone()), Some(StorageError::Read(_))),
        "reading a directory as notes.tsv must record a typed StorageError::Read"
    );
    assert!(
        app.texts()
            .iter()
            .any(|text| text.starts_with("Could not access notes file: read failed:")),
        "expected storage error banner in {:?}",
        app.texts()
    );
}
