use std::os::unix::fs::{PermissionsExt as _, symlink};

use super::*;

const DIRECTORY: u32 = 0o040_000;

#[test]
fn a_sockets_folder_is_taken_only_where_no_other_account_can_swap_a_socket() {
    let me = 1000;
    assert!(fit_for_sockets(DIRECTORY | 0o1777, 0, me));
    assert!(fit_for_sockets(DIRECTORY | 0o1777, me, me));
    assert!(fit_for_sockets(DIRECTORY | 0o700, me, me));
    assert!(!fit_for_sockets(DIRECTORY | 0o1777, 1234, me));
    assert!(!fit_for_sockets(DIRECTORY | 0o777, me, me));
    assert!(!fit_for_sockets(DIRECTORY | 0o775, 0, me));
    assert!(!fit_for_sockets(0o100_000 | 0o700, me, me));
}

#[test]
fn a_sockets_folder_is_made_open_to_all_and_never_through_a_link() {
    let root = tempfile::tempdir().unwrap();
    let sockets = root.path().join(".X11-unix");
    sockets_directory(&sockets).unwrap();
    let mode = sockets.symlink_metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o1777);
    sockets_directory(&sockets).unwrap();

    let users = root.path().join("users");
    fs::create_dir(&users).unwrap();
    fs::set_permissions(&users, fs::Permissions::from_mode(0o700)).unwrap();
    let link = root.path().join("linked");
    symlink(&users, &link).unwrap();
    assert!(sockets_directory(&link).is_err());
    let mode = users.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o700, "the folder linked to changed");
}
