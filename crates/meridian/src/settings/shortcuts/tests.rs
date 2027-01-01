use super::*;

#[test]
fn modifiers_and_the_key_are_read() {
    let (modifiers, keysym) = parse_accelerator("<Shift><Super>Tab").unwrap();
    assert_eq!(
        modifiers,
        Modifiers {
            shift: true,
            logo: true,
            ..Modifiers::default()
        }
    );
    assert_eq!(keysym, Keysym::Tab);
}

#[test]
fn letters_are_kept_lower_case() {
    assert_eq!(parse_accelerator("<Super>Q").unwrap().1, Keysym::q);
    assert!(parse_accelerator("<Primary>h").unwrap().0.ctrl);
}

#[test]
fn the_key_above_tab_is_the_grave_key() {
    let (modifiers, keysym) = parse_accelerator("<Alt>Above_Tab").unwrap();
    assert!(modifiers.alt);
    assert_eq!(keysym, Keysym::grave);
}

#[test]
fn nothing_is_read_from_what_names_no_key() {
    assert_eq!(parse_accelerator("disabled"), None);
    assert_eq!(parse_accelerator(""), None);
    assert_eq!(parse_accelerator("<Super>"), None);
    assert_eq!(parse_accelerator("<Hyper>a"), None);
}

#[test]
fn a_command_needs_both_its_command_and_its_shortcut() {
    let shortcuts = command_shortcuts([
        ("true".to_owned(), "<Super>b".to_owned()),
        (String::new(), "<Super>c".to_owned()),
        ("false".to_owned(), String::new()),
    ]);
    assert_eq!(shortcuts.len(), 1);
    assert_eq!(shortcuts[0].action, Action::Command("true".to_owned()));
}

#[test]
fn workspace_targets_stay_within_those_there_are() {
    assert_eq!(WorkspaceTarget::Left.index(0, 3), Some(0));
    assert_eq!(WorkspaceTarget::Right.index(2, 3), Some(2));
    assert_eq!(WorkspaceTarget::Last.index(0, 3), Some(2));
    assert_eq!(WorkspaceTarget::Number(3).index(0, 3), Some(2));
    assert_eq!(WorkspaceTarget::Number(4).index(0, 3), None);
    assert_eq!(WorkspaceTarget::Number(0).index(0, 3), None);
}

#[test]
fn every_default_is_for_an_action_bound() {
    let bound: Vec<&str> = meridian_bindings()
        .into_iter()
        .chain(window_bindings())
        .map(|binding| binding.key)
        .collect();
    for (action, _) in meridian_config::groups::Shortcuts::DEFAULTS {
        assert!(bound.contains(action), "{action} is bound to nothing");
    }
}

#[test]
fn alt_f4_closes_by_default() {
    let close = default_shortcuts()
        .into_iter()
        .find(|shortcut| shortcut.action == Action::Close)
        .unwrap();
    assert!(close.modifiers.alt);
    assert_eq!(close.keysym, Keysym::F4);
}

#[test]
fn a_card_open_closes_on_its_own_shortcut_alone() {
    let shell = Action::Shell;
    assert!(shell(ShellAction::ShowApps).works_held(Some("apps")));
    assert!(shell(ShellAction::ShowApps).works_held(Some("search")));
    assert!(shell(ShellAction::Search).works_held(Some("apps")));
    assert!(!shell(ShellAction::Search).works_held(Some("home-folder")));
    assert!(!shell(ShellAction::ClipboardHistory).works_held(None));
    assert!(shell(ShellAction::VolumeUp).works_held(Some("search")));
    assert!(shell(ShellAction::ScreenshotWindow).works_held(None));
    assert!(Action::LockScreen.works_held(None));
    assert!(!Action::Overview.works_held(Some("search")));
    assert!(!Action::SwitchWorkspace(WorkspaceTarget::Right).works_held(None));
}

#[test]
fn xf86_audio_pause_and_stop_have_dedicated_non_toggle_defaults() {
    let shortcuts = default_shortcuts();
    let action_for = |sym| {
        shortcuts
            .iter()
            .find(|shortcut| shortcut.modifiers == Modifiers::default() && shortcut.keysym == sym)
            .map(|shortcut| shortcut.action.clone())
    };
    assert_eq!(
        action_for(Keysym::XF86_AudioPlay),
        Some(Action::Shell(ShellAction::PlayPause))
    );
    assert_eq!(
        action_for(Keysym::XF86_AudioPause),
        Some(Action::Shell(ShellAction::MediaPause))
    );
    assert_eq!(
        action_for(Keysym::XF86_AudioStop),
        Some(Action::Shell(ShellAction::MediaStop))
    );
    assert!(ShellAction::MediaPause.works_locked());
    assert!(ShellAction::MediaStop.works_locked());
    assert!(ShellAction::AvrcpPlay.works_locked());
}

#[test]
fn overview_allows_shell_and_workspace_shortcuts() {
    let allowed = [
        Action::Overview,
        Action::SwitchWorkspace(WorkspaceTarget::Left),
        Action::SwitchWorkspace(WorkspaceTarget::Right),
        Action::SwitchWorkspace(WorkspaceTarget::Last),
        Action::SwitchWorkspace(WorkspaceTarget::Number(2)),
        Action::PerformanceOverlay,
        Action::ToggleStyle,
        Action::LockScreen,
        Action::SwitchLayout,
        Action::SwitchLayoutBackward,
        Action::Shell(ShellAction::Search),
        Action::Shell(ShellAction::ShowApps),
        Action::Shell(ShellAction::VolumeUp),
        Action::Shell(ShellAction::VolumeDown),
        Action::Shell(ShellAction::VolumeMute),
        Action::Shell(ShellAction::MicMute),
        Action::Shell(ShellAction::BrightnessUp),
        Action::Shell(ShellAction::BrightnessDown),
        Action::Shell(ShellAction::PlayPause),
        Action::Shell(ShellAction::Screenshot),
        Action::Shell(ShellAction::ScreenshotScreen),
        Action::Shell(ShellAction::ScreenshotWindow),
        Action::Shell(ShellAction::RecordScreen),
        Action::Shell(ShellAction::PowerButton),
    ];
    for action in allowed {
        assert!(
            action.works_in_overview(),
            "{action:?} should work in overview"
        );
    }
}

#[test]
fn overview_blocks_window_and_launcher_shortcuts() {
    let blocked = [
        Action::Close,
        Action::KillWindow,
        Action::SwitchWindows,
        Action::SwitchWindowsBackward,
        Action::SwitchGroup,
        Action::SwitchGroupBackward,
        Action::Minimize,
        Action::Maximize,
        Action::Unmaximize,
        Action::Tile(Side::Left),
        Action::Tile(Side::Right),
        Action::ToggleMaximized,
        Action::ToggleFullscreen,
        Action::Terminal,
        Action::HomeFolder,
        Action::RestoreShortcuts,
        Action::ShowDesktop,
        Action::Home,
        Action::Scratchpad,
        Action::MoveToScratchpad,
        Action::MoveToWorkspace(WorkspaceTarget::Right),
        Action::MoveToWorkspace(WorkspaceTarget::Number(2)),
        Action::Command("true".to_owned()),
        Action::Shell(ShellAction::ClipboardHistory),
        Action::Shell(ShellAction::EmojiPicker),
        Action::Shell(ShellAction::PickColor),
    ];
    for action in blocked {
        assert!(
            !action.works_in_overview(),
            "{action:?} must be blocked in overview"
        );
    }
}
