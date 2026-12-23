use super::*;

#[test]
fn an_address_opens_by_its_scheme_and_a_file_by_its_type() {
    let types = Database::load_from(&[]);
    let kind = |target| kind_of(&target, &types);
    assert_eq!(
        kind(Target::Uri("HTTPS://example.org/a:b".to_owned())),
        "x-scheme-handler/https"
    );
    assert_eq!(
        kind(Target::Uri("mailto:a@example.org".to_owned())),
        "x-scheme-handler/mailto"
    );
    assert_eq!(kind(Target::Uri("file:///".to_owned())), "inode/directory");
    assert_eq!(object_path("org.example.Bus-App"), "/org/example/Bus_App");
}

#[test]
fn env_overrides_systemd_blocks_runtime_dir_and_bus_changes() {
    assert!(env_overrides_systemd(&[(
        "XDG_RUNTIME_DIR".to_owned(),
        Some("/tmp/isolated".to_owned()),
    )]));
    assert!(env_overrides_systemd(&[(
        "XDG_RUNTIME_DIR".to_owned(),
        None,
    )]));
    assert!(env_overrides_systemd(&[(
        "DBUS_SESSION_BUS_ADDRESS".to_owned(),
        Some("unix:path=/tmp/bus".to_owned()),
    )]));
    assert!(!env_overrides_systemd(&[
        ("WAYLAND_DISPLAY".to_owned(), Some("wayland-1".to_owned())),
        ("WATCHDOG_USEC".to_owned(), None),
    ]));
}

#[test]
fn shared_reaper_reaps_children_without_thread_per_child() {
    let key_file = crate::KeyFile::parse(
        "[Desktop Entry]\nType=Application\nName=Reaper\nExec=/bin/sh -c true\n",
    );
    let app = DesktopEntry::of(
        "org.example.Reaper",
        std::path::Path::new("/tmp/org.example.Reaper.desktop"),
        key_file,
    )
    .expect("desktop entry");
    let launch = Launch::default();

    // Warm the single shared reaper thread once.
    let warmup = run(
        &app,
        vec!["/bin/sh".into(), "-c".into(), "true".into()],
        &launch,
    )
    .expect("warmup launch");
    if let Some(fd) = warmup.pidfd.as_ref() {
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 5,
            tv_nsec: 0,
        };
        poll(&mut fds, Some(&timeout)).expect("warmup pidfd poll");
    }

    let count_reaper_threads = || -> usize {
        std::fs::read_dir("/proc/self/task")
            .expect("read /proc/self/task")
            .filter_map(Result::ok)
            .filter(|entry| {
                std::fs::read_to_string(entry.path().join("comm"))
                    .is_ok_and(|comm| comm.trim() == "launched-reaper")
            })
            .count()
    };
    let ready_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while count_reaper_threads() == 0 && std::time::Instant::now() < ready_deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(count_reaper_threads(), 1);

    let launched: Vec<Launched> = (0..4)
        .map(|_| {
            run(
                &app,
                vec!["/bin/sh".into(), "-c".into(), "sleep 0.05".into()],
                &launch,
            )
            .expect("child launch")
        })
        .collect();
    assert_eq!(
        count_reaper_threads(),
        1,
        "launching multiple children must share one reaper thread"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    for child in &launched {
        let pid = Pid::from_raw(child.pid.cast_signed()).expect("valid pid");
        while rustix::process::test_kill_process(pid).is_ok() {
            assert!(
                std::time::Instant::now() < deadline,
                "child {} was not reaped in time",
                child.pid
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[test]
fn extra_args_append_to_exec_and_bypass_dbus_activation() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("record.sh");
    let output = dir.path().join("args.txt");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            output.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let app = DesktopEntry::of(
            "org.example.BusApp.desktop",
            &dir.path().join("org.example.BusApp.desktop"),
            crate::KeyFile::parse(&format!(
                "[Desktop Entry]\nType=Application\nName=BusApp\nDBusActivatable=true\nExec={} --base %U\n",
                script.display()
            )),
        )
        .unwrap();
    let launching = Launch {
        extra_args: vec!["--tray".to_owned(), "with space".to_owned()],
        ..Launch::default()
    };
    let started = zbus::block_on(launch(&app, &[], &launching)).unwrap();
    assert_eq!(started.len(), 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !output.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let recorded = std::fs::read_to_string(&output).unwrap();
    assert_eq!(recorded, "--base\n--tray\nwith space\n");
}
