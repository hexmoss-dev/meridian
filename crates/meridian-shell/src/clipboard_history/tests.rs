use super::*;

#[test]
fn trusted_dir_rejects_world_writable_and_other_users() {
    assert!(is_trusted_dir_metadata(true, 0, 0o755, 1000));
    assert!(!is_trusted_dir_metadata(true, 0, 0o775, 1000));
    assert!(is_trusted_dir_metadata(true, 1000, 0o775, 1000));
    assert!(!is_trusted_dir_metadata(true, 1000, 0o777, 1000));
    assert!(!is_trusted_dir_metadata(true, 1001, 0o755, 1000));
    assert!(!is_trusted_dir_metadata(false, 1000, 0o755, 1000));
}

#[test]
fn expected_keyboard_exes_matches_libexec_and_trusted_sibling_only() {
    let dir = tempfile::tempdir().unwrap();
    let libexec = dir.path().join("libexec");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&libexec).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let installed = libexec.join(KEYBOARD_NAME);
    let sibling = bin.join(KEYBOARD_NAME);
    let shell = bin.join("meridian-shell");
    let imposter = bin.join("other-app");
    for file in [&installed, &sibling, &shell, &imposter] {
        std::fs::write(file, "").unwrap();
    }
    let euid = rustix::process::geteuid().as_raw();
    let expected = expected_keyboard_exes(None, &libexec, Some(&shell), euid);
    assert!(exe_matches_keyboard(
        &std::fs::canonicalize(&installed).unwrap(),
        &expected
    ));
    assert!(exe_matches_keyboard(
        &std::fs::canonicalize(&sibling).unwrap(),
        &expected
    ));
    assert!(!exe_matches_keyboard(
        &std::fs::canonicalize(&imposter).unwrap(),
        &expected
    ));
}

#[test]
fn expected_keyboard_exes_accepts_trusted_extra_libexec_dirs_and_rejects_untrusted() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let missing_libexec = dir.path().join("missing-libexec");
    let usr_lib = dir.path().join("usr-lib");
    let usr_lib_meridian = dir.path().join("usr-lib-meridian");
    let world_writable = dir.path().join("world-writable");
    for folder in [&usr_lib, &usr_lib_meridian, &world_writable] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::set_permissions(&world_writable, std::fs::Permissions::from_mode(0o777)).unwrap();
    let arch_kb = usr_lib.join(KEYBOARD_NAME);
    let debian_kb = usr_lib_meridian.join(KEYBOARD_NAME);
    let untrusted_kb = world_writable.join(KEYBOARD_NAME);
    for file in [&arch_kb, &debian_kb, &untrusted_kb] {
        std::fs::write(file, "").unwrap();
    }
    let euid = rustix::process::geteuid().as_raw();
    let expected = expected_keyboard_exes_in(
        None,
        &missing_libexec,
        &[&usr_lib_meridian, &usr_lib, &world_writable],
        None,
        euid,
    );
    assert!(exe_matches_keyboard(
        &std::fs::canonicalize(&arch_kb).unwrap(),
        &expected
    ));
    assert!(exe_matches_keyboard(
        &std::fs::canonicalize(&debian_kb).unwrap(),
        &expected
    ));
    assert!(!exe_matches_keyboard(
        &std::fs::canonicalize(&untrusted_kb).unwrap(),
        &expected
    ));
}

#[test]
fn focus_changes_only_report_dirty_when_selection_moves() {
    let mut open = Open {
        at: At::default(),
        chosen: 0,
    };
    assert!(!open.set_focused(0, false));
    assert!(!open.set_focused(2, false));
    assert!(!open.set_focused(0, true));
    assert_eq!(open.chosen, 0);

    assert!(open.set_focused(2, true));
    assert_eq!(open.chosen, 2);
    assert!(!open.set_focused(2, true));
}

#[test]
fn clear_all_button_is_disabled_when_empty_and_keyboard_activatable_when_non_empty() {
    use meridian_toolkit::{
        surface::{WindowOptions, window},
        testing::Driver,
    };

    struct HeaderHarness {
        has_entries: bool,
        cleared: usize,
    }

    impl Component for HeaderHarness {
        type Message = Message;

        fn update(&mut self, message: Message) {
            if matches!(message, Message::Clear) {
                self.cleared += 1;
                self.has_entries = false;
            }
        }

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            vec![window(
                "clipboard",
                WindowOptions::default(),
                Card::header(self.has_entries),
            )]
        }
    }

    let mut empty_driver = Driver::with_size(320.0, 80.0, |_| HeaderHarness {
        has_entries: false,
        cleared: 0,
    });
    empty_driver.shortcut("Tab");
    assert_eq!(empty_driver.focused(), None);
    empty_driver.shortcut("Return");
    assert_eq!(empty_driver.with(|harness| harness.cleared), 0);

    let mut filled_driver = Driver::with_size(320.0, 80.0, |_| HeaderHarness {
        has_entries: true,
        cleared: 0,
    });
    filled_driver.shortcut("Tab");
    assert_eq!(filled_driver.focused().as_deref(), Some("Clear All"));
    filled_driver.shortcut("Return");
    assert_eq!(filled_driver.with(|harness| harness.cleared), 1);
    filled_driver.shortcut("Tab");
    assert_eq!(filled_driver.focused(), None);
}
