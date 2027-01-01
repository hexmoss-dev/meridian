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
        state.runtime.shell_actions.repeat.is_none(),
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

fn overview_selected(state: &State) -> Option<WindowId> {
    state
        .shell
        .overview
        .as_ref()
        .and_then(crate::overview::Overview::selected)
}

fn press_chord_checked(state: &mut State, syms: &[Keysym]) {
    let codes: Vec<Keycode> = syms
        .iter()
        .map(|&sym| {
            state
                .seat
                .keyboard
                .keycode_for_keysym(sym)
                .unwrap_or_else(|| panic!("keycode for {sym:?}"))
        })
        .collect();
    let now = InputTime::now();
    for &code in &codes {
        state.key(code, KeyState::Pressed, now, KeyOrigin::Local);
    }
    let action_code = *codes.last().expect("non-empty chord");
    assert!(
        state.keys.taken_keys.contains(&action_code),
        "chord {syms:?} leaked action key to focused client"
    );
    for &code in codes.iter().rev() {
        state.key(code, KeyState::Released, now, KeyOrigin::Local);
    }
}

fn assert_overview_and_window_intact(
    state: &State,
    focused: WindowId,
    selected: Option<WindowId>,
    workspace: crate::workspaces::WorkspaceId,
    chord: &[Keysym],
) {
    assert!(state.overview_active(), "{chord:?} closed Overview");
    assert_eq!(
        overview_selected(state),
        selected,
        "{chord:?} moved Overview selection"
    );
    assert!(!state.switcher_open(), "{chord:?} opened switcher");
    assert!(!state.picking(), "{chord:?} started kill picker");
    assert!(
        state.shell.workspaces.scratchpad().is_none(),
        "{chord:?} opened scratchpad"
    );
    assert_eq!(
        state.current_workspace(),
        workspace,
        "{chord:?} changed workspace"
    );
    assert_eq!(
        state.shell.windows.len(),
        2,
        "{chord:?} changed window count"
    );
    let window = state.shell.window(focused).expect("focused window intact");
    assert!(window.tile().is_none(), "{chord:?} tiled focused window");
    assert!(!window.maximized(), "{chord:?} maximized focused window");
    assert!(
        !window.fullscreen(),
        "{chord:?} fullscreened focused window"
    );
    assert!(!window.minimized, "{chord:?} minimized focused window");
    assert_eq!(
        window.workspace, workspace,
        "{chord:?} moved focused window workspace"
    );
    assert!(state.shell.shows(window), "{chord:?} hid focused window");
}

const BLOCKED_OVERVIEW_CHORDS: &[&[Keysym]] = &[
    &[Keysym::Super_L, Keysym::Left],
    &[Keysym::Super_L, Keysym::Right],
    &[Keysym::Super_L, Keysym::Up],
    &[Keysym::Super_L, Keysym::Down],
    &[Keysym::Alt_L, Keysym::F10],
    &[Keysym::Super_L, Keysym::f],
    &[Keysym::Super_L, Keysym::h],
    &[Keysym::Alt_L, Keysym::F4],
    &[Keysym::Super_L, Keysym::Escape],
    &[Keysym::Super_L, Keysym::Return],
    &[Keysym::Super_L, Keysym::Tab],
    &[Keysym::Alt_L, Keysym::Tab],
    &[Keysym::Shift_L, Keysym::Super_L, Keysym::Tab],
    &[Keysym::Shift_L, Keysym::Super_L, Keysym::Page_Down],
    &[Keysym::Super_L, Keysym::d],
    &[Keysym::Super_L, Keysym::grave],
    &[Keysym::Control_L, Keysym::Left],
    &[Keysym::Alt_L, Keysym::Right],
    &[Keysym::Control_L, Keysym::Return],
    &[Keysym::Alt_L, Keysym::Escape],
];

fn assert_allowed_overview_controls(
    state: &mut State,
    initial_selected: Option<WindowId>,
    workspace: crate::workspaces::WorkspaceId,
) {
    let places = state.shell.overview.as_ref().expect("overview").places();
    assert_eq!(places.len(), 2);
    let (left_id, right_id) = (places[0].0, places[1].0);
    if initial_selected == Some(right_id) {
        press_chord_checked(state, &[Keysym::Left]);
        assert_eq!(overview_selected(state), Some(left_id));
    }
    press_chord_checked(state, &[Keysym::Right]);
    assert_eq!(overview_selected(state), Some(right_id));
    press_chord_checked(state, &[Keysym::Shift_L, Keysym::Tab]);
    assert_eq!(overview_selected(state), Some(left_id));

    press_chord_checked(state, &[Keysym::Super_L, Keysym::Page_Down]);
    assert!(state.overview_active(), "Super+Page_Down closed Overview");
    assert_ne!(state.current_workspace(), workspace);
    press_chord_checked(state, &[Keysym::Super_L, Keysym::Page_Up]);
    assert!(state.overview_active(), "Super+Page_Up closed Overview");
    assert_eq!(state.current_workspace(), workspace);

    press_chord_checked(state, &[Keysym::Super_L, Keysym::s]);
    assert!(!state.overview_active(), "Super+S should close Overview");
    press_chord_checked(state, &[Keysym::Super_L, Keysym::s]);
    assert!(state.overview_active(), "Super+S should reopen Overview");

    press_chord_checked(state, &[Keysym::Super_L, Keysym::x]);
    assert!(!state.overview_active(), "Super+X should exit Overview");
    assert!(state.search_handoff_active(), "Super+X should open search");

    press_chord_checked(state, &[Keysym::Super_L, Keysym::s]);
    assert!(state.overview_active());
    press_chord_checked(state, &[Keysym::Super_L, Keysym::a]);
    assert!(!state.overview_active(), "Super+A should exit Overview");
}

#[test]
fn overview_blocks_window_shortcuts_and_swallows_modified_chords() {
    let (mut event_loop, mut state) = crate::handlers::tests::headless_state(1, (1280, 800), false);
    let _first =
        crate::handlers::tests::spawn_shm_window(&mut state, (320, 220), None, 0xFF30_60C0);
    let _second =
        crate::handlers::tests::spawn_shm_window(&mut state, (360, 240), None, 0xFFC0_3030);
    crate::handlers::tests::turn_until(&mut state, &mut event_loop, |s| {
        s.shell.windows.len() == 2 && s.shell.windows.iter().all(|w| w.mapped)
    });

    let focused = state.focused().expect("focused window");
    let workspace = state.current_workspace();
    state.toggle_overview();
    assert!(state.overview_active());
    let initial_selected = overview_selected(&state);

    for chord in BLOCKED_OVERVIEW_CHORDS {
        press_chord_checked(&mut state, chord);
        assert_overview_and_window_intact(&state, focused, initial_selected, workspace, chord);
    }
    assert_allowed_overview_controls(&mut state, initial_selected, workspace);
}
