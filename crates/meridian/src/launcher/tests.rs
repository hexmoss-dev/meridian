use super::*;

#[test]
fn privileged_compositor_is_only_execed_for_tty_sessions() {
    assert!(should_exec_compositor(BackendKind::Tty));
    assert!(!should_exec_compositor(BackendKind::Headless {
        outputs: 1
    }));
    assert!(!should_exec_compositor(BackendKind::Nested { outputs: 1 }));
}

#[test]
fn spawner_fd_precedes_raw_args_and_double_dash() {
    let raw = vec!["--session".to_owned(), "--".to_owned(), "extra".to_owned()];
    assert_eq!(
        compositor_command_args(&raw, Some(7)),
        vec!["--spawner-fd", "7", "--session", "--", "extra"]
    );
    assert_eq!(compositor_command_args(&raw, None), raw);
}

#[test]
fn spawner_binary_never_targets_privileged_compositor() {
    if let Some(path) = spawner_binary() {
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("meridian")
        );
    }
}
