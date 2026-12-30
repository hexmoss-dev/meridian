use std::os::unix::net::UnixStream;

use super::*;

#[test]
fn force_close_words_target_window_identifier() {
    assert_eq!(
        force_close_words("42-ab-cd"),
        ["window", "kill", "identifier:42-ab-cd"]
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

#[test]
fn collect_active_workspaces_spans_all_displays_and_skips_inactive_or_unnamed() {
    let groups = [
        ("group-1", vec![1u32]),
        ("group-2", vec![2u32, 3u32]),
        ("group-3", vec![4u32]),
    ];
    let workspaces = [
        (&"group-1", "1", false),
        (&"group-1", "2", true),
        (&"group-2", "1", true),
        (&"group-2", "2", false),
        (&"group-2", "", true),
        (&"group-3", "1", true),
        (&"missing", "1", true),
    ];
    let active = collect_active_workspaces(&groups, workspaces, |output| match output {
        1 => Some("DP-1".to_owned()),
        2 => Some("DP-2".to_owned()),
        3 => Some("HDMI-A-1".to_owned()),
        _ => None,
    });

    assert_eq!(
        active,
        HashSet::from([
            ("DP-1".to_owned(), "2".to_owned()),
            ("DP-2".to_owned(), "1".to_owned()),
            ("HDMI-A-1".to_owned(), "1".to_owned()),
        ])
    );

    let empty = collect_active_workspaces::<&str, u32>(&[], [], |_| None);
    assert!(empty.is_empty());
}

#[test]
fn sync_output_registrations_replaces_stale_handle_on_same_name_hotplug() {
    let mut regs: HashMap<String, (u32, u32)> = HashMap::new();
    let wanted = HashSet::from(["DP-1".to_owned()]);
    let mut next_reg = 0u32;
    let mut destroyed = Vec::new();

    assert!(sync_output_registrations(
        &mut regs,
        &wanted,
        |_| Some(1),
        |_| {
            next_reg += 1;
            next_reg
        },
        |reg| destroyed.push(reg),
    ));
    assert_eq!(regs.get("DP-1"), Some(&(1, 1)));
    assert_eq!(destroyed, Vec::<u32>::new());

    // Unchanged WlOutput identity is a no-op.
    assert!(!sync_output_registrations(
        &mut regs,
        &wanted,
        |_| Some(1),
        |_| {
            next_reg += 1;
            next_reg
        },
        |reg| destroyed.push(reg),
    ));
    assert_eq!(regs.get("DP-1"), Some(&(1, 1)));
    assert_eq!(destroyed, Vec::<u32>::new());

    // Same connector name with a replacement WlOutput destroys the stale handle
    // and registers the replacement output immediately.
    assert!(sync_output_registrations(
        &mut regs,
        &wanted,
        |_| Some(2),
        |_| {
            next_reg += 1;
            next_reg
        },
        |reg| destroyed.push(reg),
    ));
    assert_eq!(regs.get("DP-1"), Some(&(2, 2)));
    assert_eq!(destroyed, [1]);

    // Missing connector destroys the stale registration even while still wanted.
    assert!(sync_output_registrations(
        &mut regs,
        &wanted,
        |_| None,
        |_| {
            next_reg += 1;
            next_reg
        },
        |reg| destroyed.push(reg),
    ));
    assert!(regs.is_empty());
    assert_eq!(destroyed, [1, 2]);
}
