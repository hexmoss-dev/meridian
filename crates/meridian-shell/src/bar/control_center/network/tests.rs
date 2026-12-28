use meridian_services::nm::{ACTIVATED, WifiSecurity};

use super::*;

fn link(path: &str, kind: LinkKind, state: u32) -> Link {
    Link {
        path: path.to_owned(),
        kind,
        state,
        connection: (state == ACTIVATED).then(|| format!("{path} connection")),
        udi: path.to_owned(),
        saved: None,
    }
}

#[test]
fn a_phone_on_usb_is_shown_past_a_port_with_no_cable() {
    let links = [
        link("port", LinkKind::Ethernet, UNAVAILABLE),
        link("phone", LinkKind::UsbEthernet, ACTIVATED),
    ];
    assert_eq!(chosen(&links).map(|link| link.path.as_str()), Some("phone"));
    let snapshot = Snapshot {
        links: links.into(),
        wifi_device: Some("wifi".to_owned()),
        primary: "802-3-ethernet".to_owned(),
        ..Snapshot::default()
    };
    let shown = link_shown(&snapshot).expect("a link for the tile");
    assert_eq!(
        (shown.title(), shown.status()),
        ("USB Ethernet".to_owned(), "phone connection".to_owned())
    );
}

#[test]
fn the_modem_carrying_data_is_shown_before_one_that_is_only_on() {
    let modems = |states: &[(&str, State)]| -> Vec<Mobile> {
        states
            .iter()
            .map(|&(path, state)| Mobile {
                modem: Modem {
                    path: path.to_owned(),
                    state,
                    ..Modem::default()
                },
                bars: 0,
            })
            .collect()
    };
    let three = modems(&[
        ("off", State::Off),
        ("first", State::Searching),
        ("second", State::Registered),
    ]);
    let shown = |links: &[Link]| {
        modem_shown(&three, links).map(|(mobile, carries)| (mobile.modem.path.as_str(), carries))
    };
    assert_eq!(shown(&[]), Some(("first", false)));
    assert_eq!(
        shown(&[link("second", LinkKind::Mobile, ACTIVATED)]),
        Some(("second", true))
    );
    assert_eq!(
        shown(&[link("second", LinkKind::Mobile, 30)]),
        Some(("first", false))
    );
    let none = modems(&[("off", State::Off), ("locked", State::Locked)]);
    assert_eq!(modem_shown(&none, &[]), None);
}

#[test]
fn a_link_coming_up_goes_before_one_that_only_could() {
    let links = [
        link("first", LinkKind::Ethernet, 30),
        link("second", LinkKind::Mobile, 70),
    ];
    assert_eq!(
        chosen(&links).map(|link| link.path.as_str()),
        Some("second")
    );
    let links = [
        link("first", LinkKind::Ethernet, 30),
        link("second", LinkKind::Ethernet, 30),
    ];
    assert_eq!(chosen(&links).map(|link| link.path.as_str()), Some("first"));
}

#[test]
fn wifi_keeps_the_tile_while_it_is_what_is_used() {
    let snapshot = Snapshot {
        links: vec![link(
            "phone",
            LinkKind::Bluetooth("Phone".to_owned()),
            ACTIVATED,
        )],
        wifi_device: Some("wifi".to_owned()),
        primary: "802-11-wireless".to_owned(),
        ..Snapshot::default()
    };
    assert!(link_shown(&snapshot).is_none());
    let snapshot = Snapshot {
        primary: "bluetooth".to_owned(),
        ..snapshot
    };
    assert_eq!(
        link_shown(&snapshot).map(Link::title).as_deref(),
        Some("Phone")
    );
}

#[test]
fn the_icon_follows_what_the_connection_in_use_goes_over() {
    assert_eq!(primary_icon("bridge"), Some("network-wired-symbolic"));
    assert_eq!(primary_icon("bluetooth"), Some("bluetooth-active-symbolic"));
    assert_eq!(
        primary_icon("gsm"),
        Some("network-cellular-connected-symbolic")
    );
    assert_eq!(primary_icon("wireguard"), Some("network-vpn-symbolic"));
    assert_eq!(primary_icon("802-11-wireless"), None);
}

#[test]
fn a_port_with_no_cable_says_so() {
    assert_eq!(
        link("port", LinkKind::Ethernet, UNAVAILABLE).status(),
        "Cable Unplugged"
    );
    assert_eq!(
        link("modem", LinkKind::Mobile, UNAVAILABLE).status(),
        "Unavailable"
    );
    assert_eq!(
        link("port", LinkKind::Ethernet, 30).status(),
        "Disconnected"
    );
}

#[test]
fn a_signal_hovering_at_a_step_keeps_its_bars() {
    let mut shown = signal_bars(82);
    assert_eq!(shown, 4);
    for strength in [80, 79, 81, 78, 82, 77] {
        shown = signal_bars_from(shown, strength);
        assert_eq!(shown, 4, "at {strength}");
    }
    shown = signal_bars_from(shown, 76);
    assert_eq!(shown, 3, "well under the step");
    for strength in [81, 84, 80] {
        shown = signal_bars_from(shown, strength);
        assert_eq!(shown, 3, "at {strength}");
    }
    assert_eq!(signal_bars_from(shown, 86), 4, "well over it");
    assert_eq!(signal_bars_from(3, 20), 1, "a fall past several steps");
}

#[test]
fn strength_updates_ignore_inactive_aps_and_unchanged_bars_when_closed() {
    let active = AccessPoint {
        path: "/ap/active".to_owned(),
        ssid: "Home".to_owned(),
        strength: 80,
        bars: signal_bars(80),
        security: WifiSecurity::Psk,
    };
    let other = AccessPoint {
        path: "/ap/other".to_owned(),
        ssid: "Neighbor".to_owned(),
        strength: 40,
        bars: signal_bars(40),
        security: WifiSecurity::Psk,
    };
    assert!(!should_forward_strength("/ap/other", false, "/ap/active"));
    assert!(should_forward_strength("/ap/active", false, "/ap/active"));
    assert!(should_forward_strength("/ap/other", true, "/ap/active"));

    let mut snapshot = Snapshot {
        wifi_on: true,
        in_reach: vec![active.clone(), other.clone()],
        points: vec![active, other],
        active_point: "/ap/active".to_owned(),
        primary: "802-11-wireless".to_owned(),
        ..Snapshot::default()
    };
    assert!(!apply_closed_strength(
        &mut snapshot,
        "/ap/other",
        95,
        signal_bars(40),
        signal_bars(95)
    ));
    assert!(!apply_closed_strength(
        &mut snapshot,
        "/ap/active",
        79,
        signal_bars(80),
        signal_bars(80)
    ));
    assert!(apply_closed_strength(
        &mut snapshot,
        "/ap/active",
        30,
        signal_bars(80),
        signal_bars(30)
    ));
    assert_eq!(snapshot.points[0].bars, signal_bars(30));
    // Wi-Fi bar strength still updates live while Ethernet is primary.
    snapshot.primary = "802-3-ethernet".to_owned();
    assert!(apply_closed_strength(
        &mut snapshot,
        "/ap/active",
        90,
        signal_bars(30),
        signal_bars(90)
    ));
    assert_eq!(snapshot.points[0].bars, signal_bars(90));
    snapshot.wifi_on = false;
    assert!(!apply_closed_strength(
        &mut snapshot,
        "/ap/active",
        30,
        signal_bars(90),
        signal_bars(30)
    ));
}

#[test]
fn bar_icon_prioritizes_connected_wifi_over_ethernet_and_falls_back_cleanly() {
    let active = AccessPoint {
        path: "/ap/active".to_owned(),
        ssid: "Home".to_owned(),
        strength: 85,
        bars: signal_bars(85),
        security: WifiSecurity::Psk,
    };
    let eth_up = link("eth0", LinkKind::Ethernet, ACTIVATED);
    let eth_down = link("eth0", LinkKind::Ethernet, UNAVAILABLE);

    // Wi-Fi connected alongside Ethernet primary still displays Wi-Fi signal bars.
    let both_up = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        primary: "802-3-ethernet".to_owned(),
        links: vec![eth_up.clone()],
        points: vec![active.clone()],
        active_point: active.path.clone(),
        ..Snapshot::default()
    };
    assert_eq!(
        view::primary_bar_icon(&both_up, true, Some(&active), false, false),
        Some((meridian_services::nm::SIGNAL_ICONS[active.bars], true))
    );

    // Disconnected Wi-Fi falls back to active Ethernet.
    assert_eq!(
        view::primary_bar_icon(&both_up, true, None, false, false),
        Some(("network-wired-symbolic", true))
    );

    // Wi-Fi enabled without connection shows wireless offline icon.
    let wifi_disconnected = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        links: vec![eth_down.clone()],
        ..Snapshot::default()
    };
    assert_eq!(
        view::primary_bar_icon(&wifi_disconnected, true, None, false, false),
        Some(("network-wireless-offline-symbolic", false))
    );

    // Wi-Fi powered off without Ethernet shows wireless disabled icon unless airplane mode is on.
    let wifi_off = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: false,
        ..Snapshot::default()
    };
    assert_eq!(
        view::primary_bar_icon(&wifi_off, false, None, false, false),
        Some(("network-wireless-disabled-symbolic", false))
    );
    assert_eq!(
        view::primary_bar_icon(&wifi_off, false, None, false, true),
        None
    );

    // Wired-only machine with cable unplugged shows wired disconnected icon.
    let wired_only = Snapshot {
        links: vec![eth_down],
        ..Snapshot::default()
    };
    assert_eq!(
        view::primary_bar_icon(&wired_only, false, None, false, false),
        Some(("network-wired-disconnected-symbolic", false))
    );
}

#[test]
fn standalone_network_popover_uses_mobile_page_only_for_pure_cellular() {
    assert_eq!(
        view::standalone_network_popover(false, true),
        view::NetworkPopover::MobileOnly
    );
    assert_eq!(
        view::standalone_network_popover(true, true),
        view::NetworkPopover::Network
    );
    assert_eq!(
        view::standalone_network_popover(true, false),
        view::NetworkPopover::Network
    );
}

struct NetworkList {
    snapshot: Snapshot,
    wifi_on: bool,
    in_control_center: bool,
}

impl meridian_toolkit::surface::Component for NetworkList {
    type Message = Message;

    fn update(&mut self, _: Message) {}

    fn view(
        &self,
        cx: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Message>> {
        use meridian_toolkit::{
            column,
            surface::{WindowOptions, window},
        };
        let items = view::network_page_sections(
            &self.snapshot,
            self.wifi_on,
            cx.style(),
            self.in_control_center,
        );
        vec![window("network", WindowOptions::new(), column(items))]
    }
}

fn network_section_texts(snapshot: Snapshot, in_control_center: bool) -> Vec<String> {
    let wifi_on = snapshot.wifi_on;
    network_section_texts_with_wifi(snapshot, wifi_on, in_control_center)
}

fn network_section_texts_with_wifi(
    snapshot: Snapshot,
    wifi_on: bool,
    in_control_center: bool,
) -> Vec<String> {
    meridian_toolkit::testing::Driver::with_size(340.0, 600.0, move |_| NetworkList {
        snapshot,
        wifi_on,
        in_control_center,
    })
    .texts()
}

#[test]
fn vpn_and_tailscale_render_in_control_center_and_are_omitted_from_panel_popover() {
    use meridian_tailscale::{Peer, State as TailscaleState};

    let snapshot = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        points: vec![AccessPoint {
            path: "/ap/home".to_owned(),
            ssid: "Home".to_owned(),
            strength: 80,
            bars: 4,
            security: WifiSecurity::Psk,
        }],
        vpns: vec![Vpn {
            path: "/vpn/office".to_owned(),
            name: "Office VPN".to_owned(),
            active: None,
        }],
        tailnet: Some(Tailnet {
            state: TailscaleState::Running,
            operator: true,
            exit_nodes: vec![Peer {
                id: "node-1".to_owned(),
                name: "Router".to_owned(),
                online: true,
            }],
            ..Tailnet::default()
        }),
        ..Snapshot::default()
    };

    let cc_texts = network_section_texts(snapshot.clone(), true);
    assert!(cc_texts.iter().any(|text| text == "Home"), "{cc_texts:?}");
    assert!(cc_texts.iter().any(|text| text == "VPN"), "{cc_texts:?}");
    assert!(
        cc_texts.iter().any(|text| text == "Office VPN"),
        "{cc_texts:?}"
    );
    assert!(
        cc_texts.iter().any(|text| text == "Tailscale"),
        "{cc_texts:?}"
    );
    assert!(cc_texts.iter().any(|text| text == "Router"), "{cc_texts:?}");

    let panel_texts = network_section_texts(snapshot, false);
    assert!(
        panel_texts.iter().any(|text| text == "Home"),
        "{panel_texts:?}"
    );
    assert!(
        !panel_texts
            .iter()
            .any(|text| matches!(text.as_str(), "VPN" | "Office VPN" | "Tailscale" | "Router")),
        "standalone panel popover must omit VPN and Tailscale: {panel_texts:?}"
    );
}

#[test]
fn standalone_network_popover_omits_unplugged_wired_links_and_keeps_plugged_in() {
    let unplugged = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        links: vec![link("eth0", LinkKind::Ethernet, UNAVAILABLE)],
        ..Snapshot::default()
    };
    let standalone_unplugged = network_section_texts(unplugged.clone(), false);
    assert_eq!(
        standalone_unplugged
            .iter()
            .filter(|text| text.as_str() == "Wired")
            .count(),
        0,
        "standalone popover must omit unplugged wired section and row: {standalone_unplugged:?}"
    );
    let cc_unplugged = network_section_texts(unplugged, true);
    assert_eq!(
        cc_unplugged
            .iter()
            .filter(|text| text.as_str() == "Wired")
            .count(),
        2,
        "control center subpage keeps wired section and row: {cc_unplugged:?}"
    );

    let plugged = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        links: vec![link("eth0", LinkKind::Ethernet, UNAVAILABLE + 10)],
        ..Snapshot::default()
    };
    let plugged_texts = network_section_texts(plugged, false);
    assert_eq!(
        plugged_texts
            .iter()
            .filter(|text| text.as_str() == "Wired")
            .count(),
        2,
        "standalone popover must show Wired heading and row when plugged in: {plugged_texts:?}"
    );
}

#[test]
fn switch_failed_reverts_matching_generation_and_preserves_newer_toggle() {
    use meridian_toolkit::{
        Context,
        surface::{Component, Surface},
        testing::Driver,
    };

    struct Harness(RefCell<Network>);

    impl Component for Harness {
        type Message = Message;

        fn update(&mut self, _: Self::Message) {}

        fn view(&self, _: &Context) -> Vec<Surface<Self::Message>> {
            Vec::new()
        }
    }

    let driver = Driver::new(|sender| {
        let tailscale = sender.spawn(std::future::pending::<Message>());
        Harness(RefCell::new(Network {
            sender,
            connection: None,
            running: true,
            snapshot: Snapshot {
                wifi_device: Some("/wifi".to_owned()),
                wifi_on: false,
                ..Snapshot::default()
            },
            modems: Vec::new(),
            switched: None,
            switch_gen: 0,
            wifi_switched: None,
            wifi_switch_gen: 0,
            data_switched: None,
            data_switch_gen: 0,
            set_up: HashSet::new(),
            sim_lock: sim_lock::SimLock::default(),
            vpn_asked: HashMap::new(),
            settling: None,
            reading: None,
            _starting: meridian_loop::Task::start(std::future::pending::<()>()),
            _tailscale: tailscale,
            following: Vec::new(),
            watch_all_strengths: Rc::new(Cell::new(false)),
            active_point: Rc::default(),
        }))
    });

    driver.with(|harness| {
        let mut network = harness.0.borrow_mut();
        // Without a bus connection, switch_primary must not leave switched stuck.
        network.switch_primary(true);
        assert!(!network.on());
        assert_eq!(network.switched, None);

        // Matching failure token clears optimistic state back to snapshot (false).
        network.switch_gen = 1;
        network.switched = Some((1, SwitchTarget::Wifi, true));
        assert!(network.on());
        assert!(network.switch_failed(1));
        assert!(!network.on());

        // Stale failure token leaves newer toggle untouched.
        network.switch_gen = 2;
        network.switched = Some((2, SwitchTarget::Wifi, true));
        assert!(!network.switch_failed(1));
        assert!(network.on());
        assert!(network.switch_failed(2));
        assert!(!network.on());

        // Secondary Wi-Fi switch follows the same generation rules.
        network.wifi_switch_gen = 2;
        network.wifi_switched = Some((2, true));
        assert!(!network.wifi_switch_failed(1));
        assert!(network.effective_wifi_on());
        assert!(network.wifi_switch_failed(2));
        assert!(!network.effective_wifi_on());

        // Mobile data optimistic toggle follows the same generation rules.
        network.data_switch_gen = 2;
        network.data_switched = Some((2, true));
        assert!(!network.data_switch_failed(1));
        assert_eq!(network.data_switched, Some((2, true)));
        assert!(network.data_switch_failed(2));
        assert_eq!(network.data_switched, None);
    });
}

fn test_network(sender: Sender<Message>, snapshot: Snapshot) -> Network {
    let tailscale = sender.spawn(std::future::pending::<Message>());
    Network {
        sender,
        connection: None,
        running: true,
        snapshot,
        modems: Vec::new(),
        switched: None,
        switch_gen: 0,
        wifi_switched: None,
        wifi_switch_gen: 0,
        data_switched: None,
        data_switch_gen: 0,
        set_up: HashSet::new(),
        sim_lock: sim_lock::SimLock::default(),
        vpn_asked: HashMap::new(),
        settling: None,
        reading: None,
        _starting: meridian_loop::Task::start(std::future::pending::<()>()),
        _tailscale: tailscale,
        following: Vec::new(),
        watch_all_strengths: Rc::new(Cell::new(false)),
        active_point: Rc::default(),
    }
}

#[test]
fn intermediate_read_preserves_switched_states_until_reconciled_or_stopped() {
    use meridian_toolkit::{
        Context,
        surface::{Component, Surface},
        testing::Driver,
    };

    struct Harness(RefCell<Network>);

    impl Component for Harness {
        type Message = Message;

        fn update(&mut self, _: Self::Message) {}

        fn view(&self, _: &Context) -> Vec<Surface<Self::Message>> {
            Vec::new()
        }
    }

    let wifi_on_snap = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        ..Snapshot::default()
    };
    let driver = Driver::new(|sender| Harness(RefCell::new(test_network(sender, wifi_on_snap))));

    driver.with(|harness| {
        let mut network = harness.0.borrow_mut();

        // Toggling primary Wi-Fi off holds effective state across stale wifi_on=true snapshots.
        network.switched = Some((1, SwitchTarget::Wifi, false));
        assert!(!network.on());
        assert!(!network.effective_wifi_on());
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: true,
            ..Snapshot::default()
        });
        assert!(!network.on());
        assert!(!network.effective_wifi_on());
        assert_eq!(network.switched, Some((1, SwitchTarget::Wifi, false)));

        // Reconciles once NM reports wifi_on=false.
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: false,
            ..Snapshot::default()
        });
        assert!(!network.on());
        assert_eq!(network.switched, None);

        // Disconnecting primary Ethernet clears its target once Ethernet drops without suppressing Wi-Fi.
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: true,
            primary: "802-3-ethernet".to_owned(),
            links: vec![link("eth0", LinkKind::Ethernet, ACTIVATED)],
            ..Snapshot::default()
        });
        network.switched = Some((2, SwitchTarget::Link("eth0".to_owned()), false));
        assert!(!network.on());
        assert!(network.effective_wifi_on());
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: true,
            primary: "802-3-ethernet".to_owned(),
            links: vec![link("eth0", LinkKind::Ethernet, ACTIVATED)],
            ..Snapshot::default()
        });
        assert_eq!(
            network.switched,
            Some((2, SwitchTarget::Link("eth0".to_owned()), false))
        );
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: true,
            links: vec![link("eth0", LinkKind::Ethernet, 30)],
            ..Snapshot::default()
        });
        assert_eq!(network.switched, None);
        assert!(network.on());

        // Stopping NetworkManager clears pending optimistic switches.
        network.switched = Some((3, SwitchTarget::Wifi, false));
        network.wifi_switched = Some((4, false));
        network.data_switched = Some((5, true));
        network.running = false;
        network.reconcile_switches();
        assert_eq!(network.switched, None);
        assert_eq!(network.wifi_switched, None);
        assert_eq!(network.data_switched, None);
    });
}

#[test]
fn effective_wifi_on_drives_bar_icon_and_wifi_choices() {
    let active = AccessPoint {
        path: "/ap/home".to_owned(),
        ssid: "Home".to_owned(),
        strength: 85,
        bars: signal_bars(85),
        security: WifiSecurity::Psk,
    };
    let snapshot = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        points: vec![active.clone()],
        active_point: active.path.clone(),
        ..Snapshot::default()
    };

    // Optimistic off hides Wi-Fi rows and switches panel icon to disabled even while snapshot.wifi_on is still true.
    assert_eq!(
        view::primary_bar_icon(&snapshot, false, Some(&active), false, false),
        Some(("network-wireless-disabled-symbolic", false))
    );
    let collapsed = network_section_texts_with_wifi(snapshot.clone(), false, false);
    assert!(
        !collapsed.iter().any(|text| text == "Home"),
        "optimistic wifi off must hide access points immediately: {collapsed:?}"
    );

    // Optimistic on exposes Wi-Fi rows even before snapshot.wifi_on flips to true.
    let stale_off = Snapshot {
        wifi_on: false,
        ..snapshot
    };
    assert_eq!(
        view::primary_bar_icon(&stale_off, true, Some(&active), false, false),
        Some((meridian_services::nm::SIGNAL_ICONS[active.bars], true))
    );
    let expanded = network_section_texts_with_wifi(stale_off, true, false);
    assert!(
        expanded.iter().any(|text| text == "Home"),
        "optimistic wifi on must show access points immediately: {expanded:?}"
    );
}

#[test]
fn wifi_switch_paths_clear_opposite_overrides_and_reconcile() {
    use meridian_toolkit::{
        Context,
        surface::{Component, Surface},
        testing::Driver,
    };

    struct Harness(RefCell<Network>);

    impl Component for Harness {
        type Message = Message;

        fn update(&mut self, _: Self::Message) {}

        fn view(&self, _: &Context) -> Vec<Surface<Self::Message>> {
            Vec::new()
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(dir.path());
    let connection = bus.connect();
    let wifi_on_snap = Snapshot {
        wifi_device: Some("/wifi".to_owned()),
        wifi_on: true,
        ..Snapshot::default()
    };
    let driver = Driver::new(move |sender| {
        let mut network = test_network(sender, wifi_on_snap);
        network.connection = Some(connection);
        Harness(RefCell::new(network))
    });

    driver.with(|harness| {
        let mut network = harness.0.borrow_mut();

        // Primary Wi-Fi toggle off followed by set_wifi_on(true) (e.g. Airplane Mode)
        // clears the opposing primary override so reconciliation cannot get stuck.
        network.switch_primary(false);
        assert!(!network.effective_wifi_on());
        assert!(!network.on());
        network.set_wifi_on(true);
        assert!(network.effective_wifi_on());
        assert!(network.on());
        assert_eq!(network.switched, None);
        assert!(matches!(network.wifi_switched, Some((_, true))));
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: true,
            ..Snapshot::default()
        });
        assert_eq!(network.switched, None);
        assert_eq!(network.wifi_switched, None);
        assert!(network.effective_wifi_on());

        // set_wifi_on(true) followed by opposing primary Wi-Fi toggle off clears wifi_switched.
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: false,
            ..Snapshot::default()
        });
        network.set_wifi_on(true);
        assert!(network.effective_wifi_on());
        network.switch_primary(false);
        assert!(!network.effective_wifi_on());
        assert!(!network.on());
        assert_eq!(network.wifi_switched, None);
        assert!(matches!(
            network.switched,
            Some((_, SwitchTarget::Wifi, false))
        ));
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: false,
            ..Snapshot::default()
        });
        assert_eq!(network.switched, None);
        assert_eq!(network.wifi_switched, None);

        // When primary is an Ethernet link, switch_wifi must keep the link override intact.
        network.apply_snapshot(Snapshot {
            wifi_device: Some("/wifi".to_owned()),
            wifi_on: true,
            primary: "802-3-ethernet".to_owned(),
            links: vec![link("eth0", LinkKind::Ethernet, ACTIVATED)],
            ..Snapshot::default()
        });
        network.switch_primary(false);
        network.switch_wifi(false);
        assert!(matches!(
            network.switched,
            Some((_, SwitchTarget::Link(ref path), false)) if path == "eth0"
        ));
        assert!(matches!(network.wifi_switched, Some((_, false))));
        assert!(!network.effective_wifi_on());
    });
}
