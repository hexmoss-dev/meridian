use std::fs;

use super::*;

fn app(id: &str, types: &str) -> DesktopEntry {
    DesktopEntry::of(
        id,
        Path::new("/usr/share/applications").join(id).as_path(),
        KeyFile::parse(&format!(
            "[Desktop Entry]\nType=Application\nName={id}\nExec=x\nMimeType={types}\n"
        )),
    )
    .unwrap()
}

fn database(root: &Path) -> Database {
    let mime = root.join("mime");
    fs::create_dir_all(&mime).unwrap();
    fs::write(
        mime.join("subclasses"),
        "text/markdown text/plain\napplication/x-compressed-tar application/gzip\n",
    )
    .unwrap();
    fs::write(mime.join("aliases"), "text/x-markdown text/markdown\n").unwrap();
    Database::load_from(&[mime])
}

fn ids(apps: &[&DesktopEntry]) -> Vec<String> {
    apps.iter().map(|app| app.id().to_owned()).collect()
}

#[test]
fn lists_add_take_away_and_choose_apps_for_a_type() {
    let root = tempfile::tempdir().unwrap();
    let types = database(root.path());
    let apps = [
        app("editor.desktop", "text/plain;"),
        app("notes.desktop", "text/markdown;"),
        app("viewer.desktop", "text/markdown;text/plain;"),
        app("archiver.desktop", "application/gzip;"),
    ];
    let (user, system) = (
        root.path().join("user.list"),
        root.path().join("system.list"),
    );
    fs::write(
        &user,
        "[Added Associations]\ntext/markdown=editor.desktop;\n\
             [Removed Associations]\ntext/markdown=viewer.desktop;\n",
    )
    .unwrap();
    fs::write(
        &system,
        "[Default Applications]\ntext/markdown=missing.desktop;viewer.desktop;\n\
             [Added Associations]\ntext/markdown=viewer.desktop;\n",
    )
    .unwrap();
    let associations = Associations::load_from(&[user.clone(), system]);
    assert_eq!(
        ids(&associations.recommended_for("text/markdown", &apps, &types)),
        ["editor.desktop", "notes.desktop"]
    );
    // The default named, though taken away from the associations.
    assert_eq!(
        associations
            .default_for("text/x-markdown", &apps, &types)
            .map(DesktopEntry::id),
        Some("viewer.desktop")
    );
    assert_eq!(
        ids(&associations.all_for("text/markdown", &apps, &types)),
        ["editor.desktop", "notes.desktop", "viewer.desktop"]
    );
    // None named: the first that opens it, or a type it is a kind of.
    assert_eq!(
        associations
            .default_for("application/x-compressed-tar", &apps, &types)
            .map(DesktopEntry::id),
        Some("archiver.desktop")
    );
    assert_eq!(associations.default_for("image/png", &apps, &types), None);

    set_default_in(&user, &["text/markdown"], "notes.desktop").unwrap();
    set_default_in(&user, &["text/markdown"], "viewer.desktop").unwrap();
    let associations = Associations::load_from(std::slice::from_ref(&user));
    assert_eq!(
        associations
            .default_for("text/markdown", &apps, &types)
            .map(DesktopEntry::id),
        Some("viewer.desktop")
    );
    assert_eq!(
        ids(&associations.recommended_for("text/markdown", &apps, &types)),
        ["viewer.desktop", "notes.desktop", "editor.desktop"]
    );
    let written = fs::read_to_string(&user).unwrap();
    assert!(
        !written.contains("Removed Associations]\ntext/markdown"),
        "{written}"
    );

    set_default_in(&user, &["text/markdown", "text/plain"], "notes.desktop").unwrap();
    let associations = Associations::load_from(std::slice::from_ref(&user));
    assert_eq!(
        associations
            .default_for("text/markdown", &apps, &types)
            .map(DesktopEntry::id),
        Some("notes.desktop")
    );
    assert_eq!(
        associations
            .default_for("text/plain", &apps, &types)
            .map(DesktopEntry::id),
        Some("notes.desktop")
    );
}

#[test]
fn set_default_in_propagates_read_error_without_clobbering() {
    use std::os::unix::fs::PermissionsExt;

    if rustix::process::geteuid().as_raw() == 0 {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let list = root.path().join("mimeapps.list");
    let original = "[Default Applications]\ntext/plain=keep.desktop;\n";
    fs::write(&list, original).unwrap();
    fs::set_permissions(&list, fs::Permissions::from_mode(0o000)).unwrap();

    let result = set_default_in(&list, &["text/html"], "browser.desktop");
    fs::set_permissions(&list, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        result.is_err(),
        "unreadable mimeapps.list must fail instead of overwriting"
    );
    assert_eq!(fs::read_to_string(&list).unwrap(), original);
}

#[test]
fn set_default_preserves_existing_file_on_non_not_found_read_error() {
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("mimeapps.list");
    let invalid = b"[Default Applications]\n\xff\xfe\n";
    fs::write(&user, invalid).unwrap();

    let err = set_default_in(&user, &["text/plain"], "notes.desktop")
        .expect_err("non-NotFound read error must propagate");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&user).unwrap(), invalid);
}
