use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use meridian_loop::bus::{Properties, owned};

use super::{
    DropTarget, Message,
    client::{
        BUS_NAME, CONNECT_UNIT, ConnectClient, INTERFACE_NAME, OBJECT_PATH, ShelfCommand,
        sync_service_unit_on,
    },
    menus::{MenuAction, device_context_menu, tile_hover_popover},
    model::{
        ConnectNotice, ConnectSnapshot, PairedDeviceInfo, TransferDirection, TransferInfo,
        TransferKind, TransferState, TransportKind, extract_drop_link, format_bytes, format_eta,
        format_saved_path, format_speed, is_http_url, merge_incoming_transfer_ids, parse_drop_uris,
        parse_paired_devices, parse_transfers, summarize, transfer_meta_line,
    },
    state::{
        AUTO_HIDE_GRACE, INCOMING_AUTO_HIDE_GRACE, ShelfConfig, ShelfStateMachine,
        ShelfSuppression, ShelfTimer, in_top_center_drag, in_top_center_edge,
    },
    tiles::{TileViewState, build_transfer_tile},
    touch_interaction_transition,
    transfers_bridge::{
        CancelDispatch, INTERNAL_SENDER, active_dock_transfers, install as install_dock_bridge,
        route_cancel, sync_into_dock,
    },
    view::{
        SHELF_GAP_BELOW_BAR, SHELF_WIDTH, ShelfCardState, build_shelf_card, frame_shelf_card,
        plate_top_margin,
    },
};

fn enabled_config() -> ShelfConfig {
    ShelfConfig {
        enabled: true,
        hover_edge: true,
        auto_show: true,
        dwell_ms: 250,
    }
}

fn device_dict(
    id: &str,
    name: &str,
    online: bool,
    transport: &str,
    lan: &[&str],
    tailscale: &[&str],
) -> Properties {
    let mut dict = Properties::new();
    dict.insert("id".to_owned(), owned(id.to_owned()));
    dict.insert("name".to_owned(), owned(name.to_owned()));
    dict.insert("kind".to_owned(), owned("desktop".to_owned()));
    dict.insert(
        "lan_addresses".to_owned(),
        owned(lan.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()),
    );
    dict.insert(
        "tailscale_addresses".to_owned(),
        owned(
            tailscale
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>(),
        ),
    );
    dict.insert("last_seen".to_owned(), owned(1_700_000_000_u64));
    dict.insert("file_sharing".to_owned(), owned("ask".to_owned()));
    dict.insert("clipboard".to_owned(), owned("both".to_owned()));
    dict.insert("allow_streaming".to_owned(), owned(false));
    dict.insert("online".to_owned(), owned(online));
    dict.insert("transport".to_owned(), owned(transport.to_owned()));
    dict
}

fn transfer_dict(
    id: &str,
    peer_id: &str,
    peer_name: &str,
    direction: &str,
    kind: &str,
    title: &str,
    state: &str,
) -> Properties {
    let mut dict = Properties::new();
    dict.insert("id".to_owned(), owned(id.to_owned()));
    dict.insert("peer_id".to_owned(), owned(peer_id.to_owned()));
    dict.insert("peer_name".to_owned(), owned(peer_name.to_owned()));
    dict.insert("direction".to_owned(), owned(direction.to_owned()));
    dict.insert("kind".to_owned(), owned(kind.to_owned()));
    dict.insert("title".to_owned(), owned(title.to_owned()));
    dict.insert("state".to_owned(), owned(state.to_owned()));
    dict.insert("bytes_done".to_owned(), owned(50_u64 * 1024 * 1024));
    dict.insert("bytes_total".to_owned(), owned(100_u64 * 1024 * 1024));
    dict.insert("files_done".to_owned(), owned(12_u32));
    dict.insert("files_total".to_owned(), owned(42_u32));
    dict.insert("speed_bps".to_owned(), owned(44_u64 * 1024 * 1024));
    dict.insert("eta_secs".to_owned(), owned(18_u64));
    dict.insert(
        "saved_paths".to_owned(),
        owned(vec!["/tmp/meridian-received/design-assets".to_owned()]),
    );
    dict.insert("link_url".to_owned(), owned(String::new()));
    dict.insert("link_text".to_owned(), owned(String::new()));
    dict.insert("error".to_owned(), owned(String::new()));
    dict.insert("created_at".to_owned(), owned(200_u64));
    dict.insert("updated_at".to_owned(), owned(201_u64));
    dict
}

#[test]
fn disabled_shelf_stays_dormant_for_drag_hover_incoming_and_toggle() {
    let mut machine = ShelfStateMachine::new(ShelfConfig::default());
    assert!(!machine.is_open());

    let drag = machine.sensor_drag_enter();
    assert!(!drag.changed);
    assert!(!machine.is_open());

    let hover = machine.sensor_hover(true);
    assert_eq!(hover.timers, Vec::new());
    assert!(!machine.is_open());

    let incoming = machine.incoming_activity();
    assert!(!incoming.changed);
    assert_eq!(machine.queued_incoming(), 0);

    let toggle = machine.toggle();
    assert!(!toggle.changed);
    assert!(!machine.is_open());
}

#[test]
fn drag_enter_reveals_immediately_even_when_hover_edge_is_disabled() {
    let mut cfg = enabled_config();
    cfg.hover_edge = false;
    let mut machine = ShelfStateMachine::new(cfg);

    let hover = machine.sensor_hover(true);
    assert_eq!(hover.timers, Vec::new());
    assert!(!machine.is_open());

    let drag = machine.sensor_drag_enter();
    assert!(drag.changed);
    assert!(drag.opened);
    assert!(machine.is_open());
    assert!(
        drag.timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
}

#[test]
fn hover_dwell_drag_and_incoming_auto_hide_without_plate_hold() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.sensor_hover(true);
    let opened = machine.dwell_elapsed();
    assert!(opened.opened);
    assert!(
        opened
            .timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    assert!(!machine.is_held_open());
    let closed = machine.hide_grace_elapsed();
    assert!(closed.changed && !machine.is_open());

    let drag = machine.sensor_drag_enter();
    assert!(
        drag.timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    let entered = machine.set_plate_hovered(true);
    assert!(entered.timers.contains(&ShelfTimer::CancelHideGrace));
    machine.hide_grace_elapsed();
    assert!(machine.is_open());
    let left = machine.set_plate_hovered(false);
    assert!(
        left.timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    machine.hide_grace_elapsed();
    assert!(!machine.is_open());

    let incoming = machine.incoming_activity();
    assert!(
        incoming
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    machine.hide_grace_elapsed();
    assert!(!machine.is_open());

    machine.set_has_pending_ask(true);
    let ask_incoming = machine.incoming_activity();
    assert!(ask_incoming.timers.contains(&ShelfTimer::CancelHideGrace));
    machine.hide_grace_elapsed();
    assert!(machine.is_open());
    let ask_done = machine.set_has_pending_ask(false);
    assert!(
        ask_done
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    machine.hide_grace_elapsed();
    assert!(!machine.is_open());
}

#[test]
fn plain_hover_waits_for_dwell_and_cancels_on_early_leave() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    let enter = machine.sensor_hover(true);
    assert!(!machine.is_open());
    assert_eq!(
        enter.timers,
        vec![ShelfTimer::Dwell(Duration::from_millis(250))]
    );

    let leave = machine.sensor_hover(false);
    assert!(leave.timers.contains(&ShelfTimer::CancelDwell));
    let late_fire = machine.dwell_elapsed();
    assert!(!late_fire.changed);
    assert!(!machine.is_open());

    let reenter = machine.sensor_hover(true);
    assert_eq!(
        reenter.timers,
        vec![ShelfTimer::Dwell(Duration::from_millis(250))]
    );
    let elapsed = machine.dwell_elapsed();
    assert!(elapsed.changed);
    assert!(machine.is_open());
}

#[test]
fn zero_ms_dwell_reveals_immediately_on_hover() {
    let mut cfg = enabled_config();
    cfg.dwell_ms = 0;
    let mut machine = ShelfStateMachine::new(cfg);
    let enter = machine.sensor_hover(true);
    assert!(enter.changed);
    assert!(machine.is_open());
}

#[test]
fn hover_dwell_is_suppressed_by_fullscreen_bar_menu_window_drag_and_lock() {
    let cases = [
        ShelfSuppression {
            fullscreen: true,
            ..ShelfSuppression::default()
        },
        ShelfSuppression {
            bar_menu_open: true,
            ..ShelfSuppression::default()
        },
        ShelfSuppression {
            window_drag_active: true,
            ..ShelfSuppression::default()
        },
        ShelfSuppression {
            overview: true,
            ..ShelfSuppression::default()
        },
        ShelfSuppression {
            locked: true,
            ..ShelfSuppression::default()
        },
    ];
    for suppression in cases {
        let mut machine = ShelfStateMachine::new(enabled_config());
        machine.set_suppression(suppression);
        let enter = machine.sensor_hover(true);
        assert!(
            enter.timers.is_empty() && !machine.is_open(),
            "hover dwell must stay suppressed for {suppression:?}"
        );
    }
}

#[test]
fn overview_suppresses_shelf_auto_show_toggle_and_closes_open_shelf() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.open();
    assert!(machine.is_open());

    let entered = machine.set_suppression(ShelfSuppression {
        overview: true,
        ..ShelfSuppression::default()
    });
    assert!(entered.changed);
    assert!(!machine.is_open());

    assert!(!machine.toggle().changed && !machine.is_open());
    assert!(!machine.open().changed && !machine.is_open());
    assert!(!machine.sensor_drag_enter().changed && !machine.is_open());

    let incoming = machine.incoming_activity();
    assert!(incoming.changed);
    assert!(!machine.is_open());
    assert_eq!(machine.queued_incoming(), 1);

    let exited = machine.set_suppression(ShelfSuppression::default());
    assert!(exited.changed);
    assert!(machine.is_open());
    assert_eq!(machine.queued_incoming(), 0);
}

#[test]
fn explicit_fullscreen_toggle_stays_open_across_unrelated_suppression_updates() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.set_suppression(ShelfSuppression {
        fullscreen: true,
        ..ShelfSuppression::default()
    });
    let opened = machine.toggle();
    assert!(opened.opened && machine.is_open());

    // An unrelated suppression change while still fullscreen keeps the explicitly toggled shelf open.
    machine.set_suppression(ShelfSuppression {
        fullscreen: true,
        dnd: true,
        ..ShelfSuppression::default()
    });
    assert!(machine.is_open());

    // Entering fullscreen from desktop still closes an open shelf.
    machine.set_suppression(ShelfSuppression::default());
    machine.open();
    assert!(machine.is_open());
    let closed = machine.set_suppression(ShelfSuppression {
        fullscreen: true,
        ..ShelfSuppression::default()
    });
    assert!(closed.changed && !machine.is_open());
}

#[test]
fn incoming_activity_auto_shows_or_queues_under_fullscreen_dnd_and_lock() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.set_suppression(ShelfSuppression {
        fullscreen: true,
        ..ShelfSuppression::default()
    });
    let queued = machine.incoming_activity();
    assert!(queued.changed);
    assert!(!machine.is_open());
    assert_eq!(machine.queued_incoming(), 1);

    // Switching to DND keeps the item queued until both suppressions clear.
    machine.set_suppression(ShelfSuppression {
        dnd: true,
        ..ShelfSuppression::default()
    });
    assert!(!machine.is_open());
    assert_eq!(machine.queued_incoming(), 1);

    // Locking also keeps the queue intact without revealing.
    machine.set_suppression(ShelfSuppression {
        locked: true,
        ..ShelfSuppression::default()
    });
    assert!(!machine.is_open());

    // Once fullscreen, DND, and lock are all clear, the shelf reveals and drains queue.
    let cleared = machine.set_suppression(ShelfSuppression::default());
    assert!(cleared.changed);
    assert!(machine.is_open());
    assert_eq!(machine.queued_incoming(), 0);
}

#[test]
fn auto_hide_grace_holds_while_hovered_dragging_menu_open_or_awaiting_ask() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.sensor_drag_enter();
    assert!(machine.is_open());

    machine.set_plate_hovered(true);
    let left = machine.set_plate_hovered(false);
    assert!(
        left.timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );

    // Context menu holds the shelf open even if grace elapses.
    machine.set_context_menu_open(true);
    machine.hide_grace_elapsed();
    assert!(machine.is_open());
    machine.set_context_menu_open(false);

    // Dragging a tile out holds it open.
    machine.set_dragging_out(true);
    machine.hide_grace_elapsed();
    assert!(machine.is_open());
    machine.set_dragging_out(false);

    // Pending Ask / pairing holds it open.
    machine.set_has_pending_ask(true);
    machine.hide_grace_elapsed();
    assert!(machine.is_open());

    // Resolving pending Ask schedules grace and lets elapsed close the shelf.
    let resolved = machine.set_has_pending_ask(false);
    assert!(
        resolved
            .timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    let closed = machine.hide_grace_elapsed();
    assert!(closed.changed);
    assert!(!machine.is_open());
}

fn assert_no_hide_grace(timers: &[ShelfTimer], context: &str) {
    assert!(
        !timers
            .iter()
            .any(|timer| matches!(timer, ShelfTimer::HideGrace(_))),
        "unexpected HideGrace timer during {context}: {timers:?}"
    );
}

fn assert_manual_shelf_never_auto_hides(machine: &mut ShelfStateMachine) {
    assert!(machine.is_open());

    let tick = machine.set_has_pending_ask(false);
    assert_no_hide_grace(&tick.timers, "set_has_pending_ask(false)");

    machine.set_has_pending_ask(true);
    let ask_cleared = machine.set_has_pending_ask(false);
    assert_no_hide_grace(&ask_cleared.timers, "set_has_pending_ask(true -> false)");

    machine.set_context_menu_open(true);
    let menu_closed = machine.set_context_menu_open(false);
    assert_no_hide_grace(&menu_closed.timers, "set_context_menu_open(true -> false)");

    machine.set_plate_hovered(true);
    let hover_left = machine.set_plate_hovered(false);
    assert_no_hide_grace(&hover_left.timers, "set_plate_hovered(true -> false)");

    machine.set_dragging_out(true);
    let drag_done = machine.set_dragging_out(false);
    assert_no_hide_grace(&drag_done.timers, "set_dragging_out(true -> false)");

    machine.set_plate_drag_over(true);
    let drop_left = machine.set_plate_drag_over(false);
    assert_no_hide_grace(&drop_left.timers, "set_plate_drag_over(true -> false)");

    let sensor_left = machine.sensor_drag_leave();
    assert_no_hide_grace(&sensor_left.timers, "sensor_drag_leave()");

    let incoming = machine.incoming_activity();
    assert_no_hide_grace(&incoming.timers, "incoming_activity() while manually open");

    machine.set_plate_hovered(true);
    let post_incoming_leave = machine.set_plate_hovered(false);
    assert_no_hide_grace(
        &post_incoming_leave.timers,
        "set_plate_hovered(false) after incoming_activity()",
    );

    let spurious = machine.hide_grace_elapsed();
    assert!(!spurious.changed);
    assert!(machine.is_open());
}

#[test]
fn manual_open_and_toggle_do_not_auto_hide_on_hold_changes_or_incoming() {
    let mut toggled = ShelfStateMachine::new(enabled_config());
    let opened = toggled.toggle();
    assert!(opened.opened);
    assert_no_hide_grace(&opened.timers, "toggle() open");
    assert_manual_shelf_never_auto_hides(&mut toggled);
    let closed = toggled.toggle();
    assert!(closed.changed && !toggled.is_open());

    let mut opened_explicit = ShelfStateMachine::new(enabled_config());
    let opened = opened_explicit.open();
    assert!(opened.opened);
    assert_no_hide_grace(&opened.timers, "open()");
    assert_manual_shelf_never_auto_hides(&mut opened_explicit);
    let closed = opened_explicit.close();
    assert!(closed.changed && !opened_explicit.is_open());
}

#[test]
fn incoming_activity_uses_longer_hide_grace_and_open_pins_shelf() {
    assert_eq!(INCOMING_AUTO_HIDE_GRACE, Duration::from_secs(5));
    assert!(INCOMING_AUTO_HIDE_GRACE > AUTO_HIDE_GRACE);

    let mut machine = ShelfStateMachine::new(enabled_config());
    let incoming = machine.incoming_activity();
    assert!(incoming.opened && machine.is_open());
    assert!(
        incoming
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );

    // Unrelated state sync ticks where pending ask stays false do not reset the timer.
    let noop_tick = machine.set_has_pending_ask(false);
    assert_eq!(noop_tick.timers, Vec::new());

    // Releasing holds while auto-shown by incoming activity keeps the 5 s grace.
    let menu_open = machine.set_context_menu_open(true);
    assert!(menu_open.timers.contains(&ShelfTimer::CancelHideGrace));
    let menu_closed = machine.set_context_menu_open(false);
    assert!(
        menu_closed
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );

    let dragging = machine.set_dragging_out(true);
    assert!(dragging.timers.contains(&ShelfTimer::CancelHideGrace));
    let drag_end = machine.set_dragging_out(false);
    assert!(
        drag_end
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );

    // Explicit open() while auto-shown pins the shelf and cancels hide grace.
    let pinned = machine.open();
    assert!(pinned.timers.contains(&ShelfTimer::CancelHideGrace));
    assert_no_hide_grace(&pinned.timers, "open() pinning auto-shown shelf");
    assert_manual_shelf_never_auto_hides(&mut machine);
    machine.close();
    assert!(!machine.is_open());
}

#[test]
fn queued_and_mid_hover_incoming_activity_use_incoming_hide_grace() {
    let mut machine = ShelfStateMachine::new(enabled_config());

    // Queued incoming activity revealed after suppression clears also gets the 5 s grace.
    machine.set_suppression(ShelfSuppression {
        dnd: true,
        ..ShelfSuppression::default()
    });
    machine.incoming_activity();
    assert!(!machine.is_open());
    let drained = machine.set_suppression(ShelfSuppression::default());
    assert!(drained.opened && machine.is_open());
    assert!(
        drained
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    machine.hide_grace_elapsed();
    assert!(!machine.is_open());

    // Incoming activity arriving during a pointer hover reveal extends the active grace,
    // and closing resets the next hover reveal back to AUTO_HIDE_GRACE.
    machine.sensor_hover(true);
    let hover_open = machine.dwell_elapsed();
    assert!(
        hover_open
            .timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    let extended = machine.incoming_activity();
    assert!(
        extended
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    machine.close();

    machine.sensor_hover(true);
    let next_hover = machine.dwell_elapsed();
    assert!(
        next_hover
            .timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
}

#[test]
fn touch_interaction_pins_auto_shown_unhovered_shelf_and_ignores_noop_states() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    assert_eq!(machine.touch_interacted().timers, Vec::new());

    let incoming = machine.incoming_activity();
    assert!(
        incoming
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    let pinned = machine.touch_interacted();
    assert!(!pinned.changed && !pinned.opened);
    assert_eq!(pinned.timers, vec![ShelfTimer::CancelHideGrace]);
    assert_eq!(machine.touch_interacted().timers, Vec::new());
    assert_manual_shelf_never_auto_hides(&mut machine);
    machine.close();
    assert!(!machine.is_open());

    machine.sensor_hover(true);
    let hovered = machine.dwell_elapsed();
    assert!(
        hovered
            .timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    let hover_pinned = machine.touch_interacted();
    assert_eq!(hover_pinned.timers, vec![ShelfTimer::CancelHideGrace]);
    let late = machine.hide_grace_elapsed();
    assert!(!late.changed && machine.is_open());
    let suppressed = machine.set_suppression(ShelfSuppression {
        overview: true,
        ..ShelfSuppression::default()
    });
    assert!(suppressed.changed && !machine.is_open());
}

#[test]
fn hovered_pointer_interaction_preserves_auto_hide_grace_until_pointer_leaves() {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.sensor_hover(true);
    let opened = machine.dwell_elapsed();
    assert!(
        opened
            .timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );

    let entered = machine.set_plate_hovered(true);
    assert!(entered.timers.contains(&ShelfTimer::CancelHideGrace));
    let pointer_click = machine.touch_interacted();
    assert!(!pointer_click.changed && pointer_click.timers.is_empty());

    let left = machine.set_plate_hovered(false);
    assert!(
        left.timers
            .contains(&ShelfTimer::HideGrace(AUTO_HIDE_GRACE))
    );
    let closed = machine.hide_grace_elapsed();
    assert!(closed.changed && !machine.is_open());

    let incoming = machine.incoming_activity();
    assert!(
        incoming
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    machine.set_plate_hovered(true);
    assert_eq!(machine.touch_interacted().timers, Vec::new());
    let left_incoming = machine.set_plate_hovered(false);
    assert!(
        left_incoming
            .timers
            .contains(&ShelfTimer::HideGrace(INCOMING_AUTO_HIDE_GRACE))
    );
    assert!(machine.hide_grace_elapsed().changed && !machine.is_open());
}

#[test]
fn paired_device_parsing_sorts_online_first_and_selects_transport_tags() {
    let parsed = parse_paired_devices(vec![
        device_dict("d3", "phone", false, "", &["192.168.1.90"], &[]),
        device_dict(
            "d2",
            "work-laptop",
            true,
            "tailscale",
            &["192.168.1.77"],
            &["100.84.19.12"],
        ),
        device_dict("d1", "alpha", true, "lan", &["192.168.1.42"], &[]),
    ]);
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed[0].name, "alpha");
    assert_eq!(parsed[0].transport, TransportKind::Lan);
    assert_eq!(parsed[0].transport.tag(), "LAN");
    assert_eq!(parsed[0].primary_address(), Some("192.168.1.42"));

    assert_eq!(parsed[1].name, "work-laptop");
    assert_eq!(parsed[1].transport, TransportKind::Tailscale);
    assert_eq!(parsed[1].transport.tag(), "TS");
    assert_eq!(parsed[1].primary_address(), Some("100.84.19.12"));

    assert_eq!(parsed[2].name, "phone");
    assert_eq!(parsed[2].transport, TransportKind::Offline);
    assert_eq!(parsed[2].transport.tag(), "OFF");

    let light = meridian_toolkit::style::Style::new(meridian_toolkit::style::Choices {
        scheme: meridian_toolkit::style::Scheme::Light,
        ..meridian_toolkit::style::Choices::default()
    });
    let dark = meridian_toolkit::style::Style::new(meridian_toolkit::style::Choices {
        scheme: meridian_toolkit::style::Scheme::Dark,
        ..meridian_toolkit::style::Choices::default()
    });
    let light_ts = super::menus::tailscale_text_color(&light);
    let dark_ts = super::menus::tailscale_text_color(&dark);
    assert!(
        meridian_toolkit::style::contrast_ratio(light_ts, light.card.background) >= 4.5,
        "Tailscale tag in Light mode must meet WCAG AA contrast"
    );
    assert!(
        meridian_toolkit::style::contrast_ratio(dark_ts, dark.card.background) >= 4.5,
        "Tailscale tag in Dark mode must meet WCAG AA contrast"
    );
}

#[test]
fn transfer_parsing_summary_and_incoming_detection_work() {
    let mut link = transfer_dict(
        "t-link",
        "d2",
        "work-laptop",
        "incoming",
        "link",
        "Connectivity Spec",
        "done",
    );
    link.insert(
        "link_url".to_owned(),
        owned("https://meridian.local/docs/connectivity".to_owned()),
    );
    link.insert("saved_paths".to_owned(), owned(Vec::<String>::new()));
    link.insert("created_at".to_owned(), owned(300_u64));

    let running = transfer_dict(
        "t-run",
        "d1",
        "workstation",
        "incoming",
        "folder",
        "design-assets",
        "running",
    );
    let ask = transfer_dict(
        "t-ask",
        "d2",
        "work-laptop",
        "incoming",
        "files",
        "mockup.png",
        "pending-approval",
    );
    let parsed = parse_transfers(vec![running, ask, link]);
    assert_eq!(parsed[0].id, "t-link");
    assert!(parsed[0].is_draggable());
    assert_eq!(parsed[0].kind, TransferKind::Link);

    let snapshot = ConnectSnapshot {
        enabled: true,
        available: true,
        locked: false,
        devices: vec![PairedDeviceInfo {
            id: "d1".to_owned(),
            name: "workstation".to_owned(),
            kind: "desktop".to_owned(),
            lan_addresses: vec!["192.168.1.42".to_owned()],
            tailscale_addresses: Vec::new(),
            last_seen: 0,
            file_sharing: "auto-accept".to_owned(),
            clipboard: "both".to_owned(),
            allow_streaming: false,
            online: true,
            transport: TransportKind::Lan,
        }],
        transfers: parsed.clone(),
    };
    let dismissed = HashSet::new();
    let summary = summarize(&snapshot, &dismissed);
    assert_eq!(summary.online_devices, 1);
    assert_eq!(summary.active_count, 1);
    assert_eq!(summary.ask_count, 1);
    assert_eq!(summary.done_count, 1);
    assert!((summary.progress - 0.5).abs() < 0.01);

    // Initial seed never triggers incoming auto-show; a newly arriving incoming item does.
    let mut seen = HashMap::new();
    assert!(!merge_incoming_transfer_ids(&mut seen, &parsed[1..], false));
    assert!(merge_incoming_transfer_ids(&mut seen, &parsed, true));
    assert!(!merge_incoming_transfer_ids(&mut seen, &parsed, true));
}

#[test]
fn transfer_formatting_covers_bytes_speed_eta_folder_counts_and_paths() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(48 * 1024), "48 KB");
    assert_eq!(format_bytes(12_897_484), "12.3 MB");
    assert_eq!(format_bytes(2_147_483_648), "2.00 GB");

    assert_eq!(format_speed(0), "0 KB/s");
    assert_eq!(format_speed(640 * 1024), "640 KB/s");
    assert_eq!(format_speed(5 * 1024 * 1024 + 200 * 1024), "5.2 MB/s");
    assert_eq!(format_speed(44 * 1024 * 1024), "44 MB/s");

    assert_ne!(format_eta(None), "");
    assert!(format_eta(Some(18)).contains("18"));
    assert!(format_eta(Some(125)).contains('2'));
    assert!(format_eta(Some(125)).contains('5'));

    let home = meridian_dirs::home();
    let saved = home.join("Downloads/Meridian/photo.png");
    assert_eq!(format_saved_path(&saved), "~/Downloads/Meridian/photo.png");
    assert_eq!(
        format_saved_path(Path::new("/var/tmp/file.bin")),
        "/var/tmp/file.bin"
    );

    let folder_done = TransferInfo {
        id: "f1".to_owned(),
        peer_id: "d1".to_owned(),
        peer_name: "workstation".to_owned(),
        direction: TransferDirection::Incoming,
        kind: TransferKind::Folder,
        title: "design-assets".to_owned(),
        state: TransferState::Done,
        bytes_done: 128 * 1024 * 1024,
        bytes_total: 128 * 1024 * 1024,
        files_done: 42,
        files_total: 42,
        speed_bps: 0,
        eta_secs: None,
        saved_paths: vec![PathBuf::from("/tmp/design-assets")],
        link_url: None,
        link_text: None,
        error: None,
        created_at: 1,
        updated_at: 2,
    };
    let folder_meta = transfer_meta_line(&folder_done);
    assert!(folder_meta.contains("42"));
    assert!(folder_meta.contains("128 MB"));
}

#[test]
fn drop_parsers_extract_file_paths_and_links() {
    let uris = vec![
        "file:///tmp/report.pdf".to_owned(),
        "https://ignored.example/not-a-file".to_owned(),
        "file:///home/user/My%20Photos".to_owned(),
    ];
    let paths = parse_drop_uris(&uris);
    assert_eq!(
        paths,
        vec![
            PathBuf::from("/tmp/report.pdf"),
            PathBuf::from("/home/user/My Photos"),
        ]
    );
    assert_eq!(
        extract_drop_link("  https://meridian.local/spec  "),
        Some(("https://meridian.local/spec".to_owned(), String::new()))
    );
    assert_eq!(
        extract_drop_link("http://example.org/path"),
        Some(("http://example.org/path".to_owned(), String::new()))
    );
    assert_eq!(
        extract_drop_link("ftp://files.example.org/archive.zip"),
        Some((
            String::new(),
            "ftp://files.example.org/archive.zip".to_owned()
        ))
    );
    assert_eq!(
        extract_drop_link("mailto:test@example.org"),
        Some((String::new(), "mailto:test@example.org".to_owned()))
    );
    assert_eq!(
        extract_drop_link("shared snippet"),
        Some((String::new(), "shared snippet".to_owned()))
    );
    assert_eq!(extract_drop_link("   "), None);

    assert!(is_http_url("https://example.org"));
    assert!(is_http_url("http://192.168.1.2:8080/a"));
    assert!(!is_http_url("file:///etc/passwd"));
    assert!(!is_http_url("javascript:alert(1)"));
    assert!(!is_http_url("ftp://example.org"));
    assert!(!is_http_url("mailto:a@b.c"));
    assert!(!is_http_url("https://example.org/\nfoo"));
}

#[test]
fn dock_transfers_bridge_maps_active_items_only_and_clears_finished_or_disabled() {
    let mut running = sample_transfer("t-run", "video.mkv", TransferState::Running, Vec::new());
    running.bytes_done = 500_000;
    running.bytes_total = 2_000_000;
    let ask = sample_transfer(
        "t-ask",
        "photo.png",
        TransferState::PendingApproval,
        Vec::new(),
    );
    let done = sample_transfer(
        "t-done",
        "done.pdf",
        TransferState::Done,
        vec![PathBuf::from("/tmp/done.pdf")],
    );
    let declined = sample_transfer("t-dec", "no.txt", TransferState::Declined, Vec::new());
    let canceled = sample_transfer("t-can", "stop.zip", TransferState::Canceled, Vec::new());
    let failed = sample_transfer("t-fail", "err.bin", TransferState::Failed, Vec::new());

    let mut snapshot = ConnectSnapshot {
        enabled: true,
        available: true,
        transfers: vec![running, ask, done, declined, canceled, failed],
        ..ConnectSnapshot::default()
    };

    let entries = active_dock_transfers(&snapshot);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].key.sender, INTERNAL_SENDER);
    assert_eq!(entries[0].key.id, "t-run");
    assert_eq!(entries[0].state, crate::transfers::TransferState::Running);
    assert_eq!(entries[0].progress, Some(0.25));
    assert!(entries[0].cancellable && entries[0].can_open && !entries[0].pausable);

    assert_eq!(entries[1].key.id, "t-ask");
    assert_eq!(entries[1].state, crate::transfers::TransferState::Waiting);
    assert_eq!(entries[1].progress, None);
    assert!(entries[1].cancellable && entries[1].can_open && !entries[1].pausable);

    assert_eq!(
        route_cancel(&snapshot, "t-ask"),
        Some(CancelDispatch::Deny("t-ask".to_owned()))
    );
    assert_eq!(
        route_cancel(&snapshot, "t-run"),
        Some(CancelDispatch::Cancel("t-run".to_owned()))
    );
    assert_eq!(route_cancel(&snapshot, "t-done"), None);

    // Leaving active state or disabling clears entries from Dock Transfers.
    let dock = crate::transfers::Transfers::detached();
    sync_into_dock(&dock, &snapshot);
    assert_eq!(dock.entries().len(), 2);

    snapshot.transfers[0].state = TransferState::Done;
    snapshot.transfers[1].state = TransferState::Failed;
    sync_into_dock(&dock, &snapshot);
    assert_eq!(dock.entries(), Vec::new());

    snapshot.transfers[0].state = TransferState::Running;
    sync_into_dock(&dock, &snapshot);
    assert_eq!(dock.entries().len(), 1);
    snapshot.enabled = false;
    sync_into_dock(&dock, &snapshot);
    assert_eq!(dock.entries(), Vec::new());

    snapshot.enabled = true;
    snapshot.available = false;
    sync_into_dock(&dock, &snapshot);
    assert_eq!(dock.entries(), Vec::new());
}

#[test]
fn dock_transfers_bridge_routes_open_to_shelf_and_cancel_by_state() {
    let _running = meridian_loop::Loop::new().expect("loop");
    let dock = crate::transfers::Transfers::detached();
    let client = ConnectClient::detached(true);
    let opened = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let opened_count = std::rc::Rc::clone(&opened);
    client.register_shelf_hook(move |cmd| {
        if matches!(cmd, ShelfCommand::Open(None)) {
            opened_count.set(opened_count.get() + 1);
        }
    });
    let sub = install_dock_bridge(&dock, &client);

    let ask = sample_transfer(
        "t-ask",
        "photo.png",
        TransferState::PendingApproval,
        Vec::new(),
    );
    let running = sample_transfer("t-run", "clip.mp4", TransferState::Running, Vec::new());
    client.set_test_snapshot(ConnectSnapshot {
        enabled: true,
        available: true,
        transfers: vec![ask, running],
        ..ConnectSnapshot::default()
    });
    assert_eq!(dock.entries().len(), 2);

    let key = crate::transfers::TransferKey {
        sender: INTERNAL_SENDER.to_owned(),
        id: "t-run".to_owned(),
    };
    dock.open(&key, "");
    assert_eq!(opened.get(), 1);

    // Clicking Cancel on an active internal entry dispatches without panicking.
    dock.cancel(&key);
    let ask_key = crate::transfers::TransferKey {
        sender: INTERNAL_SENDER.to_owned(),
        id: "t-ask".to_owned(),
    };
    dock.cancel(&ask_key);
    client.unsubscribe(sub);
}

#[test]
fn dock_transfers_bridge_falls_back_when_transfer_title_is_blank() {
    let mut blank_with_peer =
        sample_transfer("t-blank-peer", "   ", TransferState::Running, Vec::new());
    blank_with_peer.peer_name = "pipa".to_owned();

    let mut both_blank = sample_transfer(
        "t-blank-all",
        "",
        TransferState::PendingApproval,
        Vec::new(),
    );
    both_blank.peer_name = "  ".to_owned();

    let snapshot = ConnectSnapshot {
        enabled: true,
        available: true,
        transfers: vec![blank_with_peer, both_blank],
        ..ConnectSnapshot::default()
    };
    let entries = active_dock_transfers(&snapshot);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].title, "pipa");
    assert_eq!(
        entries[1].title,
        meridian_locale::tr!("connectivity-shelf-title")
    );
}

struct TileHarness {
    snapshot: ConnectSnapshot,
    accepted: Vec<String>,
    denied: Vec<String>,
}

impl meridian_toolkit::surface::Component for TileHarness {
    type Message = Message;

    fn update(&mut self, msg: Message) {
        match msg {
            Message::AcceptTransfer(id) => self.accepted.push(id),
            Message::DenyTransfer(id) => self.denied.push(id),
            _ => {}
        }
    }

    fn view(
        &self,
        _cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        let tiles: Vec<_> = self
            .snapshot
            .transfers
            .iter()
            .map(|transfer| {
                build_transfer_tile(
                    transfer,
                    &self.snapshot,
                    TileViewState {
                        has_finished: true,
                        ..TileViewState::default()
                    },
                )
            })
            .collect();
        vec![meridian_toolkit::surface::window(
            "shelf-tiles",
            meridian_toolkit::surface::WindowOptions::default(),
            meridian_toolkit::row(tiles).spacing(8.0),
        )]
    }
}

fn sample_transfer(
    id: &str,
    title: &str,
    state: TransferState,
    saved_paths: Vec<PathBuf>,
) -> TransferInfo {
    TransferInfo {
        id: id.to_owned(),
        peer_id: "d1".to_owned(),
        peer_name: "pipa".to_owned(),
        direction: TransferDirection::Incoming,
        kind: TransferKind::Files,
        title: title.to_owned(),
        state,
        bytes_done: u64::from(state == TransferState::Done) * 2_000_000,
        bytes_total: 2_000_000,
        files_done: u32::from(state == TransferState::Done),
        files_total: 1,
        speed_bps: 0,
        eta_secs: None,
        saved_paths,
        link_url: None,
        link_text: None,
        error: None,
        created_at: 1,
        updated_at: 1,
    }
}

#[test]
fn transfer_tiles_keep_uniform_height_and_show_only_icon_and_title() {
    let ask = sample_transfer(
        "t-ask",
        "mockup.png",
        TransferState::PendingApproval,
        Vec::new(),
    );
    let mut running = sample_transfer(
        "t-run",
        "archive.tar.gz",
        TransferState::Running,
        Vec::new(),
    );
    running.bytes_done = 1_000_000;
    running.speed_bps = 10_000_000;
    running.eta_secs = Some(12);
    let done = sample_transfer(
        "t-done",
        "slides.pdf",
        TransferState::Done,
        vec![PathBuf::from("/tmp/slides.pdf")],
    );
    let failed = sample_transfer("t-fail", "broken.bin", TransferState::Failed, Vec::new());
    let snapshot = ConnectSnapshot {
        enabled: true,
        available: true,
        locked: false,
        devices: vec![sample_device(true, "both")],
        transfers: vec![ask, running, done, failed],
    };
    let driver = meridian_toolkit::testing::Driver::with_size(524.0, 200.0, move |_| TileHarness {
        snapshot,
        accepted: Vec::new(),
        denied: Vec::new(),
    });
    let heights: Vec<f32> = ["t-ask", "t-run", "t-done", "t-fail"]
        .into_iter()
        .map(|id| {
            driver
                .drawn_background_of_key(("transfer-tile", id.to_owned()))
                .expect("drawn tile")
                .rect
                .height
        })
        .collect();
    assert!(
        heights
            .windows(2)
            .all(|pair| (pair[0] - pair[1]).abs() < 0.5),
        "all transfer tile states must share one height, got {heights:?}"
    );
    assert!(driver.shows("slides.pdf"));
    assert!(
        !driver.shows("pipa"),
        "peer name must live in hover popover, not on grid tile"
    );
    assert!(
        !driver.shows("2.0 MB"),
        "size metadata must live in hover popover, not on grid tile"
    );
}

struct ShelfCardHarness {
    snapshot: ConnectSnapshot,
    dismissed: HashSet<String>,
    drag_target: Option<DropTarget>,
    hovered_device: Option<String>,
    hovered_tile: Option<String>,
}

impl meridian_toolkit::surface::Component for ShelfCardHarness {
    type Message = Message;

    fn update(&mut self, _: Message) {}

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        use meridian_toolkit::{Align, WidgetLayout};
        let state = ShelfCardState {
            snapshot: &self.snapshot,
            dismissed: &self.dismissed,
            drag_target: self.drag_target.as_ref(),
            hovered_device: self.hovered_device.as_deref(),
            hovered_tile: self.hovered_tile.as_deref(),
            open_menu: None,
        };
        let card = build_shelf_card(&state, SHELF_WIDTH, meridian_motion::MotionStyle::DepthPeel)
            .align(Align::Start, Align::Start);
        vec![meridian_toolkit::surface::window(
            "shelf-card-probe",
            meridian_toolkit::surface::WindowOptions::default(),
            card,
        )]
    }
}

struct TilePopoverHost(TransferInfo, PairedDeviceInfo);

impl meridian_toolkit::surface::Component for TilePopoverHost {
    type Message = Message;

    fn update(&mut self, _: Message) {}

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        vec![meridian_toolkit::surface::window(
            "tile-pop",
            meridian_toolkit::surface::WindowOptions::default(),
            tile_hover_popover(&self.0, Some(&self.1)),
        )]
    }
}

fn measure_shelf_card(
    snapshot: ConnectSnapshot,
    drag_target: Option<DropTarget>,
    hovered_device: Option<&str>,
    hovered_tile: Option<&str>,
) -> (f32, f32, Option<f32>) {
    let driver =
        meridian_toolkit::testing::Driver::with_size(640.0, 420.0, move |_| ShelfCardHarness {
            snapshot,
            dismissed: HashSet::new(),
            drag_target,
            hovered_device: hovered_device.map(str::to_owned),
            hovered_tile: hovered_tile.map(str::to_owned),
        });
    let card = driver
        .drawn_background_of_key("shelf-card")
        .expect("drawn shelf card");
    let first_pill_w = driver
        .drawn_background_of_key(("device", "dev-0".to_owned()))
        .map(|rect| rect.rect.width);
    (card.rect.width, card.rect.height, first_pill_w)
}

fn make_long_devices(count: usize) -> Vec<PairedDeviceInfo> {
    (0..count)
        .map(|idx| PairedDeviceInfo {
            id: format!("dev-{idx}"),
            name: format!("Very-Long-Tablet-Device-Name-{idx}"),
            kind: "tablet".to_owned(),
            lan_addresses: vec![format!("192.168.1.{}", 20 + idx)],
            tailscale_addresses: Vec::new(),
            last_seen: 100,
            file_sharing: "ask".to_owned(),
            clipboard: "both".to_owned(),
            allow_streaming: false,
            online: true,
            transport: if idx % 2 == 0 {
                TransportKind::Lan
            } else {
                TransportKind::Tailscale
            },
        })
        .collect()
}

#[test]
fn shelf_card_size_stays_stable_across_hover_drag_progress_and_finished_states() {
    let (base_w, base_h, _) = measure_shelf_card(
        ConnectSnapshot {
            enabled: true,
            available: true,
            ..ConnectSnapshot::default()
        },
        None,
        None,
        None,
    );
    assert!((base_w - SHELF_WIDTH).abs() < 0.5, "base_w={base_w}");

    let six_devices = make_long_devices(6);
    let empty_six = ConnectSnapshot {
        enabled: true,
        available: true,
        devices: six_devices.clone(),
        ..ConnectSnapshot::default()
    };
    let (w_six, h_six, pill_rest_w) = measure_shelf_card(empty_six.clone(), None, None, None);
    assert!((w_six - base_w).abs() < 0.5 && (h_six - base_h).abs() < 0.5);

    let (w_drag_empty, h_drag_empty, _) =
        measure_shelf_card(empty_six.clone(), Some(DropTarget::EmptyGrid), None, None);
    assert!((w_drag_empty - base_w).abs() < 0.5 && (h_drag_empty - base_h).abs() < 0.5);

    let (w_hover_dev, h_hover_dev, pill_hover_w) =
        measure_shelf_card(empty_six.clone(), None, Some("dev-0"), None);
    assert!((w_hover_dev - base_w).abs() < 0.5 && (h_hover_dev - base_h).abs() < 0.5);

    let (w_drag_dev, h_drag_dev, pill_drag_w) = measure_shelf_card(
        empty_six,
        Some(DropTarget::Device("dev-0".to_owned())),
        None,
        None,
    );
    assert!((w_drag_dev - base_w).abs() < 0.5 && (h_drag_dev - base_h).abs() < 0.5);
    assert!(
        (pill_rest_w.unwrap() - pill_hover_w.unwrap()).abs() < 0.5
            && (pill_rest_w.unwrap() - pill_drag_w.unwrap()).abs() < 0.5,
        "device pill width must not jump across rest/hover/drag-over: {pill_rest_w:?} vs {pill_hover_w:?} vs {pill_drag_w:?}"
    );

    let ask = sample_transfer(
        "t-ask",
        "mockup.png",
        TransferState::PendingApproval,
        Vec::new(),
    );
    let mut running = sample_transfer(
        "t-run",
        "archive.tar.gz",
        TransferState::Running,
        Vec::new(),
    );
    running.bytes_done = 500_000;
    running.speed_bps = 12_000_000;
    running.eta_secs = Some(8);
    let done = sample_transfer(
        "t-done",
        "slides.pdf",
        TransferState::Done,
        vec![PathBuf::from("/tmp/slides.pdf")],
    );
    let failed = sample_transfer("t-fail", "broken.bin", TransferState::Failed, Vec::new());

    let (w_active, h_active, _) = measure_shelf_card(
        ConnectSnapshot {
            enabled: true,
            available: true,
            devices: six_devices.clone(),
            transfers: vec![ask.clone(), running.clone()],
            ..ConnectSnapshot::default()
        },
        None,
        None,
        None,
    );
    assert!((w_active - base_w).abs() < 0.5 && (h_active - base_h).abs() < 0.5);

    running.bytes_done = 1_980_000;
    let mixed = ConnectSnapshot {
        enabled: true,
        available: true,
        devices: six_devices,
        transfers: vec![ask, running, done.clone(), failed],
        ..ConnectSnapshot::default()
    };
    let (w_mixed, h_mixed, _) = measure_shelf_card(mixed.clone(), None, None, None);
    assert!((w_mixed - base_w).abs() < 0.5 && (h_mixed - base_h).abs() < 0.5);

    let (w_tile_hover, h_tile_hover, _) = measure_shelf_card(mixed, None, None, Some("t-done"));
    assert!((w_tile_hover - base_w).abs() < 0.5 && (h_tile_hover - base_h).abs() < 0.5);

    let pop_driver = meridian_toolkit::testing::Driver::with_size(360.0, 220.0, |_| {
        TilePopoverHost(done, sample_device(true, "both"))
    });
    assert!(pop_driver.shows("slides.pdf"));
    assert!(pop_driver.shows("pipa · LAN"));
    assert!(pop_driver.shows("1.9 MB"));
    assert!(pop_driver.shows(&meridian_locale::tr!("connectivity-shelf-drag-hint")));
}

#[test]
fn pending_ask_tile_renders_accept_and_deny_buttons_while_completed_tiles_do_not() {
    let ask = sample_transfer(
        "t-ask",
        "mockup.png",
        TransferState::PendingApproval,
        Vec::new(),
    );
    let done = sample_transfer(
        "t-done",
        "slides.pdf",
        TransferState::Done,
        vec![PathBuf::from("/tmp/slides.pdf")],
    );
    let snapshot = ConnectSnapshot {
        enabled: true,
        available: true,
        locked: false,
        devices: Vec::new(),
        transfers: vec![ask, done],
    };
    let mut driver =
        meridian_toolkit::testing::Driver::with_size(420.0, 140.0, move |_| TileHarness {
            snapshot,
            accepted: Vec::new(),
            denied: Vec::new(),
        });
    assert!(
        driver
            .drawn_background_of_key(("accept", "t-ask".to_owned()))
            .is_some()
    );
    assert!(
        driver
            .drawn_background_of_key(("deny", "t-ask".to_owned()))
            .is_some()
    );
    assert!(
        driver
            .drawn_background_of_key(("accept", "t-done".to_owned()))
            .is_none()
    );
    assert!(
        driver
            .drawn_background_of_key(("deny", "t-done".to_owned()))
            .is_none()
    );

    driver.press_key(("accept", "t-ask".to_owned()));
    assert_eq!(
        driver.with(|s| s.accepted.clone()),
        vec!["t-ask".to_owned()]
    );
    driver.press_key(("deny", "t-ask".to_owned()));
    assert_eq!(driver.with(|s| s.denied.clone()), vec!["t-ask".to_owned()]);
}

fn start_mock_connect_service(address: &str) -> meridian_testing::Service {
    let introspection = format!(
        r#"<interface name="{INTERFACE_NAME}">
            <property name="Locked" type="b" access="read"/>
            <method name="ListPairedDevices"><arg type="aa{{sv}}" direction="out"/></method>
            <method name="ListTransfers"><arg type="aa{{sv}}" direction="out"/></method>
        </interface>"#
    );
    let device_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let devices_reply = vec![device_dict(
        "d1",
        "workstation",
        true,
        "lan",
        &["192.168.1.42"],
        &[],
    )];
    let paired_devices_reply = vec![
        device_dict("d1", "workstation", true, "lan", &["192.168.1.42"], &[]),
        device_dict("d2", "pipa", true, "lan", &["192.168.1.43"], &[]),
    ];
    let transfers_reply = vec![transfer_dict(
        "t1",
        "d1",
        "workstation",
        "incoming",
        "folder",
        "design-assets",
        "running",
    )];
    meridian_testing::Service::builder(BUS_NAME)
        .object_with_properties(
            OBJECT_PATH,
            &introspection,
            [("Locked", meridian_testing::value(false))],
            move |call, _| match call.method.as_str() {
                "ListPairedDevices" => {
                    let count = device_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let reply = if count == 0 {
                        devices_reply.clone()
                    } else {
                        paired_devices_reply.clone()
                    };
                    Ok(meridian_testing::Reply::with((reply,)))
                }
                "ListTransfers" => Ok(meridian_testing::Reply::with((transfers_reply.clone(),))),
                other => Err((
                    "org.freedesktop.DBus.Error.UnknownMethod".to_owned(),
                    format!("unknown {other}"),
                )),
            },
        )
        .start(address)
}

#[test]
fn connect_client_reads_devices_and_transfers_and_ignores_pairing_requests() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let _service = start_mock_connect_service(bus.address());

    let mut running = meridian_loop::Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let client = ConnectClient::detached(true);
    let notices = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_notices = std::rc::Rc::clone(&notices);
    let _sub = client.subscribe(move |notice| seen_notices.borrow_mut().push(notice));
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = std::rc::Rc::clone(&done);
    let synced_client = std::rc::Rc::clone(&client);
    let signal_notices = std::rc::Rc::clone(&notices);
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("bus connection");
        synced_client.sync_from(&connection).await;
        signal_notices.borrow_mut().clear();

        let requested = zbus::Message::signal(OBJECT_PATH, INTERFACE_NAME, "PairingStateChanged")
            .build(&("s1", "requested", "pipa"))
            .expect("requested signal");
        synced_client
            .dispatch_test_signal(&connection, &requested)
            .await;
        assert!(
            signal_notices.borrow().is_empty(),
            "pairing requests must be handled in Settings, not wake the Connectivity Shelf"
        );

        let paired = zbus::Message::signal(OBJECT_PATH, INTERFACE_NAME, "PairingStateChanged")
            .build(&("s1", "paired", "pipa"))
            .expect("paired signal");
        synced_client
            .dispatch_test_signal(&connection, &paired)
            .await;
        finished.set(true);
    });
    running.turn_until(|| done.get());

    let snapshot = client.snapshot();
    assert!(snapshot.available);
    assert!(!snapshot.locked);
    assert_eq!(snapshot.devices.len(), 2);
    assert!(snapshot.devices.iter().any(|device| device.name == "pipa"));
    assert_eq!(snapshot.transfers.len(), 1);
    assert_eq!(snapshot.transfers[0].title, "design-assets");
    assert!(
        !notices.borrow().contains(&ConnectNotice::IncomingTransfer),
        "pairing completion must refresh devices without triggering incoming transfer auto-show"
    );
}

#[test]
fn connectivity_shelf_fluent_keys_have_all_locale_parity() {
    const LOCALES: &[&str] = &[
        "de", "es", "fr", "it", "ja", "ko", "pl", "pt-BR", "ru", "uk", "zh-CN",
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locale");
    let en = parse_connectivity_keys(&root.join("en-US/meridian.ftl"));
    assert!(
        en.len() >= 45,
        "expected Connectivity Shelf keys in en-US catalog, found {}",
        en.len()
    );
    for locale in LOCALES {
        let translated = parse_connectivity_keys(&root.join(format!("{locale}/meridian.ftl")));
        assert_eq!(
            en, translated,
            "{locale} catalog must match en-US connectivity-shelf keys and variables"
        );
    }
}

#[derive(Clone)]
enum BarHarnessMsg {
    ClockClicked,
    ClockSecondary,
    EdgePointer(Option<(f32, f32)>),
    EdgeDragEnter,
    EdgeDragLeave,
    EdgeDrop,
}

struct BarEdgeHarness {
    clock_clicks: usize,
    clock_secondary: usize,
    edge_events: Vec<bool>,
    drag_enters: usize,
}

impl meridian_toolkit::surface::Component for BarEdgeHarness {
    type Message = BarHarnessMsg;

    fn update(&mut self, msg: BarHarnessMsg) {
        match msg {
            BarHarnessMsg::ClockClicked => self.clock_clicks += 1,
            BarHarnessMsg::ClockSecondary => self.clock_secondary += 1,
            BarHarnessMsg::EdgePointer(at) => {
                self.edge_events
                    .push(at.is_some_and(|(x, y)| in_top_center_edge(1000.0, 0.0, x, y)));
            }
            BarHarnessMsg::EdgeDragEnter => self.drag_enters += 1,
            BarHarnessMsg::EdgeDragLeave | BarHarnessMsg::EdgeDrop => {}
        }
    }

    fn view(
        &self,
        _cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<BarHarnessMsg>> {
        use meridian_toolkit::{Align, WidgetInput, WidgetLayout, label, overlay};
        let clock = overlay![label("12:00").align(Align::Center, Align::Center)]
            .min_size(120.0, 32.0)
            .align(Align::Center, Align::Center)
            .on_press(BarHarnessMsg::ClockClicked)
            .on_secondary_press(|_, _| BarHarnessMsg::ClockSecondary)
            .touch_hit_slop(44.0);
        let bar = overlay![clock].min_size(1000.0, 32.0);
        let bar = crate::bar::connectivity::attach_edge_sensor(
            bar.into(),
            1000.0,
            BarHarnessMsg::EdgePointer,
            || BarHarnessMsg::EdgeDragEnter,
            || BarHarnessMsg::EdgeDragLeave,
            |_| BarHarnessMsg::EdgeDrop,
        );
        vec![meridian_toolkit::surface::window(
            "bar-sensor",
            meridian_toolkit::surface::WindowOptions::default(),
            bar,
        )]
    }
}

#[test]
fn panel_edge_sensor_preserves_clock_clicks_and_tracks_center_edge_hover() {
    let mut driver =
        meridian_toolkit::testing::Driver::with_size(1000.0, 32.0, |_| BarEdgeHarness {
            clock_clicks: 0,
            clock_secondary: 0,
            edge_events: Vec::new(),
            drag_enters: 0,
        });
    // Clicking and secondary-clicking at y = 1.0 over the centered Clock must reach the Clock.
    driver.click_at(500.0, 1.0);
    driver.secondary_click_at(500.0, 1.0);
    assert_eq!(driver.with(|s| s.clock_clicks), 1);
    assert_eq!(driver.with(|s| s.clock_secondary), 1);

    // Moving across the top-center strip tracks edge enter and leave without eating clicks.
    driver.pointer_move(500.0, 1.0);
    driver.pointer_move(500.0, 12.0);
    driver.pointer_move(40.0, 1.0);
    driver.pointer_leave();
    let seen = driver.with(|s| s.edge_events.clone());
    assert!(seen.contains(&true));
    assert_eq!(seen.last(), Some(&false));

    assert!(in_top_center_edge(1000.0, 0.0, 500.0, 2.0));
    assert!(!in_top_center_edge(1000.0, 0.0, 500.0, 5.0));
    assert!(!in_top_center_edge(1000.0, 0.0, 100.0, 1.0));
    let floating_offset = crate::bar::connectivity::edge_top_offset(crate::edge::Look::Floating);
    let floating_bar_offset =
        crate::bar::connectivity::edge_top_offset(crate::edge::Look::FloatingBar);
    assert!((floating_offset - 4.0).abs() < f32::EPSILON);
    assert!((floating_bar_offset - 4.0).abs() < f32::EPSILON);
    assert!(
        crate::bar::connectivity::edge_top_offset(crate::edge::Look::Transparent).abs()
            < f32::EPSILON
    );
    assert!(in_top_center_edge(1000.0, floating_offset, 500.0, 5.0));
    assert!(in_top_center_drag(1000.0, 500.0));
    assert!(!in_top_center_drag(1000.0, 120.0));
}

struct DeviceMenuHarness {
    device: PairedDeviceInfo,
    actions: Vec<MenuAction>,
}

impl meridian_toolkit::surface::Component for DeviceMenuHarness {
    type Message = Message;

    fn update(&mut self, msg: Message) {
        if let Message::MenuAction(action) = msg {
            self.actions.push(action);
        }
    }

    fn view(
        &self,
        _cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        vec![meridian_toolkit::surface::window(
            "device-menu",
            meridian_toolkit::surface::WindowOptions::default(),
            device_context_menu(&self.device),
        )]
    }
}

fn sample_device(online: bool, clipboard: &str) -> PairedDeviceInfo {
    PairedDeviceInfo {
        id: "dev-1".to_owned(),
        name: "pipa".to_owned(),
        kind: "tablet".to_owned(),
        lan_addresses: vec!["192.168.1.20".to_owned()],
        tailscale_addresses: Vec::new(),
        last_seen: 100,
        file_sharing: "ask".to_owned(),
        clipboard: clipboard.to_owned(),
        allow_streaming: false,
        online,
        transport: if online {
            TransportKind::Lan
        } else {
            TransportKind::Offline
        },
    }
}

#[test]
fn device_context_menu_offers_send_files_and_gates_send_clipboard_by_policy() {
    assert!(!sample_device(true, "off").can_send_clipboard());
    assert!(!sample_device(true, "receive").can_send_clipboard());
    assert!(sample_device(true, "send").can_send_clipboard());
    assert!(sample_device(true, "both").can_send_clipboard());

    let mut off_driver =
        meridian_toolkit::testing::Driver::with_size(260.0, 200.0, |_| DeviceMenuHarness {
            device: sample_device(true, "off"),
            actions: Vec::new(),
        });
    let send_files = meridian_locale::tr!("connectivity-shelf-send-files");
    let send_clip = meridian_locale::tr!("connectivity-shelf-send-clipboard");
    off_driver.press(&send_files);
    assert!(off_driver.shows(&send_clip));
    off_driver.click_at(130.0, 56.0);
    assert_eq!(
        off_driver.with(|s| s.actions.clone()),
        vec![MenuAction::SendFiles("dev-1".to_owned())]
    );

    let mut both_driver =
        meridian_toolkit::testing::Driver::with_size(260.0, 200.0, |_| DeviceMenuHarness {
            device: sample_device(true, "both"),
            actions: Vec::new(),
        });
    both_driver.press(&send_clip);
    assert_eq!(
        both_driver.with(|s| s.actions.clone()),
        vec![MenuAction::SendClipboard]
    );
}

#[test]
fn sync_service_unit_enables_starts_and_stops_disables_connect_unit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let introspection = r#"<interface name="org.freedesktop.systemd1.Manager">
        <method name="EnableUnitFiles">
            <arg type="as" direction="in"/><arg type="b" direction="in"/><arg type="b" direction="in"/>
        </method>
        <method name="DisableUnitFiles">
            <arg type="as" direction="in"/><arg type="b" direction="in"/>
        </method>
        <method name="StartUnit">
            <arg type="s" direction="in"/><arg type="s" direction="in"/>
        </method>
        <method name="StopUnit">
            <arg type="s" direction="in"/><arg type="s" direction="in"/>
        </method>
        <method name="Reload"/>
    </interface>"#;
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let recorded = std::sync::Arc::clone(&calls);
    let _service = meridian_testing::Service::builder("org.freedesktop.systemd1")
        .object("/org/freedesktop/systemd1", introspection, move |call| {
            recorded
                .lock()
                .expect("lock")
                .push(format!("{}:{}", call.method, CONNECT_UNIT));
            Ok(meridian_testing::Reply::empty())
        })
        .start(bus.address());

    let mut running = meridian_loop::Loop::new().expect("loop");
    let address = bus.address().to_owned();
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = std::rc::Rc::clone(&done);
    meridian_loop::spawn(async move {
        let connection = zbus::connection::Builder::address(address.as_str())
            .build()
            .await
            .expect("bus connection");
        sync_service_unit_on(&connection, true)
            .await
            .expect("enable+start");
        sync_service_unit_on(&connection, false)
            .await
            .expect("stop+disable");
        finished.set(true);
    });
    running.turn_until(|| done.get());

    assert_eq!(
        *calls.lock().expect("lock"),
        vec![
            format!("EnableUnitFiles:{CONNECT_UNIT}"),
            format!("Reload:{CONNECT_UNIT}"),
            format!("StartUnit:{CONNECT_UNIT}"),
            format!("StopUnit:{CONNECT_UNIT}"),
            format!("DisableUnitFiles:{CONNECT_UNIT}"),
            format!("Reload:{CONNECT_UNIT}"),
        ]
    );
}

#[test]
fn control_center_connectivity_tile_places_while_off_and_dims_disabled_icon() {
    use crate::bar::control_center::connectivity::{
        connectivity_icon_opacity, connectivity_tile_subtitle, should_auto_place_connectivity,
    };
    use crate::control_center::layout::{self, Size};

    let default_layout = layout::read(meridian_config::groups::ControlCenter::default().layout);
    assert!(should_auto_place_connectivity(
        false,
        false,
        &default_layout
    ));
    assert!(!should_auto_place_connectivity(
        true,
        false,
        &default_layout
    ));
    let mut with_tile = default_layout.clone();
    with_tile.push(("connectivity".to_owned(), Size::Medium));
    assert!(!should_auto_place_connectivity(false, true, &with_tile));

    let custom = vec![("network".to_owned(), Size::Medium)];
    assert!(!should_auto_place_connectivity(false, false, &custom));
    assert!(should_auto_place_connectivity(false, true, &custom));

    assert!((connectivity_icon_opacity(false) - 0.45).abs() < f32::EPSILON);
    assert!((connectivity_icon_opacity(true) - 1.0).abs() < f32::EPSILON);

    let dismissed = HashSet::new();
    let off = ConnectSnapshot::default();
    assert_eq!(
        connectivity_tile_subtitle(&off, &dismissed),
        meridian_locale::tr!("off")
    );
    let on_with_peer = ConnectSnapshot {
        enabled: true,
        available: true,
        devices: vec![sample_device(true, "both")],
        ..ConnectSnapshot::default()
    };
    assert_eq!(
        connectivity_tile_subtitle(&on_with_peer, &dismissed),
        "pipa"
    );
}

#[test]
fn control_center_connectivity_device_icons_match_device_kind() {
    use meridian_paired::DeviceKind;

    let icon = |kind: &str| DeviceKind::parse(kind).unwrap_or_default().icon_name();
    assert_eq!(icon("desktop"), "video-display-symbolic");
    assert_eq!(icon("laptop"), "computer-symbolic");
    assert_eq!(icon("tablet"), "tablet-symbolic");
    assert_eq!(icon("phone"), "phone-symbolic");
    assert_eq!(icon(""), "video-display-symbolic");
    assert_eq!(icon("unknown"), "video-display-symbolic");
}

struct TopStripHarness {
    has_finished: bool,
    closed: usize,
    cleared: usize,
}

impl meridian_toolkit::surface::Component for TopStripHarness {
    type Message = Message;

    fn update(&mut self, msg: Message) {
        match msg {
            Message::Close => self.closed += 1,
            Message::ClearFinished => self.cleared += 1,
            _ => {}
        }
    }

    fn view(
        &self,
        _cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        let pills = meridian_toolkit::label("pipa").into();
        vec![meridian_toolkit::surface::window(
            "top-strip",
            meridian_toolkit::surface::WindowOptions::default(),
            super::view::build_top_strip(pills, self.has_finished),
        )]
    }
}

#[test]
fn shelf_top_strip_omits_title_and_shows_close_and_conditional_clear() {
    let title = meridian_locale::tr!("connectivity-shelf-title");
    let clear = meridian_locale::tr!("connectivity-shelf-clear-finished");
    let close = meridian_locale::tr!("close");

    let mut plain =
        meridian_toolkit::testing::Driver::with_size(520.0, 64.0, |_| TopStripHarness {
            has_finished: false,
            closed: 0,
            cleared: 0,
        });
    assert!(plain.shows("pipa"));
    assert!(!plain.shows(&title));
    assert!(!plain.shows(&clear));
    plain.press(&close);
    assert_eq!(plain.with(|s| s.closed), 1);

    let mut with_finished =
        meridian_toolkit::testing::Driver::with_size(520.0, 64.0, |_| TopStripHarness {
            has_finished: true,
            closed: 0,
            cleared: 0,
        });
    assert!(!with_finished.shows(&title));
    with_finished.press(&clear);
    with_finished.press(&close);
    assert_eq!(with_finished.with(|s| (s.cleared, s.closed)), (1, 1));
}

struct ShelfInteractionHarness {
    snapshot: ConnectSnapshot,
    dismissed: HashSet<String>,
    messages: Vec<Message>,
}

impl meridian_toolkit::surface::Component for ShelfInteractionHarness {
    type Message = Message;

    fn update(&mut self, msg: Message) {
        self.messages.push(msg);
    }

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        use meridian_toolkit::{Align, WidgetLayout};
        let state = ShelfCardState {
            snapshot: &self.snapshot,
            dismissed: &self.dismissed,
            drag_target: None,
            hovered_device: None,
            hovered_tile: None,
            open_menu: None,
        };
        let card = build_shelf_card(&state, SHELF_WIDTH, meridian_motion::MotionStyle::DepthPeel)
            .align(Align::Start, Align::Start);
        vec![meridian_toolkit::surface::window(
            "shelf-interaction",
            meridian_toolkit::surface::WindowOptions::default(),
            card,
        )]
    }
}

fn scrollable_shelf_snapshot() -> ConnectSnapshot {
    let transfers = (0..10)
        .map(|idx| {
            sample_transfer(
                &format!("t-{idx}"),
                &format!("file-{idx}.pdf"),
                TransferState::Done,
                vec![PathBuf::from(format!("/tmp/file-{idx}.pdf"))],
            )
        })
        .collect();
    ConnectSnapshot {
        enabled: true,
        available: true,
        locked: false,
        devices: make_long_devices(6),
        transfers,
    }
}

fn touch_drag(
    driver: &mut meridian_toolkit::testing::Driver<ShelfInteractionHarness>,
    id: i32,
    from: (f32, f32),
    to: (f32, f32),
) {
    let start = Instant::now();
    let mid = (
        from.0 + (to.0 - from.0) * 0.4,
        from.1 + (to.1 - from.1) * 0.4,
    );
    driver.touch_down(id, from.0, from.1, start);
    driver.touch_move(id, mid.0, mid.1, start + Duration::from_millis(16));
    driver.touch_move(id, to.0, to.1, start + Duration::from_millis(32));
    driver.touch_up(id, start + Duration::from_millis(48));
}

fn feed_into_auto_shown_machine(messages: &[Message]) -> ShelfStateMachine {
    let mut machine = ShelfStateMachine::new(enabled_config());
    machine.incoming_activity();
    for msg in messages {
        if matches!(msg, Message::Close) {
            machine.close();
        } else {
            let _ = touch_interaction_transition(&mut machine, msg);
        }
    }
    machine
}

fn new_interaction_driver() -> meridian_toolkit::testing::Driver<ShelfInteractionHarness> {
    meridian_toolkit::testing::Driver::with_size(640.0, 420.0, |_| ShelfInteractionHarness {
        snapshot: scrollable_shelf_snapshot(),
        dismissed: HashSet::new(),
        messages: Vec::new(),
    })
}

fn take_messages_since(
    driver: &meridian_toolkit::testing::Driver<ShelfInteractionHarness>,
    start: usize,
) -> Vec<Message> {
    driver.with(|s| s.messages[start..].to_vec())
}

#[test]
fn shelf_card_pins_on_touch_without_pinning_on_initial_layout() {
    let mut driver = new_interaction_driver();
    let initial = driver.with(|s| s.messages.clone());
    assert!(
        !initial
            .iter()
            .any(|msg| matches!(msg, Message::PlateInteracted)),
        "initial layout must not emit PlateInteracted"
    );
    let mut after_initial = feed_into_auto_shown_machine(&initial);
    after_initial.hide_grace_elapsed();
    assert!(
        !after_initial.is_open(),
        "initial scroll layout callback must not pin an auto-shown shelf"
    );

    let card = driver
        .drawn_background_of_key("shelf-card")
        .expect("drawn shelf card")
        .rect;
    let before = driver.with(|s| s.messages.len());
    let now = Instant::now();
    driver.touch_down(
        1,
        card.x + card.width * 0.5,
        card.y + card.height - 6.0,
        now,
    );
    driver.touch_up(1, now + Duration::from_millis(20));
    let touch_msgs = take_messages_since(&driver, before);
    assert!(
        touch_msgs
            .iter()
            .any(|msg| matches!(msg, Message::PlateInteracted))
    );
    let mut after_touch = feed_into_auto_shown_machine(&touch_msgs);
    after_touch.hide_grace_elapsed();
    assert!(after_touch.is_open());
}

#[test]
fn shelf_scroll_containers_emit_positive_scroll_and_pin_auto_shown_shelf() {
    let mut driver = new_interaction_driver();

    let before_pills = driver.with(|s| s.messages.len());
    driver.scroll_in("Very-Long-Tablet-Device-Name-0", 48.0);
    let pill_msgs = take_messages_since(&driver, before_pills);
    assert!(
        pill_msgs
            .iter()
            .any(|msg| matches!(msg, Message::PlateScrolled(offset) if *offset > 0.0)),
        "horizontal device strip scroll must emit positive PlateScrolled"
    );
    let mut after_pill_scroll = feed_into_auto_shown_machine(&pill_msgs);
    after_pill_scroll.hide_grace_elapsed();
    assert!(after_pill_scroll.is_open());

    let before_grid = driver.with(|s| s.messages.len());
    driver.scroll_in("file-0.pdf", 48.0);
    let grid_msgs = take_messages_since(&driver, before_grid);
    assert!(
        grid_msgs
            .iter()
            .any(|msg| matches!(msg, Message::PlateScrolled(offset) if *offset > 0.0)),
        "vertical transfer grid scroll must emit positive PlateScrolled"
    );
    let mut after_grid_scroll = feed_into_auto_shown_machine(&grid_msgs);
    after_grid_scroll.hide_grace_elapsed();
    assert!(after_grid_scroll.is_open());

    let tile = driver
        .drawn_background_of_key(("transfer-tile", "t-0".to_owned()))
        .expect("drawn first transfer tile")
        .rect;
    let before_grid_touch = driver.with(|s| s.messages.len());
    let grid_start = (tile.x + tile.width * 0.5, tile.y + tile.height * 0.5);
    touch_drag(
        &mut driver,
        2,
        grid_start,
        (grid_start.0, grid_start.1 - 60.0),
    );
    let grid_touch_msgs = take_messages_since(&driver, before_grid_touch);
    assert!(
        !grid_touch_msgs
            .iter()
            .any(|msg| matches!(msg, Message::Close)),
        "scrolling transfer grid upward must not trigger top-strip dismissal"
    );
}

#[test]
fn shelf_top_strip_upward_swipe_closes_while_other_drags_do_not() {
    let mut driver = new_interaction_driver();
    let pill = driver
        .drawn_background_of_key(("device", "dev-0".to_owned()))
        .expect("drawn first device pill")
        .rect;
    let start = (pill.x + pill.width * 0.6, pill.y + pill.height * 0.5);

    let before_horiz = driver.with(|s| s.messages.len());
    touch_drag(&mut driver, 1, start, (start.0 - 80.0, start.1));
    let horiz_msgs = take_messages_since(&driver, before_horiz);
    assert!(
        !horiz_msgs.iter().any(|msg| matches!(msg, Message::Close)),
        "horizontal device strip drag must not dismiss shelf"
    );
    assert!(
        horiz_msgs
            .iter()
            .any(|msg| matches!(msg, Message::PlateScrolled(offset) if *offset > 0.0)),
        "horizontal touch drag must still scroll device pills"
    );

    let before_non_dismiss = driver.with(|s| s.messages.len());
    touch_drag(&mut driver, 2, start, (start.0, start.1 - 16.0));
    touch_drag(&mut driver, 3, start, (start.0, start.1 + 40.0));
    let non_dismiss = take_messages_since(&driver, before_non_dismiss);
    assert!(
        !non_dismiss.iter().any(|msg| matches!(msg, Message::Close)),
        "short upward or downward top strip drag must not close shelf"
    );

    let before_up = driver.with(|s| s.messages.len());
    touch_drag(&mut driver, 4, start, (start.0, start.1 - 40.0));
    let up_msgs = take_messages_since(&driver, before_up);
    assert_eq!(
        up_msgs
            .iter()
            .filter(|msg| matches!(msg, Message::Close))
            .count(),
        1,
        "upward swipe past threshold on top strip must emit Close once"
    );
}

#[test]
fn shelf_top_strip_buttons_work_cleanly_after_touch_pin_interaction() {
    let mut driver = new_interaction_driver();
    let clear = meridian_locale::tr!("connectivity-shelf-clear-finished");
    let before_clear = driver.with(|s| s.messages.len());
    driver.press(&clear);
    let clear_msgs = take_messages_since(&driver, before_clear);
    assert!(
        clear_msgs
            .iter()
            .any(|msg| matches!(msg, Message::ClearFinished))
    );

    let card = driver
        .drawn_background_of_key("shelf-card")
        .expect("drawn shelf card")
        .rect;
    let pill = driver
        .drawn_background_of_key(("device", "dev-0".to_owned()))
        .expect("drawn first device pill")
        .rect;
    let before_close_tap = driver.with(|s| s.messages.len());
    let now = Instant::now();
    let close_at = (card.x + card.width - 24.0, pill.y + pill.height * 0.5);
    driver.touch_down(5, close_at.0, close_at.1, now);
    driver.touch_up(5, now + Duration::from_millis(20));
    let close_msgs = take_messages_since(&driver, before_close_tap);
    let interacted_pos = close_msgs
        .iter()
        .position(|msg| matches!(msg, Message::PlateInteracted));
    let close_pos = close_msgs
        .iter()
        .position(|msg| matches!(msg, Message::Close));
    assert!(
        matches!((interacted_pos, close_pos), (Some(i), Some(c)) if i < c),
        "touching Close must emit PlateInteracted on down followed by Close on up"
    );
    let after_close = feed_into_auto_shown_machine(&close_msgs);
    assert!(
        !after_close.is_open(),
        "Close must still close shelf after PlateInteracted fires on touch down"
    );
}

struct FramedShelfHost {
    messages: Vec<Message>,
}

impl meridian_toolkit::surface::Component for FramedShelfHost {
    type Message = Message;

    fn update(&mut self, message: Message) {
        self.messages.push(message);
    }

    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        let snapshot = ConnectSnapshot::default();
        let dismissed = HashSet::new();
        let state = ShelfCardState {
            snapshot: &snapshot,
            dismissed: &dismissed,
            drag_target: None,
            hovered_device: None,
            hovered_tile: None,
            open_menu: None,
        };
        let framed = frame_shelf_card(build_shelf_card(
            &state,
            SHELF_WIDTH,
            meridian_motion::MotionStyle::DepthPeel,
        ));
        vec![meridian_toolkit::surface::window(
            "framed-shelf-probe",
            meridian_toolkit::surface::WindowOptions::default(),
            framed,
        )]
    }
}

#[test]
fn shelf_frame_reserves_top_room_without_shifting_visual_gap() {
    let mut driver =
        meridian_toolkit::testing::Driver::with_size(640.0, 420.0, |_| FramedShelfHost {
            messages: Vec::new(),
        });
    let card = driver
        .drawn_background_of_key("shelf-card")
        .expect("drawn shelf card")
        .rect;
    let style = meridian_toolkit::style::Style::new(meridian_toolkit::style::Choices::default());
    let top_shadow =
        (style.shadows.card.blur + style.shadows.card.spread - style.shadows.card.y).max(2.0);
    let fan = crate::motion::card_pose(
        meridian_motion::MotionStyle::MagneticFan,
        crate::motion::SurfaceAnchor::Top,
    );
    let fan_reach = fan.offset.1.abs() + (SHELF_WIDTH * 0.5) * fan.turn.abs().to_radians().sin();
    let lift = crate::motion::card_pose(
        meridian_motion::MotionStyle::StackLift,
        crate::motion::SurfaceAnchor::Top,
    );
    let lift_reach = lift.offset.1.abs() + lift.lift * 1.4;
    assert!(card.y >= top_shadow, "top room must clear shadow/rim");
    assert!(
        card.y >= fan_reach + top_shadow,
        "top room must clear MagneticFan travel plus shadow"
    );
    assert!(
        card.y >= lift_reach + top_shadow,
        "top room must clear StackLift travel plus shadow"
    );

    assert_eq!(plate_top_margin(24), 0);
    for bar_thickness in [32, 40, 64, 72] {
        let margin = plate_top_margin(bar_thickness);
        assert!(margin >= 0);
        assert_eq!(
            margin + card.y.round() as i32,
            bar_thickness + SHELF_GAP_BELOW_BAR
        );
    }

    driver.pointer_move(card.x + 20.0, 10.0);
    driver.click_at(card.x + 20.0, 10.0);
    assert!(driver.with(|host| {
        !host
            .messages
            .iter()
            .any(|msg| matches!(msg, Message::PlateHover(_) | Message::PlateInteracted))
    }));
}

fn parse_connectivity_keys(path: &Path) -> BTreeMap<String, BTreeSet<String>> {
    let text = fs::read_to_string(path).expect("locale file readable");
    let mut keys: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') {
            current = None;
            if let Some((id, rest)) = line.split_once('=') {
                let id = id.trim();
                if id.starts_with("connectivity-shelf-") {
                    let mut vars = BTreeSet::new();
                    collect_vars(rest, &mut vars);
                    keys.insert(id.to_owned(), vars);
                    current = Some(id.to_owned());
                }
            }
        } else if let Some(id) = &current
            && let Some(vars) = keys.get_mut(id)
        {
            collect_vars(line, vars);
        }
    }
    keys
}

fn collect_vars(segment: &str, vars: &mut BTreeSet<String>) {
    let mut rest = segment;
    while let Some((_, after)) = rest.split_once('$') {
        let name: String = after
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        if !name.is_empty() {
            vars.insert(name);
        }
        rest = after;
    }
}
