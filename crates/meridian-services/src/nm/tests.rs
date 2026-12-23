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
