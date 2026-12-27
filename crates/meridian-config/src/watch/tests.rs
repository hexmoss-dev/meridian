use std::os::unix::fs::{PermissionsExt, symlink};

use super::*;

#[test]
fn unreadable_system_dir_still_watches_user_config_and_drops_stale_link_watches() {
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("user");
    let external = root.path().join("external");
    let sys = root.path().join("sys");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&external).unwrap();
    fs::create_dir_all(&sys).unwrap();

    if rustix::process::geteuid().as_raw() != 0 {
        fs::set_permissions(&sys, fs::Permissions::from_mode(0o000)).unwrap();
        let watcher = Watcher::new(&[user.as_path()], Some(sys.as_path()));
        fs::set_permissions(&sys, fs::Permissions::from_mode(0o700)).unwrap();
        let mut watcher = watcher.expect("unreadable system dir must not abort user watcher");
        fs::write(user.join("demo.toml"), "x = 1\n").unwrap();
        assert!(watcher.changed().includes("demo"));
    }

    let target = external.join("linked.toml");
    fs::write(&target, "a = 1\n").unwrap();
    let link_dir = root.path().join("user-links");
    fs::create_dir_all(&link_dir).unwrap();
    symlink(&target, link_dir.join("demo.toml")).unwrap();

    let mut watcher = Watcher::new(&[link_dir.as_path()], None).unwrap();
    assert!(
        !watcher.linked.is_empty(),
        "initial symlink must register an external target watch"
    );
    let moved = root.path().join("user-links-moved");
    fs::rename(&link_dir, &moved).unwrap();
    let _ = watcher.changed();
    assert!(
        watcher.linked.is_empty(),
        "moving watched folder away must release stale external symlink watches"
    );
}
