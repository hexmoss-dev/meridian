use std::fmt::Write as _;

use super::*;

fn tree() -> (tempfile::TempDir, Places) {
    let directory = tempfile::tempdir().unwrap();
    let places = Places {
        cgroups: directory.path().join("cgroup"),
        processes: directory.path().join("proc"),
    };
    fs::create_dir_all(&places.cgroups).unwrap();
    (directory, places)
}

#[test]
fn only_regions_of_a_device_with_memory_count() {
    let (_directory, places) = tree();
    fs::write(
        places.cgroups.join("dmem.capacity"),
        "drm/0000:03:00.0/vram0 8589934592\ndrm/0000:03:00.0/stolen 0\nttm/system 100\n\
         drm/0000:03:00.0 100\nsystem 100\nnvidia/00000000:01:00.0/vidmem 12884901888\n",
    )
    .unwrap();
    assert_eq!(
        places.regions(),
        [
            Region {
                name: "drm/0000:03:00.0/vram0".to_owned(),
                bytes: 8_589_934_592
            },
            Region {
                name: "nvidia/00000000:01:00.0/vidmem".to_owned(),
                bytes: 12_884_901_888
            }
        ]
    );
}

#[test]
fn apps_have_memory_kept_only_once_root_turned_the_controller_on_for_them() {
    let (_directory, places) = tree();
    fs::write(
        places.cgroups.join("dmem.capacity"),
        "drm/card/vram0 1024\n",
    )
    .unwrap();
    let manager = places.user_manager(1000);
    fs::create_dir_all(&manager).unwrap();
    assert!(!places.available(1000));
    fs::write(manager.join("dmem.low"), "").unwrap();
    assert!(places.available(1000));
    assert!(!places.available(1001));
}

#[test]
fn a_share_of_each_region_is_kept() {
    let (_directory, places) = tree();
    fs::write(places.cgroups.join("dmem.low"), "").unwrap();
    let regions = [Region {
        name: "drm/card/vram0".to_owned(),
        bytes: 1000,
    }];
    keep(&places.cgroups, &regions, 0.9).unwrap();
    assert_eq!(
        fs::read_to_string(places.cgroups.join("dmem.low")).unwrap(),
        "drm/card/vram0 900"
    );
}

#[test]
fn root_turns_the_controller_on_down_to_each_users_slice_and_not_inside_it() {
    let (_directory, places) = tree();
    let manager = places.user_manager(1000);
    let session = manager.with_file_name("session-3.scope");
    let files = ["cgroup.subtree_control", "dmem.low", "dmem.min"];
    for cgroup in [
        places.cgroups.clone(),
        places.cgroups.join("user.slice"),
        manager.parent().unwrap().to_owned(),
        manager.clone(),
        session.clone(),
    ] {
        fs::create_dir_all(&cgroup).unwrap();
        for file in files {
            fs::write(cgroup.join(file), "").unwrap();
        }
    }
    fs::write(session.join("cgroup.procs"), "500\n").unwrap();
    fs::create_dir_all(places.processes.join("500")).unwrap();
    std::os::unix::fs::symlink(
        "/usr/libexec/meridian-compositor",
        places.processes.join("500/exe"),
    )
    .unwrap();
    let regions = [Region {
        name: "drm/card/vram0".to_owned(),
        bytes: 1000,
    }];
    let slices = set_up_users(&places, &regions, None).unwrap();
    assert_eq!(slices, [manager.parent().unwrap()]);
    let read = |cgroup: &Path, file: &str| fs::read_to_string(cgroup.join(file)).unwrap();
    for cgroup in [
        &places.cgroups,
        &places.cgroups.join("user.slice"),
        manager.parent().unwrap(),
    ] {
        assert_eq!(
            read(cgroup, "cgroup.subtree_control"),
            "+dmem",
            "{cgroup:?}"
        );
    }
    // The user's systemd is put in its cgroup after the cgroup is made,
    // which the kernel refuses once the controller is on below it.
    assert_eq!(read(&manager, "cgroup.subtree_control"), "");
    for cgroup in [&places.cgroups.join("user.slice"), &manager, &session] {
        assert_eq!(
            read(cgroup, "dmem.low"),
            "drm/card/vram0 1000",
            "{cgroup:?}"
        );
    }
    assert_eq!(read(&session, "cgroup.subtree_control"), "");
    // Held outright: the session and the user's systemd, and their
    // parents for both.
    for cgroup in [&session, &manager] {
        assert_eq!(read(cgroup, "dmem.min"), "drm/card/vram0 100", "{cgroup:?}");
    }
    for cgroup in [
        manager.parent().unwrap(),
        &places.cgroups.join("user.slice"),
    ] {
        assert_eq!(read(cgroup, "dmem.min"), "drm/card/vram0 200", "{cgroup:?}");
    }
}

#[test]
fn users_clamps_are_lifted_where_their_children_have_the_cpu_controller() {
    let (_directory, places) = tree();
    let users = places.cgroups.join("user.slice");
    assert!(!lift_users_clamps(&places), "lifted without clamps");
    let lifted = places.user_manager(1000);
    let slice = lifted.parent().unwrap().to_owned();
    let higher = places.user_manager(1001);
    let higher_slice = higher.parent().unwrap().to_owned();
    let other = places.user_manager(1002);
    let other_slice = other.parent().unwrap().to_owned();
    for (cgroup, below, clamp) in [
        (&users, "cpu memory", "0.00"),
        (&slice, "cpu memory", "25.00"),
        (&lifted, "cpu memory pids", "0.00"),
        (&higher_slice, "cpu", "max"),
        (&higher, "cpu", "85.00"),
        (&other_slice, "cpu", "0.00"),
        // Its units would all run at its clamp.
        (&other, "memory pids", "0.00"),
    ] {
        fs::create_dir_all(cgroup).unwrap();
        fs::write(cgroup.join("cgroup.subtree_control"), below).unwrap();
        fs::write(cgroup.join("cpu.uclamp.min"), clamp).unwrap();
    }
    assert!(lift_users_clamps(&places));
    let clamp = |cgroup: &Path| fs::read_to_string(cgroup.join("cpu.uclamp.min")).unwrap();
    for cgroup in [&users, &slice, &lifted, &other_slice] {
        assert_eq!(clamp(cgroup), "50", "{cgroup:?}");
    }
    assert_eq!(clamp(&higher_slice), "max");
    assert_eq!(clamp(&higher), "85.00");
    assert_eq!(clamp(&other), "0.00");
    let mark = |cgroup: &Path| {
        let mut before = [0; 16];
        let length = rustix::fs::getxattr(cgroup, CLAMP_BEFORE, &mut before[..]).ok()?;
        Some(String::from_utf8_lossy(&before[..length]).into_owned())
    };
    assert_eq!(mark(&slice).as_deref(), Some("25.00"));
    assert_eq!(mark(&higher).as_deref(), Some("85.00"));
    assert_eq!(mark(&other), None);
}

#[test]
fn a_session_holds_a_tenth_of_a_region_up_to_512_mib() {
    let region = |bytes| Region {
        name: "drm/card/vram0".to_owned(),
        bytes,
    };
    assert_eq!(held_for_session(&region(4 << 30)), 429_496_729);
    assert_eq!(held_for_session(&region(16 << 30)), 512 << 20);
}

#[test]
fn a_process_is_found_in_its_cgroup() {
    let (_directory, places) = tree();
    fs::create_dir_all(places.processes.join("42")).unwrap();
    fs::write(
        places.processes.join("42/cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-x.scope\n",
    )
    .unwrap();
    assert_eq!(
        places.cgroup_of(42).as_deref(),
        Some("/user.slice/user-1000.slice/user@1000.service/app.slice/app-x.scope")
    );
    assert_eq!(places.cgroup_of(43), None);
    assert_eq!(places.app_unit(1000, 42).as_deref(), Some("app-x.scope"));
    assert_eq!(
        places.app_cgroup(1000, 42),
        Some(PathBuf::from("app-x.scope"))
    );
    assert_eq!(places.app_unit(1001, 42), None);
}

#[test]
fn nested_flatpak_and_dbus_cgroups_preserve_leaf_path() {
    let (_directory, places) = tree();
    fs::create_dir_all(places.processes.join("77")).unwrap();
    fs::write(
        places.processes.join("77/cgroup"),
        "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.foo-77.scope/app\n",
    )
    .unwrap();
    assert_eq!(
        places.app_unit(1000, 77).as_deref(),
        Some("app-flatpak-org.foo-77.scope")
    );
    assert_eq!(
        places.app_cgroup(1000, 77),
        Some(PathBuf::from("app-flatpak-org.foo-77.scope/app"))
    );
}

#[test]
fn memory_low_scales_with_ram_and_caps_at_256_mib() {
    assert_eq!(memory_low_for_holder(2 << 30), 128 << 20);
    assert_eq!(memory_low_for_holder(8 << 30), 256 << 20);
    assert_eq!(memory_low_for_holder(32 << 30), 256 << 20);
    assert_eq!(
        parse_memtotal_bytes("MemTotal:       16384000 kB\n"),
        16_384_000 * 1024
    );
}

#[test]
fn meridian_session_detection_excludes_ssh_and_plain_tty() {
    let (_directory, places) = tree();
    assert!(is_meridian_session(
        &places,
        1000,
        "session-2.scope",
        "wayland",
        "meridian",
        "seat0",
    ));
    assert!(!is_meridian_session(
        &places,
        1000,
        "session-3.scope",
        "wayland",
        "other",
        "seat0",
    ));
    assert!(!is_meridian_session(
        &places,
        1000,
        "session-4.scope",
        "unspecified",
        "",
        "seat0",
    ));

    let tty_scope = places
        .cgroups
        .join("user.slice/user-1000.slice/session-5.scope");
    fs::create_dir_all(&tty_scope).unwrap();
    fs::write(tty_scope.join("cgroup.procs"), "500\n").unwrap();
    let proc_dir = places.processes.join("500");
    fs::create_dir_all(&proc_dir).unwrap();
    std::os::unix::fs::symlink("/usr/bin/bash", proc_dir.join("exe")).unwrap();
    assert!(!is_meridian_session(
        &places,
        1000,
        "session-5.scope",
        "tty",
        "",
        "seat0",
    ));

    fs::remove_file(proc_dir.join("exe")).unwrap();
    std::os::unix::fs::symlink("/usr/libexec/meridian-compositor", proc_dir.join("exe")).unwrap();
    assert!(is_meridian_session(
        &places,
        1000,
        "session-5.scope",
        "tty",
        "",
        "seat0",
    ));
    assert!(
        !is_meridian_session(&places, 1000, "session-5.scope", "tty", "", ""),
        "Type=tty session with empty seat (SSH) must be excluded"
    );

    fs::remove_file(proc_dir.join("exe")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/meridian", proc_dir.join("exe")).unwrap();
    fs::write(proc_dir.join("cmdline"), b"meridian\0window\0").unwrap();
    assert!(!is_meridian_session(
        &places,
        1000,
        "session-5.scope",
        "tty",
        "",
        "seat0",
    ));
    fs::write(proc_dir.join("cmdline"), b"meridian\0--session\0").unwrap();
    assert!(is_meridian_session(
        &places,
        1000,
        "session-5.scope",
        "tty",
        "",
        "seat0",
    ));
}

#[test]
fn cpu_is_weighed_where_the_users_systemd_has_the_controller() {
    let (_directory, places) = tree();
    let manager = places.user_manager(1000);
    fs::create_dir_all(&manager).unwrap();
    assert!(!places.weighs_cpu(1000));
    fs::write(
        manager.join("cgroup.controllers"),
        "cpuset io memory pids\n",
    )
    .unwrap();
    assert!(!places.weighs_cpu(1000));
    fs::write(manager.join("cgroup.controllers"), "cpu io memory pids\n").unwrap();
    assert!(places.weighs_cpu(1000));
}

#[test]
fn turn_on_below_skips_write_when_dmem_is_already_enabled() {
    let (_directory, places) = tree();
    let control = places.cgroups.join("cgroup.subtree_control");
    fs::write(&control, "cpu memory dmem\n").unwrap();
    turn_on_below(&places.cgroups).unwrap();
    assert_eq!(fs::read_to_string(&control).unwrap(), "cpu memory dmem\n");

    fs::write(&control, "cpu memory\n").unwrap();
    turn_on_below(&places.cgroups).unwrap();
    assert_eq!(fs::read_to_string(&control).unwrap(), "+dmem");
}

#[test]
fn tty_session_rejects_spoofed_comm_without_trusted_exe() {
    let (_directory, places) = tree();
    let tty_scope = places
        .cgroups
        .join("user.slice/user-1000.slice/session-9.scope");
    fs::create_dir_all(&tty_scope).unwrap();
    fs::write(tty_scope.join("cgroup.procs"), "501\n").unwrap();
    let proc_dir = places.processes.join("501");
    fs::create_dir_all(&proc_dir).unwrap();
    fs::write(proc_dir.join("comm"), "meridian-compos\n").unwrap();
    std::os::unix::fs::symlink("/tmp/spoofed-compositor", proc_dir.join("exe")).unwrap();
    assert!(
        !is_meridian_session(&places, 1000, "session-9.scope", "tty", "", "seat0"),
        "spoofed comm with untrusted exe must not be treated as a Meridian session"
    );
}

#[test]
fn tty_session_caps_scanned_pids_and_cmdline_bytes() {
    let (_directory, places) = tree();
    let tty_scope = places
        .cgroups
        .join("user.slice/user-1000.slice/session-10.scope");
    fs::create_dir_all(&tty_scope).unwrap();
    let mut procs = String::new();
    for pid in 1000..(1000 + MAX_PIDS_PER_SCOPE) {
        let _ = writeln!(procs, "{pid}");
    }
    procs.push_str("9999\n");
    fs::write(tty_scope.join("cgroup.procs"), &procs).unwrap();
    let tail_proc = places.processes.join("9999");
    fs::create_dir_all(&tail_proc).unwrap();
    std::os::unix::fs::symlink("/usr/libexec/meridian-compositor", tail_proc.join("exe")).unwrap();
    assert!(
        !is_meridian_session(&places, 1000, "session-10.scope", "tty", "", "seat0"),
        "PID past MAX_PIDS_PER_SCOPE must not be scanned"
    );

    fs::write(tty_scope.join("cgroup.procs"), "9998\n").unwrap();
    let huge_proc = places.processes.join("9998");
    fs::create_dir_all(&huge_proc).unwrap();
    std::os::unix::fs::symlink("/usr/bin/meridian", huge_proc.join("exe")).unwrap();
    let mut cmdline = vec![b'a'; MAX_PROC_READ_BYTES + 32];
    cmdline.extend_from_slice(b"\0--session\0");
    fs::write(huge_proc.join("cmdline"), &cmdline).unwrap();
    assert!(
        !is_meridian_session(&places, 1000, "session-10.scope", "tty", "", "seat0"),
        "cmdline beyond MAX_PROC_READ_BYTES must not be read"
    );
}

#[test]
fn non_graphical_sessions_receive_zero_dmem_min_and_aggregate_is_capped() {
    let (_directory, places) = tree();
    let files = ["cgroup.subtree_control", "dmem.low", "dmem.min"];
    let user_slice = places.cgroups.join("user.slice");
    let slice = user_slice.join("user-1000.slice");
    let manager = places.user_manager(1000);
    for cgroup in [&places.cgroups, &user_slice, &slice, &manager] {
        fs::create_dir_all(cgroup).unwrap();
        for file in files {
            fs::write(cgroup.join(file), "").unwrap();
        }
    }
    let mut scopes = Vec::new();
    for index in 1..=20 {
        let scope = slice.join(format!("session-{index}.scope"));
        fs::create_dir_all(&scope).unwrap();
        for file in files {
            fs::write(scope.join(file), "").unwrap();
        }
        scopes.push(scope);
    }
    let region = Region {
        name: "drm/card/vram0".to_owned(),
        bytes: 4 << 30,
    };
    set_up_users(&places, std::slice::from_ref(&region), None).unwrap();
    let read_min = |cgroup: &Path| {
        let text = fs::read_to_string(cgroup.join("dmem.min")).unwrap();
        text.split_once(' ')
            .and_then(|(_, bytes)| bytes.trim().parse::<u64>().ok())
            .unwrap()
    };
    for scope in &scopes {
        assert_eq!(
            read_min(scope),
            0,
            "non-graphical scope {scope:?} must hold 0 dmem.min"
        );
    }
    assert!(
        read_min(&user_slice) <= region.bytes / 2,
        "user.slice dmem.min exceeded half of VRAM"
    );

    let active = BTreeSet::from([(1000, "session-1.scope".to_owned())]);
    set_up_users(&places, std::slice::from_ref(&region), Some(&active)).unwrap();
    assert_eq!(read_min(&scopes[0]), held_for_session(&region));
    for scope in &scopes[1..] {
        assert_eq!(read_min(scope), 0);
    }
    assert_eq!(read_min(&manager), held_for_session(&region));
    assert_eq!(read_min(&user_slice), held_for_session(&region) * 2);
}

#[test]
fn per_user_and_aggregate_dmem_min_holders_are_capped() {
    let (_directory, places) = tree();
    let files = ["cgroup.subtree_control", "dmem.low", "dmem.min"];
    let user_slice = places.cgroups.join("user.slice");
    for cgroup in [&places.cgroups, &user_slice] {
        fs::create_dir_all(cgroup).unwrap();
        for file in files {
            fs::write(cgroup.join(file), "").unwrap();
        }
    }
    let mut next_pid = 1000u32;
    for uid in [1000u32, 1001u32] {
        let slice = user_slice.join(format!("user-{uid}.slice"));
        let manager = places.user_manager(uid);
        for cgroup in [&slice, &manager] {
            fs::create_dir_all(cgroup).unwrap();
            for file in files {
                fs::write(cgroup.join(file), "").unwrap();
            }
        }
        for index in 1..=6 {
            let scope = slice.join(format!("session-{index}.scope"));
            fs::create_dir_all(&scope).unwrap();
            for file in files {
                fs::write(scope.join(file), "").unwrap();
            }
            let pid = next_pid;
            next_pid += 1;
            fs::write(scope.join("cgroup.procs"), format!("{pid}\n")).unwrap();
            let proc_dir = places.processes.join(pid.to_string());
            fs::create_dir_all(&proc_dir).unwrap();
            std::os::unix::fs::symlink("/usr/libexec/meridian-compositor", proc_dir.join("exe"))
                .unwrap();
        }
    }
    let region = Region {
        name: "drm/card/vram0".to_owned(),
        bytes: 4 << 30,
    };
    set_up_users(&places, std::slice::from_ref(&region), None).unwrap();
    let read_min = |cgroup: &Path| {
        let text = fs::read_to_string(cgroup.join("dmem.min")).unwrap();
        text.split_once(' ')
            .and_then(|(_, bytes)| bytes.trim().parse::<u64>().ok())
            .unwrap()
    };
    let expected_user_cap = held_for_session(&region) * 4;
    for uid in [1000u32, 1001u32] {
        let slice = user_slice.join(format!("user-{uid}.slice"));
        assert_eq!(read_min(&slice), expected_user_cap);
        let held_scopes = (1..=6)
            .filter(|index| read_min(&slice.join(format!("session-{index}.scope"))) > 0)
            .count();
        assert_eq!(held_scopes, 3);
    }
    assert_eq!(read_min(&user_slice), region.bytes / 2);
}
