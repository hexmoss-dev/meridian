use std::fs;

use super::*;

fn write(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

const APP: &str = "[Desktop Entry]\nType=Application\nName=App\nExec=app\n";

#[test]
fn the_first_folder_wins_and_hidden_takes_an_app_away() {
    let root = tempfile::tempdir().unwrap();
    let (user, system) = (root.path().join("user"), root.path().join("system"));
    write(&system, "org.example.Kept.desktop", APP);
    write(&system, "org.example.Removed.desktop", APP);
    write(&system, "kde/org.example.Nested.desktop", APP);
    write(
        &system,
        "org.example.Link.desktop",
        "[Desktop Entry]\nType=Link\nName=L\n",
    );
    write(
        &system,
        "org.example.NoExec.desktop",
        "[Desktop Entry]\nType=Application\nName=N\n",
    );
    write(
        &system,
        "org.example.Bus.desktop",
        "[Desktop Entry]\nType=Application\nName=Bus\nDBusActivatable=true\n",
    );
    write(
        &user,
        "org.example.Kept.desktop",
        &APP.replace("Name=App", "Name=Mine"),
    );
    write(
        &user,
        "org.example.Removed.desktop",
        "[Desktop Entry]\nType=Application\nHidden=true\n",
    );
    let folders = [user, system];
    let apps = all_in(&folders);
    let ids: Vec<&str> = apps.iter().map(DesktopEntry::id).collect();
    assert_eq!(
        ids,
        [
            "org.example.Kept.desktop",
            "kde-org.example.Nested.desktop",
            "org.example.Bus.desktop"
        ]
    );
    assert_eq!(apps[0].name(), "Mine");
    assert_eq!(
        find_in(&folders, "kde-org.example.Nested").map(|app| app.name()),
        Some("App".to_owned())
    );
    assert_eq!(find_in(&folders, "org.example.Removed.desktop"), None);
    assert_eq!(find_in(&folders, "org.example.Missing"), None);
}

#[test]
fn an_id_finds_nothing_outside_the_folders() {
    let root = tempfile::tempdir().unwrap();
    let (folder, outside) = (root.path().join("share/applications"), root.path());
    write(&folder, "kde/org.example.Nested.desktop", APP);
    write(outside, "org.example.Outside.desktop", APP);
    let folders = [folder.clone()];
    for id in [
        "../../org.example.Outside",
        "kde/../../../org.example.Outside.desktop",
        "..-..-org.example.Outside",
        &outside.join("org.example.Outside").display().to_string(),
    ] {
        assert_eq!(find_in(&folders, id), None, "{id}");
    }
    assert!(find_in(&folders, "kde-org.example.Nested").is_some());
}

#[test]
fn an_app_installed_later_is_heard_of() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("share/applications");
    let mut watcher = Watcher::of(vec![folder.clone()]).unwrap();
    assert!(!watcher.changed());
    fs::create_dir_all(&folder).unwrap();
    assert!(watcher.changed());
    write(&folder, "org.example.New.desktop", APP);
    assert!(watcher.changed());
    write(&folder, "sub/org.example.Deep.desktop", APP);
    assert!(watcher.changed());
    fs::remove_file(folder.join("sub/org.example.Deep.desktop")).unwrap();
    assert!(watcher.changed());
    assert!(!watcher.changed());
}

#[test]
fn non_desktop_files_in_application_folders_are_ignored() {
    let root = tempfile::tempdir().expect("tempdir");
    let folder = root.path().join("applications");
    fs::create_dir_all(&folder).expect("create applications dir");
    let mut watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    assert!(!watcher.changed());

    write(&folder, "mimeinfo.cache", "[MIME Cache]\n");
    write(&folder, "org.example.Temp.desktop;6789abcd", APP);
    write(&folder, "defaults.list", "");
    assert!(
        !watcher.changed(),
        "cache and temporary non-desktop files should not trigger app reloads"
    );

    write(&folder, "org.example.Real.desktop", APP);
    assert!(
        watcher.changed(),
        "desktop files must still trigger reloads"
    );
}

#[test]
fn directory_symlink_cycles_do_not_recurse_and_valid_symlinks_work() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().expect("temp dir");
    let apps_dir = root.path().join("applications");
    let external = root.path().join("external");
    write(&apps_dir, "org.example.App.desktop", APP);
    write(&external, "org.example.Ext.desktop", APP);
    fs::create_dir_all(apps_dir.join("sub")).expect("sub dir");
    symlink(".", apps_dir.join("loop")).expect("self symlink");
    symlink(".", apps_dir.join("loop2")).expect("second self symlink");
    symlink("..", apps_dir.join("sub/back")).expect("parent symlink");
    symlink(&external, apps_dir.join("ext")).expect("external symlink");

    let apps = all_in(&[apps_dir]);
    let ids: Vec<&str> = apps.iter().map(DesktopEntry::id).collect();
    assert_eq!(
        ids,
        ["ext-org.example.Ext.desktop", "org.example.App.desktop"]
    );
}

#[test]
fn hyphenated_subdirectory_ids_are_found_and_moved_watched_dir_rearms() {
    let root = tempfile::tempdir().expect("temp dir");
    let folder = root.path().join("applications");
    write(&folder, "my-vendor/app.desktop", APP);
    write(&folder, "a-b/c-d/org.example.Deep.desktop", APP);

    assert!(
        find_in(std::slice::from_ref(&folder), "my-vendor-app.desktop").is_some(),
        "path_of_id must resolve hyphenated subdirectories"
    );
    assert!(
        find_in(std::slice::from_ref(&folder), "a-b-c-d-org.example.Deep").is_some(),
        "path_of_id must resolve nested hyphenated subdirectories"
    );

    let mut watcher = Watcher::of(vec![folder.clone()]).expect("watcher");
    assert!(!watcher.changed());
    let moved = root.path().join("applications-old");
    fs::rename(&folder, &moved).expect("rename watched folder");
    assert!(
        watcher.changed(),
        "renaming watched applications folder must trigger MOVE_SELF"
    );
    fs::create_dir_all(&folder).expect("recreate applications folder");
    let _ = watcher.changed();
    write(&folder, "org.example.AfterMove.desktop", APP);
    assert!(
        watcher.changed(),
        "recreated applications folder must continue reporting new desktop entries"
    );
}
