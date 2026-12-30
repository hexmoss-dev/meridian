use super::*;

#[test]
fn plate_footprint_covers_plate_and_edge_gap_across_edges_and_fractional_height() {
    // Fractional height 92.5 -> surface_deep 93.0; plate 60.0 + edge gap 8.0.
    let bottom = plate_footprint(
        Edge::Bottom,
        (1440.0, 900.0),
        1440.0,
        92.5,
        (500.0, 940.0),
        60.0,
        8.0,
    );
    assert_eq!(
        bottom,
        Rect {
            x: 500,
            y: 831,
            width: 440,
            height: 69,
        }
    );
    assert_eq!(bottom.y + bottom.height, 900);

    // Edge::Right must align to display_width - height.ceil() with zero 1 px mismatch.
    let right = plate_footprint(
        Edge::Right,
        (1440.0, 900.0),
        868.0,
        92.5,
        (200.0, 668.0),
        60.0,
        8.0,
    );
    assert_eq!(
        right,
        Rect {
            x: 1371,
            y: 232,
            width: 69,
            height: 468,
        }
    );
    assert_eq!(right.x + right.width, 1440);

    // Edge::Left starts flush at x = 0 covering the edge gap and plate.
    let left = plate_footprint(
        Edge::Left,
        (1440.0, 900.0),
        868.0,
        92.5,
        (200.0, 668.0),
        60.0,
        8.0,
    );
    assert_eq!(
        left,
        Rect {
            x: 0,
            y: 232,
            width: 68,
            height: 468,
        }
    );
}

#[test]
fn restore_after_popup_matches_visibility_and_cover_state() {
    // Always restores even if covered; Dodge restores only when uncovered; Autohide stays hidden.
    assert!(should_restore_after_popup(
        Visibility::Always,
        false,
        false,
        true
    ));
    assert!(should_restore_after_popup(
        Visibility::Dodge,
        false,
        false,
        false
    ));
    assert!(!should_restore_after_popup(
        Visibility::Dodge,
        false,
        false,
        true
    ));
    assert!(!should_restore_after_popup(
        Visibility::Autohide,
        false,
        false,
        false
    ));
    assert!(should_restore_after_popup(
        Visibility::Autohide,
        true,
        false,
        true
    ));
    assert!(should_restore_after_popup(
        Visibility::Autohide,
        false,
        true,
        true
    ));
}

fn test_window(
    id: u32,
    activated: bool,
    tiled: bool,
    frame: Option<Rect>,
) -> crate::wayland::Window {
    crate::wayland::Window {
        id,
        title: String::new(),
        app_id: String::new(),
        activated,
        minimized: false,
        fullscreen: false,
        last_active: 0,
        frame,
        corners: 0,
        tiled,
        identifier: None,
        icon_name: None,
        icon_image: None,
        preview: None,
        attention: false,
        parent: None,
        workspace: None,
    }
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn dock_covered_follows_active_window_and_tiled_layout() {
    let display = rect(0, 0, 1440, 900);
    let resting = rect(500, 830, 440, 70);
    let full = Some(rect(8, 40, 1424, 852));
    let left_half = Some(rect(8, 40, 708, 852));
    let top_left = Some(rect(8, 40, 708, 422));
    let top_right = Some(rect(724, 40, 708, 422));
    let small_clear = Some(rect(100, 80, 400, 300));

    // Background maximized or tiled window leaves dock visible while clear floating window is active.
    assert!(!dock_covered(
        &[
            test_window(1, false, false, full),
            test_window(2, true, false, small_clear),
        ],
        display,
        resting,
    ));
    assert!(!dock_covered(
        &[
            test_window(1, false, true, left_half),
            test_window(2, true, false, small_clear),
        ],
        display,
        resting,
    ));

    // Active top-right quarter beside a left-half tile hides the dock because a peer tile covers it.
    assert!(dock_covered(
        &[
            test_window(1, false, true, left_half),
            test_window(2, true, true, top_right),
        ],
        display,
        resting,
    ));

    // Two top-quarter tiles leaving the bottom clear keep the dock visible; active maximized hides it.
    assert!(!dock_covered(
        &[
            test_window(1, false, true, top_left),
            test_window(2, true, true, top_right),
        ],
        display,
        resting,
    ));
    assert!(dock_covered(
        &[test_window(1, true, false, full)],
        display,
        resting,
    ));
}

#[test]
fn dock_covered_ignores_other_display_and_zero_sized_frames() {
    let display = rect(0, 0, 1440, 900);
    let resting = rect(500, 830, 440, 70);
    let left_half = Some(rect(8, 40, 708, 852));

    assert!(!dock_covered(
        &[
            test_window(1, false, true, left_half),
            test_window(2, true, true, Some(rect(1448, 40, 700, 400))),
        ],
        display,
        resting,
    ));
    assert!(!dock_covered(
        &[test_window(1, true, false, Some(rect(600, 850, 0, 0)))],
        display,
        resting,
    ));
    assert!(dock_covered(
        &[test_window(1, true, false, None)],
        display,
        resting,
    ));
}

#[test]
fn popup_covers_dock_dodges_panel_popups_while_deferring_control_center_to_open_card() {
    let resting = rect(500, 830, 440, 70);
    let tall_panel_popup = Some(rect(600, 40, 320, 840));
    assert!(popup_covers_dock(false, tall_panel_popup, resting));
    assert!(
        !popup_covers_dock(true, tall_panel_popup, resting),
        "Control Center transparent backdrop must defer to open_card bounds"
    );

    let open_card = crate::control_center::open_card::OpenCard::default();
    open_card.set_center_open(Some("DP-1".to_owned()));
    assert!(open_card.owned_by_center_on("DP-1"));
    assert!(!open_card.owned_by_center_on("HDMI-A-1"));
    open_card.set_center_open(None);
    assert!(!open_card.owned_by_center_on("DP-1"));
}

#[test]
fn closing_control_center_keeps_retiring_popup_deferred_until_compositor_clears_or_replaces_it() {
    let resting = rect(700, 830, 440, 70);
    let center_frame_popup = Some(rect(1040, 36, 380, 848));
    let other_panel_popup = Some(rect(600, 36, 280, 840));
    let open_card = crate::control_center::open_card::OpenCard::default();
    let notifications = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let count = std::rc::Rc::clone(&notifications);
    open_card.follow(move || count.set(count.get() + 1));

    open_card.set_bar_menu_open(true);
    open_card.set_center_open(Some("DP-1".to_owned()));
    open_card.set(Some(("DP-1".to_owned(), rect(1040, 36, 380, 420))));
    notifications.set(0);

    // Closing Control Center (or launching Settings from it) before the
    // compositor unmaps the full-height dismiss popup must notify once and
    // must not trigger dock popup-dodge for the retiring frame.
    open_card.close_bar_card(center_frame_popup);
    assert_eq!(notifications.get(), 1);
    assert!(!open_card.owned_by_center_on("DP-1"));
    assert!(!open_card.bar_menu_open());
    assert!(
        !popup_covers_dock(
            open_card.defers_popup_on("DP-1", center_frame_popup),
            center_frame_popup,
            resting,
        ),
        "dock must not jump while Control Center's closing popup is still unmapping"
    );
    // Another display is not affected by DP-1's retiring popup.
    assert!(popup_covers_dock(
        open_card.defers_popup_on("HDMI-A-1", center_frame_popup),
        center_frame_popup,
        resting,
    ));

    // Once the compositor reports the popup cleared, a later non-center popup
    // at the same coordinates is dodged normally.
    assert!(!open_card.defers_popup_on("DP-1", None));
    assert!(popup_covers_dock(
        open_card.defers_popup_on("DP-1", center_frame_popup),
        center_frame_popup,
        resting,
    ));

    // Replacing a closing Control Center immediately with a different panel
    // popup clears deferral and dodges the new popup.
    open_card.set_center_open(Some("DP-1".to_owned()));
    open_card.close_bar_card(center_frame_popup);
    assert!(popup_covers_dock(
        open_card.defers_popup_on("DP-1", other_panel_popup),
        other_panel_popup,
        resting,
    ));
}
