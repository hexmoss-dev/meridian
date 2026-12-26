use super::{Lookups, app_id_at, sandboxed, sandboxed_at, scope_unit_in, uid_owns_active_seat};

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
    assert_eq!(
        app_id_at(process.path()).as_deref(),
        Some("org.example.App")
    );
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
