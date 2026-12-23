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
