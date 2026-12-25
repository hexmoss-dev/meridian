use std::os::unix::net::UnixStream;

use super::*;

#[test]
fn force_close_command_targets_window_identifier() {
    assert_eq!(
        force_close_command("42-ab-cd"),
        "window\u{1f}kill\u{1f}identifier:42-ab-cd"
    );
}

#[test]
fn awake_drops_late_sleep_inhibitor_after_toggled_off() {
    let mut awake = Awake {
        wanted: true,
        ..Awake::default()
    };
    let generation = awake.begin_sleep_inhibit().expect("starts inhibit");
    assert!(
        awake.begin_sleep_inhibit().is_none(),
        "in-flight inhibit is not duplicated"
    );

    awake.wanted = false;
    awake.clear_sleep_inhibit();

    let fd = OwnedFd::from(UnixStream::pair().expect("socket pair").0);
    assert!(!awake.finish_sleep_inhibit(generation, Some(fd)));
    assert!(awake.sleep_lock.is_none());

    awake.wanted = true;
    let next = awake.begin_sleep_inhibit().expect("re-acquires inhibit");
    let fd = OwnedFd::from(UnixStream::pair().expect("socket pair").0);
    assert!(awake.finish_sleep_inhibit(next, Some(fd)));
    assert!(awake.sleep_lock.is_some());
}

#[test]
fn named_connector_without_matching_group_does_not_fall_back_to_first_display() {
    let groups = [("group-1", vec!["DP-1"]), ("group-2", vec!["DP-2"])];
    assert_eq!(
        select_workspace_group(&groups, Some(&"DP-2"), true),
        Some(1)
    );
    assert_eq!(select_workspace_group(&groups, Some(&"DP-3"), true), None);
    assert_eq!(select_workspace_group(&groups, None, true), None);
    assert_eq!(select_workspace_group(&groups, None, false), Some(0));
}
