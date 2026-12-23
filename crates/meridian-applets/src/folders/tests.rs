use std::path::Component;

use super::*;

#[test]
fn an_owner_s_folder_is_one_part_of_a_path() {
    let root = tempfile::tempdir().expect("a folder");
    let roots = [root.path(); 3];
    for owner in ["someone/clock#2", "../..", "a/./b"] {
        for folder in under(roots, owner) {
            assert_eq!(folder.parent(), Some(root.path()), "{owner}");
            assert_ne!(folder.file_name(), None);
        }
    }
    let [first, ..] = under(roots, "someone/clock#2");
    assert_eq!(first, root.path().join("someone%2Fclock%232"));
}

#[test]
fn empty_and_dot_owners_stay_strict_children_of_root() {
    let root = tempfile::tempdir().expect("a folder");
    let roots = [root.path(); 3];
    for owner in ["", ".", ".."] {
        for folder in under(roots, owner) {
            let rel = folder
                .strip_prefix(root.path())
                .expect("folder stays under root");
            let mut parts = rel.components();
            assert!(
                matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none(),
                "owner {owner:?} resolved to {}",
                folder.display(),
            );
            assert_eq!(folder.parent(), Some(root.path()), "owner {owner:?}");
        }
    }
    let [empty, ..] = under(roots, "");
    let [percent, ..] = under(roots, "%");
    let [dot, ..] = under(roots, ".");
    let [dot_dot, ..] = under(roots, "..");
    let [encoded_dot, ..] = under(roots, "%2E");
    assert_ne!(empty, percent);
    assert_ne!(dot, dot_dot);
    assert_ne!(dot, encoded_dot);
}

#[test]
fn deleting_empty_or_dot_owners_leaves_root_and_siblings_intact() {
    for owner in ["", ".", ".."] {
        let base = tempfile::tempdir().expect("a base folder");
        let root = base.path().join("applets");
        let other = root.join("other/kept");
        let sibling = base.path().join("sibling/kept");
        std::fs::create_dir_all(other.parent().expect("other parent")).expect("create other");
        std::fs::write(&other, "a").expect("write other");
        std::fs::create_dir_all(sibling.parent().expect("sibling parent")).expect("create sibling");
        std::fs::write(&sibling, "b").expect("write sibling");

        delete_all(&under([root.as_path(); 3], owner));

        assert!(other.exists(), "owner {owner:?} deleted another applet");
        assert!(
            sibling.exists(),
            "owner {owner:?} deleted a sibling of root"
        );
    }
}

#[test]
fn deleting_an_owner_s_folders_takes_what_they_hold() {
    let root = tempfile::tempdir().expect("a folder");
    let folders = under([root.path(); 3], "someone/clock");
    std::fs::create_dir_all(folders[0].join("deep")).expect("a folder in it");
    std::fs::write(folders[0].join("deep/kept"), "x").expect("a file in it");
    delete_all(&folders);
    assert!(!folders[0].exists());
    assert_eq!(std::fs::read_dir(root.path()).expect("the root").count(), 0);
}

#[test]
fn background_delete_removes_folders_off_the_calling_thread() {
    let root = tempfile::tempdir().expect("a folder");
    let folders = under([root.path(); 3], "someone/clock");
    std::fs::create_dir_all(folders[0].join("deep")).expect("a folder in it");
    std::fs::write(folders[0].join("deep/kept"), "x").expect("a file in it");
    let target = folders[0].clone();
    delete_off_thread(folders);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while target.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!target.exists());
}
