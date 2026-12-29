use std::collections::{HashMap, HashSet};

use meridian_applets::{Lane, Placement};
use meridian_protocols::app_menu::snapshot::{
    MenuItemKind, MenuItemSnapshot, ToggleState, TopMenuSnapshot,
};

use super::{
    GlobalMenuState, GlobalMenuTarget, open_target_is_valid, outputs_with_global_menu,
    resolve_open_target, snapshot_sections, step_top_menu_id,
};

fn top_menu(id: u32, label: &str) -> TopMenuSnapshot {
    TopMenuSnapshot {
        id,
        label: label.to_owned(),
        mnemonic: None,
        items: Vec::new(),
    }
}

#[test]
fn outputs_with_global_menu_tracks_only_displays_hosting_the_applet() {
    let placed = HashMap::from([
        (
            "DP-1".to_owned(),
            vec![
                Placement::new(Lane::Start, "search"),
                Placement::new(Lane::Start, "global-menu"),
            ],
        ),
        (
            "HDMI-A-1".to_owned(),
            vec![
                Placement::new(Lane::Start, "search"),
                Placement::new(Lane::Start, "window"),
            ],
        ),
        (
            "DP-2".to_owned(),
            vec![Placement::new(Lane::Start, "global-menu#2")],
        ),
    ]);
    assert_eq!(
        outputs_with_global_menu(&placed),
        HashSet::from(["DP-1".to_owned(), "DP-2".to_owned()])
    );
}

#[test]
fn step_top_menu_id_wraps_across_visible_menus_and_skips_overflowed() {
    let menus = vec![
        top_menu(10, "App"),
        top_menu(20, "File"),
        top_menu(30, "Edit"),
        top_menu(40, "View"),
    ];
    let overflowed = [40];
    assert_eq!(step_top_menu_id(&menus, &overflowed, 10, 1), Some(20));
    assert_eq!(step_top_menu_id(&menus, &overflowed, 30, 1), Some(10));
    assert_eq!(step_top_menu_id(&menus, &overflowed, 10, -1), Some(30));
    assert_eq!(step_top_menu_id(&menus, &overflowed, 20, -1), Some(10));
}

#[test]
fn resolve_open_target_handles_default_visible_overflowed_and_unknown_ids() {
    let menus = vec![
        top_menu(10, "App"),
        top_menu(20, "File"),
        top_menu(30, "View"),
    ];
    let overflowed = [30];
    assert_eq!(
        resolve_open_target(&menus, &overflowed, 0),
        Some(GlobalMenuTarget::Top(10))
    );
    assert_eq!(
        resolve_open_target(&menus, &overflowed, 20),
        Some(GlobalMenuTarget::Top(20))
    );
    assert_eq!(
        resolve_open_target(&menus, &overflowed, 30),
        Some(GlobalMenuTarget::Overflow)
    );
    assert_eq!(resolve_open_target(&menus, &overflowed, 999), None);
    assert_eq!(resolve_open_target(&[], &[], 0), None);
}

#[test]
fn open_target_is_valid_rejects_removed_top_menu_and_empty_overflow() {
    let menus = vec![top_menu(10, "App"), top_menu(20, "File")];
    assert!(open_target_is_valid(GlobalMenuTarget::Top(10), &menus, &[]));
    assert!(open_target_is_valid(GlobalMenuTarget::Top(20), &menus, &[]));
    assert!(!open_target_is_valid(
        GlobalMenuTarget::Top(30),
        &menus,
        &[]
    ));
    assert!(!open_target_is_valid(
        GlobalMenuTarget::Overflow,
        &menus,
        &[]
    ));
    assert!(open_target_is_valid(
        GlobalMenuTarget::Overflow,
        &menus,
        &[20]
    ));
    assert!(!open_target_is_valid(
        GlobalMenuTarget::Overflow,
        &menus,
        &[99]
    ));
}

#[test]
fn snapshot_sections_splits_separators_and_preserves_item_metadata() {
    let items = vec![
        MenuItemSnapshot {
            id: 1,
            label: "Save".to_owned(),
            mnemonic: Some('S'),
            kind: MenuItemKind::Action,
            enabled: true,
            destructive: false,
            toggle: ToggleState::None,
            icon: Some("document-save-symbolic".to_owned()),
            accelerator: Some("Ctrl+S".to_owned()),
        },
        MenuItemSnapshot {
            id: 0,
            label: String::new(),
            mnemonic: None,
            kind: MenuItemKind::Separator,
            enabled: false,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        },
        MenuItemSnapshot {
            id: 0,
            label: "Theme".to_owned(),
            mnemonic: None,
            kind: MenuItemKind::Heading,
            enabled: false,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        },
        MenuItemSnapshot {
            id: 2,
            label: "Dark".to_owned(),
            mnemonic: None,
            kind: MenuItemKind::Action,
            enabled: true,
            destructive: false,
            toggle: ToggleState::Radio(true),
            icon: None,
            accelerator: None,
        },
        MenuItemSnapshot {
            id: 3,
            label: "Recent".to_owned(),
            mnemonic: None,
            kind: MenuItemKind::Submenu(vec![MenuItemSnapshot {
                id: 4,
                label: "Clear".to_owned(),
                mnemonic: None,
                kind: MenuItemKind::Action,
                enabled: false,
                destructive: true,
                toggle: ToggleState::None,
                icon: None,
                accelerator: None,
            }]),
            enabled: true,
            destructive: false,
            toggle: ToggleState::None,
            icon: None,
            accelerator: None,
        },
    ];
    let sections = snapshot_sections(42, &items);
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].len(), 1);
    assert_eq!(sections[0][0].label(), "Save");
    assert_eq!(sections[0][0].mnemonic_char(), Some('S'));
    assert_eq!(sections[0][0].icon_name(), Some("document-save-symbolic"));
    assert_eq!(sections[1].len(), 3);
    assert_eq!(sections[1][0].label(), "Theme");
    assert!(!sections[1][0].is_enabled());
    assert_eq!(sections[1][1].label(), "Dark");
    assert!(sections[1][1].is_enabled());
    assert_eq!(sections[1][2].label(), "Recent");
}

#[test]
fn global_menu_hides_closes_and_blocks_actions_while_overview_is_active() {
    let menus = vec![top_menu(10, "App"), top_menu(20, "File")];
    let mut state = GlobalMenuState::default();
    assert!(state.visible());

    let opened = state.prepare_open(
        "DP-1".to_owned(),
        "global-menu".to_owned(),
        7,
        GlobalMenuTarget::Top(10),
        None,
    );
    assert_eq!(opened, Some((1, true)));
    assert!(state.open.is_some());

    // Entering Overview hides the applet and closes the active popup session.
    let closed = state.set_overview(true);
    assert!(
        !state.visible(),
        "global menu must hide while Overview is open"
    );
    assert_eq!(
        closed.as_ref().map(|menu| (menu.window_id, menu.serial)),
        Some((7, 1)),
        "open global menu session must close on Overview enter"
    );
    assert!(state.open.is_none());

    // Open, step, and activate are refused while Overview is active.
    assert_eq!(
        state.prepare_open(
            "DP-1".to_owned(),
            "global-menu".to_owned(),
            7,
            GlobalMenuTarget::Top(20),
            None,
        ),
        None
    );
    assert!(state.open.is_none());
    assert_eq!(state.prepare_step(&menus, 1), None);
    assert_eq!(state.prepare_activate(7), None);

    // Exiting Overview restores visibility and normal menu operations.
    assert_eq!(state.set_overview(false), None);
    assert!(
        state.visible(),
        "global menu must reappear on Overview exit"
    );
    let reopened = state.prepare_open(
        "DP-1".to_owned(),
        "global-menu".to_owned(),
        7,
        GlobalMenuTarget::Top(10),
        None,
    );
    assert_eq!(reopened, Some((2, true)));
    assert_eq!(
        state.prepare_step(&menus, 1).map(|(_, next_id)| next_id),
        Some(20)
    );
    assert_eq!(state.prepare_activate(7), Some(2));
}
