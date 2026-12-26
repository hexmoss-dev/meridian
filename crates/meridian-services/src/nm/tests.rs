use meridian_loop::bus::get;

use super::*;

#[test]
fn link_kind_icons_match_each_variant() {
    assert_eq!(LinkKind::Ethernet.icon(), "network-wired-symbolic");
    assert_eq!(LinkKind::UsbEthernet.icon(), "network-wired-symbolic");
    assert_eq!(
        LinkKind::Bluetooth("Phone".to_owned()).icon(),
        "bluetooth-active-symbolic"
    );
    assert_eq!(
        LinkKind::Mobile.icon(),
        "network-cellular-connected-symbolic"
    );
    assert_eq!(LinkKind::Bluetooth("Phone".to_owned()).title(), "Phone");
    assert_eq!(LinkKind::Ethernet.status(PREPARING, None), "Connecting…");
    assert_eq!(
        LinkKind::Ethernet.status(DEACTIVATING, None),
        "Disconnecting…"
    );
}

#[test]
fn wifi_security_distinguishes_open_psk_transition_and_sae_only_aps() {
    assert_eq!(WifiSecurity::from_ap_flags(0, 0, 0), WifiSecurity::Open);
    assert!(!WifiSecurity::Open.is_secured());
    assert_eq!(WifiSecurity::Open.key_mgmt(), None);

    assert_eq!(
        WifiSecurity::from_ap_flags(AP_PRIVACY, 0, 0),
        WifiSecurity::Psk
    );
    assert_eq!(
        WifiSecurity::from_ap_flags(AP_PRIVACY, AP_SEC_KEY_MGMT_PSK, 0),
        WifiSecurity::Psk
    );
    assert_eq!(
        WifiSecurity::from_ap_flags(AP_PRIVACY, 0, 0x188),
        WifiSecurity::Psk
    );
    // WPA2/WPA3 transition advertises both PSK and SAE.
    assert_eq!(
        WifiSecurity::from_ap_flags(
            AP_PRIVACY,
            0,
            0x88 | AP_SEC_KEY_MGMT_PSK | AP_SEC_KEY_MGMT_SAE,
        ),
        WifiSecurity::Psk
    );
    assert_eq!(WifiSecurity::Psk.key_mgmt(), Some("wpa-psk"));

    // WPA3-Personal only advertises SAE without PSK.
    let sae = WifiSecurity::from_ap_flags(AP_PRIVACY, 0, 0x88 | AP_SEC_KEY_MGMT_SAE);
    assert_eq!(sae, WifiSecurity::Sae);
    assert!(sae.is_secured());
    assert_eq!(sae.key_mgmt(), Some("sae"));
    assert_eq!(
        WifiSecurity::from_ap_flags(0, 0, AP_SEC_KEY_MGMT_SAE),
        WifiSecurity::Sae
    );
}

#[test]
fn signal_bars_and_icon_apply_hysteresis_and_thresholds() {
    assert_eq!(signal_icon(0), "network-wireless-signal-none-symbolic");
    assert_eq!(signal_icon(6), "network-wireless-signal-weak-symbolic");
    assert_eq!(signal_icon(31), "network-wireless-signal-ok-symbolic");
    assert_eq!(signal_icon(56), "network-wireless-signal-good-symbolic");
    assert_eq!(
        signal_icon(81),
        "network-wireless-signal-excellent-symbolic"
    );

    let mut shown = signal_bars(82);
    assert_eq!(shown, 4);
    for strength in [80, 79, 81, 78, 82, 77] {
        shown = signal_bars_from(shown, strength);
        assert_eq!(shown, 4, "at {strength}");
    }
    shown = signal_bars_from(shown, 76);
    assert_eq!(shown, 3);
    assert_eq!(signal_bars_from(shown, 86), 4);
    assert_eq!(signal_bars_from(3, 20), 1);
}

#[test]
fn strongest_access_points_keeps_active_first_and_deduplicates_ssids() {
    let points = vec![
        AccessPoint {
            path: "/ap/hidden".to_owned(),
            ssid: String::new(),
            strength: 95,
            bars: 4,
            security: WifiSecurity::Psk,
        },
        AccessPoint {
            path: "/ap/home-strong".to_owned(),
            ssid: "Home".to_owned(),
            strength: 90,
            bars: 4,
            security: WifiSecurity::Psk,
        },
        AccessPoint {
            path: "/ap/home-active".to_owned(),
            ssid: "Home".to_owned(),
            strength: 40,
            bars: 2,
            security: WifiSecurity::Psk,
        },
        AccessPoint {
            path: "/ap/guest".to_owned(),
            ssid: "Guest".to_owned(),
            strength: 75,
            bars: 3,
            security: WifiSecurity::Open,
        },
    ];
    let best = strongest_access_points(&points, "/ap/home-active");
    let paths: Vec<&str> = best.iter().map(|point| point.path.as_str()).collect();
    assert_eq!(paths, ["/ap/home-active", "/ap/guest"]);
}

#[test]
fn join_settings_selects_sae_psk_or_open() {
    let sae = join_settings(WifiSecurity::Sae, Some("secret"));
    assert_eq!(
        get::<String>(&sae["802-11-wireless-security"], "key-mgmt").as_deref(),
        Some("sae")
    );
    assert_eq!(
        get::<String>(&sae["802-11-wireless-security"], "psk").as_deref(),
        Some("secret")
    );

    let psk = join_settings(WifiSecurity::Psk, Some("secret"));
    assert_eq!(
        get::<String>(&psk["802-11-wireless-security"], "key-mgmt").as_deref(),
        Some("wpa-psk")
    );

    assert!(join_settings(WifiSecurity::Open, None).is_empty());
}

#[test]
fn owe_and_enterprise_ap_flags_classify_accurately() {
    assert_eq!(
        WifiSecurity::from_ap_flags(AP_PRIVACY, 0, 0x88 | AP_SEC_KEY_MGMT_OWE),
        WifiSecurity::Open
    );
    assert_eq!(
        WifiSecurity::from_ap_flags(AP_PRIVACY, 0, 0x88 | AP_SEC_KEY_MGMT_OWE_TM),
        WifiSecurity::Open
    );
    let enterprise = WifiSecurity::from_ap_flags(AP_PRIVACY, 0, 0x88 | AP_SEC_KEY_MGMT_802_1X);
    assert_eq!(enterprise, WifiSecurity::Enterprise);
    assert!(enterprise.is_secured());
    assert_eq!(enterprise.key_mgmt(), Some("wpa-eap"));
}

#[test]
fn map_bounded_limits_in_flight_concurrency_without_dropping_items() {
    let active = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let peak = std::rc::Rc::new(std::cell::Cell::new(0_usize));
    let results = run_future(map_bounded(0..200_usize, |item| {
        let active = std::rc::Rc::clone(&active);
        let peak = std::rc::Rc::clone(&peak);
        async move {
            let now = active.get() + 1;
            active.set(now);
            peak.set(peak.get().max(now));
            meridian_loop::yield_now().await;
            active.set(active.get() - 1);
            Some(item)
        }
    }));
    assert_eq!(results.len(), 200);
    assert!(
        peak.get() <= MAX_IN_FLIGHT_CALLS,
        "peak concurrency {} exceeded {MAX_IN_FLIGHT_CALLS}",
        peak.get()
    );
}

#[test]
fn strongest_access_points_skips_nul_filled_ssids() {
    let points = vec![AccessPoint {
        path: "/ap/nuls".to_owned(),
        ssid: "\0\0\0\0".to_owned(),
        strength: 95,
        bars: 4,
        security: WifiSecurity::Open,
    }];
    assert_eq!(strongest_access_points(&points, ""), []);
}

fn run_future<T>(future: impl std::future::Future<Output = T>) -> T {
    let mut running = meridian_loop::Loop::new().expect("loop");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    loop {
        if let std::task::Poll::Ready(done) = future
            .as_mut()
            .poll(&mut std::task::Context::from_waker(waker))
        {
            return done;
        }
        assert!(std::time::Instant::now() < deadline, "timed out");
        running
            .turn(Some(std::time::Duration::from_millis(5)))
            .expect("loop turns");
    }
}

#[test]
fn read_access_points_handles_many_aps_and_sanitizes_ssids() {
    let directory = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(directory.path());
    let wireless_xml = format!(r#"<node><interface name="{WIRELESS}"/></node>"#);
    let ap_xml = format!(r#"<node><interface name="{ACCESS_POINT}"/></node>"#);

    let mut ap_paths = Vec::new();
    let mut builder = meridian_testing::Service::builder(SERVICE);
    for idx in 0..160_usize {
        let path = format!("/org/freedesktop/NetworkManager/AccessPoint/{idx}");
        let ssid: Vec<u8> = match idx {
            0 => vec![0, 0, 0, 0],
            1 => b"Cafe\x1b\nNet".to_vec(),
            _ => format!("Net-{idx}").into_bytes(),
        };
        builder = builder.properties(
            &path,
            &ap_xml,
            [
                ("Ssid", owned(ssid)),
                ("Strength", owned(70_u8)),
                ("Flags", owned(0_u32)),
                ("WpaFlags", owned(0_u32)),
                ("RsnFlags", owned(0_u32)),
            ],
        );
        ap_paths.push(object_path(&path));
    }
    let _nm = builder
        .properties(
            "/org/freedesktop/NetworkManager/Devices/0",
            &wireless_xml,
            [
                ("ActiveAccessPoint", owned(object_path("/"))),
                ("AccessPoints", owned(ap_paths)),
            ],
        )
        .start(bus.address());

    let (_, aps) = run_future(async {
        let connection = zbus::connection::Builder::address(bus.address())
            .expect("address")
            .build()
            .await
            .expect("connected");
        read_access_points(&connection, "/org/freedesktop/NetworkManager/Devices/0").await
    });
    assert_eq!(aps.len(), 159);
    assert!(aps.iter().all(|ap| !ap.ssid.contains('\0')));
    assert!(aps.iter().any(|ap| ap.ssid == "CafeNet"));
}

#[test]
fn read_devices_ignores_root_active_connection_path() {
    let directory = tempfile::tempdir().expect("tempdir");
    let bus = meridian_testing::Bus::start(directory.path());
    let device_xml = format!(r#"<node><interface name="{DEVICE}"/></node>"#);
    let active_xml = format!(r#"<node><interface name="{ACTIVE}"/></node>"#);

    let _nm = meridian_testing::Service::builder(SERVICE)
        .properties(
            "/org/freedesktop/NetworkManager/Devices/1",
            &device_xml,
            [
                ("Managed", owned(true)),
                ("State", owned(ACTIVATED)),
                ("Udi", owned("/sys/devices/pci0/eth0")),
                ("DeviceType", owned(ETHERNET)),
                ("ActiveConnection", owned(object_path("/"))),
            ],
        )
        .properties(
            "/org/freedesktop/NetworkManager/Devices/2",
            &device_xml,
            [
                ("Managed", owned(true)),
                ("State", owned(ACTIVATED)),
                ("Udi", owned("/sys/devices/pci0/eth1")),
                ("DeviceType", owned(ETHERNET)),
                (
                    "ActiveConnection",
                    owned(object_path(
                        "/org/freedesktop/NetworkManager/ActiveConnection/2",
                    )),
                ),
            ],
        )
        .properties(
            "/org/freedesktop/NetworkManager/ActiveConnection/2",
            &active_xml,
            [
                ("Id", owned("Wired")),
                ("Connection", owned(object_path("/"))),
            ],
        )
        .start(bus.address());

    let devices = run_future(async {
        let connection = zbus::connection::Builder::address(bus.address())
            .expect("address")
            .build()
            .await
            .expect("connected");
        read_devices(
            &connection,
            &[
                "/org/freedesktop/NetworkManager/Devices/1".to_owned(),
                "/org/freedesktop/NetworkManager/Devices/2".to_owned(),
            ],
        )
        .await
    });
    assert_eq!(devices.links.len(), 2);
    assert_eq!(devices.links[0].saved, None);
    assert_eq!(devices.links[1].connection.as_deref(), Some("Wired"));
    assert_eq!(devices.links[1].saved, None);
}
