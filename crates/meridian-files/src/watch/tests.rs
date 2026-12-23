use std::fs;

use super::*;

#[test]
fn a_file_followed_is_told_as_it_is_written_or_replaced_and_its_neighbours_are_not() {
    let folder = tempfile::tempdir().unwrap();
    let picture = folder.path().join("picture.png");
    fs::write(&picture, "one").unwrap();
    let mut watch = Watch::new().unwrap();
    watch.file(&picture).unwrap();
    fs::write(folder.path().join("other.png"), "x").unwrap();
    assert_eq!(watch.changes(), [] as [String; 0]);
    fs::write(&picture, "two").unwrap();
    assert_eq!(watch.changes(), std::slice::from_ref(&picture));
    let written = folder.path().join(".picture.png.new");
    fs::write(&written, "three").unwrap();
    fs::rename(&written, &picture).unwrap();
    assert_eq!(watch.changes(), std::slice::from_ref(&picture));
    fs::remove_file(&picture).unwrap();
    assert_eq!(watch.changes(), [picture]);
}

#[test]
fn a_folder_followed_tells_its_entries_and_its_own_going() {
    let above = tempfile::tempdir().unwrap();
    let folder = above.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let mut watch = Watch::new().unwrap();
    watch.folder(&folder).unwrap();
    fs::write(folder.join("a"), "a").unwrap();
    fs::create_dir(folder.join("b")).unwrap();
    fs::write(folder.join("b/deeper"), "c").unwrap();
    assert_eq!(watch.changes(), [folder.join("a"), folder.join("b")]);
    fs::rename(folder.join("a"), above.path().join("a")).unwrap();
    assert_eq!(watch.changes(), [folder.join("a")]);
    fs::remove_dir_all(&folder).unwrap();
    assert!(watch.changes().contains(&folder));
    assert!(watch.watched.is_empty());
}

#[test]
fn a_file_forgotten_is_told_no_more_and_its_folder_let_go_with_the_last() {
    let folder = tempfile::tempdir().unwrap();
    let (a, b) = (folder.path().join("a"), folder.path().join("b"));
    let mut watch = Watch::new().unwrap();
    watch.file(&a).unwrap();
    watch.file(&b).unwrap();
    watch.forget(&a);
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();
    assert_eq!(watch.changes(), std::slice::from_ref(&b));
    watch.forget(&b);
    assert!(watch.watched.is_empty());
    fs::write(&b, "b again").unwrap();
    assert_eq!(watch.changes(), [] as [String; 0]);
    watch.folder(folder.path()).unwrap();
    watch.forget(folder.path());
    assert!(watch.watched.is_empty());
}

#[test]
fn a_task_waits_for_the_next_change() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a");
    let mut watch = Watch::new().unwrap();
    watch.file(&file).unwrap();
    let writing = {
        let file = file.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            fs::write(file, "a").unwrap();
        })
    };
    assert_eq!(
        async_io::block_on(watch.next()).unwrap(),
        std::slice::from_ref(&file)
    );
    writing.join().unwrap();
}

#[test]
fn a_file_followed_beside_its_folder_tells_the_whole_folder() {
    let folder = tempfile::tempdir().unwrap();
    let mut watch = Watch::new().unwrap();
    watch.file(&folder.path().join("a")).unwrap();
    watch.folder(folder.path()).unwrap();
    fs::write(folder.path().join("b"), "b").unwrap();
    assert_eq!(watch.changes(), [folder.path().join("b")]);
}

#[test]
fn moving_parent_folder_emits_watched_file_path() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("dir");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("config.toml");
    fs::write(&file, "a = 1").unwrap();
    let mut watch = Watch::new().unwrap();
    watch.file(&file).unwrap();
    let moved = root.path().join("moved");
    fs::rename(&dir, &moved).unwrap();
    assert!(
        watch.changes().contains(&file),
        "moving watched file's parent directory must report the watched file"
    );
}
