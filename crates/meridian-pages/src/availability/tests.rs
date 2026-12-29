use super::*;

#[test]
fn streaming_requires_binary_or_systemd_unit() {
    assert!(!Availability::from_probe(&Probe::default()).streaming);
    assert!(
        Availability::from_probe(&Probe {
            stream_binary: true,
            ..Probe::default()
        })
        .streaming
    );
    assert!(
        Availability::from_probe(&Probe {
            stream_unit: true,
            ..Probe::default()
        })
        .streaming
    );
}

#[test]
fn bluetooth_requires_installed_service_and_adapter_without_flickering_when_stopped() {
    // Adapter present but bluez uninstalled -> hidden.
    assert!(
        !Availability::from_probe(&Probe {
            bluetooth_adapter: true,
            ..Probe::default()
        })
        .bluetooth
    );
    // bluez installed (unit or activatable) but no adapter and daemon not running -> hidden.
    assert!(
        !Availability::from_probe(&Probe {
            bluez_unit: true,
            bluez_bus_activatable: true,
            ..Probe::default()
        })
        .bluetooth
    );
    // bluez running on a machine without Bluetooth hardware -> hidden.
    assert!(
        !Availability::from_probe(&Probe {
            bluez_unit: true,
            bluez_bus_activatable: true,
            bluez_bus_owned: true,
            ..Probe::default()
        })
        .bluetooth
    );
    // bluez installed and adapter present even while daemon is stopped -> shown.
    assert!(
        Availability::from_probe(&Probe {
            bluez_bus_activatable: true,
            bluetooth_adapter: true,
            ..Probe::default()
        })
        .bluetooth
    );
    assert!(
        Availability::from_probe(&Probe {
            bluez_unit: true,
            bluetooth_adapter: true,
            ..Probe::default()
        })
        .bluetooth
    );
}

#[test]
fn bluez_managed_objects_detects_adapter_interface() {
    use std::collections::HashMap;
    use zbus::OwnedObjectPath;

    let mut objects = meridian_loop::bus::Objects::new();
    assert!(!objects_have_bluez_adapter(&objects));

    let agent_path = OwnedObjectPath::try_from("/org/bluez").expect("object path");
    objects.insert(
        agent_path,
        HashMap::from([("org.bluez.AgentManager1".to_owned(), HashMap::new())]),
    );
    assert!(!objects_have_bluez_adapter(&objects));

    let adapter_path = OwnedObjectPath::try_from("/org/bluez/hci0").expect("object path");
    objects.insert(
        adapter_path,
        HashMap::from([(BLUEZ_ADAPTER_INTERFACE.to_owned(), HashMap::new())]),
    );
    assert!(objects_have_bluez_adapter(&objects));
}

#[test]
fn merge_preserves_live_confirmed_capabilities() {
    let live = Availability {
        streaming: true,
        bluetooth: true,
        wifi: false,
    };
    let detected = Availability {
        streaming: false,
        bluetooth: false,
        wifi: true,
    };
    assert_eq!(live.merge(detected), Availability::all());
    assert_eq!(
        Availability::none().merge(detected),
        Availability {
            streaming: false,
            bluetooth: false,
            wifi: true,
        }
    );
}

#[test]
fn wifi_requires_network_manager_and_wireless_capability() {
    // Wireless NIC present without NetworkManager -> hidden.
    assert!(
        !Availability::from_probe(&Probe {
            wireless_interface: true,
            ..Probe::default()
        })
        .wifi
    );
    // NetworkManager installed on wired-only desktop -> hidden.
    assert!(
        !Availability::from_probe(&Probe {
            nm_bus_activatable: true,
            nm_unit: true,
            ..Probe::default()
        })
        .wifi
    );
    // NetworkManager installed and wireless NIC present while daemon stopped -> shown.
    assert!(
        Availability::from_probe(&Probe {
            nm_bus_activatable: true,
            wireless_interface: true,
            ..Probe::default()
        })
        .wifi
    );
    assert!(
        Availability::from_probe(&Probe {
            nm_unit: true,
            wireless_interface: true,
            ..Probe::default()
        })
        .wifi
    );
}

#[test]
fn lists_name_gates_optional_and_modem_pages_consistently() {
    let none = Availability::none();
    assert!(none.lists_name("displays", false));
    assert!(none.lists_name("network", false));
    assert!(none.lists_name("connectivity", false));
    assert!(none.lists_name("connectivity/file-sharing", false));
    assert!(!none.lists_name("connectivity/streaming", false));
    assert!(!none.lists_name("streaming", false));
    assert!(!none.lists_name("bluetooth", false));
    assert!(!none.lists_name("wifi", false));
    assert!(!none.lists_name("mobile-network", false));
    assert!(none.lists_name("mobile-network", true));

    let all = Availability::all();
    assert!(all.lists_name("connectivity", false));
    assert!(all.lists_name("connectivity/streaming", false));
    assert!(all.lists_name("streaming", false));
    assert!(all.lists_name("bluetooth", false));
    assert!(all.lists_name("wifi", false));
}

#[test]
fn filesystem_probes_detect_units_adapters_and_wireless_interfaces() {
    let dir = tempfile::tempdir().expect("tempdir");

    let units = dir.path().join("units");
    fs::create_dir_all(&units).expect("units dir");
    assert!(!unit_exists(std::slice::from_ref(&units), STREAM_UNIT));
    fs::write(units.join(STREAM_UNIT), "[Unit]\n").expect("unit file");
    assert!(unit_exists(&[units], STREAM_UNIT));

    let bt = dir.path().join("bluetooth");
    fs::create_dir_all(&bt).expect("bt dir");
    assert!(!has_bluetooth_adapter_in(&bt));
    fs::create_dir_all(bt.join("hci0")).expect("hci0");
    assert!(has_bluetooth_adapter_in(&bt));

    let net = dir.path().join("net");
    fs::create_dir_all(net.join("eth0")).expect("eth0");
    assert!(!has_wireless_interface_in(&net));
    fs::create_dir_all(net.join("wlan0/wireless")).expect("wlan0 wireless");
    assert!(has_wireless_interface_in(&net));

    let net_phy = dir.path().join("net-phy");
    fs::create_dir_all(net_phy.join("wlp2s0/phy80211")).expect("phy80211");
    assert!(has_wireless_interface_in(&net_phy));

    let dbus = dir.path().join("dbus-system-services");
    fs::create_dir_all(&dbus).expect("dbus dir");
    assert!(!unit_exists(
        std::slice::from_ref(&dbus),
        BLUEZ_DBUS_SERVICE_FILE
    ));
    fs::write(dbus.join(BLUEZ_DBUS_SERVICE_FILE), "[D-BUS Service]\n").expect("bluez dbus service");
    assert!(unit_exists(
        std::slice::from_ref(&dbus),
        BLUEZ_DBUS_SERVICE_FILE
    ));
    assert!(!unit_exists(
        std::slice::from_ref(&dbus),
        NM_DBUS_SERVICE_FILE
    ));
    fs::write(dbus.join(NM_DBUS_SERVICE_FILE), "[D-BUS Service]\n").expect("nm dbus service");
    assert!(unit_exists(&[dbus], NM_DBUS_SERVICE_FILE));
}

#[test]
fn needs_bus_probe_only_when_bluetooth_or_wifi_unconfirmed() {
    assert!(Availability::none().needs_bus_probe());
    assert!(
        Availability {
            streaming: true,
            bluetooth: false,
            wifi: false,
        }
        .needs_bus_probe()
    );
    assert!(
        Availability {
            streaming: false,
            bluetooth: true,
            wifi: false,
        }
        .needs_bus_probe()
    );
    assert!(
        Availability {
            streaming: false,
            bluetooth: false,
            wifi: true,
        }
        .needs_bus_probe()
    );
    assert!(
        !Availability {
            streaming: false,
            bluetooth: true,
            wifi: true,
        }
        .needs_bus_probe()
    );
    assert!(!Availability::all().needs_bus_probe());
}

#[test]
fn detect_with_preserves_local_probe_immediately_without_bus() {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let probe = Probe {
        stream_binary: true,
        bluez_bus_activatable: true,
        bluetooth_adapter: true,
        nm_unit: true,
        wireless_interface: true,
        ..Probe::default()
    };
    let mut future = pin!(Availability::detect_with(probe, None));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Availability::all())
    );

    let partial = Probe {
        stream_unit: true,
        bluez_unit: true,
        bluetooth_adapter: true,
        ..Probe::default()
    };
    let mut future = pin!(Availability::detect_with(partial, None));
    assert_eq!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Availability {
            streaming: true,
            bluetooth: true,
            wifi: false,
        })
    );
}
