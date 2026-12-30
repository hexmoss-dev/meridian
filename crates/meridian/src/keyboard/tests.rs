use super::*;
use crate::{
    seat::keyboard::Keyboard,
    settings::{Shortcut, WorkspaceTarget, default_shortcuts},
};

const TOP_ROW_DIGITS: [(u32, usize); 10] = [
    (10, 1),
    (11, 2),
    (12, 3),
    (13, 4),
    (14, 5),
    (15, 6),
    (16, 7),
    (17, 8),
    (18, 9),
    (19, 10),
];

fn match_chord(
    keyboard: &mut Keyboard,
    shortcuts: &[Shortcut],
    shift: bool,
    digit_code: u32,
) -> Option<Action> {
    let super_code = keyboard
        .keycode_for_keysym(Keysym::Super_L)
        .expect("Super_L keycode");
    let shift_code = keyboard
        .keycode_for_keysym(Keysym::Shift_L)
        .expect("Shift_L keycode");
    keyboard.update_key_for_test(super_code, KeyState::Pressed);
    if shift {
        keyboard.update_key_for_test(shift_code, KeyState::Pressed);
    }
    let code = Keycode::new(digit_code);
    keyboard.update_key_for_test(code, KeyState::Pressed);
    let syms = keyboard.key_syms(code);
    let mods = keyboard.modifier_state();
    let held = Modifiers {
        shift: mods.shift,
        ctrl: mods.ctrl,
        alt: mods.alt,
        logo: mods.logo,
    };
    let action = shortcut_candidates(code, &syms)
        .into_iter()
        .find_map(|sym| {
            shortcuts
                .iter()
                .find(|shortcut| shortcut.modifiers == held && shortcut.keysym == sym)
                .map(|shortcut| shortcut.action.clone())
        });
    keyboard.update_key_for_test(code, KeyState::Released);
    if shift {
        keyboard.update_key_for_test(shift_code, KeyState::Released);
    }
    keyboard.update_key_for_test(super_code, KeyState::Released);
    action
}

#[test]
fn super_and_shift_super_digits_match_workspaces_across_layouts() {
    let shortcuts = default_shortcuts();
    for (layouts, active) in [("us", 0), ("us,ru", 1), ("us,ua", 1), ("fr", 0)] {
        let mut keyboard = Keyboard::new(
            XkbConfig {
                layout: layouts,
                variant: "",
                options: None,
            },
            25,
            600,
        )
        .expect("keymap");
        keyboard.select_layout_for_test(active);
        for (code, workspace) in TOP_ROW_DIGITS {
            assert_eq!(
                match_chord(&mut keyboard, &shortcuts, false, code),
                Some(Action::SwitchWorkspace(WorkspaceTarget::Number(workspace))),
                "Super+digit failed for workspace {workspace} on layout {layouts}[{active}]"
            );
            assert_eq!(
                match_chord(&mut keyboard, &shortcuts, true, code),
                Some(Action::MoveToWorkspace(WorkspaceTarget::Number(workspace))),
                "Shift+Super+digit failed for workspace {workspace} on layout {layouts}[{active}]"
            );
        }
    }
}

#[test]
fn media_keys_split_pause_stop_and_guard_avrcp_play_cd() {
    let shortcuts = default_shortcuts();
    let mut keyboard = Keyboard::new(
        XkbConfig {
            layout: "us",
            variant: "",
            options: None,
        },
        25,
        600,
    )
    .expect("keymap");

    let mut resolve = |raw_code: u32, origin: KeyOrigin| -> Option<Action> {
        let code = Keycode::new(raw_code);
        keyboard.update_key_for_test(code, KeyState::Pressed);
        let syms = keyboard.key_syms(code);
        let action = shortcut_candidates(code, &syms)
            .into_iter()
            .find_map(|sym| {
                shortcuts
                    .iter()
                    .find(|shortcut| {
                        shortcut.modifiers == Modifiers::default() && shortcut.keysym == sym
                    })
                    .map(|shortcut| apply_avrcp_origin(shortcut.action.clone(), code, origin))
            });
        keyboard.update_key_for_test(code, KeyState::Released);
        action
    };

    assert_eq!(
        resolve(PAUSE_CD, KeyOrigin::BluetoothAvrcp),
        Some(Action::Shell(ShellAction::MediaPause))
    );
    assert_eq!(
        resolve(STOP_CD, KeyOrigin::BluetoothAvrcp),
        Some(Action::Shell(ShellAction::MediaStop))
    );
    assert_eq!(
        resolve(PLAY_PAUSE, KeyOrigin::Local),
        Some(Action::Shell(ShellAction::PlayPause))
    );
    assert_eq!(
        resolve(PLAY_PAUSE, KeyOrigin::BluetoothAvrcp),
        Some(Action::Shell(ShellAction::AvrcpPlay))
    );
    assert_eq!(
        resolve(PLAY_CD, KeyOrigin::Local),
        Some(Action::Shell(ShellAction::PlayPause))
    );
    assert_eq!(
        resolve(PLAY_CD, KeyOrigin::BluetoothAvrcp),
        Some(Action::Shell(ShellAction::AvrcpPlay))
    );
    assert_eq!(
        resolve(PLAY, KeyOrigin::Local),
        Some(Action::Shell(ShellAction::PlayPause))
    );
    assert_eq!(
        resolve(PLAY, KeyOrigin::BluetoothAvrcp),
        Some(Action::Shell(ShellAction::AvrcpPlay))
    );
    assert_eq!(
        resolve(MEDIA, KeyOrigin::Local),
        Some(Action::Shell(ShellAction::PlayPause))
    );
    assert!(sound_key(Keycode::new(PLAY_CD)));
    assert!(sound_key(Keycode::new(PAUSE_CD)));
    assert!(sound_key(Keycode::new(STOP_CD)));
    assert!(sound_key(Keycode::new(PLAY_PAUSE)));
    assert!(sound_key(Keycode::new(PLAY)));
    assert!(sound_key(Keycode::new(MEDIA)));
}

#[test]
fn non_keymap_text_injection_in_overview_arms_no_repeating_timer() {
    let (_event_loop, mut state) = crate::handlers::tests::headless_state(1, (800, 600), false);
    state.toggle_overview();
    assert!(state.overview_active());

    state
        .inject_text("при", KeyOrigin::Local)
        .expect("inject non-keymap text in overview");
    assert!(
        state.shell_actions.repeat.is_none(),
        "synthetic text injection must not arm repeating search-key timers"
    );
}

#[test]
fn super_tap_is_ignored_while_picking() {
    let (_event_loop, mut state) = crate::handlers::tests::headless_state(1, (800, 600), false);
    let super_code = state
        .seat
        .keyboard
        .keycode_for_keysym(Keysym::Super_L)
        .expect("Super_L keycode");

    state.start_kill_window();
    assert!(state.picking());

    let now = InputTime::now();
    state.key(super_code, KeyState::Pressed, now, KeyOrigin::Local);
    state.key(super_code, KeyState::Released, now, KeyOrigin::Local);
    assert!(
        !state.overview_active(),
        "tapping Super while picking must not open Overview"
    );

    state.give_up_pick(now);
    assert!(!state.picking());

    state.key(super_code, KeyState::Pressed, now, KeyOrigin::Local);
    state.key(super_code, KeyState::Released, now, KeyOrigin::Local);
    assert!(
        state.overview_active(),
        "tapping Super after picking ends should open Overview"
    );
}
