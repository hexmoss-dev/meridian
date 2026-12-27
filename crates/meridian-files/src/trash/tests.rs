use std::os::unix::fs::symlink;

use super::*;

#[test]
fn a_drive_s_top_is_read_from_the_mount_table_and_the_system_s_own_left_out() {
    assert_eq!(
        drive_top("/dev/sdb1 /run/media/someone/My\\040Drive vfat rw,nosuid 0 0"),
        Some(PathBuf::from("/run/media/someone/My Drive"))
    );
    assert_eq!(drive_top("/dev/sdb1 /media/USB vfat ro,nosuid 0 0"), None);
    assert_eq!(drive_top("proc /proc proc rw,nosuid 0 0"), None);
    assert_eq!(drive_top("tmpfs /tmp tmpfs rw 0 0"), None);
    assert_eq!(drive_top("/dev/nvme0n1p3 /boot ext4 rw 0 0"), None);
    assert_eq!(drive_top("/dev/dm-0 /run/user/1000/doc fuse rw 0 0"), None);
    assert_eq!(
        drive_top("/dev/sdc1 /data ext4 rw 0 0"),
        Some(PathBuf::from("/data"))
    );
    assert_eq!(unescape("/a\\011b\\134c\\0"), PathBuf::from("/a\tb\\c\\0"));
}

#[test]
fn a_drive_s_trash_is_the_user_s_own_or_in_a_shared_one_that_is_sticky() {
    let uid = rustix::process::getuid().as_raw();
    let top = tempfile::tempdir().expect("a drive");
    let on_drive = || {
        folders(&[top.path().to_owned()])
            .into_iter()
            .filter(|trash| trash.starts_with(top.path()))
            .collect::<Vec<_>>()
    };
    let own = top.path().join(format!(".Trash-{uid}"));
    fs::create_dir_all(own.join("files")).expect("the user's own part");
    assert_eq!(on_drive(), std::slice::from_ref(&own));

    let shared = top.path().join(".Trash");
    DirBuilder::new()
        .mode(0o777)
        .create(&shared)
        .expect("a shared trash");
    fs::create_dir(shared.join(uid.to_string())).expect("the user's part in it");
    assert_eq!(on_drive(), std::slice::from_ref(&own));
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777))
        .expect("the shared trash sticky");
    assert_eq!(on_drive(), [shared.join(uid.to_string()), own.clone()]);

    let elsewhere = tempfile::tempdir().expect("another drive");
    fs::remove_dir_all(&own).expect("the own part gone");
    symlink(elsewhere.path(), &own).expect("a link in its place");
    assert_eq!(on_drive(), [shared.join(uid.to_string())]);
}

#[test]
fn a_drive_s_trash_is_made_in_the_shared_one_when_it_is_sticky_else_the_user_s_own() {
    let uid = rustix::process::getuid().as_raw();
    let top = tempfile::tempdir().expect("a drive");
    let own = top.path().join(format!(".Trash-{uid}"));
    assert_eq!(drive_trash(top.path(), uid).unwrap(), own);
    assert_eq!(own.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    let shared = top.path().join(".Trash");
    DirBuilder::new().mode(0o1777).create(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
    assert_eq!(
        drive_trash(top.path(), uid).unwrap(),
        shared.join(uid.to_string())
    );
}

#[test]
fn the_trash_is_full_while_any_part_of_it_holds_something_until_emptied() {
    let top = tempfile::tempdir().expect("a drive");
    let (first, second) = (top.path().join("first"), top.path().join("second"));
    for trash in [&first, &second] {
        fs::create_dir_all(trash.join("files")).expect("a part of the trash");
        fs::create_dir_all(trash.join("info")).expect("a part of the trash");
    }
    let parts = [first, second.clone()];
    assert!(!full(&parts));
    fs::create_dir(second.join("files/folder")).unwrap();
    fs::write(second.join("files/folder/junk"), "junk").expect("something in it");
    fs::write(second.join("info/folder.trashinfo"), "info").unwrap();
    assert!(full(&parts));
    empty(&parts);
    assert!(!full(&parts));
    assert!(fs::read_dir(second.join("info")).unwrap().next().is_none());
}

#[test]
fn a_drive_s_trash_holding_a_link_for_its_files_or_info_is_neither_listed_nor_emptied() {
    let uid = rustix::process::getuid().as_raw();
    for linked in ["files", "info"] {
        let top = tempfile::tempdir().expect("a drive");
        let elsewhere = tempfile::tempdir().expect("a folder elsewhere");
        fs::write(elsewhere.path().join("kept"), "kept").unwrap();
        let trash = top.path().join(format!(".Trash-{uid}"));
        fs::create_dir(&trash).unwrap();
        for part in ["files", "info"] {
            if part == linked {
                symlink(elsewhere.path(), trash.join(part)).unwrap();
            } else {
                fs::create_dir(trash.join(part)).unwrap();
            }
        }
        let listed = folders(&[top.path().to_owned()]);
        assert!(!listed.contains(&trash), "{linked} linked: {listed:?}");
        empty(std::slice::from_ref(&trash));
        assert!(elsewhere.path().join("kept").exists(), "{linked} linked");

        fs::remove_file(trash.join(linked)).unwrap();
        fs::create_dir(trash.join(linked)).unwrap();
        fs::write(trash.join("files/junk"), "junk").unwrap();
        fs::write(trash.join("info/junk.trashinfo"), "info").unwrap();
        assert!(folders(&[top.path().to_owned()]).contains(&trash));
        empty(std::slice::from_ref(&trash));
        assert!(!full(std::slice::from_ref(&trash)));
        assert!(!trash.join("info/junk.trashinfo").exists());
    }
}

#[test]
fn a_file_is_not_put_in_a_trash_holding_a_link_for_its_files_or_info() {
    for linked in ["files", "info"] {
        let folder = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let home = folder.path().join("Trash");
        fs::create_dir_all(&home).unwrap();
        symlink(elsewhere.path(), home.join(linked)).unwrap();
        let file = folder.path().join("notes");
        fs::write(&file, "notes").unwrap();
        assert!(put_in(&file, &home).is_err(), "{linked} linked");
        assert!(file.exists(), "{linked} linked");
        assert!(
            fs::read_dir(elsewhere.path()).unwrap().next().is_none(),
            "{linked} linked"
        );
    }
}

#[test]
fn a_file_put_in_the_trash_goes_with_its_info_and_a_name_of_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("data/Trash");
    let file = folder.path().join("my notes.txt");
    fs::write(&file, "first").unwrap();
    let went = put_in(&file, &home).unwrap();
    assert_eq!(went, home.join("files/my notes.txt"));
    assert!(!file.exists());
    assert_eq!(fs::read_to_string(&went).unwrap(), "first");
    let info = fs::read_to_string(home.join("info/my notes.txt.trashinfo")).unwrap();
    let mut lines = info.lines();
    assert_eq!(lines.next(), Some("[Trash Info]"));
    assert_eq!(
        lines.next().map(str::to_owned),
        Some(format!(
            "Path={}",
            escape(&folder.path().canonicalize().unwrap().join("my notes.txt"))
        ))
    );
    let date = lines.next().unwrap().strip_prefix("DeletionDate=").unwrap();
    assert!(date.parse::<jiff::civil::DateTime>().is_ok(), "{date}");
    assert!(info.contains("%20notes.txt\n"));
    assert_eq!(home.metadata().unwrap().permissions().mode() & 0o777, 0o700);

    fs::write(&file, "second").unwrap();
    assert_eq!(
        put_in(&file, &home).unwrap(),
        home.join("files/my notes.2.txt")
    );
    assert!(home.join("info/my notes.2.txt.trashinfo").exists());

    let link = folder.path().join("link");
    symlink(&went, &link).unwrap();
    assert_eq!(put_in(&link, &home).unwrap(), home.join("files/link"));
    assert!(
        home.join("files/link")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    assert!(put_in(&folder.path().join("missing"), &home).is_err());
    assert!(!home.join("info/missing.trashinfo").exists());
}

#[test]
fn trashing_does_not_replace_an_orphan_already_in_files() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("data/Trash");
    fs::create_dir_all(home.join("files")).unwrap();
    fs::create_dir_all(home.join("info")).unwrap();
    let orphan = home.join("files/a.txt");
    fs::write(&orphan, "earlier").unwrap();

    let file = folder.path().join("a.txt");
    fs::write(&file, "later").unwrap();
    let went = put_in(&file, &home).unwrap();
    assert_eq!(went, home.join("files/a.2.txt"));
    assert_eq!(fs::read_to_string(&orphan).unwrap(), "earlier");
    assert_eq!(fs::read_to_string(&went).unwrap(), "later");
    assert!(!home.join("info/a.txt.trashinfo").exists());
    assert!(home.join("info/a.2.txt.trashinfo").exists());
}

#[test]
fn a_file_put_in_the_trash_goes_back_where_it_was_unless_its_place_is_taken() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("data/Trash");
    let file = folder.path().canonicalize().unwrap().join("100% done.txt");
    fs::write(&file, "kept").unwrap();
    let went = put_in(&file, &home).unwrap();
    assert_eq!(put_back(&went).unwrap(), file);
    assert_eq!(fs::read_to_string(&file).unwrap(), "kept");
    assert!(!home.join("info/100% done.txt.trashinfo").exists());

    let went = put_in(&file, &home).unwrap();
    fs::write(&file, "in its place").unwrap();
    assert!(put_back(&went).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "in its place");
    assert!(went.exists(), "left in the trash");
}

#[test]
fn a_file_put_back_from_a_drive_s_trash_goes_under_the_drive_s_top() {
    let top = tempfile::tempdir().unwrap();
    for trash in [
        top.path().join(".Trash-1000"),
        top.path().join(".Trash/1000"),
    ] {
        fs::create_dir_all(trash.join("files")).unwrap();
        fs::create_dir_all(trash.join("info")).unwrap();
        fs::write(trash.join("files/a b"), "on the drive").unwrap();
        fs::write(
            trash.join("info/a b.trashinfo"),
            "[Trash Info]\nPath=photos/a%20b\nDeletionDate=2026-11-27T12:00:00\n",
        )
        .unwrap();
        fs::create_dir_all(top.path().join("photos")).unwrap();
        let back = put_back(&trash.join("files/a b")).unwrap();
        assert_eq!(back, top.path().join("photos/a b"));
        assert!(back.exists());
        fs::remove_file(back).unwrap();
    }
}

fn write_trashed_entry(trash: &Path, name: &str, path_value: &str) -> PathBuf {
    fs::create_dir_all(trash.join("files")).expect("files dir");
    fs::create_dir_all(trash.join("info")).expect("info dir");
    let item = trash.join("files").join(name);
    fs::write(&item, "payload").expect("write item");
    fs::write(
        trash.join("info").join(format!("{name}.trashinfo")),
        format!("[Trash Info]\nPath={path_value}\nDeletionDate=2026-11-27T12:00:00\n"),
    )
    .expect("write info");
    item
}

#[test]
fn put_back_refuses_traversal_and_escape_outside_drive_trash() {
    let root = tempfile::tempdir().expect("temp dir");
    let drive = root.path().join("drive");
    let outside = root.path().join("outside");
    fs::create_dir_all(&outside).expect("outside dir");
    fs::create_dir_all(&drive).expect("drive dir");

    let trash = drive.join(".Trash-1000");
    let rel = write_trashed_entry(&trash, "rel", "../outside/escaped-rel");
    assert!(put_back(&rel).is_err());
    assert!(rel.exists() && !outside.join("escaped-rel").exists());

    let shared = drive.join(".Trash/1000");
    let escaped_abs = outside.join("escaped-abs");
    let abs = write_trashed_entry(&shared, "abs", &escape(&escaped_abs));
    assert!(put_back(&abs).is_err());
    assert!(abs.exists() && !escaped_abs.exists());

    symlink(&outside, drive.join("linked-dir")).expect("symlink subdir");
    let via_link = write_trashed_entry(&trash, "via-link", "linked-dir/escaped-link");
    assert!(put_back(&via_link).is_err());
    assert!(via_link.exists() && !outside.join("escaped-link").exists());

    for (name, bad_path) in [("empty", ""), ("nul", "bad%00name"), ("dot", ".")] {
        let entry = write_trashed_entry(&trash, name, bad_path);
        assert!(put_back(&entry).is_err(), "{name}");
        assert!(entry.exists(), "{name}");
    }
}

#[test]
fn put_back_refuses_non_files_parent_and_symlinked_trash_folders() {
    let root = tempfile::tempdir().expect("temp dir");
    let drive = root.path().join("drive");
    let trash = drive.join(".Trash-1000");
    fs::create_dir_all(trash.join("other")).expect("other dir");
    fs::create_dir_all(trash.join("info")).expect("info dir");
    let wrong_parent = trash.join("other/not-in-files");
    fs::write(&wrong_parent, "payload").expect("write item");
    fs::write(
        trash.join("info/not-in-files.trashinfo"),
        "[Trash Info]\nPath=restored\nDeletionDate=2026-11-27T12:00:00\n",
    )
    .expect("write info");
    assert!(put_back(&wrong_parent).is_err());
    assert!(wrong_parent.exists());

    let elsewhere = root.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("elsewhere dir");
    for linked in ["files", "info"] {
        let bad_trash = drive.join(format!(".Trash-{linked}"));
        fs::create_dir_all(&bad_trash).expect("bad trash");
        for part in ["files", "info"] {
            if part == linked {
                symlink(&elsewhere, bad_trash.join(part)).expect("symlink part");
            } else {
                fs::create_dir(bad_trash.join(part)).expect("dir part");
            }
        }
        let item = bad_trash.join("files/sym");
        fs::write(&item, "payload").expect("write sym");
        fs::write(
            bad_trash.join("info/sym.trashinfo"),
            "[Trash Info]\nPath=restored-sym\nDeletionDate=2026-11-27T12:00:00\n",
        )
        .expect("write sym info");
        assert!(put_back(&item).is_err(), "{linked} linked");
        assert!(item.exists(), "{linked} linked");
    }
}

#[test]
fn long_filename_trashing_fits_within_255_bytes_and_sets_0600_info() {
    let root = tempfile::tempdir().expect("temp dir");
    let trash = root.path().join("trash");
    fs::create_dir_all(trash.join("files")).expect("files dir");
    fs::create_dir_all(trash.join("info")).expect("info dir");
    let long_name = format!("{}.txt", "a".repeat(246));
    let source = root.path().join(&long_name);
    fs::write(&source, "hello").expect("write source");
    let info = "[Trash Info]\nPath=a\nDeletionDate=2026-12-15T00:00:00\n";
    let trashed = move_into_trash(&trash, &source, info).expect("move_into_trash");
    let trashed_name = trashed.file_name().unwrap().to_str().unwrap();
    let info_path = trash.join("info").join(format!("{trashed_name}.trashinfo"));
    assert!(info_path.exists());
    assert!(info_path.file_name().unwrap().as_bytes().len() <= 255);
    let mode = fs::metadata(&info_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn emptying_trash_removes_owned_read_only_subdirectories() {
    let root = tempfile::tempdir().expect("temp dir");
    let trash = root.path().join("trash");
    let readonly_dir = trash.join("files/locked");
    fs::create_dir_all(&readonly_dir).expect("create locked dir");
    fs::create_dir_all(trash.join("info")).expect("create info dir");
    fs::write(readonly_dir.join("child"), "data").expect("write child");
    fs::set_permissions(&readonly_dir, fs::Permissions::from_mode(0o500)).expect("chmod 500");
    empty(std::slice::from_ref(&trash));
    let still_there = readonly_dir.exists();
    if still_there {
        let _ = fs::set_permissions(&readonly_dir, fs::Permissions::from_mode(0o700));
    }
    assert!(
        !still_there,
        "empty() must remove owned read-only subdirectories in trash"
    );
}

#[test]
fn put_back_rejects_oversized_and_non_regular_trashinfo() {
    let root = tempfile::tempdir().expect("temp dir");
    let drive = root.path().join("drive");
    let trash = drive.join(".Trash-1000");
    fs::create_dir_all(trash.join("files")).expect("files dir");
    fs::create_dir_all(trash.join("info")).expect("info dir");

    let oversized = trash.join("files/oversized");
    fs::write(&oversized, "payload").expect("write item");
    let header = "[Trash Info]\nPath=oversized\nDeletionDate=2026-11-27T12:00:00\n#";
    let mut huge_info = String::with_capacity(64 * 1024 + 1);
    huge_info.push_str(header);
    huge_info.extend(std::iter::repeat_n('x', 64 * 1024 + 1 - header.len()));
    assert_eq!(huge_info.len(), 64 * 1024 + 1);
    fs::write(trash.join("info/oversized.trashinfo"), &huge_info).expect("write huge info");
    let err = put_back(&oversized).expect_err("oversized trashinfo must fail");
    assert!(
        matches!(&err, Error::PutBack { source, .. } if source.kind() == io::ErrorKind::InvalidData),
        "{err:?}"
    );
    assert!(oversized.exists() && !drive.join("oversized").exists());

    let exact = trash.join("files/exact");
    fs::write(&exact, "payload").expect("write exact item");
    let exact_header = "[Trash Info]\nPath=exact\nDeletionDate=2026-11-27T12:00:00\n#";
    let mut exact_info = String::with_capacity(64 * 1024);
    exact_info.push_str(exact_header);
    exact_info.extend(std::iter::repeat_n('x', 64 * 1024 - exact_header.len()));
    assert_eq!(exact_info.len(), 64 * 1024);
    fs::write(trash.join("info/exact.trashinfo"), &exact_info).expect("write exact info");
    let restored = put_back(&exact).expect("exact limit trashinfo should succeed");
    assert_eq!(restored, drive.join("exact"));

    let special = trash.join("files/devnull");
    fs::write(&special, "payload").expect("write special item");
    symlink("/dev/null", trash.join("info/devnull.trashinfo")).expect("symlink devnull");
    let special_err = put_back(&special).expect_err("non-regular trashinfo must fail");
    assert!(
        matches!(&special_err, Error::PutBack { source, .. } if source.kind() == io::ErrorKind::InvalidInput),
        "{special_err:?}"
    );
    assert!(special.exists());
}

#[test]
fn make_owned_dirs_writable_handles_deep_readonly_trees_without_stack_overflow() {
    let top = tempfile::tempdir().expect("trash root");
    let trash = top.path().join("Trash");
    let mut cur = trash.join("files/deep");
    fs::create_dir_all(&cur).unwrap();
    fs::create_dir_all(trash.join("info")).unwrap();
    let mut dirs = vec![cur.clone()];
    for _ in 0..800 {
        cur = cur.join("a");
        fs::create_dir(&cur).unwrap();
        dirs.push(cur.clone());
    }
    fs::write(cur.join("leaf"), "x").unwrap();
    for dir in dirs.iter().rev() {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).unwrap();
    }

    let trash_clone = trash.clone();
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            empty(&[trash_clone]);
        })
        .expect("spawn bounded-stack thread")
        .join()
        .expect("deep readonly trash emptied without stack overflow");
    assert!(!full(&[trash]));
}

#[test]
fn drive_top_of_returns_none_for_cross_device_mountpoint_or_subvolume() {
    let top = tempfile::tempdir().expect("temp dir");
    let child = top.path().join("subvol");
    fs::create_dir(&child).unwrap();
    let parent_dev = top.path().metadata().unwrap().dev();
    assert!(drive_top_of(&child, parent_dev).is_some());
    assert_eq!(
        drive_top_of(&child, parent_dev.wrapping_add(1)),
        None,
        "mountpoint or subvolume with a different device than its parent has no same-device trash"
    );
}
