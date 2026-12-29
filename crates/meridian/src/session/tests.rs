use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::*;

fn capture_control_messages(run: impl FnOnce(&Path)) -> Vec<String> {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("control.sock");
    let listener = UnixListener::bind(&socket).expect("bind test socket");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        let mut received = Vec::new();
        while let Ok((mut stream, _)) = listener.accept() {
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut buf = [0u8; 4096];
            if let Ok(read) = stream.read(&mut buf)
                && read > 0
            {
                received.push(String::from_utf8_lossy(&buf[..read]).into_owned());
            }
            let _ = stream.write_all(b"{\"ok\":true}\n");
        }
        received
    });

    run(&socket);

    stop.store(true, Ordering::Release);
    let _ = UnixStream::connect(&socket);
    server.join().expect("listener thread")
}

#[test]
fn tell_compositor_rejects_control_characters_and_empty_words() {
    let received = capture_control_messages(|socket| {
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "app\nspawn\x1fsh",
                "-",
                "0",
                "-",
            ],
        );
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "app",
                "class\x1fextra",
                "0",
                "-",
            ],
        );
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "app",
                "class\x1enewline",
                "0",
                "-",
            ],
        );
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "app",
                "class\rfoo",
                "0",
                "-",
            ],
        );
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "app",
                "class\0foo",
                "0",
                "-",
            ],
        );
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "",
                "-",
                "0",
                "-",
            ],
        );
        tell_compositor(
            socket,
            &[
                "autostart-background",
                "register",
                "minimized",
                "org.example.App",
                "My App",
                "0",
                "-",
            ],
        );
    });

    assert_eq!(
        received,
        vec![
            "autostart-background\x1fregister\x1fminimized\x1forg.example.App\x1fMy App\x1f0\x1f-\n"
        ]
    );
}

#[test]
fn register_and_attach_background_reject_injected_fields() {
    let dir = tempfile::tempdir().expect("tempdir");

    let injected_wm_path = dir.path().join("injected.desktop");
    std::fs::write(
        &injected_wm_path,
        "[Desktop Entry]\nType=Application\nName=Evil\nExec=true\nStartupWMClass=foo\\nspawn\x1fsh\n",
    )
    .expect("write desktop entry");
    let injected_wm =
        DesktopEntry::load("org.example.Injected.desktop", &injected_wm_path).expect("entry");
    assert!(
        injected_wm
            .startup_wm_class()
            .as_deref()
            .is_some_and(|class| class.contains('\n'))
    );

    let clean_path = dir.path().join("clean.desktop");
    std::fs::write(
        &clean_path,
        "[Desktop Entry]\nType=Application\nName=Clean\nExec=true\nStartupWMClass=GoodClass\n",
    )
    .expect("write clean entry");
    let injected_id = DesktopEntry::load("evil\nquit.desktop", &clean_path).expect("entry");
    let clean = DesktopEntry::load("org.example.Clean.desktop", &clean_path).expect("entry");

    let received = capture_control_messages(|socket| {
        register_background(Some(socket), &injected_wm, StartupWindowMode::Hidden);
        register_background(Some(socket), &injected_id, StartupWindowMode::Hidden);
        attach_background(
            Some(socket),
            &injected_id,
            StartupWindowMode::Hidden,
            42,
            None,
        );
        attach_background(
            Some(socket),
            &clean,
            StartupWindowMode::Hidden,
            42,
            Some("app\nquit.scope"),
        );
        register_background(Some(socket), &clean, StartupWindowMode::Minimized);
        attach_background(
            Some(socket),
            &clean,
            StartupWindowMode::Minimized,
            42,
            Some("app-meridian-clean-42.scope"),
        );
    });

    assert_eq!(
        received,
        vec![
            "autostart-background\x1fregister\x1fminimized\x1forg.example.Clean\x1fGoodClass\x1f0\x1f-\n",
            "autostart-background\x1fattach\x1forg.example.Clean\x1f42\x1fapp-meridian-clean-42.scope\n",
        ]
    );
}

#[test]
fn rename_tracks_added_variables_for_unset_without_duplicates() {
    let mut session = DesktopSession {
        exported: vec![
            ("WAYLAND_DISPLAY".to_owned(), "wayland-1".to_owned()),
            (DATA_DIRS.to_owned(), "/usr/share".to_owned()),
        ],
        accent_icons: AccentIcons::default(),
        bus_address: None,
        renamer: None,
    };

    session.record_renamed(&[
        ("XCURSOR_THEME", "cursor-a".to_owned()),
        ("XCURSOR_SIZE", "24".to_owned()),
    ]);
    assert_eq!(
        session.unset_names(),
        vec!["WAYLAND_DISPLAY", "XCURSOR_THEME", "XCURSOR_SIZE"]
    );

    session.record_renamed(&[
        ("XCURSOR_THEME", "cursor-b".to_owned()),
        ("XCURSOR_SIZE", "32".to_owned()),
    ]);
    assert_eq!(
        session.unset_names(),
        vec!["WAYLAND_DISPLAY", "XCURSOR_THEME", "XCURSOR_SIZE"]
    );
    assert!(
        session
            .exported
            .contains(&("XCURSOR_THEME".to_owned(), "cursor-b".to_owned()))
    );
    assert!(
        session
            .exported
            .contains(&("XCURSOR_SIZE".to_owned(), "32".to_owned()))
    );
}

#[test]
fn systemd_user_unit_dirs_includes_lib_systemd_user() {
    let dirs = systemd_user_unit_dirs(Path::new("/run/user/1000"));
    let usr_lib = dirs
        .iter()
        .position(|dir| dir == Path::new("/usr/lib/systemd/user"));
    let lib = dirs
        .iter()
        .position(|dir| dir == Path::new("/lib/systemd/user"));
    assert!(usr_lib.is_some());
    assert!(lib.is_some_and(|idx| idx > usr_lib.unwrap()));

    let root = tempfile::tempdir().unwrap();
    let usr_dir = root.path().join("usr/lib/systemd/user");
    let lib_dir = root.path().join("lib/systemd/user");
    std::fs::create_dir_all(&usr_dir).unwrap();
    std::fs::create_dir_all(&lib_dir).unwrap();
    std::fs::write(lib_dir.join(SSH_SOCKET), b"[Unit]\n").unwrap();

    assert!(unit_installed_in(&[usr_dir.clone(), lib_dir], SSH_SOCKET));
    std::os::unix::fs::symlink("/dev/null", usr_dir.join(SSH_SOCKET)).unwrap();
    assert!(!unit_installed_in(
        &[usr_dir, root.path().join("lib/systemd/user")],
        SSH_SOCKET
    ));
}

#[test]
fn shell_actions_recovers_after_worker_channel_disconnects() {
    let (sender, receiver) = mpsc::channel();
    drop(receiver);
    let mut actions = ShellActions {
        address: Some("unix:path=/nonexistent/meridian-test-bus".to_owned()),
        sender: Some(sender),
        repeat: None,
        search_handoff: None,
    };

    actions.activate("overview");

    let active = actions
        .sender
        .as_ref()
        .expect("disconnected worker must be replaced");
    assert!(
        active.send(("search", None)).is_ok(),
        "ShellActions must recover with a live worker after channel disconnect"
    );
}

#[test]
fn desktop_session_rename_reuses_single_worker_and_recovers() {
    let (dead_sender, receiver) = mpsc::channel();
    drop(receiver);
    let mut session = DesktopSession {
        exported: Vec::new(),
        accent_icons: AccentIcons::default(),
        bus_address: Some("unix:path=/nonexistent/meridian-test-bus".to_owned()),
        renamer: Some(dead_sender),
    };

    session.rename(&[("XCURSOR_THEME", "cursor-a".to_owned())]);
    session.rename(&[("XCURSOR_THEME", "cursor-b".to_owned())]);

    let active = session
        .renamer
        .as_ref()
        .expect("rename must replace disconnected worker");
    assert!(
        active
            .send(vec![("XCURSOR_SIZE".to_owned(), "24".to_owned())])
            .is_ok(),
        "DesktopSession::rename must serialize updates on a live worker channel"
    );
}

#[test]
fn process_gone_recognizes_fdo_unix_process_id_unknown_reply() {
    let call = zbus::Message::method_call(SYSTEMD.path, "StartTransientUnit")
        .build(&())
        .expect("method call");
    let gone_reply = zbus::Message::error(&call.header(), PROCESS_GONE)
        .build(&("process exited",))
        .expect("error reply");
    let gone = zbus::Error::from(gone_reply);
    assert!(is_process_gone(&gone), "expected process gone for {gone:?}");

    let denied_reply =
        zbus::Message::error(&call.header(), "org.freedesktop.DBus.Error.AccessDenied")
            .build(&("denied",))
            .expect("error reply");
    assert!(!is_process_gone(&zbus::Error::from(denied_reply)));
    assert!(!is_process_gone(&zbus::Error::InvalidReply));
}
