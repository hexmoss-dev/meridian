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
    snapshot.primary = "802-3-ethernet".to_owned();
    assert!(!apply_closed_strength(
        &mut snapshot,
        "/ap/active",
        90,
        signal_bars(30),
        signal_bars(90)
    ));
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
        network.switched = Some((1, true));
        assert!(network.on());
        assert!(network.switch_failed(1));
        assert!(!network.on());

        // Stale failure token leaves newer toggle untouched.
        network.switch_gen = 2;
        network.switched = Some((2, true));
        assert!(!network.switch_failed(1));
        assert!(network.on());
        assert!(network.switch_failed(2));
        assert!(!network.on());

        // Mobile data optimistic toggle follows the same generation rules.
        network.data_switch_gen = 2;
        network.data_switched = Some((2, true));
        assert!(!network.data_switch_failed(1));
        assert_eq!(network.data_switched, Some((2, true)));
        assert!(network.data_switch_failed(2));
        assert_eq!(network.data_switched, None);
    });
}
