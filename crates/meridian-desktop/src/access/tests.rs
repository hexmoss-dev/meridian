use super::{
    Lookups, app_id_at, app_id_in, parse_bwrap_child_pid, sandboxed, sandboxed_at, scope_unit_in,
    uid_owns_active_seat,
};

fn host_proc_dir() -> tempfile::TempDir {
    let process = tempfile::tempdir().unwrap();
    std::fs::write(process.path().join("status"), "Name:\tapp\nNSpid:\t100\n").unwrap();
    std::fs::write(
        process.path().join("mountinfo"),
        "36 35 98:0 / / rw - ext4 /dev/sda1 rw\n",
    )
    .unwrap();
    std::fs::write(
        process.path().join("cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/session.slice/app.service\n",
    )
    .unwrap();
    process
}

#[test]
fn this_test_is_not_sandboxed_and_a_flatpak_root_is() {
    assert!(!sandboxed(std::process::id()));
    let process = host_proc_dir();
    std::fs::create_dir(process.path().join("root")).unwrap();
    assert!(!sandboxed_at(process.path()));
    std::fs::write(process.path().join("root/.flatpak-info"), "[Application]\n").unwrap();
    assert!(sandboxed_at(process.path()));
    assert_eq!(app_id_at(process.path()), None);
    std::fs::write(
        process.path().join("root/.flatpak-info"),
        "[Application]\nname=org.example.App\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
    assert_eq!(app_id_at(process.path()), None);
    std::fs::write(
        process.path().join("mountinfo"),
        "38 35 98:0 / /.flatpak-info ro,nosuid,nodev - tmpfs tmpfs rw\n",
    )
    .unwrap();
    assert_eq!(app_id_at(process.path()), None);
}

#[test]
fn self_mounted_ro_flatpak_info_without_cgroup_or_host_instance_is_rejected() {
    let process = host_proc_dir();
    std::fs::write(
        process.path().join("status"),
        "Name:\tspoof\nNSpid:\t100\t1\n",
    )
    .unwrap();
    std::fs::write(
        process.path().join("mountinfo"),
        "38 35 98:0 / /.flatpak-info ro,nosuid,nodev - tmpfs tmpfs rw\n",
    )
    .unwrap();
    std::fs::create_dir(process.path().join("root")).unwrap();
    std::fs::write(
        process.path().join("root/.flatpak-info"),
        "[Application]\nname=org.victim.Secrets\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
    assert_eq!(app_id_at(process.path()), None);
}

#[test]
fn a_process_not_to_be_looked_into_is_told_by_its_scope() {
    let process = host_proc_dir();
    let cgroup = process.path().join("cgroup");
    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/session.slice/meridian-lock.service\n",
    )
    .unwrap();
    assert!(!sandboxed_at(process.path()));
    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
             app-flatpak-org.example.App-3625.scope\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
    assert_eq!(
        app_id_at(process.path()).as_deref(),
        Some("org.example.App")
    );
    assert!(sandboxed_at(&process.path().join("gone")));
    assert_eq!(app_id_at(&process.path().join("gone")), None);
}

#[test]
fn nested_flatpak_cgroup_segments_resolve_app_id() {
    let process = host_proc_dir();
    let cgroup = process.path().join("cgroup");
    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
             app-flatpak-org.example.App-3625.scope/app\n",
    )
    .expect("write cgroup");
    assert!(sandboxed_at(process.path()));
    assert_eq!(
        app_id_at(process.path()).as_deref(),
        Some("org.example.App")
    );

    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
             app-flatpak-org.example.Deep-42.scope/app/child\n",
    )
    .expect("write deep cgroup");
    assert_eq!(
        app_id_at(process.path()).as_deref(),
        Some("org.example.Deep")
    );

    std::fs::write(
        &cgroup,
        "0::/user.slice/app-flatpak-org.example.Bad-.scope/app\n",
    )
    .expect("write invalid cgroup");
    assert_eq!(app_id_at(process.path()), None);
}

#[test]
fn a_caller_that_leaves_while_asked_about_is_not_kept() {
    let mut lookups = Lookups::default();
    lookups.start(":1.7");
    lookups.left(":1.7");
    assert!(!lookups.end(":1.7"));
    lookups.start(":1.8");
    lookups.left(":1.9");
    assert!(lookups.end(":1.8"));
}

#[test]
fn active_seat_uid_matches_only_active_user_session() {
    let dir = tempfile::tempdir().unwrap();
    let seats = dir.path().join("seats");
    let sessions = dir.path().join("sessions");
    std::fs::create_dir_all(&seats).unwrap();
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(seats.join("seat0"), "IS_SEAT0=1\nACTIVE=2\n").unwrap();
    std::fs::write(sessions.join("2"), "UID=1000\nCLASS=user\nSTATE=active\n").unwrap();
    std::fs::write(sessions.join("3"), "UID=1001\nCLASS=user\nSTATE=online\n").unwrap();
    assert!(uid_owns_active_seat(1000, &seats, &sessions));
    assert!(!uid_owns_active_seat(1001, &seats, &sessions));
    std::fs::write(seats.join("seat0"), "IS_SEAT0=1\nACTIVE=c1\n").unwrap();
    std::fs::write(sessions.join("c1"), "UID=970\nCLASS=greeter\n").unwrap();
    assert!(!uid_owns_active_seat(1000, &seats, &sessions));
    assert!(!uid_owns_active_seat(970, &seats, &sessions));
}

#[test]
fn child_pid_namespace_in_status_is_detected_without_root_access() {
    let process = host_proc_dir();
    assert!(!sandboxed_at(process.path()));

    std::fs::write(
        process.path().join("status"),
        "Name:\tapp\nNSpid:\t100\t1\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
}

#[test]
fn flatpak_mountinfo_matches_mount_point_field_strictly() {
    let process = host_proc_dir();
    std::fs::write(
        process.path().join("mountinfo"),
        "36 35 98:0 /.flatpak-info /mnt/other rw - tmpfs tmpfs rw\n\
             37 35 98:0 / /mnt/foo/.flatpak-info rw - tmpfs tmpfs rw\n",
    )
    .unwrap();
    assert!(!sandboxed_at(process.path()));

    std::fs::write(
        process.path().join("mountinfo"),
        "38 35 98:0 / /.flatpak-info ro,nosuid,nodev - tmpfs tmpfs rw\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
}

#[test]
fn snap_cgroup_is_detected_with_or_without_root_access() {
    let process = host_proc_dir();
    let cgroup = process.path().join("cgroup");
    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/my-snap.service\n",
    )
    .unwrap();
    assert!(!sandboxed_at(process.path()));

    std::fs::write(
        &cgroup,
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/snap.example.app-42.scope\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));

    std::fs::create_dir(process.path().join("root")).unwrap();
    assert!(sandboxed_at(process.path()));
}

#[test]
fn missing_or_unreadable_proc_metadata_fails_closed() {
    for entry in ["status", "mountinfo", "cgroup"] {
        let process = host_proc_dir();
        std::fs::create_dir(process.path().join("root")).unwrap();
        std::fs::remove_file(process.path().join(entry)).unwrap();
        assert!(sandboxed_at(process.path()), "missing {entry}");
    }
    let process = host_proc_dir();
    std::fs::remove_file(process.path().join("status")).unwrap();
    std::fs::create_dir(process.path().join("status")).unwrap();
    assert!(sandboxed_at(process.path()));
}

#[test]
fn app_id_unescapes_systemd_hex_sequences_in_cgroup_scope() {
    let process = host_proc_dir();
    std::fs::write(
            process.path().join("cgroup"),
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.example.My\\x2dApp-4242.scope\n",
        )
        .unwrap();
    assert_eq!(
        app_id_at(process.path()).as_deref(),
        Some("org.example.My-App")
    );
}

#[test]
fn scope_unit_in_extracts_meridian_and_flatpak_scopes() {
    assert_eq!(
        scope_unit_in(
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                 app-meridian-org.example.App-123-1.scope\n"
        )
        .as_deref(),
        Some("app-meridian-org.example.App-123-1.scope")
    );
    assert_eq!(
        scope_unit_in(
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
                 app-flatpak-org.example.App-42.scope/app/child\n"
        )
        .as_deref(),
        Some("app-flatpak-org.example.App-42.scope")
    );
    assert_eq!(
        scope_unit_in(
            "0::/user.slice/user-1000.slice/user@1000.service/session.slice/\
                 meridian-shell.service\n"
        ),
        None
    );
}

#[test]
fn unescape_systemd_unit_decodes_hex_and_preserves_invalid_sequences() {
    use super::unescape_systemd_unit;

    assert_eq!(unescape_systemd_unit("org.example.App"), "org.example.App");
    assert_eq!(
        unescape_systemd_unit("org.example.My\\x2dApp"),
        "org.example.My-App"
    );
    assert_eq!(unescape_systemd_unit("caf\\xc3\\xa9"), "café");
    assert_eq!(unescape_systemd_unit("bad\\xff"), "bad\\xff");
    assert_eq!(unescape_systemd_unit("short\\x2"), "short\\x2");
    assert_eq!(unescape_systemd_unit("nonhex\\xZZ"), "nonhex\\xZZ");
    assert_eq!(unescape_systemd_unit("literal\\y2d"), "literal\\y2d");
}

#[test]
fn parent_pid_reads_current_parent_and_parses_parenthesized_comm() {
    use super::{parent_pid, parent_pid_in};

    let pid = rustix::process::getpid().as_raw_nonzero().get();
    let expected = rustix::process::getppid().map_or(0, |ppid| ppid.as_raw_nonzero().get());
    assert_eq!(parent_pid(pid), Some(expected));
    assert_eq!(parent_pid(0), None);
    assert_eq!(parent_pid(-1), None);

    assert_eq!(
        parent_pid_in("1234 (my ) app (1)) S 567 1234 1234 0"),
        Some(567)
    );
    assert_eq!(parent_pid_in("1234 malformed"), None);
    assert_eq!(parent_pid_in("1234 (app) S"), None);
    assert_eq!(parent_pid_in("1234 (app) S notanumber 1"), None);
}

#[test]
fn app_id_rejects_unmounted_writable_symlink_mismatched_and_traversal_flatpak_info() {
    let process = host_proc_dir();
    std::fs::write(
        process.path().join("status"),
        "Name:\tapp\nNSpid:\t100\t1\n",
    )
    .unwrap();
    std::fs::create_dir(process.path().join("root")).unwrap();
    std::fs::write(
        process.path().join("root/.flatpak-info"),
        "[Application]\nname=org.victim.App\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
    assert_eq!(
        app_id_at(process.path()),
        None,
        "writable rootfs .flatpak-info without ro mount must not grant an app id"
    );

    std::fs::write(
        process.path().join("mountinfo"),
        "38 35 98:0 / /.flatpak-info rw,nosuid,nodev - tmpfs tmpfs rw\n",
    )
    .unwrap();
    assert!(sandboxed_at(process.path()));
    assert_eq!(
        app_id_at(process.path()),
        None,
        "rw .flatpak-info mount must not grant an app id"
    );

    std::fs::write(
        process.path().join("mountinfo"),
        "38 35 98:0 / /.flatpak-info ro,nosuid,nodev - tmpfs tmpfs rw\n",
    )
    .unwrap();
    std::fs::write(
        process.path().join("root/.flatpak-info"),
        "[Application]\nname=../etc\n",
    )
    .unwrap();
    assert_eq!(
        app_id_at(process.path()),
        None,
        "traversal app id in .flatpak-info must be rejected"
    );

    std::fs::write(
        process.path().join("root/.flatpak-info"),
        "[Application]\nname=org.example.Fake\n",
    )
    .unwrap();
    std::fs::write(
        process.path().join("cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/\
             app-flatpak-org.example.Real-42.scope\n",
    )
    .unwrap();
    assert_eq!(
        app_id_at(process.path()),
        None,
        "mismatched cgroup and .flatpak-info must fail closed"
    );

    std::fs::write(
        process.path().join("cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/session.slice/app.service\n",
    )
    .unwrap();
    let target = process.path().join("real-info");
    std::fs::write(&target, "[Application]\nname=org.example.Linked\n").unwrap();
    std::fs::remove_file(process.path().join("root/.flatpak-info")).unwrap();
    std::os::unix::fs::symlink(&target, process.path().join("root/.flatpak-info")).unwrap();
    assert_eq!(
        app_id_at(process.path()),
        None,
        "symlinked .flatpak-info must be rejected"
    );
}

fn write_proc_entry(
    proc_root: &std::path::Path,
    pid: u32,
    parent_pid: u32,
    mountinfo: &str,
    cgroup: &str,
) -> std::path::PathBuf {
    let dir = proc_root.join(pid.to_string());
    std::fs::create_dir_all(dir.join("root")).unwrap();
    std::fs::write(
        dir.join("status"),
        format!("Name:\tapp\nPPid:\t{parent_pid}\nNSpid:\t{pid}\t1\n"),
    )
    .unwrap();
    std::fs::write(dir.join("mountinfo"), mountinfo).unwrap();
    std::fs::write(dir.join("cgroup"), cgroup).unwrap();
    dir
}

#[test]
fn verified_host_flatpak_instance_resolves_app_id_and_rejects_forgeries() {
    let root = tempfile::tempdir().unwrap();
    let proc_root = root.path().join("proc");
    let runtime_dir = tempfile::tempdir().unwrap();
    let uid = rustix::process::geteuid().as_raw();
    let ro_mount = "38 35 98:0 / /.flatpak-info ro,nosuid,nodev - tmpfs tmpfs rw\n";
    let plain_cgroup = "0::/user.slice/user-1000.slice/session.slice/app.service\n";

    let instance_dir = runtime_dir.path().join(".flatpak/1234567890");
    std::fs::create_dir_all(&instance_dir).unwrap();
    let host_info = instance_dir.join("info");
    let info_text =
        "[Application]\nname=org.example.Verified\n\n[Instance]\ninstance-id=1234567890\n";
    std::fs::write(&host_info, info_text).unwrap();
    std::fs::write(
        instance_dir.join("bwrapinfo.json"),
        r#"{ "child-pid": 200, "mnt-namespace": 4026532200 }"#,
    )
    .unwrap();

    // Exact child-pid and descendant PIDs referencing the same host inode succeed.
    let child_proc = write_proc_entry(&proc_root, 200, 1, ro_mount, plain_cgroup);
    std::fs::hard_link(&host_info, child_proc.join("root/.flatpak-info")).unwrap();
    assert_eq!(
        app_id_in(&proc_root, 200, Some(runtime_dir.path()), uid).as_deref(),
        Some("org.example.Verified")
    );

    let grandchild_proc = write_proc_entry(&proc_root, 250, 200, ro_mount, plain_cgroup);
    std::fs::hard_link(&host_info, grandchild_proc.join("root/.flatpak-info")).unwrap();
    assert_eq!(
        app_id_in(&proc_root, 250, Some(runtime_dir.path()), uid).as_deref(),
        Some("org.example.Verified")
    );

    // Same contents in a separate inode (attacker self-mounted copy) is rejected.
    let forged_copy = write_proc_entry(&proc_root, 260, 200, ro_mount, plain_cgroup);
    std::fs::write(forged_copy.join("root/.flatpak-info"), info_text).unwrap();
    assert_eq!(
        app_id_in(&proc_root, 260, Some(runtime_dir.path()), uid),
        None,
        "self-mounted copy with distinct inode must fail closed"
    );

    // Unrelated PID pointing to the real host inode is rejected by bwrapinfo.json ancestor check.
    let unrelated = write_proc_entry(&proc_root, 300, 1, ro_mount, plain_cgroup);
    std::fs::hard_link(&host_info, unrelated.join("root/.flatpak-info")).unwrap();
    assert_eq!(
        app_id_in(&proc_root, 300, Some(runtime_dir.path()), uid),
        None,
        "unrelated process must fail bwrapinfo.json ancestor check"
    );

    // Path traversal instance-id is rejected.
    let bad_instance = write_proc_entry(&proc_root, 310, 200, ro_mount, plain_cgroup);
    std::fs::write(
        bad_instance.join("root/.flatpak-info"),
        "[Application]\nname=org.example.Verified\n\n[Instance]\ninstance-id=../escape\n",
    )
    .unwrap();
    assert_eq!(
        app_id_in(&proc_root, 310, Some(runtime_dir.path()), uid),
        None
    );

    // Symlinked instance directory is rejected by O_NOFOLLOW.
    let sym_dir = runtime_dir.path().join(".flatpak/sym-instance");
    std::os::unix::fs::symlink(&instance_dir, &sym_dir).unwrap();
    let sym_proc = write_proc_entry(&proc_root, 320, 200, ro_mount, plain_cgroup);
    std::fs::hard_link(&host_info, sym_proc.join("root/.flatpak-info")).unwrap();
    assert_eq!(
        app_id_in(&proc_root, 320, Some(runtime_dir.path()), uid + 1),
        None,
        "host directory owned by a different uid must fail closed"
    );
}

#[test]
fn bwrap_child_pid_parser_extracts_top_level_positive_integer() {
    assert_eq!(
        parse_bwrap_child_pid(r#"{"mnt-namespace": 4026532200, "child-pid": 4242}"#),
        Some(4242)
    );
    assert_eq!(
        parse_bwrap_child_pid(
            r#"{"note": "\"child-pid\": 1", "nested": {"child-pid": 2}, "child-pid": 99}"#
        ),
        Some(99)
    );
    assert_eq!(parse_bwrap_child_pid(r#"{"child-pid": 0}"#), None);
    assert_eq!(parse_bwrap_child_pid(r#"{"child-pid": -5}"#), None);
    assert_eq!(parse_bwrap_child_pid(r#"{"child-pid": "42"}"#), None);
    assert_eq!(parse_bwrap_child_pid(r#"{"other": 1}"#), None);
}
